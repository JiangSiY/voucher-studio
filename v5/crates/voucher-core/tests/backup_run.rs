use std::path::PathBuf;

use voucher_core::services::backup;
use voucher_core::{seed, Db};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/bootstrap.json")
}

#[test]
fn backup_run_archives_mirrors_and_reports_status() {
    let db = Db::open_memory().unwrap();
    seed::seed_demo(db.conn(), &fixtures(), true).unwrap();
    let data = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let secrets = tempfile::tempdir().unwrap();
    std::env::set_var("CENTER_BACKUP_EXTERNAL_DIR", external.path());
    std::env::set_var("CENTER_SECRETS_FILE", secrets.path().join("secrets.json"));

    let status = backup::run_backup(db.conn(), data.path()).unwrap();
    assert_eq!(status["external"]["state"], "ok");
    assert!(status["local"]
        .as_str()
        .is_some_and(|path| std::path::Path::new(path).is_file()));
    assert!(std::fs::read_dir(data.path().join("backups"))
        .unwrap()
        .flatten()
        .any(|entry| entry.path().extension().and_then(|v| v.to_str()) == Some("gz")));
    assert!(std::fs::read_dir(external.path().join("V5"))
        .unwrap()
        .flatten()
        .any(|entry| entry.path().extension().and_then(|v| v.to_str()) == Some("gz")));

    let loaded = backup::status(data.path());
    assert_eq!(loaded["backup"], status["backup"]);
    assert!(!backup::due(data.path(), 24));

    std::env::remove_var("CENTER_BACKUP_EXTERNAL_DIR");
    std::env::remove_var("CENTER_SECRETS_FILE");
}
