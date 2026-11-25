//! 后台任务进度出口（给 SSE 用）。
//!
//! `voucher-api` 与 `voucher-core` 都不认识 HTTP/SSE；这里只留一个进程级回调槽：
//! `center-server` 启动时把「事件 → `tokio::sync::broadcast`」的闭包塞进来，
//! 业务代码在跑 OCR / 图像增强时调 [`emit`]。没有服务端（CLI/单测）时槽为空，
//! 调用是 no-op —— 不改变任何既有返回值与线程语义。
//!
//! 为什么用 `std::sync::RwLock` 而不是 tokio：`voucher-api` 目前不依赖 tokio，
//! 回调本身也不允许 await（core 的进度回调是同步 `Fn`）。

use std::sync::{Arc, OnceLock, RwLock};

use serde::Serialize;

/// 一条进度事件。字段名走 camelCase，前端 `EventSource` 直接消费。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressEvent {
    pub task_id: String,
    pub phase: String,
    pub percent: u8,
    pub message: String,
}

impl ProgressEvent {
    pub fn new(
        task_id: impl Into<String>,
        phase: impl Into<String>,
        percent: u8,
        message: impl Into<String>,
    ) -> Self {
        Self {
            task_id: task_id.into(),
            phase: phase.into(),
            percent: percent.min(100),
            message: message.into(),
        }
    }

    /// 按「已完成 / 总数」算百分比；总数为 0 时按 100 处理（空任务直接完成）。
    pub fn from_counts(
        task_id: impl Into<String>,
        phase: impl Into<String>,
        done: usize,
        total: usize,
    ) -> Self {
        let percent = (done.min(total) * 100)
            .checked_div(total)
            .map(|v| v as u8)
            .unwrap_or(100);
        Self::new(task_id, phase, percent, format!("已处理 {done}/{total}"))
    }
}

type Sink = Arc<dyn Fn(ProgressEvent) + Send + Sync>;

static SINK: OnceLock<RwLock<Option<Sink>>> = OnceLock::new();

fn cell() -> &'static RwLock<Option<Sink>> {
    SINK.get_or_init(|| RwLock::new(None))
}

/// 安装/替换进度出口。返回旧出口（测试用来恢复现场）。
pub fn set_sink(sink: Sink) -> Option<Sink> {
    let mut guard = cell().write().unwrap_or_else(|e| e.into_inner());
    guard.replace(sink)
}

/// 卸掉出口（测试隔离用；生产不调用）。
pub fn clear_sink() -> Option<Sink> {
    let mut guard = cell().write().unwrap_or_else(|e| e.into_inner());
    guard.take()
}

/// 发一条进度；没有订阅方时静默丢弃。
pub fn emit(event: ProgressEvent) {
    let sink = {
        let guard = cell().read().unwrap_or_else(|e| e.into_inner());
        guard.clone()
    };
    if let Some(sink) = sink {
        sink(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn percent_is_clamped_and_counts_are_safe() {
        assert_eq!(ProgressEvent::from_counts("t", "p", 0, 0).percent, 100);
        assert_eq!(ProgressEvent::from_counts("t", "p", 1, 3).percent, 33);
        assert_eq!(ProgressEvent::from_counts("t", "p", 9, 3).percent, 100);
        assert_eq!(ProgressEvent::new("t", "p", 250, "x").percent, 100);
    }

    #[test]
    fn sink_receives_events_and_clear_is_safe() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink_seen = seen.clone();
        let previous = set_sink(Arc::new(move |e| {
            sink_seen.lock().expect("lock").push(e);
        }));
        assert!(previous.is_none(), "测试开始前不应有全局出口");
        emit(ProgressEvent::new("task-1", "ocr", 42, "已处理 42%"));
        let rows = seen.lock().expect("lock");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].task_id, "task-1");
        assert_eq!(rows[0].percent, 42);
        drop(rows);
        clear_sink();
        emit(ProgressEvent::new("task-2", "ocr", 1, "no sink"));
    }
}
