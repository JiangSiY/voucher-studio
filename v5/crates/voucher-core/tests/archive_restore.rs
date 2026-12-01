use std::path::PathBuf;

use voucher_core::services::backup;
use voucher_core::{seed, Db};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/bootstrap.json")
}

#[test]
fn tar_archive_is_listed_and_staged_for_restore() {
    let db = Db::open_memory().unwrap();
    seed::seed_demo(db.conn(), &fixtures(), true).unwrap();
    let data = tempfile::tempdir().unwrap();
    let secrets = tempfile::tempdir().unwrap();
    std::env::set_var("CENTER_SECRETS_FILE", secrets.path().join("secrets.json"));
    let status = backup::run_backup(db.conn(), data.path()).unwrap();
    let stamp = status["backup"].as_str().unwrap().to_string();

    let archives = backup::list_archives(data.path()).unwrap();
    assert_eq!(archives.len(), 1);
    assert_eq!(archives[0]["archive"], stamp);
    assert!(archives[0]["bytes"].as_u64().unwrap() > 0);

    backup::stage_restore_archive(data.path(), &stamp).unwrap();
    let pending = std::fs::read_to_string(data.path().join("restore.pending")).unwrap();
    assert!(pending.ends_with(&format!("archive-{stamp}")));
    assert!(std::path::Path::new(&pending).join("voucher.db").is_file());

    assert!(backup::stage_restore_archive(data.path(), "../evil").is_err());
    assert!(backup::stage_restore_archive(data.path(), "missing").is_err());
}

#[test]
fn webdav_settings_roundtrip_hides_password() {
    let db = Db::open_memory().unwrap();
    let secrets = tempfile::tempdir().unwrap();
    std::env::set_var("CENTER_SECRETS_FILE", secrets.path().join("secrets.json"));
    let saved = backup::save_webdav_settings(
        db.conn(),
        Some("https://dav.example.com/dav/"),
        Some("owner@example.com"),
        Some("app-password"),
    )
    .unwrap();
    assert_eq!(saved["url"], "https://dav.example.com/dav");
    assert_eq!(saved["configured"], true);
    assert_eq!(saved["passwordSet"], true);
    assert!(saved.get("password").is_none());

    let loaded = backup::webdav_settings(db.conn());
    assert_eq!(loaded["userSource"], "config");
    assert_eq!(loaded["url"], "https://dav.example.com/dav");
    assert!(backup::webdav_config(db.conn()).is_some());

    assert!(backup::save_webdav_settings(db.conn(), Some("ftp://x"), None, None).is_err());
    std::fs::remove_file(secrets.path().join("secrets.json")).ok();
}
