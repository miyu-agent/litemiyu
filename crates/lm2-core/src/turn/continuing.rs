//! 接着写被打断的回复（2026-11-27 帮手四十三，照 litemiyu `lm-kernel/src/assemble/render.rs` 的 `continues`、
//! `drivers/openai_chat.rs` 的 `continuing`、`openai_chat/messages.rs` 的 `continue_at`）：回答写一半连接断了、接着请求的那一次
//! （日志最后是「回复被截断」那一条，[`super::request::REPLY_CUT`]，紧挨着半截的回答），档案里写了 `continuation` 的一家（出厂只有
//! DeepSeek）不发最后那句「回复被截断」，半截那条 assistant 加上 `"prefix":true`，发到它的路径（`/beta/chat/completions`）。
//! 别的照平常的写（那一句在最后，她照着接着说）。
//!
//! 只有这一次少见的请求不照每条记着的长度写：整份编进内存里，去掉最后一条、给倒数第二条加上那个字段。

use std::io;

use lm2_json::raw::{elements, fields};

use super::Conn;
use super::request::REPLY_CUT;
use crate::store::Session;

/// 这一次要接着写：交回改好的请求体、发到的地址。不是接着写的、这一家不会接着写的、改不成的没有（照平常的发）。
pub(super) fn body(
    conn: &Conn,
    s: &Session,
    seen: usize,
    plain: &mut dyn lm2_net::Body,
) -> Option<(Vec<u8>, lm2_net::Url)> {
    let how = conn.compat.continuation.as_ref()?;
    if conn.driver != crate::drivers::Driver::Chat || !cut_last(s, seen) {
        return None;
    }
    let mut whole = Vec::new();
    plain.write_to(&mut whole).ok()?;
    let changed = rewrite(&whole, how.field)?;
    Some((changed, conn.base.join(&how.path)))
}

/// 日志的前 `seen` 行最后是「回复被截断」，前面紧挨着一条回答（同旧程序 `continues`：被打断的那一句后面又来了别的就不算）。
fn cut_last(s: &Session, seen: usize) -> bool {
    let log = s.log();
    let Some(last) = seen.checked_sub(1) else {
        return false;
    };
    let mut buf = Vec::new();
    if log.read(last, &mut buf).is_err() || buf.as_slice() != REPLY_CUT {
        return false;
    }
    let Some(before) = last.checked_sub(1) else {
        return false;
    };
    if log.read(before, &mut buf).is_err() {
        return false;
    }
    let mut assistant = false;
    let _ = fields(&buf, &mut |k, v| {
        if k == "k" {
            assistant = v == br#""assistant""#;
        }
        Ok(())
    });
    assistant
}

/// 请求体 `whole` 里 `messages` 的最后一条是 user、倒数第二条是 assistant 的：去掉最后一条，倒数第二条的末尾加上 `"<field>":true`。
fn rewrite(whole: &[u8], field: &str) -> Option<Vec<u8>> {
    let mut messages = None;
    fields(whole, &mut |k, v| {
        if k == "messages" {
            messages = Some(v);
        }
        Ok(())
    })
    .ok()?;
    let messages = messages?;
    let mut items: Vec<&[u8]> = Vec::new();
    elements(messages, &mut |v| {
        items.push(v);
        Ok(())
    })
    .ok()?;
    let [.., assistant, user] = items.as_slice() else {
        return None;
    };
    let role = |m: &[u8]| {
        let mut role = None;
        let _ = fields(m, &mut |k, v| {
            if k == "role" {
                role = Some(v.to_vec());
            }
            Ok(())
        });
        role
    };
    if role(user)?.as_slice() != br#""user""# || role(assistant)?.as_slice() != br#""assistant""# {
        return None;
    }
    // 原文里的位置（`fields`、`elements` 交出的都是 `whole` 的一截）。
    let at = |part: &[u8]| part.as_ptr() as usize - whole.as_ptr() as usize;
    let assistant_end = at(assistant) + assistant.len();
    let messages_end = at(messages) + messages.len();
    let mut out = Vec::with_capacity(whole.len());
    out.extend_from_slice(&whole[..assistant_end - 1]);
    out.extend_from_slice(format!(",\"{field}\":true}}").as_bytes());
    out.push(b']');
    out.extend_from_slice(&whole[messages_end..]);
    Some(out)
}

/// 交给 [`super::request::send`] 的正文：改好的那一份。
pub(super) struct Rewritten(pub Vec<u8>);

impl lm2_net::Body for Rewritten {
    fn len(&mut self) -> io::Result<u64> {
        Ok(self.0.len() as u64)
    }
    fn write_to(&mut self, out: &mut dyn io::Write) -> io::Result<()> {
        out.write_all(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::rewrite;

    #[test]
    fn the_cut_line_is_dropped_and_the_half_reply_continues() {
        let whole = br#"{"model":"m","messages":[{"role":"system","content":"s"},{"role":"user","content":"u"},{"role":"assistant","content":"half","reasoning_content":""},{"role":"user","content":"<reply-cut>x</reply-cut>\n"}],"stream":true}"#;
        let got = rewrite(whole, "prefix").expect("改得成");
        assert_eq!(
            String::from_utf8(got).expect("UTF-8"),
            r#"{"model":"m","messages":[{"role":"system","content":"s"},{"role":"user","content":"u"},{"role":"assistant","content":"half","reasoning_content":"","prefix":true}],"stream":true}"#
        );
        let not_cut =
            br#"{"messages":[{"role":"user","content":"u"},{"role":"assistant","content":"a"}]}"#;
        assert_eq!(rewrite(not_cut, "prefix"), None, "最后一条不是 user 的不改");
    }
}
