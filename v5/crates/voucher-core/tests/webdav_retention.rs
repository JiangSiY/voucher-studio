use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use chrono::{Datelike, Duration, Local};
use voucher_core::services::backup;
use voucher_core::{seed, Db};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/bootstrap.json")
}

fn read_request(stream: &mut std::net::TcpStream) -> (String, String) {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    while !buffer.windows(4).any(|window| window == b"\r\n\r\n") {
        let read = stream.read(&mut chunk).unwrap_or(0);
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
    let head = String::from_utf8_lossy(&buffer).to_string();
    let method = head
        .lines()
        .next()
        .unwrap_or("")
        .split(' ')
        .next()
        .unwrap_or("")
        .to_string();
    let path = head
        .lines()
        .next()
        .unwrap_or("")
        .split(' ')
        .nth(1)
        .unwrap_or("")
        .to_string();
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
        let read = stream.read(&mut chunk).unwrap_or(0);
        if read == 0 {
            break;
        }
        remaining = remaining.saturating_sub(read);
    }
    (method, path)
}

fn reply(stream: &mut std::net::TcpStream, status: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: application/xml\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
}

#[test]
fn webdav_prunes_current_daily_and_previous_monthly() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let deletes = Arc::new(Mutex::new(Vec::new()));
    let deletes_thread = deletes.clone();

    let now = Local::now().date_naive();
    let current = now.format("%Y/%m").to_string();
    let previous_date = now.with_day(1).unwrap() - Duration::days(1);
    let previous = previous_date.format("%Y/%m").to_string();
    let current_prefix = now.format("%Y%m").to_string();
    let previous_prefix = previous_date.format("%Y%m").to_string();
    let current_thread = current.clone();
    let previous_thread = previous.clone();
    let current_prefix_thread = current_prefix.clone();
    let previous_prefix_thread = previous_prefix.clone();

    std::thread::spawn(move || {
        for _ in 0..16 {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let (method, path) = read_request(&mut stream);
            match method.as_str() {
                "PROPFIND" => {
                    let is_previous = path.contains(&previous_thread);
                    let folder = if is_previous {
                        &previous_thread
                    } else {
                        &current_thread
                    };
                    let count = if is_previous { 2 } else { 10 };
                    let prefix = if is_previous {
                        &previous_prefix_thread
                    } else {
                        &current_prefix_thread
                    };
                    let mut xml = String::from("<d:multistatus xmlns:d=\"DAV:\">");
                    for index in 1..=count {
                        xml.push_str(&format!(
                            "<d:response><d:href>/dav/V5/{folder}/{prefix}01-0000{index:02}.tar.gz</d:href></d:response>"
                        ));
                    }
                    xml.push_str("</d:multistatus>");
                    reply(&mut stream, "207 Multi-Status", &xml);
                }
                "DELETE" => {
                    deletes_thread.lock().unwrap().push(path);
                    reply(&mut stream, "200 OK", "");
                }
                _ => reply(&mut stream, "200 OK", ""),
            }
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
    std::env::set_var("CENTER_WEBDAV_DAILY_DAYS", "7");

    let status = backup::run_backup(db.conn(), data.path()).unwrap();
    assert_eq!(status["webdav"]["state"], "ok", "{status}");
    assert_eq!(status["webdav"]["pruned"], 4, "{status}");
    let paths = deletes.lock().unwrap().clone();
    assert_eq!(paths.len(), 4, "{paths:?}");
    assert!(paths.iter().any(|path| path.contains(&current)));
    assert!(paths.iter().any(|path| path.contains(&previous)));

    std::env::remove_var("CENTER_SECRETS_FILE");
    std::env::remove_var("CENTER_WEBDAV_URL");
    std::env::remove_var("CENTER_WEBDAV_USER");
    std::env::remove_var("CENTER_WEBDAV_PASSWORD");
    std::env::remove_var("CENTER_WEBDAV_DAILY_DAYS");
}
