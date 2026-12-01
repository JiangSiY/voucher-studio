use std::collections::HashMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::header::{HeaderMap, HeaderValue, CONTENT_TYPE, COOKIE, SET_COOKIE};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{json, Value};
use tokio::net::TcpListener;

use voucher_api::{
    AllocationInput, DocumentFilter, DocumentInput, MeterInput, PartyInput, PaymentInput,
    ProjectInput, ReadingInput, SettlementInput,
};
use voucher_core::models::CoreError;
use voucher_core::services::{
    accounting, attachments, auth, backup, documents, exports, funds, imports, master, meta, ocr,
    prints, workbooks,
};

use crate::state::AppState;

type Resp = Response<Full<Bytes>>;

#[derive(Debug)]
struct ApiErr {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl ApiErr {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }
    fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", message)
    }
    fn unauthorized() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "unauthorized", "login required")
    }
    fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", message)
    }
    fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, "conflict", message)
    }
    fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", message)
    }
}

impl From<rusqlite::Error> for ApiErr {
    fn from(error: rusqlite::Error) -> Self {
        Self::internal(format!("database: {error}"))
    }
}

impl From<CoreError> for ApiErr {
    fn from(error: CoreError) -> Self {
        match error {
            CoreError::NotFound(message) => Self::not_found(message),
            CoreError::Conflict(message) => Self::conflict(message),
            CoreError::Validation(message) => Self::bad_request(message),
            CoreError::NotConfigured(message) => {
                Self::new(StatusCode::CONFLICT, "ocr_not_configured", message)
            }
            CoreError::Upstream(message) => Self::new(StatusCode::BAD_GATEWAY, "upstream", message),
            CoreError::OldSchema(version) => {
                Self::internal(format!("old schema v{version}: use the archived v4 app"))
            }
            CoreError::FutureSchema(version) => Self::internal(format!("future schema v{version}")),
            CoreError::Sql(error) => Self::internal(format!("database: {error}")),
            CoreError::Io(error) => Self::internal(format!("io: {error}")),
            CoreError::Json(error) => Self::bad_request(format!("json: {error}")),
        }
    }
}

pub async fn serve(state: Arc<AppState>, addr: SocketAddr) -> std::io::Result<()> {
    let listener = TcpListener::bind(addr).await?;
    serve_listener(state, listener).await
}

pub async fn serve_listener(state: Arc<AppState>, listener: TcpListener) -> std::io::Result<()> {
    let addr = listener
        .local_addr()
        .map(|a| a.to_string())
        .unwrap_or_else(|_| "(unknown)".into());
    log::info!("V5 center-server listening on http://{addr}");
    loop {
        let (stream, _peer) = listener.accept().await?;
        let st = state.clone();
        tokio::spawn(async move {
            let io = TokioIo::new(stream);
            let service = service_fn(move |req: Request<Incoming>| {
                let st = st.clone();
                async move { Ok::<_, Infallible>(route(req, st).await) }
            });
            if let Err(error) = hyper::server::conn::http1::Builder::new()
                .serve_connection(io, service)
                .await
            {
                log::debug!("connection closed: {error}");
            }
        });
    }
}

async fn route(req: Request<Incoming>, st: Arc<AppState>) -> Resp {
    let mut response = match handle(req, st).await {
        Ok(response) => response,
        Err(error) => {
            if error.status.is_server_error() {
                log::error!("{}: {}", error.code, error.message);
            }
            json_resp(
                error.status,
                json!({"code": error.code, "message": error.message}),
            )
        }
    };
    let headers = response.headers_mut();
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    headers.insert(
        "content-security-policy",
        HeaderValue::from_static(
            "default-src 'self'; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline';              script-src 'self'; connect-src 'self'; font-src 'self' data:; frame-ancestors 'none'",
        ),
    );
    response
}

async fn handle(req: Request<Incoming>, st: Arc<AppState>) -> Result<Resp, ApiErr> {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_string();
    let headers = req.headers().clone();

    if path.starts_with("/api/") {
        return api(req, st, method, &path, &query, &headers).await;
    }
    if method != Method::GET && method != Method::HEAD {
        return Err(ApiErr::new(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "only GET/HEAD",
        ));
    }
    static_file(&st, &path).await
}

async fn api(
    req: Request<Incoming>,
    st: Arc<AppState>,
    method: Method,
    path: &str,
    query: &str,
    headers: &HeaderMap,
) -> Result<Resp, ApiErr> {
    if method == Method::GET && path == "/api/health" {
        let db = st.db.lock().map_err(|_| ApiErr::internal("db lock"))?;
        return Ok(json_resp(
            StatusCode::OK,
            json!({
                "ok": true,
                "version": env!("CARGO_PKG_VERSION"),
                "schemaVersion": voucher_core::SCHEMA_VERSION,
                "tables": db.table_count().map_err(ApiErr::from)?,
                "views": db.view_count().map_err(ApiErr::from)?,
            }),
        ));
    }

    let session = cookie_value(headers, "vs_session");

    if method == Method::GET && path == "/api/auth/status" {
        let db = st.db.lock().map_err(|_| ApiErr::internal("db lock"))?;
        let status = auth::status(db.conn(), session.as_deref()).map_err(ApiErr::from)?;
        return Ok(json_resp(
            StatusCode::OK,
            json!({
                "needsSetup": status.needs_setup,
                "authenticated": status.authenticated,
                "authRequired": st.auth_required,
            }),
        ));
    }

    if method == Method::POST && path == "/api/auth/setup" {
        let body = read_json(req).await?;
        let password = body
            .get("password")
            .and_then(Value::as_str)
            .ok_or_else(|| ApiErr::bad_request("password is required"))?;
        let db = st.db.lock().map_err(|_| ApiErr::internal("db lock"))?;
        let session = auth::setup(db.conn(), password).map_err(ApiErr::from)?;
        return Ok(with_session(
            json!({"ok": true, "user": "owner"}),
            &session,
            st.cookie_secure,
        ));
    }

    if method == Method::POST && path == "/api/auth/login" {
        let body = read_json(req).await?;
        let password = body
            .get("password")
            .and_then(Value::as_str)
            .ok_or_else(|| ApiErr::bad_request("password is required"))?;
        let db = st.db.lock().map_err(|_| ApiErr::internal("db lock"))?;
        let session = auth::login(db.conn(), password).map_err(ApiErr::from)?;
        return Ok(with_session(
            json!({"ok": true, "user": "owner"}),
            &session,
            st.cookie_secure,
        ));
    }

    if method == Method::POST && path == "/api/auth/password" {
        let body = read_json(req).await?;
        let current = body
            .get("current")
            .and_then(Value::as_str)
            .ok_or_else(|| ApiErr::bad_request("current password is required"))?;
        let next = body
            .get("next")
            .and_then(Value::as_str)
            .ok_or_else(|| ApiErr::bad_request("next password is required"))?;
        let db = st.db.lock().map_err(|_| ApiErr::internal("db lock"))?;
        auth::change_password(db.conn(), current, next).map_err(ApiErr::from)?;
        return Ok(clear_session(json!({"ok": true}), st.cookie_secure));
    }

    if method == Method::POST && path == "/api/auth/logout" {
        if let Some(session) = session.as_deref() {
            let db = st.db.lock().map_err(|_| ApiErr::internal("db lock"))?;
            let _ = auth::logout(db.conn(), session);
        }
        return Ok(clear_session(json!({"ok": true}), st.cookie_secure));
    }

    if st.auth_required {
        let allowed = session
            .as_deref()
            .map(|id| {
                st.db
                    .lock()
                    .ok()
                    .map(|db| auth::validate(db.conn(), id).unwrap_or(false))
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        if !allowed {
            return Err(ApiErr::unauthorized());
        }
    }

    if let Some(response) = export_route(&st, &method, path, query).await? {
        return Ok(response);
    }

    // Attachments use raw bodies (not JSON), so handle them before the JSON body path.
    if method == Method::POST
        && path.starts_with("/api/documents/")
        && path.ends_with("/attachments")
    {
        let doc_no = percent_decode(
            path.trim_start_matches("/api/documents/")
                .trim_end_matches("/attachments")
                .trim_end_matches('/'),
        );
        if doc_no.is_empty() {
            return Err(ApiErr::bad_request("document number is required"));
        }
        let file_name = header_str(headers, "x-file-name").unwrap_or_else(|| "upload.bin".into());
        let mime = header_str(headers, "content-type")
            .unwrap_or_else(|| "application/octet-stream".into());
        let bytes = read_raw_body(req, 20 * 1024 * 1024).await?;
        let db = st.db.lock().map_err(|_| ApiErr::internal("db lock"))?;
        let row = attachments::create(
            db.conn(),
            &st.data_dir,
            &doc_no,
            &percent_decode(&file_name),
            &mime,
            &bytes,
        )
        .map_err(ApiErr::from)?;
        return Ok(json_resp(StatusCode::CREATED, row));
    }

    if path.starts_with("/api/attachments/") {
        let rest = path.trim_start_matches("/api/attachments/");
        let mut parts = rest.split('/');
        let attachment_no = percent_decode(parts.next().unwrap_or(""));
        let action = parts.next().unwrap_or("");
        if attachment_no.is_empty() {
            return Err(ApiErr::not_found("attachment number is required"));
        }
        if method == Method::GET && action == "file" {
            let (file_path, _file_name, mime) = {
                let db = st.db.lock().map_err(|_| ApiErr::internal("db lock"))?;
                let (path, name) = attachments::file(db.conn(), &st.data_dir, &attachment_no)
                    .map_err(ApiErr::from)?;
                let mime: String = db
                    .conn()
                    .query_row(
                        "SELECT mime_type FROM attachments WHERE attachment_no = ?1",
                        rusqlite::params![attachment_no],
                        |row| row.get(0),
                    )
                    .unwrap_or_else(|_| "application/octet-stream".into());
                (path, name, mime)
            };
            let bytes = tokio::fs::read(&file_path)
                .await
                .map_err(|e| ApiErr::internal(format!("read attachment: {e}")))?;
            return Ok(Response::builder()
                .status(StatusCode::OK)
                .header(CONTENT_TYPE, mime)
                .header("content-disposition", "inline")
                .header("cache-control", "private, max-age=300")
                .body(Full::new(Bytes::from(bytes)))
                .unwrap());
        }

        if method == Method::POST && action == "ocr" {
            if std::env::var("CENTER_OCR_STUB").as_deref() == Ok("1") {
                let db = st.db.lock().map_err(|_| ApiErr::internal("db lock"))?;
                let row = attachments::mark_ocr(db.conn(), &attachment_no, "done", Some(0.0))
                    .map_err(ApiErr::from)?;
                let _ = ocr::record_call(db.conn(), 1);
                return Ok(json_resp(StatusCode::OK, row));
            }
            // 1) Read metadata/config under the DB lock, then drop it before the network call.
            let prepared = {
                let db = st.db.lock().map_err(|_| ApiErr::internal("db lock"))?;
                let cfg = ocr::runtime_config(db.conn())
                    .map_err(ApiErr::from)?
                    .ok_or_else(|| {
                        ApiErr::new(
                        StatusCode::CONFLICT,
                        "ocr_not_configured",
                        "真实 OCR 未配置：在设置 → 云端 OCR 填 Key，或设置 CENTER_OCR_API_KEY。",
                    )
                    })?;
                let (path, _file_name) = attachments::file(db.conn(), &st.data_dir, &attachment_no)
                    .map_err(ApiErr::from)?;
                let mime = db
                    .conn()
                    .query_row(
                        "SELECT mime_type FROM attachments WHERE attachment_no = ?1",
                        rusqlite::params![attachment_no],
                        |row| row.get::<_, String>(0),
                    )
                    .unwrap_or_else(|_| "image/jpeg".into());
                (path, mime, cfg)
            };
            // 2) Blocking HTTP must not hold the DB mutex nor block the async runtime.
            let (path, mime, cfg) = prepared;
            let started_at = voucher_core::now();
            let started = std::time::Instant::now();
            let model = cfg.model.clone();
            let engine = ocr::engine_name(&cfg.api_url);
            let outcome =
                match tokio::task::spawn_blocking(move || ocr::recognize_file(&path, &mime, &cfg))
                    .await
                {
                    Ok(Ok(outcome)) => outcome,
                    Ok(Err(error)) => {
                        record_ocr_failure(
                            st.as_ref(),
                            &attachment_no,
                            &error.to_string(),
                            &started_at,
                            started,
                            &model,
                            &engine,
                        );
                        return Err(ApiErr::from(error));
                    }
                    Err(error) => {
                        let message = format!("ocr task: {error}");
                        record_ocr_failure(
                            st.as_ref(),
                            &attachment_no,
                            &message,
                            &started_at,
                            started,
                            &model,
                            &engine,
                        );
                        return Err(ApiErr::internal(message));
                    }
                };
            let finished_at = voucher_core::now();
            let duration_ms = started.elapsed().as_millis() as i64;
            // 3) Persist the result with a fresh short-lived lock.
            let db = st.db.lock().map_err(|_| ApiErr::internal("db lock"))?;
            let _ = ocr::record_call(db.conn(), 1);
            let row = attachments::mark_ocr_result_meta(
                db.conn(),
                &attachment_no,
                "done",
                outcome.confidence,
                &outcome.text,
                &outcome.fields.to_string(),
                Some(&started_at),
                Some(&finished_at),
                Some(duration_ms),
                &outcome.model,
                &outcome.engine,
            )
            .map_err(ApiErr::from)?;
            return Ok(json_resp(
                StatusCode::OK,
                json!({
                    "attachment": row,
                    "text": outcome.text,
                    "fields": outcome.fields,
                    "confidence": outcome.confidence,
                }),
            ));
        }

        let db = st.db.lock().map_err(|_| ApiErr::internal("db lock"))?;
        return match (method, action) {
            (Method::GET, "") => {
                let row = attachments::get(db.conn(), &attachment_no).map_err(ApiErr::from)?;
                Ok(json_resp(StatusCode::OK, row))
            }
            (Method::DELETE, "") => {
                attachments::delete(db.conn(), &st.data_dir, &attachment_no)
                    .map_err(ApiErr::from)?;
                Ok(json_resp(StatusCode::OK, json!({"ok": true})))
            }
            (Method::POST, "primary") => {
                attachments::set_primary(db.conn(), &attachment_no).map_err(ApiErr::from)?;
                Ok(json_resp(StatusCode::OK, json!({"ok": true})))
            }
            _ => Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "unsupported attachment route",
            )),
        };
    }

    // Read JSON bodies before locking SQLite, so no `&Connection` is held across await.
    let wants_body = matches!(method, Method::POST | Method::PATCH);
    let body = if wants_body {
        Some(read_json(req).await?)
    } else {
        None
    };

    // Backup snapshots under the DB lock, releases it, then tars/uploads off the async runtime.
    if method == Method::POST && path == "/api/backup" {
        let st = st.clone();
        let row = tokio::task::spawn_blocking(move || -> Result<Value, ApiErr> {
            let (base, webdav) = {
                let db = st.db.lock().map_err(|_| ApiErr::internal("db lock"))?;
                let base = backup::create_backup(db.conn(), &st.data_dir).map_err(ApiErr::from)?;
                let webdav = backup::webdav_config(db.conn());
                (base, webdav)
            };
            backup::finalize_backup(&st.data_dir, base, webdav).map_err(ApiErr::from)
        })
        .await
        .map_err(|error| ApiErr::internal(error.to_string()))??;
        return Ok(json_resp(StatusCode::OK, row));
    }

    if method == Method::POST && path == "/api/settings/webdav/test" {
        let st = st.clone();
        let value = tokio::task::spawn_blocking(move || {
            let config = st
                .db
                .lock()
                .ok()
                .and_then(|db| backup::webdav_config(db.conn()));
            backup::test_webdav_config(config)
        })
        .await
        .map_err(|error| ApiErr::internal(error.to_string()))?;
        return Ok(json_resp(StatusCode::OK, value));
    }

    let db = st.db.lock().map_err(|_| ApiErr::internal("db lock"))?;
    let conn = db.conn();

    if method == Method::GET && path == "/api/meta" {
        return Ok(json_resp(
            StatusCode::OK,
            serde_json::to_value(meta::meta(conn).map_err(ApiErr::from)?)
                .map_err(|e| ApiErr::internal(e.to_string()))?,
        ));
    }

    if method == Method::GET && path == "/api/bootstrap" {
        let period = query_map(query)
            .get("period")
            .cloned()
            .unwrap_or_else(|| "2026-10".into());
        let data = voucher_api::bootstrap(conn, &period).map_err(ApiErr::from)?;
        return Ok(json_resp(
            StatusCode::OK,
            serde_json::to_value(data).map_err(|e| ApiErr::internal(e.to_string()))?,
        ));
    }

    if method == Method::GET
        && path.starts_with("/api/documents/")
        && path.ends_with("/attachments")
    {
        let doc_no = percent_decode(
            path.trim_start_matches("/api/documents/")
                .trim_end_matches("/attachments")
                .trim_end_matches('/'),
        );
        let rows = attachments::list(conn, &doc_no).map_err(ApiErr::from)?;
        return Ok(json_resp(
            StatusCode::OK,
            serde_json::to_value(rows).map_err(|e| ApiErr::internal(e.to_string()))?,
        ));
    }
    if path == "/api/documents" || path.starts_with("/api/documents/") {
        return documents_api(conn, method, path, query, body);
    }
    if path == "/api/payments" || path.starts_with("/api/payments/") {
        return payments_api(conn, method, path, body);
    }
    if path == "/api/settlements" || path.starts_with("/api/settlements/") {
        return settlements_api(conn, method, path, query, body);
    }
    if path == "/api/imports" {
        if method != Method::GET {
            return Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "GET",
            ));
        }
        let rows = imports::batches(conn).map_err(ApiErr::from)?;
        return Ok(json_resp(
            StatusCode::OK,
            serde_json::to_value(rows).map_err(|e| ApiErr::internal(e.to_string()))?,
        ));
    }
    if path == "/api/imports/master" {
        if method != Method::POST {
            return Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "POST",
            ));
        }
        let input: voucher_api::ImportMasterInput = body_input(body)?;
        let result = imports::import_master(conn, &input).map_err(ApiErr::from)?;
        return Ok(json_resp(
            StatusCode::OK,
            serde_json::to_value(result).map_err(|e| ApiErr::internal(e.to_string()))?,
        ));
    }
    if path == "/api/imports/opening-balances" {
        if method != Method::POST {
            return Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "POST",
            ));
        }
        let body = body.ok_or_else(|| ApiErr::bad_request("body is required"))?;
        let rows: Vec<voucher_api::OpeningBalanceInput> =
            serde_json::from_value(body.get("rows").cloned().unwrap_or(Value::Array(vec![])))
                .map_err(|e| ApiErr::bad_request(format!("json: {e}")))?;
        let result = imports::import_opening(conn, &rows).map_err(ApiErr::from)?;
        return Ok(json_resp(
            StatusCode::OK,
            serde_json::to_value(result).map_err(|e| ApiErr::internal(e.to_string()))?,
        ));
    }
    if path == "/api/imports/documents" {
        if method != Method::POST {
            return Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "POST",
            ));
        }
        let body = body.ok_or_else(|| ApiErr::bad_request("body is required"))?;
        let rows: Vec<voucher_api::DocumentInput> =
            serde_json::from_value(body.get("rows").cloned().unwrap_or(Value::Array(vec![])))
                .map_err(|e| ApiErr::bad_request(format!("json: {e}")))?;
        let result = imports::import_documents(conn, &rows).map_err(ApiErr::from)?;
        return Ok(json_resp(
            StatusCode::OK,
            serde_json::to_value(result).map_err(|e| ApiErr::internal(e.to_string()))?,
        ));
    }
    if let Some(batch_no) = path.strip_prefix("/api/imports/") {
        if batch_no.is_empty() || batch_no.contains('/') {
            return Err(ApiErr::not_found("import batch"));
        }
        if method != Method::GET {
            return Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "GET",
            ));
        }
        let row = imports::batch(conn, batch_no).map_err(ApiErr::from)?;
        return Ok(json_resp(StatusCode::OK, row));
    }
    if let Some(kind) = path.strip_prefix("/api/exports/") {
        if method != Method::GET {
            return Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "GET",
            ));
        }
        let kind = kind.strip_suffix(".csv").unwrap_or(kind);
        let (file, csv) = exports::export_csv(conn, kind).map_err(ApiErr::from)?;
        return Ok(Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "text/csv; charset=utf-8")
            .header(
                "content-disposition",
                format!("attachment; filename=\"{file}\""),
            )
            .body(Full::new(Bytes::from(csv)))
            .unwrap());
    }
    if path == "/api/backup/status" {
        if method != Method::GET {
            return Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "GET",
            ));
        }
        return Ok(json_resp(StatusCode::OK, backup::status(&st.data_dir)));
    }
    if path == "/api/backup" {
        return match method {
            Method::GET => {
                let rows = backup::list_backups(&st.data_dir).map_err(ApiErr::from)?;
                Ok(json_resp(
                    StatusCode::OK,
                    serde_json::to_value(rows).map_err(|e| ApiErr::internal(e.to_string()))?,
                ))
            }
            _ => Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "GET or POST",
            )),
        };
    }
    if path == "/api/restore" {
        if method != Method::POST {
            return Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "POST",
            ));
        }
        let body = body.ok_or_else(|| ApiErr::bad_request("body is required"))?;
        let name = body
            .get("backup")
            .and_then(Value::as_str)
            .ok_or_else(|| ApiErr::bad_request("backup is required"))?;
        let row = backup::stage_restore(&st.data_dir, name).map_err(ApiErr::from)?;
        return Ok(json_resp(StatusCode::OK, row));
    }
    if path == "/api/backup/archives" {
        if method != Method::GET {
            return Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "GET",
            ));
        }
        let rows = backup::list_archives(&st.data_dir).map_err(ApiErr::from)?;
        return Ok(json_resp(
            StatusCode::OK,
            serde_json::to_value(rows).map_err(|e| ApiErr::internal(e.to_string()))?,
        ));
    }
    if path == "/api/restore/archive" {
        if method != Method::POST {
            return Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "POST",
            ));
        }
        let body = body.ok_or_else(|| ApiErr::bad_request("body is required"))?;
        let archive = body
            .get("archive")
            .and_then(Value::as_str)
            .ok_or_else(|| ApiErr::bad_request("archive is required"))?;
        let row = backup::stage_restore_archive(&st.data_dir, archive).map_err(ApiErr::from)?;
        return Ok(json_resp(StatusCode::OK, row));
    }
    if path == "/api/settings/webdav" {
        return match method {
            Method::GET => {
                let value = backup::webdav_settings(conn);
                Ok(json_resp(StatusCode::OK, value))
            }
            Method::PATCH => {
                let body = body.ok_or_else(|| ApiErr::bad_request("body is required"))?;
                let url = body.get("url").and_then(Value::as_str);
                let user = body.get("user").and_then(Value::as_str);
                let password = body.get("password").and_then(Value::as_str);
                let value = backup::save_webdav_settings(conn, url, user, password)
                    .map_err(ApiErr::from)?;
                Ok(json_resp(StatusCode::OK, value))
            }
            _ => Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "GET or PATCH",
            )),
        };
    }
    if path == "/api/settings/ocr" {
        return match method {
            Method::GET => {
                let value = ocr::settings(conn).map_err(ApiErr::from)?;
                Ok(json_resp(StatusCode::OK, value))
            }
            Method::PATCH => {
                let body = body.ok_or_else(|| ApiErr::bad_request("body is required"))?;
                let api_url = body.get("apiUrl").and_then(Value::as_str);
                let model = body.get("model").and_then(Value::as_str);
                let api_key = body.get("apiKey").and_then(Value::as_str);
                let names = body.get("companyNames").map(|value| match value {
                    Value::Array(items) => items
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("\n"),
                    Value::String(text) => text.clone(),
                    _ => String::new(),
                });
                let value = ocr::save_settings(conn, api_url, model, api_key, names.as_deref())
                    .map_err(ApiErr::from)?;
                Ok(json_resp(StatusCode::OK, value))
            }
            _ => Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "GET or PATCH",
            )),
        };
    }
    if path == "/api/settings/ocr/usage/reset" {
        if method != Method::POST {
            return Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "POST",
            ));
        }
        let body = body.ok_or_else(|| ApiErr::bad_request("body is required"))?;
        let reason = body.get("reason").and_then(Value::as_str).unwrap_or("");
        let value = ocr::reset_usage(conn, reason).map_err(ApiErr::from)?;
        return Ok(json_resp(StatusCode::OK, value));
    }
    if path == "/api/settings/ocr/limit" {
        if method != Method::POST {
            return Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "POST",
            ));
        }
        let body = body.ok_or_else(|| ApiErr::bad_request("body is required"))?;
        let limit = body
            .get("limitCents")
            .and_then(Value::as_i64)
            .ok_or_else(|| ApiErr::bad_request("limitCents is required"))?;
        let reason = body.get("reason").and_then(Value::as_str).unwrap_or("");
        let value = ocr::set_limit(conn, limit, reason).map_err(ApiErr::from)?;
        return Ok(json_resp(StatusCode::OK, value));
    }

    if path == "/api/accounting/accounts" {
        return match method {
            Method::GET => {
                let rows = accounting::accounts(conn).map_err(ApiErr::from)?;
                Ok(json_resp(
                    StatusCode::OK,
                    serde_json::to_value(rows).map_err(|e| ApiErr::internal(e.to_string()))?,
                ))
            }
            Method::POST => {
                let body = body.ok_or_else(|| ApiErr::bad_request("body is required"))?;
                let code = body
                    .get("accountCode")
                    .and_then(Value::as_str)
                    .ok_or_else(|| ApiErr::bad_request("accountCode is required"))?;
                let name = body
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| ApiErr::bad_request("name is required"))?;
                let account_type = body
                    .get("accountType")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let parent = body.get("parentCode").and_then(Value::as_str);
                let aux = body.get("auxTypes").and_then(Value::as_str);
                let row = accounting::create_account(conn, code, name, account_type, parent, aux)
                    .map_err(ApiErr::from)?;
                Ok(json_resp(StatusCode::CREATED, row))
            }
            _ => Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "GET or POST",
            )),
        };
    }
    if path == "/api/accounting/journals" {
        return match method {
            Method::GET => {
                let period = query_map(query)
                    .get("period")
                    .cloned()
                    .unwrap_or_else(|| "2026-10".into());
                let rows = accounting::journals(conn, &period).map_err(ApiErr::from)?;
                Ok(json_resp(
                    StatusCode::OK,
                    serde_json::to_value(rows).map_err(|e| ApiErr::internal(e.to_string()))?,
                ))
            }
            Method::POST => {
                let input: voucher_api::JournalInput = body_input(body)?;
                let row = accounting::create_journal(conn, &input).map_err(ApiErr::from)?;
                Ok(json_resp(StatusCode::CREATED, row))
            }
            _ => Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "GET or POST",
            )),
        };
    }
    if path.starts_with("/api/accounting/journals/") {
        let rest = path.trim_start_matches("/api/accounting/journals/");
        let mut parts = rest.split('/');
        let journal_no = percent_decode(parts.next().unwrap_or(""));
        let action = parts.next().unwrap_or("");
        if journal_no.is_empty() {
            return Err(ApiErr::not_found("journal number is required"));
        }
        return match (method, action) {
            (Method::GET, "") => {
                let row = accounting::journal(conn, &journal_no).map_err(ApiErr::from)?;
                Ok(json_resp(StatusCode::OK, row))
            }
            (Method::POST, "post") => {
                let row = accounting::post_journal(conn, &journal_no).map_err(ApiErr::from)?;
                Ok(json_resp(StatusCode::OK, row))
            }
            (Method::POST, "void") => {
                let row = accounting::void_journal(conn, &journal_no).map_err(ApiErr::from)?;
                Ok(json_resp(StatusCode::OK, row))
            }
            (Method::PATCH, "") => {
                let input: voucher_api::JournalInput = body_input(body)?;
                let row =
                    accounting::update_journal(conn, &journal_no, &input).map_err(ApiErr::from)?;
                Ok(json_resp(StatusCode::OK, row))
            }
            _ => Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "GET / post / void",
            )),
        };
    }
    if path == "/api/accounting/opening-balances" {
        if method != Method::POST {
            return Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "POST",
            ));
        }
        let body = body.ok_or_else(|| ApiErr::bad_request("body is required"))?;
        let rows: Vec<voucher_api::OpeningBalanceInput> =
            serde_json::from_value(body.get("rows").cloned().unwrap_or(Value::Array(vec![])))
                .map_err(|e| ApiErr::bad_request(format!("json: {e}")))?;
        let count = accounting::import_opening_balances(conn, &rows).map_err(ApiErr::from)?;
        return Ok(json_resp(StatusCode::OK, json!({"imported": count})));
    }
    if path.starts_with("/api/accounting/periods/") {
        let rest = path.trim_start_matches("/api/accounting/periods/");
        let mut parts = rest.split('/');
        let period = percent_decode(parts.next().unwrap_or(""));
        let action = parts.next().unwrap_or("");
        if method != Method::POST {
            return Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "POST",
            ));
        }
        let row = match action {
            "close" => accounting::close_period(conn, &period).map_err(ApiErr::from)?,
            "reopen" => accounting::reopen_period(conn, &period).map_err(ApiErr::from)?,
            _ => return Err(ApiErr::not_found(format!("period action {action}"))),
        };
        return Ok(json_resp(StatusCode::OK, row));
    }
    if path == "/api/parties" || path.starts_with("/api/parties/") {
        return master_api(conn, method, path, body, MasterKind::Party);
    }
    if path == "/api/projects" || path.starts_with("/api/projects/") {
        return master_api(conn, method, path, body, MasterKind::Project);
    }
    if path == "/api/meters" || path.starts_with("/api/meters/") {
        return master_api(conn, method, path, body, MasterKind::Meter);
    }
    if path == "/api/accounting/trial-balance" {
        let period = query_map(query)
            .get("period")
            .cloned()
            .unwrap_or_else(|| "2026-10".into());
        let rows = accounting::trial_balance(conn, &period).map_err(ApiErr::from)?;
        return Ok(json_resp(
            StatusCode::OK,
            serde_json::to_value(rows).map_err(|e| ApiErr::internal(e.to_string()))?,
        ));
    }
    if path == "/api/accounting/journals" {
        let period = query_map(query)
            .get("period")
            .cloned()
            .unwrap_or_else(|| "2026-10".into());
        let rows = accounting::journals(conn, &period).map_err(ApiErr::from)?;
        return Ok(json_resp(
            StatusCode::OK,
            serde_json::to_value(rows).map_err(|e| ApiErr::internal(e.to_string()))?,
        ));
    }
    if path == "/api/accounting/periods" {
        let rows = accounting::periods(conn).map_err(ApiErr::from)?;
        return Ok(json_resp(
            StatusCode::OK,
            serde_json::to_value(rows).map_err(|e| ApiErr::internal(e.to_string()))?,
        ));
    }

    Err(ApiErr::not_found(format!(
        "no API route for {method} {path}"
    )))
}

fn documents_api(
    conn: &rusqlite::Connection,
    method: Method,
    path: &str,
    query: &str,
    body: Option<Value>,
) -> Result<Resp, ApiErr> {
    if path == "/api/documents" {
        return match method {
            Method::GET => {
                let filter = parse_document_filter(query);
                let page = documents::list(conn, &filter).map_err(ApiErr::from)?;
                Ok(json_resp(
                    StatusCode::OK,
                    serde_json::to_value(page).map_err(|e| ApiErr::internal(e.to_string()))?,
                ))
            }
            Method::POST => {
                let input: DocumentInput = body_input(body)?;
                let doc = documents::create(conn, &input).map_err(ApiErr::from)?;
                Ok(json_resp(
                    StatusCode::CREATED,
                    serde_json::to_value(doc).map_err(|e| ApiErr::internal(e.to_string()))?,
                ))
            }
            _ => Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "GET or POST",
            )),
        };
    }

    let rest = path.trim_start_matches("/api/documents/");
    let mut parts = rest.split('/');
    let doc_no = percent_decode(parts.next().unwrap_or(""));
    let action = parts.next().unwrap_or("");
    if doc_no.is_empty() {
        return Err(ApiErr::not_found("document number is required"));
    }

    if action.is_empty() {
        return match method {
            Method::GET => {
                let doc = documents::get(conn, &doc_no).map_err(ApiErr::from)?;
                Ok(json_resp(
                    StatusCode::OK,
                    serde_json::to_value(doc).map_err(|e| ApiErr::internal(e.to_string()))?,
                ))
            }
            Method::PATCH => {
                let input: DocumentInput = body_input(body)?;
                let doc = documents::update(conn, &doc_no, &input).map_err(ApiErr::from)?;
                Ok(json_resp(
                    StatusCode::OK,
                    serde_json::to_value(doc).map_err(|e| ApiErr::internal(e.to_string()))?,
                ))
            }
            _ => Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "GET or PATCH",
            )),
        };
    }

    if method != Method::POST {
        return Err(ApiErr::new(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "POST",
        ));
    }
    let doc = match action {
        "review" => documents::review(conn, &doc_no),
        "archive" => documents::archive(conn, &doc_no),
        "void" => documents::void(conn, &doc_no),
        _ => {
            return Err(ApiErr::not_found(format!(
                "unknown document action {action}"
            )))
        }
    }
    .map_err(ApiErr::from)?;
    Ok(json_resp(
        StatusCode::OK,
        serde_json::to_value(doc).map_err(|e| ApiErr::internal(e.to_string()))?,
    ))
}

fn payments_api(
    conn: &rusqlite::Connection,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> Result<Resp, ApiErr> {
    if path == "/api/payments" {
        return match method {
            Method::GET => {
                let rows = funds::list_payments(conn).map_err(ApiErr::from)?;
                Ok(json_resp(
                    StatusCode::OK,
                    serde_json::to_value(rows).map_err(|e| ApiErr::internal(e.to_string()))?,
                ))
            }
            Method::POST => {
                let input: PaymentInput = body_input(body)?;
                let row = funds::create_payment(conn, &input).map_err(ApiErr::from)?;
                Ok(json_resp(
                    StatusCode::CREATED,
                    serde_json::to_value(row).map_err(|e| ApiErr::internal(e.to_string()))?,
                ))
            }
            _ => Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "GET or POST",
            )),
        };
    }

    let rest = path.trim_start_matches("/api/payments/");
    let mut parts = rest.split('/');
    let payment_no = percent_decode(parts.next().unwrap_or(""));
    let action = parts.next().unwrap_or("");
    if payment_no.is_empty() {
        return Err(ApiErr::not_found("payment number is required"));
    }
    match (method, action) {
        (Method::GET, "") => {
            let row = funds::get_payment(conn, &payment_no).map_err(ApiErr::from)?;
            Ok(json_resp(
                StatusCode::OK,
                serde_json::to_value(row).map_err(|e| ApiErr::internal(e.to_string()))?,
            ))
        }
        (Method::GET, "allocations") => {
            let rows = funds::allocations(conn, &payment_no).map_err(ApiErr::from)?;
            Ok(json_resp(
                StatusCode::OK,
                serde_json::to_value(rows).map_err(|e| ApiErr::internal(e.to_string()))?,
            ))
        }
        (Method::POST, "void") => {
            let row = funds::void_payment(conn, &payment_no).map_err(ApiErr::from)?;
            Ok(json_resp(
                StatusCode::OK,
                serde_json::to_value(row).map_err(|e| ApiErr::internal(e.to_string()))?,
            ))
        }
        _ => Err(ApiErr::not_found("payment route")),
    }
}

fn settlements_api(
    conn: &rusqlite::Connection,
    method: Method,
    path: &str,
    query: &str,
    body: Option<Value>,
) -> Result<Resp, ApiErr> {
    if path == "/api/settlements/candidates" {
        if method != Method::GET {
            return Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "GET",
            ));
        }
        let payment_no = query_map(query)
            .get("paymentNo")
            .cloned()
            .unwrap_or_default();
        if payment_no.is_empty() {
            return Err(ApiErr::bad_request("paymentNo is required"));
        }
        let rows = funds::candidates(conn, &payment_no).map_err(ApiErr::from)?;
        return Ok(json_resp(
            StatusCode::OK,
            serde_json::to_value(rows).map_err(|e| ApiErr::internal(e.to_string()))?,
        ));
    }
    if path == "/api/settlements" {
        return match method {
            Method::GET => {
                let rows = funds::list_settlements(conn).map_err(ApiErr::from)?;
                Ok(json_resp(
                    StatusCode::OK,
                    serde_json::to_value(rows).map_err(|e| ApiErr::internal(e.to_string()))?,
                ))
            }
            Method::POST => {
                let input: SettlementInput = body_input(body)?;
                let rows = funds::create_settlements(conn, &input).map_err(ApiErr::from)?;
                Ok(json_resp(
                    StatusCode::CREATED,
                    serde_json::to_value(rows).map_err(|e| ApiErr::internal(e.to_string()))?,
                ))
            }
            _ => Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "GET or POST",
            )),
        };
    }

    if method == Method::DELETE {
        let rest = path.trim_start_matches("/api/settlements/");
        let mut parts = rest.split('/');
        let settlement_no = percent_decode(parts.next().unwrap_or(""));
        let seq: i64 = parts
            .next()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| ApiErr::bad_request("settlement seq is required"))?;
        funds::void_settlement(conn, &settlement_no, seq).map_err(ApiErr::from)?;
        return Ok(json_resp(StatusCode::OK, json!({"ok": true})));
    }

    Err(ApiErr::not_found("settlement route"))
}

enum MasterKind {
    Party,
    Project,
    Meter,
}

fn master_api(
    conn: &rusqlite::Connection,
    method: Method,
    path: &str,
    body: Option<Value>,
    kind: MasterKind,
) -> Result<Resp, ApiErr> {
    let base = match kind {
        MasterKind::Party => "/api/parties",
        MasterKind::Project => "/api/projects",
        MasterKind::Meter => "/api/meters",
    };
    let rest = path.trim_start_matches(base).trim_start_matches('/');
    let mut parts = rest.split('/');
    let id = percent_decode(parts.next().unwrap_or(""));
    let sub = parts.next().unwrap_or("");

    if matches!(kind, MasterKind::Party) && sub == "arap" {
        let row = conn
            .query_row(
                "SELECT party_no, receivable_cents, received_cents, receivable_unsettled_cents,
                        payable_cents, paid_cents, payable_unsettled_cents, balance_cents
                 FROM v_unit_arap WHERE party_no = ?1",
                rusqlite::params![id],
                |row| {
                    Ok(json!({
                        "partyNo": row.get::<_, String>(0)?,
                        "receivableCents": row.get::<_, i64>(1)?,
                        "receivedCents": row.get::<_, i64>(2)?,
                        "receivableUnsettledCents": row.get::<_, i64>(3)?,
                        "payableCents": row.get::<_, i64>(4)?,
                        "paidCents": row.get::<_, i64>(5)?,
                        "payableUnsettledCents": row.get::<_, i64>(6)?,
                        "balanceCents": row.get::<_, i64>(7)?,
                    }))
                },
            )
            .map_err(|_| ApiErr::not_found(format!("party {id}")))?;
        return Ok(json_resp(StatusCode::OK, row));
    }

    if matches!(kind, MasterKind::Project) && matches!(sub, "pl" | "investment" | "cash-flow") {
        let value = if sub == "pl" {
            conn.query_row(
                "SELECT project_no, revenue_cents, cost_cents, gross_profit_cents
                 FROM v_project_pl WHERE project_no = ?1",
                rusqlite::params![id],
                |row| {
                    Ok(json!({
                        "projectNo": row.get::<_, String>(0)?,
                        "revenueCents": row.get::<_, i64>(1)?,
                        "costCents": row.get::<_, i64>(2)?,
                        "grossProfitCents": row.get::<_, i64>(3)?,
                    }))
                },
            )
            .map_err(|_| ApiErr::not_found(format!("project {id}")))?
        } else if sub == "investment" {
            conn.query_row(
                "SELECT project_no, investment_cents, cash_in_cents, cash_out_cents
                 FROM v_project_investment WHERE project_no = ?1",
                rusqlite::params![id],
                |row| {
                    Ok(json!({
                        "projectNo": row.get::<_, String>(0)?,
                        "investmentCents": row.get::<_, i64>(1)?,
                        "cashInCents": row.get::<_, i64>(2)?,
                        "cashOutCents": row.get::<_, i64>(3)?,
                    }))
                },
            )
            .map_err(|_| ApiErr::not_found(format!("project {id}")))?
        } else {
            let mut stmt = conn
                .prepare(
                    "SELECT period, SUM(CASE WHEN direction='in' THEN amount_cents ELSE 0 END),
                            SUM(CASE WHEN direction='out' THEN amount_cents ELSE 0 END)
                     FROM payments WHERE project_no = ?1 AND voided_at IS NULL
                     GROUP BY period ORDER BY period",
                )
                .map_err(ApiErr::from)?;
            let rows = stmt
                .query_map(rusqlite::params![id], |row| {
                    Ok(json!({
                        "period": row.get::<_, String>(0)?,
                        "cashInCents": row.get::<_, i64>(1)?,
                        "cashOutCents": row.get::<_, i64>(2)?,
                    }))
                })
                .map_err(ApiErr::from)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(ApiErr::from)?;
            Value::Array(rows)
        };
        return Ok(json_resp(StatusCode::OK, value));
    }

    if matches!(kind, MasterKind::Meter) && sub == "readings" {
        if id.is_empty() {
            return Err(ApiErr::not_found("meter number is required"));
        }
        return match method {
            Method::GET => {
                let rows = master::list_readings(conn, &id).map_err(ApiErr::from)?;
                Ok(json_resp(
                    StatusCode::OK,
                    serde_json::to_value(rows).map_err(|e| ApiErr::internal(e.to_string()))?,
                ))
            }
            Method::POST => {
                let input: ReadingInput = body_input(body)?;
                let row = master::create_reading(conn, &id, &input).map_err(ApiErr::from)?;
                Ok(json_resp(StatusCode::CREATED, row))
            }
            _ => Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "GET or POST",
            )),
        };
    }

    if id.is_empty() {
        return match method {
            Method::GET => {
                let value = match kind {
                    MasterKind::Party => {
                        serde_json::to_value(master::list_parties(conn).map_err(ApiErr::from)?)
                    }
                    MasterKind::Project => {
                        serde_json::to_value(master::list_projects(conn).map_err(ApiErr::from)?)
                    }
                    MasterKind::Meter => {
                        serde_json::to_value(master::list_meters(conn).map_err(ApiErr::from)?)
                    }
                };
                Ok(json_resp(
                    StatusCode::OK,
                    value.map_err(|e| ApiErr::internal(e.to_string()))?,
                ))
            }
            Method::POST => {
                let value = match kind {
                    MasterKind::Party => {
                        let input: PartyInput = body_input(body)?;
                        serde_json::to_value(
                            master::create_party(conn, &input).map_err(ApiErr::from)?,
                        )
                    }
                    MasterKind::Project => {
                        let input: ProjectInput = body_input(body)?;
                        serde_json::to_value(
                            master::create_project(conn, &input).map_err(ApiErr::from)?,
                        )
                    }
                    MasterKind::Meter => {
                        let input: MeterInput = body_input(body)?;
                        serde_json::to_value(
                            master::create_meter(conn, &input).map_err(ApiErr::from)?,
                        )
                    }
                };
                Ok(json_resp(
                    StatusCode::CREATED,
                    value.map_err(|e| ApiErr::internal(e.to_string()))?,
                ))
            }
            _ => Err(ApiErr::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "GET or POST",
            )),
        };
    }

    match method {
        Method::GET => {
            let value = match kind {
                MasterKind::Party => {
                    serde_json::to_value(master::get_party(conn, &id).map_err(ApiErr::from)?)
                }
                MasterKind::Project => {
                    serde_json::to_value(master::get_project(conn, &id).map_err(ApiErr::from)?)
                }
                MasterKind::Meter => {
                    serde_json::to_value(master::get_meter(conn, &id).map_err(ApiErr::from)?)
                }
            };
            Ok(json_resp(
                StatusCode::OK,
                value.map_err(|e| ApiErr::internal(e.to_string()))?,
            ))
        }
        Method::PATCH => {
            let value = match kind {
                MasterKind::Party => {
                    let input: PartyInput = body_input(body)?;
                    serde_json::to_value(
                        master::update_party(conn, &id, &input).map_err(ApiErr::from)?,
                    )
                }
                MasterKind::Project => {
                    let input: ProjectInput = body_input(body)?;
                    serde_json::to_value(
                        master::update_project(conn, &id, &input).map_err(ApiErr::from)?,
                    )
                }
                MasterKind::Meter => {
                    let input: MeterInput = body_input(body)?;
                    serde_json::to_value(
                        master::update_meter(conn, &id, &input).map_err(ApiErr::from)?,
                    )
                }
            };
            Ok(json_resp(
                StatusCode::OK,
                value.map_err(|e| ApiErr::internal(e.to_string()))?,
            ))
        }
        _ => Err(ApiErr::new(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "GET or PATCH",
        )),
    }
}

fn parse_document_filter(query: &str) -> DocumentFilter {
    let map = query_map(query);
    DocumentFilter {
        q: map.get("q").cloned(),
        status: map.get("status").cloned(),
        period: map.get("period").cloned(),
        doc_kind: map.get("docKind").cloned(),
        direction: map.get("direction").cloned(),
        biz_type: map.get("bizType").cloned(),
        dest: map.get("dest").cloned(),
        party_no: map.get("partyNo").cloned(),
        project_no: map.get("projectNo").cloned(),
        page: map.get("page").and_then(|v| v.parse().ok()),
        page_size: map.get("pageSize").and_then(|v| v.parse().ok()),
    }
}

fn body_input<T: serde::de::DeserializeOwned>(body: Option<Value>) -> Result<T, ApiErr> {
    let value = body.ok_or_else(|| ApiErr::bad_request("request body is required"))?;
    serde_json::from_value(value).map_err(|e| ApiErr::bad_request(format!("json: {e}")))
}

async fn read_raw_body(req: Request<Incoming>, limit: usize) -> Result<Bytes, ApiErr> {
    let bytes = req
        .into_body()
        .collect()
        .await
        .map_err(|e| ApiErr::bad_request(format!("body: {e}")))?
        .to_bytes();
    if bytes.len() > limit {
        return Err(ApiErr::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
            format!("body exceeds {} bytes", limit),
        ));
    }
    Ok(bytes)
}

fn header_str(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

async fn read_json(req: Request<Incoming>) -> Result<Value, ApiErr> {
    let bytes = req
        .into_body()
        .collect()
        .await
        .map_err(|e| ApiErr::bad_request(format!("body: {e}")))?
        .to_bytes();
    if bytes.len() > 2 * 1024 * 1024 {
        return Err(ApiErr::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
            "body exceeds 2MB",
        ));
    }
    if bytes.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice(&bytes).map_err(|e| ApiErr::bad_request(format!("json: {e}")))
}

async fn export_route(
    st: &Arc<AppState>,
    method: &Method,
    path: &str,
    query: &str,
) -> Result<Option<Resp>, ApiErr> {
    if *method != Method::GET {
        return Ok(None);
    }
    let params = query_map(query);
    let requested_period = params
        .get("period")
        .filter(|value| !value.is_empty())
        .cloned();
    if let Some(period) = requested_period.as_deref() {
        if !is_period(period) {
            return Err(ApiErr::bad_request("period must be YYYY-MM"));
        }
    }

    if path == "/api/exports/documents.xlsx" {
        let bytes = {
            let db = st.db.lock().map_err(|_| ApiErr::internal("db lock"))?;
            workbooks::documents_xlsx(db.conn(), requested_period.as_deref())
                .map_err(ApiErr::from)?
        };
        return Ok(Some(binary_resp(
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "documents.xlsx",
            bytes,
        )));
    }
    if path == "/api/exports/monthly.xlsx" {
        let period = requested_period.unwrap_or_else(current_period);
        let bytes = {
            let db = st.db.lock().map_err(|_| ApiErr::internal("db lock"))?;
            workbooks::monthly_xlsx(db.conn(), &period).map_err(ApiErr::from)?
        };
        return Ok(Some(binary_resp(
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            &format!("monthly-{period}.xlsx"),
            bytes,
        )));
    }
    if path == "/api/prints/monthly.pdf" {
        let period = requested_period.unwrap_or_else(current_period);
        let html = {
            let db = st.db.lock().map_err(|_| ApiErr::internal("db lock"))?;
            prints::monthly_print_html(db.conn(), &period).map_err(ApiErr::from)?
        };
        let bytes = render_pdf(html).await?;
        return Ok(Some(binary_resp(
            "application/pdf",
            &format!("monthly-{period}.pdf"),
            bytes,
        )));
    }
    if let Some(doc_no) = path
        .strip_prefix("/api/documents/")
        .and_then(|rest| rest.strip_suffix("/print.pdf"))
    {
        let doc_no = percent_decode(doc_no.trim_end_matches('/'));
        let html = {
            let db = st.db.lock().map_err(|_| ApiErr::internal("db lock"))?;
            prints::document_print_html(db.conn(), &doc_no).map_err(ApiErr::from)?
        };
        let bytes = render_pdf(html).await?;
        return Ok(Some(binary_resp(
            "application/pdf",
            &format!("{doc_no}.pdf"),
            bytes,
        )));
    }
    if let Some(journal_no) = path
        .strip_prefix("/api/accounting/journals/")
        .and_then(|rest| rest.strip_suffix("/print.pdf"))
    {
        let journal_no = percent_decode(journal_no.trim_end_matches('/'));
        let html = {
            let db = st.db.lock().map_err(|_| ApiErr::internal("db lock"))?;
            prints::journal_print_html(db.conn(), &journal_no).map_err(ApiErr::from)?
        };
        let bytes = render_pdf(html).await?;
        return Ok(Some(binary_resp(
            "application/pdf",
            &format!("{journal_no}.pdf"),
            bytes,
        )));
    }
    Ok(None)
}

async fn render_pdf(html: String) -> Result<Vec<u8>, ApiErr> {
    tokio::task::spawn_blocking(move || prints::html_to_pdf(&html))
        .await
        .map_err(|error| ApiErr::internal(format!("pdf task: {error}")))?
        .map_err(ApiErr::from)
}

fn binary_resp(mime: &str, file_name: &str, bytes: Vec<u8>) -> Resp {
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, mime)
        .header(
            "content-disposition",
            format!("attachment; filename=\"{}\"", file_name.replace('"', "")),
        )
        .body(Full::new(Bytes::from(bytes)))
        .unwrap()
}

fn is_period(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 7
        && bytes[4] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[5..].iter().all(u8::is_ascii_digit)
}

fn current_period() -> String {
    chrono::Local::now().format("%Y-%m").to_string()
}

async fn static_file(st: &AppState, path: &str) -> Result<Resp, ApiErr> {
    let relative = if path == "/" {
        "index.html"
    } else {
        path.trim_start_matches('/')
    };
    if relative.contains("..") {
        return Err(ApiErr::bad_request("invalid path"));
    }
    let mut file = PathBuf::from(&st.web_dir).join(relative);
    if !file.is_file() && !has_extension(relative) {
        file = st.web_dir.join("index.html");
    }
    if !file.is_file() {
        return Ok(text_resp(
            StatusCode::NOT_FOUND,
            "text/plain; charset=utf-8",
            format!(
                "V5 frontend not built.\nRun: npm run dev (for dev) or npm run build (for dist).\nLooked in: {}\n",
                st.web_dir.display()
            ),
        ));
    }
    let bytes = tokio::fs::read(&file)
        .await
        .map_err(|e| ApiErr::internal(format!("read {}: {e}", file.display())))?;
    let mime = mime_for(&file);
    Ok(Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, mime)
        .body(Full::new(Bytes::from(bytes)))
        .unwrap())
}

fn has_extension(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some()
}

fn mime_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        "ico" => "image/x-icon",
        _ => "application/octet-stream",
    }
}

fn json_resp(status: StatusCode, value: Value) -> Resp {
    let body = serde_json::to_vec(&value).unwrap_or_else(|_| b"{}".to_vec());
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "application/json; charset=utf-8")
        .header("cache-control", "no-store")
        .body(Full::new(Bytes::from(body)))
        .unwrap()
}

fn text_resp(status: StatusCode, mime: &str, body: String) -> Resp {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, mime)
        .body(Full::new(Bytes::from(body)))
        .unwrap()
}

fn with_session(value: Value, session: &str, secure: bool) -> Resp {
    let cookie = session_cookie(session, secure);
    let mut response = json_resp(StatusCode::OK, value);
    response.headers_mut().insert(SET_COOKIE, cookie);
    response
}

fn clear_session(value: Value, secure: bool) -> Resp {
    let mut response = json_resp(StatusCode::OK, value);
    let mut cookie =
        HeaderValue::from_static("vs_session=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0");
    if secure {
        cookie = HeaderValue::from_static(
            "vs_session=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0; Secure",
        );
    }
    response.headers_mut().insert(SET_COOKIE, cookie);
    response
}

fn session_cookie(session: &str, secure: bool) -> HeaderValue {
    let value = if secure {
        format!("vs_session={session}; HttpOnly; SameSite=Lax; Path=/; Max-Age=2592000; Secure")
    } else {
        format!("vs_session={session}; HttpOnly; SameSite=Lax; Path=/; Max-Age=2592000")
    };
    HeaderValue::from_str(&value).unwrap_or_else(|_| HeaderValue::from_static("vs_session="))
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(COOKIE)?.to_str().ok()?;
    for part in raw.split(';') {
        let part = part.trim();
        if let Some(value) = part.strip_prefix(&format!("{name}=")) {
            return Some(percent_decode(value));
        }
    }
    None
}

fn query_map(query: &str) -> HashMap<String, String> {
    query
        .split('&')
        .filter(|s| !s.is_empty())
        .filter_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            Some((percent_decode(key), percent_decode(value)))
        })
        .collect()
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(&value[i + 1..i + 3], 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

#[allow(dead_code)]
fn _unused(_: AllocationInput) {}

fn record_ocr_failure(
    st: &AppState,
    attachment_no: &str,
    message: &str,
    started_at: &str,
    started: std::time::Instant,
    model: &str,
    engine: &str,
) {
    let finished_at = voucher_core::now();
    let duration_ms = started.elapsed().as_millis() as i64;
    if let Ok(db) = st.db.lock() {
        let _ = ocr::record_call(db.conn(), 1);
        let _ = attachments::mark_ocr_failure(
            db.conn(),
            attachment_no,
            message,
            Some(started_at),
            Some(&finished_at),
            Some(duration_ms),
            model,
            engine,
        );
    }
}
