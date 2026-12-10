//! 窗口之间交流（阶段 3 P3，照 litemiyu `02f0b081` 的 `lm-engine/src/session/peers*`、`basesystem/sessions.rs`、`send_message.rs`，
//! 内核 `assemble/peers.rs`）：每个主会话目录里一个收件目录（[`letter`]），一封一个 JSON 文件；开着的窗口绑一个 Unix 数据报
//! 套接字当门铃（[`bell`]），发的一方放好信以后敲一下，另每 30 秒兜底扫一次；没开着的下次打开时先读。
//!
//! - 发（[`outbox`]）：`send_message` 发给别的会话的话写进它的收件目录，防刷屏在发的一方当场拦（同一个对方 600 秒里 5 句、
//!   一字不差的不发、它 50 句没回的不发）。
//! - 收（[`listen`]）：门铃响了、到了兜底的时候扫一遍，一封一封交给会话那一头（[`Arrived`]），交了的删掉。
//! - 「空了告诉我」：等的一边往对方的收件目录放一封登记；被等的一边记名单，闲下来时回一封 `idle`，窗口关了回 `closed`。对方
//!   没开着的当场照 `closed` 记一条（界面写「未打开，已停止等待」）。
//! - 交给模型的两块（[`render`]）：别的会话发来的话包一层 `<session-message from="短编号">`，空了的通知是
//!   `<session-idle session="短编号" reason="…">`。
//!
//! 只有主会话有收件目录、门铃：子代理的会话不在别的窗口的列会话里，发不到，也等不了（同旧程序）。

pub mod bell;
pub mod desk;
pub mod letter;
pub mod listen;
pub mod outbox;
pub mod render;
pub mod spot;

#[cfg(test)]
mod tests;

pub use letter::Letter;
pub use listen::{Arrived, Listener};

/// 没开着时攒下的别的会话发来的话，开回合以前同步收进日志（2026-11-28 帮手九十二，M-21：同旧程序打开会话时先扫一遍收件目录；
/// `ask`、ACP 不起等收件目录的线程，原来信一直留在 `inbox/` 里）：一封一句 `<session-message>`，第一句带上开回合的那几块
/// （`context`，用掉了的换成 `None`），落了盘的删掉。别的几种信（登记、通知、请放手、人说的一句）留着，下次全屏打开时办。子会话、
/// 只在内存里的会话没有收件目录。头一遍先删掉写到一半被杀留下的临时文件（[`letter::sweep`]）。
pub fn receive_held(s: &crate::store::Session, context: &mut Option<String>) {
    if s.in_memory() || !s.meta.parent.is_empty() {
        return;
    }
    let dir = s.dir();
    letter::sweep(dir);
    for (_, path) in letter::scan(dir) {
        let Some(Letter::Message { from, text, .. }) = letter::read(dir, &path) else {
            continue;
        };
        if let Some(desk) = s.desk() {
            desk.outbox.heard(&from);
        }
        let block = render::message(&from, &text);
        let line = crate::record::user_from(&block, context.as_deref(), &from, Some(&text));
        if s.append(&line).is_ok() {
            *context = None;
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// 会话编号的短写（同旧程序 `SessionId::short`）：最后 8 位。
pub fn short(id: &str) -> &str {
    let at = id.len().saturating_sub(8);
    id.get(at..).unwrap_or(id)
}
