//! A log file is created in `<data_dir>/logs`; redacted values stay out of it.

use parley_app::logging;

#[test]
fn creates_log_file_in_data_dir() {
    let data_dir = tempfile::tempdir().unwrap();
    let dirs = parley_core::dirs::AppDirs {
        config_dir: data_dir.path().join("config"),
        data_dir: data_dir.path().to_path_buf(),
        updates_dir: data_dir.path().join("updates"),
    };
    logging::init(&dirs.log_dir()).unwrap();
    let key = parley_core::Redacted::new("sk-secret");
    tracing::info!(%key, ?key, "hello from the log test");
    tracing::error!(target: "genai::client", "response body");
    logging::flush();

    let files: Vec<_> = std::fs::read_dir(dirs.log_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(files.len(), 1, "{files:?}");
    let name = files[0].file_name().unwrap().to_string_lossy();
    assert!(
        name.starts_with(logging::LOG_FILE_PREFIX) && name.ends_with(".log"),
        "{name}"
    );
    let text = std::fs::read_to_string(&files[0]).unwrap();
    assert!(text.contains("hello from the log test"), "{text}");
    assert!(!text.contains("response body"), "{text}");
    assert!(text.contains("<redacted>"), "{text}");
    assert!(!text.contains("sk-secret"), "{text}");
}
