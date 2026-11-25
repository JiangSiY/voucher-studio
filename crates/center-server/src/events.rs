//! 服务端事件总线：后台任务 → SSE 客户端。
//!
//! 只有一条通道（`tokio::sync::broadcast`），事件名沿用方案 §7.3 已拍板的五类
//! （`import:*` / `backup:*` / `dup:changed`），另加 `progress` 承载任务进度。
//! 没有订阅者时 `send` 返回 `Err`，一律忽略——后台任务不因没人看页面而失败。

use serde_json::Value;
use tokio::sync::broadcast;

/// 缓冲 64 条：手机端短暂断线重连不至于立刻丢进度；慢客户端由 `Lagged` 显式告知。
pub const CHANNEL_CAPACITY: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub struct ServerEvent {
    pub event: String,
    pub data: Value,
}

impl ServerEvent {
    pub fn new(event: impl Into<String>, data: Value) -> Self {
        Self {
            event: event.into(),
            data,
        }
    }
}

pub fn new_channel() -> broadcast::Sender<ServerEvent> {
    broadcast::channel(CHANNEL_CAPACITY).0
}

/// 发一条事件；无订阅者/通道关闭都不算错误。
pub fn publish(tx: &broadcast::Sender<ServerEvent>, event: impl Into<String>, data: Value) {
    let _ = tx.send(ServerEvent::new(event, data));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn publish_without_subscriber_is_ignored() {
        let tx = new_channel();
        publish(&tx, "backup:done", json!({"file":"x"}));
    }

    #[test]
    fn subscriber_receives_event() {
        let tx = new_channel();
        let mut rx = tx.subscribe();
        publish(&tx, "progress", json!({"percent": 50}));
        let ev = rx.try_recv().expect("event");
        assert_eq!(ev.event, "progress");
        assert_eq!(ev.data["percent"], 50);
    }
}
