use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;

use voucher_core::services::backup;
use voucher_core::{seed, Db};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/bootstrap.json")
}

#[test]
fn backup_uploads_to_webdav_with_mkcol_and_put() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for _ in 0..4 {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut buffer = Vec::new();
            let mut chunk = [0u8; 4096];
            while !buffer.windows(4).any(|window| window == b"\r\n\r\n") {
                let Ok(read) = stream.read(&mut chunk) else {
                    return;
                };
                if read == 0 {
                    return;
                }
                buffer.extend_from_slice(&chunk[..read]);
            }
            let head = String::from_utf8_lossy(&buffer);
            let length = head
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .and_then(|value| value.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            let body_start = buffer
                .windows(4)
                .position(|window| window == b"\r\n\r\n")
                .map(|index| index + 4)
                .unwrap_or(buffer.len());
            let mut remaining = length.saturating_sub(buffer.len().saturating_sub(body_start));
            while remaining > 0 {
                let Ok(read) = stream.read(&mut chunk) else {
                    return;
                };
                if read == 0 {
                    break;
                }
                remaining = remaining.saturating_sub(read);
            }
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    });

    let db = Db::open_memory().unwrap();
    seed::seed_demo(db.conn(), &fixtures(), true).unwrap();
    let data = tempfile::tempdir().unwrap();
    let secrets = tempfile::tempdir().unwrap();
    std::env::set_var("CENTER_SECRETS_FILE", secrets.path().join("secrets.json"));
    std::env::set_var("CENTER_WEBDAV_URL", format!("http://127.0.0.1:{port}/dav"));
    std::env::set_var("CENTER_WEBDAV_USER", "tester");
    std::env::set_var("CENTER_WEBDAV_PASSWORD", "secret");
    let status = backup::run_backup(db.conn(), data.path()).unwrap();
    assert_eq!(status["webdav"]["state"], "ok", "{status}");
    assert!(status["webdav"]["bytes"].as_u64().unwrap_or(0) > 0);

    std::env::remove_var("CENTER_WEBDAV_URL");
    std::env::remove_var("CENTER_WEBDAV_USER");
    std::env::remove_var("CENTER_WEBDAV_PASSWORD");
    std::env::remove_var("CENTER_SECRETS_FILE");
}
