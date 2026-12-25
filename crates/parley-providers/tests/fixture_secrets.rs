//! No recorded fixture may contain a key.

use std::path::Path;

/// Key prefixes of the providers, and the header that carries most keys.
const PATTERNS: [&str; 5] = ["sk-", "sk-or-", "gsk_", "AIza", "Bearer "];

fn scan(dir: &Path, files: &mut usize) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            scan(&path, files);
            continue;
        }
        *files += 1;
        let text = std::fs::read_to_string(&path).unwrap();
        for pattern in PATTERNS {
            assert!(
                !text.contains(pattern),
                "{pattern:?} found in {}",
                path.display()
            );
        }
    }
}

#[test]
fn fixtures_contain_no_keys() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut files = 0;
    scan(&dir, &mut files);
    assert!(files > 0);
}
