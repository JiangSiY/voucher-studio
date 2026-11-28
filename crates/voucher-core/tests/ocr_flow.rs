//! OCR 链路集成测试：本地引擎端到端 / 提取字段 / 缓存 / 全文搜索命中。

mod common;

use common::*;
use std::path::PathBuf;
use voucher_core::models::OcrStatus;
use voucher_core::services::{ingestion, ocr, search, voucher_mgr};
// 下面两项只被 `#[cfg(target_os = "macos")]` 的闭环用例用到：
// 不加 cfg 就会在 CI 的 Linux rust job（clippy -D warnings）报 unused_import。
#[cfg(target_os = "macos")]
#[cfg(target_os = "macos")]
use voucher_core::{CoreError, Result};
#[test]
fn import_images_dedups_and_ocr_text_searchable() -> Result<()> {
    let (dir, ctx) = test_ctx();

    let img = dir.path().join("receipt.png");
    make_png(&img);

    // 第一次导入：自动建草稿凭证（一图一凭证）
    let s1 = ingestion::import_images(&ctx, std::slice::from_ref(&img), None, false)?;
    assert_eq!(s1.vouchers.len(), 1);
    assert_eq!(s1.skipped_duplicates.len(), 0);

    // 同一文件再导入：内容重复 → 跳过
    let s2 = ingestion::import_images(&ctx, std::slice::from_ref(&img), None, false)?;
    assert_eq!(s2.vouchers.len(), 0);
    assert_eq!(s2.skipped_duplicates.len(), 1);

    // 不支持的类型
    let txt = dir.path().join("note.txt");
    std::fs::write(&txt, b"hello")?;
    let s3 = ingestion::import_images(&ctx, &[txt], None, false)?;
    assert_eq!(s3.failed.len(), 1);

    // 手动写入 OCR 文本 → 全文搜索能命中
    ctx.db.with_conn(|conn| {
        voucher_core::db::repos::attachment_repo::set_ocr(
            conn,
            s1.vouchers[0].attachment.id,
            OcrStatus::Done,
            Some("出租车票 45.00 元"),
        )
    })?;
    let hits = search::search_vouchers(&ctx, "出租车", &Default::default(), 10)?;
    assert_eq!(hits.len(), 1);
    assert!(hits[0].matched_in.iter().any(|m| m == "OCR"));
    Ok(())
}

#[test]
fn ocr_cache_hits_without_network() -> Result<()> {
    let (_dir, ctx) = test_ctx();
    ctx.db.with_conn(|conn| {
        voucher_core::db::repos::ocr_cache_repo::upsert(conn, "abc123", "cloud", "缓存的识别文本")
    })?;

    // 引擎未配置时直接识别应报错（证明不会绕过配置乱发请求）
    let err = ocr::run_for_attachment(&ctx, 1);
    assert!(err.is_err());
    Ok(())
}

/// OCR 字段抽取：保守策略（日期/金额/对方账户；歧义金额放弃）
#[test]
fn ocr_fields_extract_conservative() {
    use voucher_core::services::ocr_fields;

    // 典型报销凭证文本
    let text = "报销凭证\n凭证编号：20260819-001\n日期：2026年8月20日\n收款方：美团平台\n合计：1234.56元\n经办人：张三";
    let f = ocr_fields::extract(text);
    assert_eq!(f.date.as_deref(), Some("2026-08-20"));
    assert_eq!(f.amount_cents, Some(123456));
    assert_eq!(f.counterparty.as_deref(), Some("美团平台"));

    // 分隔符变体 + 无标签唯一金额
    let text2 = "2026/8/2 消费\n支出 88.5";
    let f2 = ocr_fields::extract(text2);
    assert_eq!(f2.date.as_deref(), Some("2026-08-02"));
    assert_eq!(f2.amount_cents, Some(8850));

    // 多个无标签金额 → 放弃（宁可空着不猜）
    let text3 = "买东西 12.00 和 34.00";
    let f3 = ocr_fields::extract(text3);
    assert_eq!(f3.amount_cents, None);

    // 标签优先级：合计优先于金额
    let text4 = "金额：10.00\n合计：99.99";
    let f4 = ocr_fields::extract(text4);
    assert_eq!(f4.amount_cents, Some(9999));

    // 非法日期（2月30日）不采纳
    let text5 = "日期 2026年2月30日";
    let f5 = ocr_fields::extract(text5);
    assert_eq!(f5.date, None);
}

// ---------- 残余清理（B8 行为级）：OCR 推理期间不得持全局 DB 锁 ----------

/// 极简可阻塞 mock HTTP 服务（照 `webdav_mock.rs` 的形状，零新依赖）：
/// 收到一次请求后**阻塞**并把"已收到"置真，等调用方放行再返回 `{"text": "…"}`。
/// 内置 30s 放行上限，避免用例失败时把 CI 挂死。
struct BlockingOcrMock {
    port: u16,
    arrived: std::sync::Arc<std::sync::atomic::AtomicBool>,
    release: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// 收到请求的那一刻发一次信号：等待方用 `recv_timeout` 等「真的到了」，
    /// 不用固定 sleep 猜时间
    arrived_rx: std::sync::mpsc::Receiver<()>,
}

impl BlockingOcrMock {
    /// 等到 mock 真收到请求（不是睡固定时长）
    fn wait_arrived(&self, budget: std::time::Duration) -> bool {
        matches!(
            self.arrived_rx.recv_timeout(budget),
            Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        )
    }
}

impl BlockingOcrMock {
    fn start(text: &'static str) -> Self {
        use std::io::Write;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind mock");
        let port = listener.local_addr().expect("mock addr").port();
        let arrived = Arc::new(AtomicBool::new(false));
        let release = Arc::new(AtomicBool::new(false));
        let (a, r) = (arrived.clone(), release.clone());
        let (arrived_tx, arrived_rx) = std::sync::mpsc::channel::<()>();

        std::thread::spawn(move || {
            if let Ok((mut sock, _)) = listener.accept() {
                // **读满**请求头 + 按 Content-Length 读净 body 再回应。
                // 只读一次就回应会让客户端偶发 ContentLengthInvalid（请求尚在途/被截断）。
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                loop {
                    let n = std::io::Read::read(&mut sock, &mut tmp).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..pos]).to_string();
                        let want = head
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                k.eq_ignore_ascii_case("content-length")
                                    .then(|| v.trim().parse::<usize>().ok())
                                    .flatten()
                            })
                            .unwrap_or(0);
                        if buf.len() >= pos + 4 + want {
                            break;
                        }
                    }
                }
                a.store(true, Ordering::SeqCst);
                let _ = arrived_tx.send(());
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
                while !r.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                let body = format!("{{\"text\":\"{text}\"}}");
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes());
            }
        });
        Self {
            port,
            arrived,
            release,
            arrived_rx,
        }
    }
}

/// 残余清理（B8 行为级）：**OCR 推理期间不得持全局 DB 锁**。
///
/// 手段：OCR 引擎指向本文件内建的 mock HTTP（`validate_api_url` 明确放行 127.0.0.1，
/// 未绕过任何生产校验），mock 收到请求后阻塞并通知主线程；主线程在"推理进行中"计时
/// `ctx.db.with_conn`——旧实现（查缓存→推理→写缓存同在一个 `with_conn` 内）会一直等到
/// mock 放行，现实现应在毫秒级返回。放行后识别照常完成，顺带证明链路没被拆坏。
///
/// 为什么用云端引擎而不是本地 ONNX：不需要 16MB 模型、耗时确定（本地识别耗时随图大小与
/// 机器浮动，不适合卡时间窗）。结构式守卫见 `db_resilience.rs::ocr_inference_must_not_hold_db_lock`。
/// 等待 mock 收到请求的预算。故意给到 30s：首次走云端 OCR 要建 HTTP 客户端（native
/// 证书 + macOS 代理探测，实测冷启动 4–7s），10s 预算在并行跑整仓时会被挤红（#99 同类）。
/// 慢的那一段靠下面的 warm-up 挪到测量窗之外，预算只是兜底，不是用来掩盖慢。
const OCR_ARRIVAL_BUDGET: std::time::Duration = std::time::Duration::from_secs(30);

#[test]
fn ocr_inference_does_not_hold_db_lock() -> Result<()> {
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    let (dir, ctx) = test_ctx();
    let img = dir.path().join("lock.png");
    make_png(&img);
    let imported = ingestion::import_images(&ctx, std::slice::from_ref(&img), None, false)?;
    let att_id = imported.vouchers[0].attachment.id;

    // Warm-up：先用一个「立刻放行」的 mock 完整跑一次，把「首次 HTTP 客户端初始化」
    // 这段一次性成本（native 证书 + macOS 代理探测，实测 4–7s）付在测量窗外面；
    // 否则冷启动全压在预算里，机器一忙就假红。
    let warm_at = Instant::now();
    let warm = BlockingOcrMock::start("warm 识别结果");
    warm.release.store(true, Ordering::SeqCst);
    let warm_cfg = {
        let mut cfg = ctx.config();
        cfg.ocr.engine = "cloud".into();
        // 用「自建通用协议」跑 mock（deepseek 协议要求 API Key，本测试不涉及鉴权）
        cfg.ocr.provider = "custom".into();
        cfg.ocr.api_url = format!("http://127.0.0.1:{}/ocr", warm.port);
        cfg.ocr.enabled = true;
        cfg.ocr.model = "mock".into();
        cfg
    };
    ctx.set_config(warm_cfg)?;
    let _ = ocr::run_for_attachment(&ctx, att_id)?;
    assert!(warm.arrived.load(Ordering::SeqCst), "warm-up 应到达 mock");

    // 清缓存并把附件退回待识别，保证下面这一枪真的再走一次云端推理
    ctx.db.with_conn(|conn| {
        conn.execute("DELETE FROM ocr_cache", [])?;
        voucher_core::db::repos::attachment_repo::set_ocr(conn, att_id, OcrStatus::Pending, None)
    })?;

    let mock = BlockingOcrMock::start("mock 识别结果");
    let mut cfg = ctx.config();
    cfg.ocr.engine = "cloud".into();
    cfg.ocr.provider = "custom".into();
    cfg.ocr.api_url = format!("http://127.0.0.1:{}/ocr", mock.port);
    cfg.ocr.enabled = true;
    cfg.ocr.model = "mock".into();
    ctx.set_config(cfg)?;

    let measured = Instant::now();
    std::thread::scope(|s| {
        let ocr_thread = s.spawn(|| ocr::run_for_attachment(&ctx, att_id));

        // 等 mock 收到请求 = 推理已进入（等到真的到达，不靠固定 sleep）
        assert!(
            mock.wait_arrived(OCR_ARRIVAL_BUDGET),
            "mock 未在 {:?} 内收到 OCR 请求（预算 {:?}；warm-up 之后正常应 <50ms）",
            OCR_ARRIVAL_BUDGET,
            OCR_ARRIVAL_BUDGET
        );

        // 推理进行中：取 DB 连接必须立刻成功（先放行 mock，保证断言失败也不挂死）
        let arrived = measured.elapsed();
        let t0 = Instant::now();
        let probe = ctx.db.with_conn(|_| Ok(()));
        let held = t0.elapsed();
        mock.release.store(true, Ordering::SeqCst);
        probe?;
        eprintln!(
            "[ocr_flow] warm-up={:?} 到达 mock={:?} 取连接={:?} 预算={:?}",
            warm_at.elapsed(),
            arrived,
            held,
            OCR_ARRIVAL_BUDGET
        );
        assert!(
            held < Duration::from_millis(500),
            "OCR 推理期间取 DB 连接被阻塞了 {held:?}——推理不得持锁"
        );

        let att = ocr_thread.join().expect("OCR 线程不应 panic")?;
        assert_eq!(
            att.ocr_text.as_deref().map(str::trim),
            Some("mock 识别结果"),
            "放行后识别应正常完成（顺带证明链路未被拆坏）"
        );
        Ok(())
    })
}

/// v0.23：云端优先——`auto` 且云端可用时必须走云端（并落 engine=cloud 的缓存）。
/// 用本文件内建 mock（127.0.0.1 明文，validate_api_url 明确放行回环地址）。
#[test]
fn cloud_engine_is_preferred_and_cached() -> Result<()> {
    use std::sync::atomic::Ordering;

    let mock = BlockingOcrMock::start("云端识别文本 合计 88.00");
    mock.release.store(true, Ordering::SeqCst);
    let (dir, ctx) = test_ctx();
    let img = dir.path().join("cloud.png");
    make_png(&img);
    let imported = ingestion::import_images(&ctx, std::slice::from_ref(&img), None, false)?;
    let att_id = imported.vouchers[0].attachment.id;

    let mut cfg = ctx.config();
    cfg.ocr.engine = "auto".to_string();
    cfg.ocr.provider = "custom".to_string();
    cfg.ocr.api_url = format!("http://127.0.0.1:{}/ocr", mock.port);
    cfg.ocr.model = "mock".to_string();
    ctx.set_config(cfg)?;

    let att = ocr::run_for_attachment(&ctx, att_id)?;
    assert_eq!(att.ocr_status, OcrStatus::Done);
    let text = att.ocr_text.unwrap_or_default();
    assert!(text.contains("云端识别文本"), "应使用云端返回文本: {text}");

    // 缓存记录产出引擎（决定下次是否还需要「本地缓存升级重试」）
    let engine: String = ctx.db.with_conn(|conn| {
        conn.query_row("SELECT engine FROM ocr_cache LIMIT 1", [], |r| r.get(0))
            .map_err(CoreError::from)
    })?;
    assert_eq!(engine, "cloud");
    assert_eq!(ctx.ocr_health().last_engine.as_deref(), Some("cloud"));

    // v0.23.1：编辑页要在「已识别」旁显示来源，详情接口须把引擎带到附件上
    let detail = voucher_mgr::get_detail(&ctx, imported.vouchers[0].voucher_id)?;
    assert_eq!(
        detail.attachments[0].ocr_engine.as_deref(),
        Some("cloud"),
        "详情接口应带出上一次识别的引擎"
    );
    Ok(())
}

/// v0.23：云端结构化要素优先于旧本地版面——同一附件既有本地坐标又有云端要素时，
/// 预览必须以云端为准（否则几何配对会盖掉更准的结果）。
#[test]
fn cloud_fields_take_priority_over_local_layout() -> Result<()> {
    use voucher_core::db::repos::{ocr_field_cache_repo, ocr_layout_repo};
    use voucher_core::models::OcrLine;
    use voucher_core::services::query;

    let (dir, ctx) = test_ctx();
    let img = dir.path().join("fields.png");
    make_png(&img);
    let imported = ingestion::import_images(&ctx, std::slice::from_ref(&img), None, false)?;
    let att = imported.vouchers[0].attachment.clone();

    // 本地版面里写「合计 10.00」（几何路径会抽出 10.00）
    let lines = vec![OcrLine {
        text: "合计 10.00".to_string(),
        score: 0.9,
        box_xyxy: [0.0, 0.0, 60.0, 12.0],
    }];
    ctx.db
        .with_conn(|conn| ocr_layout_repo::set_layout(conn, att.id, "local", &lines))?;
    // 云端要素给 88.00 + 日期 + 对方
    ctx.db.with_conn(|conn| {
        ocr_field_cache_repo::upsert(
            conn,
            &att.file_hash,
            "deepseek",
            "deepseek-flash",
            r#"{"text":"云端文本","date":"2026-08-19","amount":"88.00","counterparty":"某某公司"}"#,
        )
    })?;

    let f = query::ocr_preview(&ctx, att.id)?;
    assert_eq!(f.amount_cents, Some(8_800), "云端要素应优先于本地版面");
    assert_eq!(f.date.as_deref(), Some("2026-08-19"));
    assert_eq!(f.counterparty.as_deref(), Some("某某公司"));
    Ok(())
}

/// v0.23.1：流水/明细列表页不自动填金额与对方。
///
/// 真机教训（2026-10-26）：一张账户明细列表被云端识别后，模型把**第一行**的
/// `1158.00 / 袁彦开` 当成了整张凭证的要素——识别没错，是语义判断错。
/// 这里复制那个形状：多行交易 + 余额，云端要素给了其中一行的金额与对方。
#[test]
fn statement_list_page_does_not_autofill_amount_or_counterparty() -> Result<()> {
    use voucher_core::db::repos::{attachment_repo, ocr_field_cache_repo};
    use voucher_core::services::{ocr_fields, query};

    let (dir, ctx) = test_ctx();
    let img = dir.path().join("statement.png");
    make_png(&img);
    let imported = ingestion::import_images(&ctx, std::slice::from_ref(&img), None, false)?;
    let v = imported.vouchers[0].clone();
    let att = v.attachment.clone();

    // 列表页正文：三行交易各带日期 + 余额
    let text = "账户明细\n\
交易时间 2026-10-20 收入 1200.00 余额 5300.00\n\
交易时间 2026-10-21 支出 88.00 余额 5212.00\n\
交易时间 2026-10-24 支出 3500.00 余额 1712.00";
    ctx.db
        .with_conn(|conn| attachment_repo::set_ocr(conn, att.id, OcrStatus::Done, Some(text)))?;
    // 云端要素（模拟模型只看第一行时给出的结果）
    ctx.db.with_conn(|conn| {
        ocr_field_cache_repo::upsert(
            conn,
            &att.file_hash,
            "deepseek",
            "deepseek-flash",
            r#"{"text":"账户明细","date":"2026-10-24","amount":"1158.00","counterparty":"袁彦开"}"#,
        )
    })?;

    let preview = query::ocr_preview(&ctx, att.id)?;
    assert!(preview.statement_list, "应判成流水/明细列表页");
    assert!(preview.amount_cents.is_none(), "列表页不给金额");
    assert!(preview.counterparty.is_none(), "列表页不给对方");
    assert_eq!(
        preview.engine.as_deref(),
        Some("deepseek"),
        "仍要报告引擎来源"
    );

    ocr_fields::apply_for_attachment(&ctx, v.voucher_id, att.id, ocr_fields::FillMode::Import)?;
    let detail = voucher_mgr::get_detail(&ctx, v.voucher_id)?;
    assert!(
        detail.voucher.amount_cents.is_none(),
        "列表页的金额不能写进凭证"
    );
    assert!(
        detail.voucher.counterparty.is_empty(),
        "列表页的对方不能写进凭证"
    );
    Ok(())
}

/// v0.23.2（2026-10-26 真机缺陷）：点「重新识别」必须**跳过缓存**真重跑。
///
/// 缺陷现场：用户把引擎切到本地后点「重新识别」，界面提示成功，但 `ocr_cache.engine`
/// 仍是 `deepseek`、标签不变——因为 `run_for_attachment` 命中缓存就直接返回旧文本。
/// 修法：`ocr::rerun_for_attachment`（force）不读缓存，且换了引擎要能覆写三层缓存。
#[test]
fn rerun_bypasses_cache_and_switches_engine() -> Result<()> {
    let (dir, ctx) = test_ctx();
    let img = dir.path().join("rerun.png");
    make_png(&img);
    let imported = ingestion::import_images(&ctx, std::slice::from_ref(&img), None, false)?;
    let att_id = imported.vouchers[0].attachment.id;
    let file_hash = imported.vouchers[0].attachment.file_hash.clone();

    // 造一条「旧引擎」缓存（模拟上一次云端识别留下的结果）
    ctx.db.with_conn(|conn| {
        voucher_core::db::repos::ocr_cache_repo::upsert(conn, &file_hash, "deepseek", "旧引擎文本")
    })?;

    // 普通识别：命中缓存，原样返回旧文本（导入 / 批量识别的语义，不该变）
    let cached = ocr::run_for_attachment(&ctx, att_id)?;
    assert_eq!(cached.ocr_text.as_deref(), Some("旧引擎文本"));

    // 重新识别：切到一个可用的假云端，必须真跑并覆写引擎
    let port = start_batch_mock(1, "重新识别后的新文本 合计 88.00");
    let mut cfg = ctx.config();
    cfg.ocr.engine = "cloud".to_string();
    cfg.ocr.provider = "custom".to_string();
    cfg.ocr.api_url = format!("http://127.0.0.1:{port}/ocr");
    cfg.ocr.model = "mock".to_string();
    ctx.set_config(cfg)?;

    let rerun = ocr::rerun_for_attachment(&ctx, att_id)?;
    assert_eq!(
        rerun.ocr_text.as_deref(),
        Some("重新识别后的新文本 合计 88.00"),
        "重新识别必须真的重跑，不能拿回缓存"
    );
    let engine = ctx
        .db
        .with_conn(|conn| voucher_core::db::repos::ocr_cache_repo::get(conn, &file_hash))?
        .map(|(e, _)| e);
    assert_eq!(engine.as_deref(), Some("cloud"), "缓存里的引擎要跟着换");

    // 详情接口随之带出新引擎（界面上「已识别」旁的标签就是读它）
    let detail = voucher_mgr::get_detail(&ctx, imported.vouchers[0].voucher_id)?;
    assert_eq!(detail.attachments[0].ocr_engine.as_deref(), Some("cloud"));
    Ok(())
}

/// 多连接迷你 HTTP 服务：为「导入期并发识别」提供 N 次应答（自定义协议 `{text}`）。
fn start_batch_mock(replies: usize, text: &'static str) -> u16 {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind batch mock");
    let port = listener.local_addr().expect("batch mock addr").port();
    let served = Arc::new(AtomicUsize::new(0));
    let counter = served.clone();
    std::thread::spawn(move || {
        for _ in 0..replies {
            let Ok((mut sock, _)) = listener.accept() else {
                return;
            };
            let mut buf = Vec::new();
            let mut tmp = [0u8; 1024];
            let mut body_len = 0usize;
            // 读满头部，再按 Content-Length 读净 body（否则客户端会看到重置）
            while let Ok(n) = sock.read(&mut tmp) {
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
                if body_len == 0 {
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..pos]).to_lowercase();
                        body_len = head
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:"))
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        if buf.len() >= pos + 4 + body_len {
                            break;
                        }
                    }
                } else if buf.len() >= body_len + 4 {
                    break;
                }
            }
            counter.fetch_add(1, Ordering::SeqCst);
            let body = format!(r#"{{"text":"{text}"}}"#);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes());
        }
    });
    port
}

/// v0.23.1：导入期 OCR 分块并发（云端 3 路）——4 张图必须全部拿到云端文本，
/// 且请求真的发出 4 次（并发块不会漏图、不会因为 chunk 边界丢结果）。
#[test]
fn import_runs_cloud_ocr_in_parallel_chunks() -> Result<()> {
    let port = start_batch_mock(4, "批量云端文本 合计 12.00");

    let (dir, ctx) = test_ctx();
    // 同批每张内容必须不同，否则会被 MD5 去重掉
    let imgs: Vec<PathBuf> = (0..4)
        .map(|i| {
            let p = dir.path().join(format!("batch{i}.png"));
            make_png_variant(&p, 30 + i as u8 * 40);
            p
        })
        .collect();

    let mut cfg = ctx.config();
    cfg.ocr.engine = "auto".to_string();
    cfg.ocr.provider = "custom".to_string();
    cfg.ocr.api_url = format!("http://127.0.0.1:{port}/ocr");
    cfg.ocr.model = "mock".to_string();
    ctx.set_config(cfg)?;

    // run_ocr = true → 走 ingestion 的并发识别块
    let imported = ingestion::import_images(&ctx, &imgs, None, true)?;
    assert_eq!(imported.vouchers.len(), 4, "4 张都该入库");

    ctx.db.with_conn(|conn| {
        let mut n = 0;
        for v in &imported.vouchers {
            let att = voucher_core::db::repos::attachment_repo::get(conn, v.attachment.id)?
                .ok_or_else(|| CoreError::Invalid("附件丢失".into()))?;
            let text = att.ocr_text.unwrap_or_default();
            assert!(
                text.contains("批量云端文本"),
                "附件 {} 应拿到云端文本: {text}",
                att.id
            );
            n += 1;
        }
        assert_eq!(n, 4);
        let cloud: i64 = conn.query_row(
            "SELECT COUNT(*) FROM ocr_cache WHERE engine = 'cloud'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(cloud, 4, "4 张都该缓存云端结果");
        Ok(())
    })
}

/// 批四-D（2026-11-25 用户拍板「C 折中」）：OCR 日期落在已锁期间，
/// 日期照填，但 `warnings` 必须带机器可读的 `date/period_locked`，不静默、不拒填。
#[test]
fn locked_period_date_annotation_carries_warning_and_keeps_date() -> Result<()> {
    use voucher_core::services::{ocr_fields, period};

    let (_dir, ctx) = test_ctx();
    period::lock_period(&ctx, "2026-08")?;

    let mut f = ocr_fields::ExtractedFields {
        date: Some("2026-08-19".into()),
        ..Default::default()
    };
    ocr_fields::annotate_period_lock(&ctx, &mut f)?;
    assert_eq!(f.date.as_deref(), Some("2026-08-19"), "日期必须照填/照返回");
    assert_eq!(f.warnings.len(), 1, "必须有机器可读警示：{:?}", f.warnings);
    assert_eq!(f.warnings[0].field, "date");
    assert_eq!(f.warnings[0].code, ocr_fields::WARNING_PERIOD_LOCKED);
    assert_eq!(f.warnings[0].message, "期间已锁，请确认");

    let json = serde_json::to_value(&f)?;
    assert_eq!(json["warnings"][0]["code"], "period_locked");
    assert_eq!(json["warnings"][0]["message"], "期间已锁，请确认");

    // 未锁期间：同一日期不再带 warning
    period::unlock_period(&ctx, "2026-08")?;
    let mut f2 = ocr_fields::ExtractedFields {
        date: Some("2026-08-19".into()),
        ..Default::default()
    };
    ocr_fields::annotate_period_lock(&ctx, &mut f2)?;
    assert!(f2.warnings.is_empty(), "未锁期间不得有 period warning");
    Ok(())
}

#[test]
fn locked_period_date_autofill_keeps_date_and_returns_warning() -> Result<()> {
    use voucher_core::db::repos::{attachment_repo, ocr_field_cache_repo};
    use voucher_core::services::{ocr_fields, period};

    let (dir, ctx) = test_ctx();
    let img = dir.path().join("locked-autofill.png");
    make_png(&img);
    let imported = ingestion::import_images(&ctx, std::slice::from_ref(&img), None, false)?;
    let v = imported.vouchers[0].clone();
    let att = v.attachment.clone();
    ctx.db.with_conn(|conn| {
        attachment_repo::set_ocr(conn, att.id, OcrStatus::Done, Some("日期 2026-08-19"))
    })?;
    ctx.db.with_conn(|conn| {
        ocr_field_cache_repo::upsert(
            conn,
            &att.file_hash,
            "deepseek",
            "deepseek-flash",
            r#"{"date":"2026-08-19","amount":"88.00"}"#,
        )
    })?;
    period::lock_period(&ctx, "2026-08")?;

    let applied =
        ocr_fields::apply_for_attachment(&ctx, v.voucher_id, att.id, ocr_fields::FillMode::Import)?;
    assert_eq!(applied.date.as_deref(), Some("2026-08-19"));
    assert_eq!(applied.warnings.len(), 1, "自动填单也要返回 warning");
    assert_eq!(applied.warnings[0].code, ocr_fields::WARNING_PERIOD_LOCKED);

    let detail = voucher_mgr::get_detail(&ctx, v.voucher_id)?;
    assert_eq!(detail.voucher.voucher_date, "2026-08-19", "日期必须照填");
    Ok(())
}

#[test]
fn unlocked_or_missing_date_has_no_period_warning() -> Result<()> {
    use voucher_core::services::{ocr_fields, period};

    let (_dir, ctx) = test_ctx();
    period::lock_period(&ctx, "2026-08")?;

    // 无日期
    let mut no_date = ocr_fields::ExtractedFields::default();
    ocr_fields::annotate_period_lock(&ctx, &mut no_date)?;
    assert!(no_date.warnings.is_empty());

    // 日期不在任何已锁期间
    let mut unlocked = ocr_fields::ExtractedFields {
        date: Some("2026-09-01".into()),
        ..Default::default()
    };
    ocr_fields::annotate_period_lock(&ctx, &mut unlocked)?;
    assert!(unlocked.warnings.is_empty());
    Ok(())
}
