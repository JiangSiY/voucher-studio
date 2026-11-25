//! SSE（Server-Sent Events）：`GET /api/events` 的流式响应。
//!
//! 不引 `tokio-stream` / `async-stream` / `futures-util`：直接实现
//! `hyper::body::Body`，用 `broadcast::Receiver::poll_recv` + `Interval::poll_tick`
//! 驱动，零新增 crate（只用到 `Cargo.lock` 里已有的 hyper/http-body-util/bytes/tokio）。
//!
//! 协议细节：
//! - 每条事件：`event: <name>\ndata: <json>\n\n`；
//! - 15 秒无事件发一行注释 `: keep-alive`，防止 Tailscale / 反向代理掐空闲连接；
//! - 客户端断开时 hyper 直接 drop body，接收端随之释放，不会 panic、不会泄漏任务。

use std::convert::Infallible;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use hyper::body::{Body, Frame};
use tokio::sync::broadcast;
use tokio::time::{interval, MissedTickBehavior};

use crate::events::ServerEvent;

/// 心跳间隔（秒）；方案 §7.3 定 15s。
pub const HEARTBEAT_SECS: u64 = 15;

/// 把一条事件编码成 SSE 帧。事件名去掉换行，JSON 本身不会产生裸换行。
pub fn encode(event: &ServerEvent) -> Bytes {
    let name: String = event
        .event
        .chars()
        .filter(|c| *c != '\n' && *c != '\r')
        .collect();
    let name = if name.is_empty() { "message" } else { &name };
    let data = serde_json::to_string(&event.data).unwrap_or_else(|_| "{}".to_string());
    Bytes::from(format!("event: {name}\ndata: {data}\n\n"))
}

pub fn keep_alive() -> Bytes {
    Bytes::from_static(b": keep-alive\n\n")
}

/// SSE 流式 body：后台 pump 把 broadcast 事件/心跳转成字节帧，body 只负责按背压吐出。
/// 客户端断开时 body 被 drop，`mpsc::Sender::closed()` 让 pump 立即退出，不留任务。
pub struct SseBody {
    frames: tokio::sync::mpsc::Receiver<Bytes>,
    done: bool,
}

impl SseBody {
    fn new(frames: tokio::sync::mpsc::Receiver<Bytes>) -> Self {
        Self {
            frames,
            done: false,
        }
    }
}

impl Body for SseBody {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let this = self.as_mut().get_mut();
        if this.done {
            return Poll::Ready(None);
        }
        match this.frames.poll_recv(cx) {
            Poll::Ready(Some(bytes)) => Poll::Ready(Some(Ok(Frame::data(bytes)))),
            Poll::Ready(None) => {
                this.done = true;
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

/// 生产用：15 秒心跳。
pub fn body(rx: broadcast::Receiver<ServerEvent>) -> BoxBody<Bytes, Infallible> {
    body_with_heartbeat(rx, Duration::from_secs(HEARTBEAT_SECS))
}

/// 心跳间隔可注入（测试用毫秒级，避免真等 15 秒）。
pub fn body_with_heartbeat(
    events: broadcast::Receiver<ServerEvent>,
    heartbeat: Duration,
) -> BoxBody<Bytes, Infallible> {
    use http_body_util::BodyExt;
    let (tx, frames) = tokio::sync::mpsc::channel(8);
    tokio::spawn(pump(events, tx, heartbeat));
    SseBody::new(frames).boxed()
}

async fn pump(
    mut events: broadcast::Receiver<ServerEvent>,
    tx: tokio::sync::mpsc::Sender<Bytes>,
    heartbeat: Duration,
) {
    let mut ticker = interval(heartbeat);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    // interval 的第一拍是立即到期；丢弃它，保证「有事件时事件先于心跳」。
    ticker.tick().await;
    loop {
        tokio::select! {
            _ = tx.closed() => break,
            received = events.recv() => match received {
                Ok(event) => {
                    if tx.send(encode(&event)).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    let note = Bytes::from(format!(": lagged {skipped} events\n\n"));
                    if tx.send(note).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Closed) => break,
            },
            _ = ticker.tick() => {
                if tx.send(keep_alive()).await.is_err() {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    async fn next_frame(body: &mut BoxBody<Bytes, Infallible>) -> Option<Bytes> {
        let frame = std::future::poll_fn(|cx| Pin::new(&mut *body).poll_frame(cx)).await?;
        Some(frame.expect("frame").into_data().expect("data frame"))
    }

    #[test]
    fn encodes_progress_event_with_name_and_json() {
        let event = ServerEvent::new(
            "progress",
            json!({"taskId":"run_ocr_pending","phase":"ocr","percent":42,"message":"已处理 42%"}),
        );
        let text = String::from_utf8(encode(&event).to_vec()).expect("utf8");
        assert!(text.starts_with("event: progress\ndata: "));
        assert!(text.contains("\"taskId\":\"run_ocr_pending\""));
        assert!(text.contains("\"phase\":\"ocr\""));
        assert!(text.ends_with("\n\n"));
    }

    #[test]
    fn event_name_cannot_inject_newlines() {
        let event = ServerEvent::new("bad\nevent", json!({}));
        let text = String::from_utf8(encode(&event).to_vec()).expect("utf8");
        assert!(text.starts_with("event: badevent\n"));
    }

    #[tokio::test]
    async fn stream_yields_event_then_heartbeat() {
        let tx = crate::events::new_channel();
        let mut body = body_with_heartbeat(tx.subscribe(), Duration::from_millis(10));
        crate::events::publish(&tx, "progress", json!({"percent": 7}));
        let first = tokio::time::timeout(Duration::from_secs(1), next_frame(&mut body))
            .await
            .expect("first frame timeout")
            .expect("first frame");
        let first = String::from_utf8(first.to_vec()).expect("utf8");
        assert!(first.starts_with("event: progress\n"));

        let second = tokio::time::timeout(Duration::from_secs(1), next_frame(&mut body))
            .await
            .expect("heartbeat timeout")
            .expect("heartbeat");
        assert_eq!(second.as_ref(), b": keep-alive\n\n");
    }

    #[tokio::test]
    async fn client_disconnect_drops_body_without_panic() {
        let tx = crate::events::new_channel();
        let mut body = body_with_heartbeat(tx.subscribe(), Duration::from_millis(10));
        crate::events::publish(&tx, "progress", json!({"percent": 1}));
        let _ = next_frame(&mut body).await;
        drop(body);
        // 断开后再广播：没有接收方也不应 panic（broadcast::send 返回 Err 被忽略）
        for i in 0..100 {
            crate::events::publish(&tx, "progress", json!({"percent": i}));
        }
    }
}
