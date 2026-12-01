use voucher_core::services::secrets;

#[test]
fn file_secret_backend_round_trips_and_is_0600() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("secrets.json");
    std::env::set_var("CENTER_SECRETS_FILE", &path);
    secrets::set("ocr_api_key", "sk-test").unwrap();
    assert_eq!(secrets::get("ocr_api_key").as_deref(), Some("sk-test"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    secrets::delete("ocr_api_key").unwrap();
    assert!(secrets::get("ocr_api_key").is_none());
    std::env::remove_var("CENTER_SECRETS_FILE");
}
