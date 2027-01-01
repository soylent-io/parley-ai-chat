//! `latest.json` for the app's updater: the installers of a release, signed.

use std::fs;
use std::path::{Path, PathBuf};

use minisign::{SecretKey, SecretKeyBox};
use parley_core::dirs::APP;
use parley_update::install::InstallKind;
use parley_update::{Artifact, MANIFEST, Manifest, SIGNATURE_SUFFIX, Version, fetch};

const REPO: &str = env!("CARGO_PKG_HOMEPAGE");
/// The key in the apps built now.
const PUBLIC_KEY: &str = "packaging/update-signing.pub";
/// While the key changes: the one in the apps already installed, which the
/// release is still signed with.
const OLD_PUBLIC_KEY: &str = "packaging/update-signing-old.pub";

/// How the app was installed, its CPU, and the end of the installer's name
/// before an optional `-unsigned` and the extension.
fn installers() -> [(InstallKind, &'static str, &'static str); 5] {
    let mac = || InstallKind::MacBundle(PathBuf::new());
    [
        (mac(), "aarch64", "macos_arm64"),
        (mac(), "x86_64", "macos_x86_64"),
        (InstallKind::Msi, "x86_64", "windows_x86_64"),
        (InstallKind::Deb, "x86_64", "linux_x86_64"),
        (InstallKind::Rpm, "x86_64", "linux_x86_64"),
    ]
}

pub fn run(dir: &Path, tag: &str, root: &Path) -> Result<(), String> {
    let var = |name| std::env::var(name).unwrap_or_default();
    let key = secret_key(
        &var("UPDATE_SIGNING_KEY"),
        var("UPDATE_SIGNING_KEY_PASSWORD"),
    )?;
    write(dir, tag, &key, &public_key(root)?)?;
    println!("{MANIFEST} for {tag} signed and checked");
    Ok(())
}

fn secret_key(text: &str, password: String) -> Result<SecretKey, String> {
    if text.trim().is_empty() {
        return Err("UPDATE_SIGNING_KEY is empty".into());
    }
    // The cause could quote the key.
    let unreadable = |_| "UPDATE_SIGNING_KEY cannot be read with this password".to_owned();
    let key = || SecretKeyBox::from_string(text).map_err(unreadable);
    if password.is_empty()
        && let Ok(key) = key()?.into_unencrypted_secret_key()
    {
        return Ok(key);
    }
    // Also with an empty password: minisign encrypts a key with that too.
    key()?.into_secret_key(Some(password)).map_err(unreadable)
}

/// The public key that installed apps check this release with.
fn public_key(root: &Path) -> Result<String, String> {
    let old = root.join(OLD_PUBLIC_KEY);
    let file = if old.exists() {
        old
    } else {
        root.join(PUBLIC_KEY)
    };
    fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))
}

/// Writes the manifest and its signature to `dir`, after checking every
/// signature as the app does.
fn write(dir: &Path, tag: &str, key: &SecretKey, public: &str) -> Result<(), String> {
    let version: Version = tag
        .strip_prefix('v')
        .ok_or_else(|| format!("{tag} is not v<version>"))?
        .parse()?;
    let public = [fetch::public_key(public)?];
    let sign = |name: &str, bytes: &[u8]| {
        let comment = format!("Parley {version} {name}");
        let signature = minisign::sign(None, key, bytes, Some(&comment), None)
            .map_err(|e| format!("signing {name}: {e}"))?
            .into_string();
        fetch::verify(&public, bytes, &signature)
            .map_err(|e| format!("{name}: signature does not match the public key: {e}"))?;
        Ok::<_, String>(signature)
    };
    let mut platforms = std::collections::BTreeMap::new();
    for (kind, arch, system) in installers() {
        let extension = kind.extension();
        let stem = format!("{APP}_{version}_{system}");
        let names = [
            format!("{stem}.{extension}"),
            format!("{stem}-unsigned.{extension}"),
        ];
        let name = names
            .iter()
            .find(|name| dir.join(name).is_file())
            .ok_or_else(|| format!("{} lacks {}", dir.display(), names[0]))?;
        let bytes = fs::read(dir.join(name)).map_err(|e| format!("{name}: {e}"))?;
        let artifact = Artifact {
            url: format!("{REPO}/releases/download/{tag}/{name}"),
            size: bytes.len() as u64,
            signature: sign(name, &bytes)?,
        };
        platforms.insert(kind.manifest_key(arch), artifact);
    }
    let manifest = Manifest {
        version,
        notes_url: format!("{REPO}/releases/tag/{tag}"),
        platforms,
    };
    let json = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    let signature = sign(MANIFEST, &json)?;
    let save = |name: &str, bytes: &[u8]| {
        fs::write(dir.join(name), bytes).map_err(|e| format!("writing {name}: {e}"))
    };
    save(MANIFEST, &json)?;
    save(
        &format!("{MANIFEST}{SIGNATURE_SUFFIX}"),
        signature.as_bytes(),
    )
}

#[cfg(test)]
mod tests {
    use minisign::{KeyAlgorithm, KeyPair};

    use super::*;

    fn key_pair() -> (SecretKey, String) {
        let pair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap();
        (pair.sk, pair.pk.to_box().unwrap().into_string())
    }

    /// A release folder; the MSI is unsigned.
    fn release() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "parley_0.3.1_macos_arm64.dmg",
            "parley_0.3.1_macos_x86_64.dmg",
            "parley_0.3.1_windows_x86_64-unsigned.msi",
            "parley_0.3.1_linux_x86_64.deb",
            "parley_0.3.1_linux_x86_64.rpm",
        ] {
            fs::write(dir.path().join(name), name).unwrap();
        }
        dir
    }

    #[test]
    fn manifest_lists_and_signs_every_installer() {
        let dir = release();
        let (key, public) = key_pair();
        write(dir.path(), "v0.3.1", &key, &public).unwrap();

        let public = [fetch::public_key(&public).unwrap()];
        let text = |name: &str| fs::read_to_string(dir.path().join(name)).unwrap();
        let json = text("latest.json");
        fetch::verify(&public, json.as_bytes(), &text("latest.json.minisig")).unwrap();
        let manifest: Manifest = serde_json::from_str(&json).unwrap();
        assert_eq!(manifest.version.to_string(), "0.3.1");
        assert_eq!(manifest.notes_url, format!("{REPO}/releases/tag/v0.3.1"));
        assert_eq!(manifest.platforms.len(), installers().len());
        for (platform, artifact) in &manifest.platforms {
            let (base, name) = artifact.url.rsplit_once('/').unwrap();
            assert_eq!(base, format!("{REPO}/releases/download/v0.3.1"));
            let bytes = text(name).into_bytes();
            assert_eq!(artifact.size, bytes.len() as u64, "{platform}");
            fetch::verify(&public, &bytes, &artifact.signature).unwrap();
        }
        assert!(
            manifest.platforms["windows-x86_64"]
                .url
                .ends_with("-unsigned.msi")
        );
    }

    /// The packaging scripts name them so.
    #[test]
    fn names_are_the_ones_of_the_scripts() {
        let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts");
        let read = |name: &str| fs::read_to_string(scripts.join(name)).unwrap();
        let library = read("lib/package.sh");
        assert!(library.contains(r#"'%s_%s_%s_%s%s.%s' "$APP_SHORT_NAME" "$APP_VERSION""#));
        for (kind, _, system) in installers() {
            let (os, arch) = system.split_once('_').unwrap();
            let script = read(&format!("package-{os}.sh"));
            let extension = kind.extension();
            let has = |arch: &str, suffix: &str| {
                script.contains(&format!("artifact_name {os} {arch} {suffix} {extension})"))
            };
            let is_named = has(arch, r#""""#)
                || has(arch, r#""$SUFFIX""#)
                || has(r#""$ARCH""#, r#""$SUFFIX""#)
                    && script.contains(&format!(") ARCH={arch} ;;"));
            assert!(is_named, "{system} {extension}");
            if script.contains("$SUFFIX") {
                assert!(script.contains(r#"SUFFIX="-unsigned""#), "{os}");
            }
        }
    }

    #[test]
    fn nothing_is_written_without_an_installer_or_with_another_key() {
        let dir = release();
        let (key, public) = key_pair();
        let (_, other) = key_pair();
        let e = write(dir.path(), "v0.3.1", &key, &other).unwrap_err();
        assert!(e.contains("does not match"), "{e}");
        assert!(write(dir.path(), "0.3.1", &key, &public).is_err());
        fs::remove_file(dir.path().join("parley_0.3.1_linux_x86_64.rpm")).unwrap();
        let e = write(dir.path(), "v0.3.1", &key, &public).unwrap_err();
        assert!(e.contains("linux_x86_64.rpm"), "{e}");
        assert!(!dir.path().join("latest.json").exists());
    }

    /// The release that brings the new key is signed with the old one.
    #[test]
    fn key_change_signs_once_with_the_old_key() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("packaging")).unwrap();
        let (old_key, old) = key_pair();
        let (new_key, new) = key_pair();
        let dir = release();
        let sign = |key| write(dir.path(), "v0.3.1", key, &public_key(root.path())?);
        fs::write(root.path().join(PUBLIC_KEY), &new).unwrap();
        fs::write(root.path().join(OLD_PUBLIC_KEY), &old).unwrap();
        sign(&old_key).unwrap();
        sign(&new_key).unwrap_err();
        fs::remove_file(root.path().join(OLD_PUBLIC_KEY)).unwrap();
        sign(&new_key).unwrap();
        sign(&old_key).unwrap_err();
    }

    /// Made by pressing Enter at minisign's password prompts.
    #[test]
    fn key_encrypted_with_an_empty_password_signs() {
        let pair = KeyPair::generate_encrypted_keypair(KeyAlgorithm::Ed25519, Some(String::new()))
            .unwrap();
        let text = pair.sk.to_box(None).unwrap().into_string();
        let public = pair.pk.to_box().unwrap().into_string();
        let key = secret_key(&text, String::new()).unwrap();
        write(release().path(), "v0.3.1", &key, &public).unwrap();
        assert!(secret_key(&text, "other".into()).is_err());
    }

    #[test]
    fn unreadable_keys_are_refused_without_their_text() {
        let error = |text: &str| secret_key(text, String::new()).err().unwrap();
        assert_eq!(error(""), "UPDATE_SIGNING_KEY is empty");
        assert!(!error("untrusted comment: x\nc2VjcmV0").contains("c2VjcmV0"));
        let (key, _) = key_pair();
        let text = key.to_box(None).unwrap().into_string();
        assert!(secret_key(&text, String::new()).is_ok());
    }
}
