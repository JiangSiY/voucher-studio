//! HTTP 层：路由 + 请求解析 + 响应组装（hyper 1.x，手写路由）。
//!
//! 路由表：
//! ```text
//! GET  /api/health            健康检查（不需要登录）
//! GET  /api/auth/status       是否需要初始化 / 是否已登录
//! POST /api/auth/setup        首次设置访问密码
//! POST /api/auth/login        登录
//! POST /api/auth/logout       退出登录
//! GET  /api/capabilities      能力探测（本地 OCR / 平台 / 版本）
//! POST /api/cmd/{cmd}         业务命令（等价桌面版 invoke）
//! POST /api/upload            multipart 上传导入
//! GET  /api/asset?path=       图片/PDF 资源（附件预览）
//! GET  /api/download?path=    下载（导出批次、备份包）
//! GET  /api/events            SSE：后台任务进度/备份状态（text/event-stream）
//! GET  /*                     前端静态文件（SPA fallback）
//! ```

use std::convert::Infallible;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Body, Frame, Incoming};
use hyper::header::{HeaderValue, CONTENT_TYPE};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{json, Value};
use tokio::io::{AsyncRead, ReadBuf};
use tokio::net::TcpListener;
use tokio::sync::broadcast;

use crate::auth;
use crate::events::ServerEvent;
use crate::files;
use crate::rpc;
use crate::state::{ApiErr, AppState};
use crate::upload;

type Resp = Response<BoxBody<Bytes, Infallible>>;

/// 应用页 CSP（M6）：静态 SPA，脚本/样式/连接都同源；Vue 的 `:style` 需要 unsafe-inline。
const CSP_APP: &str = "default-src 'self'; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; script-src 'self'; connect-src 'self'; font-src 'self' data:; object-src 'none'; base-uri 'none'; frame-ancestors 'none'";
/// 附件/导出里的 HTML/SVG 是用户上传内容：禁止脚本与外部资源。
const CSP_ASSET: &str = "default-src 'none'; style-src 'unsafe-inline'; sandbox";

pub async fn serve(state: Arc<AppState>, addr: SocketAddr) -> std::io::Result<()> {
    let listener = TcpListener::bind(addr).await?;
    serve_listener(state, listener).await
}

/// 已绑定端口的服务循环（测试用 `:0` 拿临时端口后直接调用）。
pub async fn serve_listener(state: Arc<AppState>, listener: TcpListener) -> std::io::Result<()> {
    let addr = listener
        .local_addr()
        .map(|a| a.to_string())
        .unwrap_or_else(|_| "(unknown)".into());
    log::info!("Center 服务端已监听 http://{addr}");
    loop {
        let (stream, peer) = listener.accept().await?;
        let st = state.clone();
        let peer_ip = peer.ip().to_string();
        tokio::spawn(async move {
            let io = TokioIo::new(stream);
            let svc = service_fn(move |req: Request<Incoming>| {
                let st = st.clone();
                let ip = peer_ip.clone();
                async move { Ok::<_, Infallible>(route(req, st, ip).await) }
            });
            if let Err(e) = http1::Builder::new().serve_connection(io, svc).await {
                log::debug!("{peer} 连接结束：{e}");
            }
        });
    }
}

async fn route(req: Request<Incoming>, st: Arc<AppState>, peer_ip: String) -> Resp {
    match handle(req, st, peer_ip).await {
        Ok(r) => r,
        Err(e) => {
            if e.status >= 500 {
                log::error!("{} {} → {}", e.code, e.message, e.status);
            }
            json_resp(e.status, e.body(), vec![])
        }
    }
}

async fn handle(
    req: Request<Incoming>,
    st: Arc<AppState>,
    peer_ip: String,
) -> Result<Resp, ApiErr> {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_string();
    let headers = req.headers().clone();

    if path.starts_with("/api/") {
        return api(method, &path, &query, headers, req, st, peer_ip).await;
    }

    if method != Method::GET && method != Method::HEAD {
        return Err(ApiErr::new(405, "method_not_allowed", "只支持 GET"));
    }
    match files::read_spa(&st, &path).await {
        Some((bytes, mime, immutable)) => {
            let cache = if immutable {
                "public, max-age=31536000, immutable"
            } else {
                "no-cache"
            };
            Ok(bytes_resp(
                200,
                mime,
                bytes,
                vec![("cache-control".into(), cache.into())],
            ))
        }
        None => Err(ApiErr::not_found(format!(
            "找不到 {path}（前端未构建请先 npm run build）"
        ))),
    }
}

fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        if k != key {
            return None;
        }
        Some(percent_decode(v))
    })
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

async fn read_body(req: Request<Incoming>, limit: usize) -> Result<Vec<u8>, ApiErr> {
    let body = Limited::new(req.into_body(), limit);
    let collected = body
        .collect()
        .await
        .map_err(|e| ApiErr::new(413, "too_large", format!("请求体过大或读取失败：{e}")))?;
    Ok(collected.to_bytes().to_vec())
}

fn require_user(st: &Arc<AppState>, headers: &hyper::HeaderMap) -> Result<i64, ApiErr> {
    auth::current_user(&st.ctx, headers)
        .ok_or_else(|| ApiErr::unauthorized("未登录，请先输入访问密码"))
}

async fn api(
    method: Method,
    path: &str,
    query: &str,
    headers: hyper::HeaderMap,
    req: Request<Incoming>,
    st: Arc<AppState>,
    peer_ip: String,
) -> Result<Resp, ApiErr> {
    match (method.as_str(), path) {
        ("GET", "/api/health") => Ok(json_resp(
            200,
            json!({ "ok": true, "version": env!("CARGO_PKG_VERSION") }),
            vec![],
        )),
        ("GET", "/api/auth/status") => {
            let st2 = st.clone();
            let h2 = headers.clone();
            let body = tokio::task::spawn_blocking(move || auth::status(&st2.ctx, &h2))
                .await
                .map_err(|e| ApiErr::internal(format!("状态查询线程异常：{e}")))?;
            Ok(json_resp(200, body, vec![]))
        }
        ("POST", "/api/auth/setup") | ("POST", "/api/auth/login") => {
            let raw = read_body(req, 64 * 1024).await?;
            let parsed: auth::PasswordBody = serde_json::from_slice(&raw)
                .map_err(|_| ApiErr::bad_request("invalid", "请求体应为 {\"password\":\"...\"}"))?;
            let is_setup = path.ends_with("setup");
            let st2 = st.clone();
            let h2 = headers.clone();
            let ip = peer_ip.clone();
            let reply = tokio::task::spawn_blocking(move || {
                if is_setup {
                    auth::setup(&st2, &h2, &parsed)
                } else {
                    auth::login(&st2, &h2, &parsed, &ip)
                }
            })
            .await
            .map_err(|e| ApiErr::internal(format!("认证线程异常：{e}")))??;
            let extra = reply.headers.into_iter().collect::<Vec<_>>();
            Ok(json_resp(200, reply.body, extra))
        }
        ("POST", "/api/auth/logout") => {
            let st2 = st.clone();
            let h2 = headers.clone();
            let reply = tokio::task::spawn_blocking(move || auth::logout(&st2, &h2))
                .await
                .map_err(|e| ApiErr::internal(format!("退出线程异常：{e}")))?;
            Ok(json_resp(200, reply.body, reply.headers))
        }
        ("GET", "/api/events") => {
            require_user(&st, &headers)?;
            Ok(sse_resp(st.events.subscribe()))
        }
        ("GET", "/api/capabilities") => {
            require_user(&st, &headers)?;
            Ok(json_resp(200, rpc::capabilities(&st), vec![]))
        }
        ("POST", cmd_path) if cmd_path.starts_with("/api/cmd/") => {
            require_user(&st, &headers)?;
            let cmd = cmd_path.trim_start_matches("/api/cmd/").to_string();
            let raw = read_body(req, 32 * 1024 * 1024).await?;
            let args: Value = if raw.is_empty() {
                json!({})
            } else {
                serde_json::from_slice(&raw)
                    .map_err(|_| ApiErr::bad_request("invalid", "命令参数不是合法 JSON"))?
            };
            let st2 = st.clone();
            let out = tokio::task::spawn_blocking(move || rpc::run(&st2, &cmd, args))
                .await
                .map_err(|e| ApiErr::internal(format!("命令线程异常：{e}")))??;
            Ok(json_resp(200, out, vec![]))
        }
        ("POST", "/api/upload") => {
            require_user(&st, &headers)?;
            let ct = headers
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            let raw = read_body(req, upload::MAX_BODY).await?;
            let parts = upload::parse_multipart(&ct, &raw)
                .map_err(|e| ApiErr::bad_request("invalid", e))?;
            let st2 = st.clone();
            let out = tokio::task::spawn_blocking(move || -> Result<Value, ApiErr> {
                let staged = upload::stage_files(&st2, &parts)?;
                let result = upload::run_staged(&st2, &staged);
                // stage 模式的文件要继续被后续命令引用（台账 CSV 预演→写入），不能清
                if staged.mode != "stage" {
                    upload::cleanup(&staged.paths);
                }
                result
            })
            .await
            .map_err(|e| ApiErr::internal(format!("导入线程异常：{e}")))??;
            Ok(json_resp(200, out, vec![]))
        }
        ("GET", "/api/asset") => {
            require_user(&st, &headers)?;
            let raw = query_param(query, "path")
                .ok_or_else(|| ApiErr::bad_request("invalid", "缺少 path 参数"))?;
            let p = files::resolve_in_data_dir(&st, &raw, files::DataScope::Asset)?;
            let file = tokio::fs::File::open(&p)
                .await
                .map_err(|e| ApiErr::not_found(format!("读取失败：{e}")))?;
            let mime = files::mime_of(&p);
            let mut extra = vec![("cache-control".into(), "private, no-store".into())];
            if mime.starts_with("text/html") || mime == "image/svg+xml" {
                extra.push(("content-security-policy".into(), CSP_ASSET.into()));
            }
            Ok(file_resp(mime, file, extra))
        }
        ("GET", "/api/download") => {
            require_user(&st, &headers)?;
            let raw = query_param(query, "path")
                .ok_or_else(|| ApiErr::bad_request("invalid", "缺少 path 参数"))?;
            let p = files::resolve_in_data_dir(&st, &raw, files::DataScope::Download)?;
            let file = tokio::fs::File::open(&p)
                .await
                .map_err(|e| ApiErr::not_found(format!("读取失败：{e}")))?;
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "download".into());
            let mime = files::mime_of(&p);
            // 文件名含中文时必须用 filename*，否则 Chrome 会乱码
            let encoded = percent_encode(&name);
            Ok(file_resp(
                mime,
                file,
                vec![
                    (
                        "content-disposition".into(),
                        format!(
                            "attachment; filename=\"{}\"; filename*=UTF-8''{}",
                            encoded, encoded
                        ),
                    ),
                    ("cache-control".into(), "private, no-store".into()),
                ],
            ))
        }
        _ => Err(ApiErr::not_found(format!("未知接口：{path}"))),
    }
}

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn sse_resp(rx: broadcast::Receiver<ServerEvent>) -> Resp {
    let body = crate::sse::body(rx);
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"))
        .header("cache-control", "no-cache, no-transform")
        .header("connection", "keep-alive")
        .header("x-accel-buffering", "no")
        .header("x-content-type-options", "nosniff")
        .header("referrer-policy", "no-referrer")
        .header("x-frame-options", "DENY")
        .body(body)
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::from_static(b"")).boxed()))
}

fn json_resp(status: u16, body: Value, extra: Vec<(String, String)>) -> Resp {
    let bytes = serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec());
    bytes_resp(status, "application/json; charset=utf-8", bytes, extra)
}

/// 文件流式响应体：按块读文件，不再把整个 PDF/备份读进内存。
/// 读错误只能提前结束连接（Body 的错误类型是 Infallible），日志留现场。
struct FileBody {
    file: tokio::fs::File,
    buf: Vec<u8>,
    eof: bool,
}

impl FileBody {
    fn new(file: tokio::fs::File) -> Self {
        Self {
            file,
            buf: vec![0u8; 64 * 1024],
            eof: false,
        }
    }
}

impl Body for FileBody {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let this = self.get_mut();
        if this.eof {
            return Poll::Ready(None);
        }
        let FileBody { file, buf, eof } = this;
        let mut read_buf = ReadBuf::new(buf);
        match Pin::new(file).poll_read(cx, &mut read_buf) {
            Poll::Ready(Ok(())) => {
                let filled = read_buf.filled();
                if filled.is_empty() {
                    *eof = true;
                    Poll::Ready(None)
                } else {
                    Poll::Ready(Some(Ok(Frame::data(Bytes::copy_from_slice(filled)))))
                }
            }
            Poll::Ready(Err(e)) => {
                log::warn!("流式响应读取失败，连接提前结束：{e}");
                *eof = true;
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }

    fn is_end_stream(&self) -> bool {
        self.eof
    }
}

/// 与 [`bytes_resp`] 相同的安全响应头，但 body 走文件流。
fn file_resp(mime: &str, file: tokio::fs::File, extra: Vec<(String, String)>) -> Resp {
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(
            CONTENT_TYPE,
            HeaderValue::from_str(mime)
                .unwrap_or(HeaderValue::from_static("application/octet-stream")),
        )
        .header("x-content-type-options", "nosniff")
        .header("referrer-policy", "no-referrer")
        .header("x-frame-options", "DENY")
        .header(
            "permissions-policy",
            "camera=(), microphone=(), geolocation=()",
        );
    if mime.starts_with("text/html") {
        builder = builder.header("content-security-policy", CSP_APP);
    }
    for (k, v) in extra {
        if let (Ok(name), Ok(val)) = (
            hyper::header::HeaderName::try_from(k.as_str()),
            HeaderValue::from_str(&v),
        ) {
            builder = builder.header(name, val);
        }
    }
    builder
        .body(FileBody::new(file).boxed())
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::from_static(b"{}")).boxed()))
}

fn bytes_resp(status: u16, mime: &str, bytes: Vec<u8>, extra: Vec<(String, String)>) -> Resp {
    let mut builder = Response::builder()
        .status(StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR));
    builder = builder
        .header(
            CONTENT_TYPE,
            HeaderValue::from_str(mime)
                .unwrap_or(HeaderValue::from_static("application/octet-stream")),
        )
        .header("x-content-type-options", "nosniff")
        .header("referrer-policy", "no-referrer")
        .header("x-frame-options", "DENY")
        .header(
            "permissions-policy",
            "camera=(), microphone=(), geolocation=()",
        );
    if mime.starts_with("text/html") {
        builder = builder.header("content-security-policy", CSP_APP);
    }
    for (k, v) in extra {
        if let (Ok(name), Ok(val)) = (
            hyper::header::HeaderName::try_from(k.as_str()),
            HeaderValue::from_str(&v),
        ) {
            builder = builder.header(name, val);
        }
    }
    builder
        .body(Full::new(Bytes::from(bytes)).boxed())
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::from_static(b"{}")).boxed()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use voucher_core::CoreContext;

    #[tokio::test]
    async fn responses_carry_security_headers() {
        let html = bytes_resp(200, "text/html; charset=utf-8", b"x".to_vec(), vec![]);
        assert_eq!(
            html.headers().get("x-content-type-options").unwrap(),
            "nosniff"
        );
        assert_eq!(html.headers().get("x-frame-options").unwrap(), "DENY");
        assert_eq!(
            html.headers().get("referrer-policy").unwrap(),
            "no-referrer"
        );
        assert_eq!(
            html.headers().get("content-security-policy").unwrap(),
            CSP_APP
        );
        let json = json_resp(200, serde_json::json!({"ok": true}), vec![]);
        assert_eq!(
            json.headers().get("x-content-type-options").unwrap(),
            "nosniff"
        );
        assert!(json.headers().get("content-security-policy").is_none());
    }

    #[tokio::test]
    async fn sse_response_sets_event_stream_headers() {
        let tx = crate::events::new_channel();
        let resp = sse_resp(tx.subscribe());
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers()
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("text/event-stream")
        );
        assert_eq!(
            resp.headers()
                .get("cache-control")
                .and_then(|v| v.to_str().ok()),
            Some("no-cache, no-transform")
        );
    }

    #[tokio::test]
    async fn sse_endpoint_smoke_over_ephemeral_port() {
        use std::time::Duration;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpStream;

        let dir = std::env::temp_dir().join(format!(
            "center-sse-smoke-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let ctx = CoreContext::init(Some(dir.clone())).expect("init ctx");
        auth::bootstrap_password(&ctx, "correct-password").expect("bootstrap user");
        let state = Arc::new(AppState {
            ctx: Arc::new(ctx),
            web_dir: dir.clone(),
            cookie_secure: false,
            events: crate::events::new_channel(),
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind :0");
        let addr = listener.local_addr().expect("local addr");
        let server = tokio::spawn(serve_listener(state.clone(), listener));

        // 1) 登录拿 Cookie
        let body = r#"{"password":"correct-password"}"#;
        let login_req = format!(
            "POST /api/auth/login HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let mut stream = TcpStream::connect(addr).await.expect("connect login");
        stream
            .write_all(login_req.as_bytes())
            .await
            .expect("write login");
        let mut login_buf = Vec::new();
        // PBKDF2 在 debug 构建下明显慢于 release；600k 轮时 3s 会假失败。
        let _ =
            tokio::time::timeout(Duration::from_secs(30), stream.read_to_end(&mut login_buf)).await;
        let login_text = String::from_utf8_lossy(&login_buf).to_string();
        assert!(login_text.contains(" 200 "), "登录响应：{login_text}");
        let lower = login_text.to_ascii_lowercase();
        let start = lower
            .find("set-cookie: center_session=")
            .expect("Set-Cookie")
            + "set-cookie: center_session=".len();
        let token: String = login_text[start..]
            .chars()
            .take_while(|c| *c != ';' && *c != '\r' && *c != '\n')
            .collect();
        assert!(!token.is_empty(), "会话 token 为空");

        // 2) 订阅 SSE，然后广播一条 progress
        let sse_req = format!(
            "GET /api/events HTTP/1.1\r\nHost: localhost\r\nCookie: center_session={token}\r\n\r\n"
        );
        let mut sse = TcpStream::connect(addr).await.expect("connect sse");
        sse.write_all(sse_req.as_bytes()).await.expect("write sse");
        let tx = state.events.clone();
        tokio::spawn(async move {
            for _ in 0..20 {
                tokio::time::sleep(Duration::from_millis(100)).await;
                crate::events::publish(
                    &tx,
                    "progress",
                    json!({"taskId":"smoke","phase":"ocr","percent":50,"message":"smoke"}),
                );
            }
        });
        let mut sse_buf = Vec::new();
        let mut chunk = [0u8; 2048];
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while std::time::Instant::now() < deadline {
            if String::from_utf8_lossy(&sse_buf).contains("event: progress") {
                break;
            }
            match tokio::time::timeout(Duration::from_millis(500), sse.read(&mut chunk)).await {
                Ok(Ok(0)) => break,
                Ok(Ok(n)) => sse_buf.extend_from_slice(&chunk[..n]),
                _ => {}
            }
        }
        let sse_text = String::from_utf8_lossy(&sse_buf).to_string();
        assert!(
            sse_text.contains("content-type: text/event-stream"),
            "SSE 响应头：{sse_text}"
        );
        assert!(sse_text.contains("event: progress"), "SSE 事件：{sse_text}");
        assert!(
            sse_text.contains("\"taskId\":\"smoke\""),
            "SSE 体：{sse_text}"
        );

        // 3) 客户端断开不应打死服务：断开后 /api/health 仍应 200
        drop(sse);
        tokio::time::sleep(Duration::from_millis(100)).await;
        let health_req = "GET /api/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
        let mut health = TcpStream::connect(addr).await.expect("connect health");
        health
            .write_all(health_req.as_bytes())
            .await
            .expect("write health");
        let mut health_buf = Vec::new();
        let _ =
            tokio::time::timeout(Duration::from_secs(3), health.read_to_end(&mut health_buf)).await;
        let health_text = String::from_utf8_lossy(&health_buf).to_string();
        assert!(
            health_text.contains(" 200 "),
            "断开后健康检查：{health_text}"
        );

        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn json_response_is_boxed_and_serialized() {
        let resp = json_resp(200, serde_json::json!({"ok": true}), vec![]);
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers()
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("application/json; charset=utf-8")
        );
    }
}
