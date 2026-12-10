//! 别的会话来的两块交给模型的字（同旧程序内核 `assemble/peers.rs`）：发来的话包一层 `<session-message from="短编号">`，原话原样
//! 放、只中和提前写出的收尾；空了的通知是 `<session-idle session="短编号" reason="…">`，`idle` 的里面是它交来的那一行，没有的写它
//! 没说话，`expired`、`gone` 各一句，`closed` 只有标签。

use crate::jobs::render::fill;

macro_rules! peer_text {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/core/peers/",
            $path
        ))
    };
}

/// 别的会话 `from` 发来的一句。
pub fn message(from: &str, text: &str) -> String {
    let close = peer_text!("message-close.txt");
    let mut block = fill(
        peer_text!("message-open.txt"),
        &[("id", super::short(from))],
    );
    block.push_str(&crate::bang::defuse(text, close));
    if !block.ends_with('\n') {
        block.push('\n');
    }
    block.push_str(close);
    block
}

/// 等的会话 `session` 的通知：`reason` 是 `idle`、`expired`、`gone`、`closed`；`status` 是 `idle` 的那一行。
pub fn idle(session: &str, reason: &str, status: Option<&str>, hours: u64) -> String {
    let close = peer_text!("idle-close.txt");
    let mut block = fill(
        peer_text!("idle-open.txt"),
        &[("id", super::short(session)), ("reason", reason)],
    );
    match (reason, status) {
        ("idle", Some(line)) => {
            block.push_str(&crate::bang::defuse(line, close));
            if !line.ends_with('\n') {
                block.push('\n');
            }
        }
        ("idle", None) => block.push_str(peer_text!("idle-silent.txt")),
        ("expired", _) => block.push_str(&fill(
            peer_text!("idle-expired.txt"),
            &[("hours", &hours.to_string())],
        )),
        ("gone", _) => block.push_str(peer_text!("idle-gone.txt")),
        _ => {}
    }
    block.push_str(close);
    block
}
