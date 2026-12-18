//! 一个后台任务的输出（约定第十一节「输出」）：后台命令给输出的最后一截（同终端后台面板展开时读的末尾），子代理给它最近说的那一段
//! （同 AI 用 `jobs output` 看子代理）。

use super::Peek;

use super::super::usage::Words;
use super::super::wire::obj;
use crate::json::Value;

/// 一次最多给多少字节（同终端面板读的末尾 64 KiB）。
pub const OUTPUT_MAX: usize = 64 * 1024;
/// 省了 `maxBytes` 时给多少字节。
pub const OUTPUT_DEFAULT: usize = 16 * 1024;

/// 参数里的 `maxBytes`：省了的照 [`OUTPUT_DEFAULT`]，大于 [`OUTPUT_MAX`] 的照它；不是正整数的交回 `None`（照 `bad_value` 回）。
#[must_use]
pub fn max_bytes(params: &Value) -> Option<usize> {
    match params.get("maxBytes") {
        None | Some(Value::Null) => Some(OUTPUT_DEFAULT),
        Some(v) => v
            .as_u64()
            .filter(|n| *n > 0)
            .map(|n| usize::try_from(n).unwrap_or(OUTPUT_MAX).min(OUTPUT_MAX)),
    }
}

/// 后台命令的回答。`text` 是任务表读到的末尾（`Jobs::output_tail`，读不到的是 `None`），`size` 是输出一共写了多少字节（读不到的
/// 照 `text` 算），`cleared` 是输出因为总量过了上限删掉了。
#[must_use]
pub fn command_output(
    words: &Words,
    (job, running): (&str, bool),
    (text, size, cleared): (Option<&str>, Option<u64>, bool),
    max: usize,
) -> Value {
    let texts = &words.texts().jobs;
    let whole = if cleared {
        ""
    } else {
        text.unwrap_or_default()
    };
    let (shown, cut) = tail(whole, max);
    let size = size.unwrap_or(whole.len() as u64);
    let truncated = cut || size > shown.len() as u64;
    let note = match () {
        () if cleared => Value::from(texts.output_cleared.as_str()),
        () if size == 0 => Value::from(texts.no_output.as_str()),
        () => Value::Null,
    };
    obj([
        ("job", job.into()),
        ("kind", "command".into()),
        ("running", running.into()),
        ("text", shown.into()),
        ("size", size.into()),
        ("truncated", truncated.into()),
        ("cleared", cleared.into()),
        ("note", note),
    ])
}

/// 子代理的回答：它最近说的一段（`Jobs` 的子会话日志照 `lm2_core::jobs::peek` 读的），从头给到 `max` 个字节以内。
#[must_use]
pub fn agent_output(job: &str, peek: &Peek, session: Option<&str>, max: usize) -> Value {
    let reply = peek.reply.as_deref().unwrap_or_default();
    let (shown, truncated) = head(reply, max);
    let tools = peek.doing.iter().map(|t| t.as_str().into()).collect();
    obj([
        ("job", job.into()),
        ("kind", "agent".into()),
        ("running", peek.working.into()),
        ("text", shown.into()),
        ("truncated", truncated.into()),
        ("thisTurn", peek.this_turn.into()),
        ("tools", Value::Array(tools)),
        ("session", session.map_or(Value::Null, Into::into)),
    ])
}

/// 最后 `max` 个字节以内，切在字的边界上；前面截掉了的，开头因为读末尾时切坏、换成的 `�` 也去掉。交回截没截。
fn tail(text: &str, max: usize) -> (&str, bool) {
    if text.len() <= max {
        return (text, false);
    }
    let mut at = text.len() - max;
    while !text.is_char_boundary(at) {
        at += 1;
    }
    (text[at..].trim_start_matches('\u{fffd}'), true)
}

/// 头 `max` 个字节以内，切在字的边界上。
fn head(text: &str, max: usize) -> (&str, bool) {
    if text.len() <= max {
        return (text, false);
    }
    let mut at = max;
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    (&text[..at], true)
}

#[cfg(test)]
mod tests {
    use super::{head, max_bytes, tail};
    use crate::json::Value;

    #[test]
    fn cuts_keep_whole_characters() {
        let text = "第一行🙂\n第二行🎉\n";
        assert_eq!(tail(text, 8), ("行🎉\n", true));
        let (t, cut) = tail(text, 6);
        assert!(cut && text.ends_with(t), "{t:?}");
        assert_eq!(t, "🎉\n", "切在「行」的中间，不留半个字");
        let (h, cut) = head(text, 5);
        assert!(cut);
        assert_eq!(h, "第", "中文三个字节");
        assert_eq!(tail(text, 1000), (text, false));
        assert_eq!(tail("\u{fffd}\u{fffd}尾巴", 8), ("尾巴", true));
    }

    #[test]
    fn max_bytes_defaults_and_caps() {
        let p = |s: &str| crate::json::from_str::<Value>(s).expect("JSON");
        assert_eq!(max_bytes(&p("{}")), Some(16 * 1024));
        assert_eq!(max_bytes(&p(r#"{"maxBytes": null}"#)), Some(16 * 1024));
        assert_eq!(max_bytes(&p(r#"{"maxBytes": 100}"#)), Some(100));
        assert_eq!(max_bytes(&p(r#"{"maxBytes": 10000000}"#)), Some(64 * 1024));
        assert_eq!(max_bytes(&p(r#"{"maxBytes": 0}"#)), None);
        assert_eq!(max_bytes(&p(r#"{"maxBytes": "多😀"}"#)), None);
        assert_eq!(max_bytes(&p(r#"{"maxBytes": -1}"#)), None);
    }
}
