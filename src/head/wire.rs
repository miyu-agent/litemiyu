//! 头这一层：核心的更新写成 ACP 的 JSON-RPC 行。

use crate::base::split::{apart, lean};
use crate::base::rpc::{self, kn, kv};
use super::env::var_os;
use super::tui::tx;
use crate::base::{fmt, fsx, json};
use crate::core::acp::{StopReason, ToolStatus, Update};
use std::path::Path;

/// 会话 `session` 的一条通知，写到参数的头一格。
#[cold]
fn head(method: &str, session: &str, out: &mut Vec<u8>) {
    rpc::note(method, out);
    out.push(b'{');
    kv(out, "sessionId", session);
}

#[lean]
fn chunk(out: &mut Vec<u8>, kind: &str, text: &str) {
    out.extend_from_slice(b"{\"sessionUpdate\":");
    json::esc(kind, out);
    out.extend_from_slice(b",\"content\":{\"type\":\"text\",\"text\":");
    json::esc(text, out);
    out.extend_from_slice(b"}}");
}

fn status(s: ToolStatus) -> &'static str {
    match s {
        ToolStatus::InProgress => "in_progress",
        ToolStatus::Completed => "completed",
        ToolStatus::Failed => "failed",
    }
}

/// 一轮为什么停下。
#[cold]
pub fn stopped(stop: StopReason) -> &'static str {
    match stop {
        StopReason::EndTurn => "end_turn",
        StopReason::Cancelled => "cancelled",
        StopReason::MaxRequests => "max_turn_requests",
    }
}

/// 一次调用开始了（`tool_call`），写到状态为止，后面接别的几格。种类里 `read`、`write`、`edit` 是旧版的工具，只有以前的会话里有。
#[lean]
pub fn call(id: &str, name: &str, title: &str, out: &mut Vec<u8>) {
    let kind = match name {
        "view" | "read" => "read",
        "shell" => "execute",
        "write" | "edit" => "edit",
        _ => "other",
    };
    let form = "{\"sessionUpdate\":\"tool_call\",\"toolCallId\":\"@\",\"title\":\"@\",\"name\":\"@\",\"kind\":\"%\",\"status\":\"in_progress\"";
    out.extend_from_slice(fmt::fill(form, &[id, title, name, kind].map(fmt::Arg::S)).as_bytes());
}

/// 参数 `raw` 是一个 JSON 对象的，多写一格 `rawInput`。
#[lean]
fn input(raw: &str, out: &mut Vec<u8>) {
    if json::root(raw).is_some_and(json::Raw::is_object) && json::valid(raw) {
        out.extend_from_slice(b",\"rawInput\":");
        on_one_line(raw, out);
    }
}

/// 对象 `p` 里 `key` 那一格的字；没有、不是字的是空的。
#[cold]
pub fn text(p: json::Raw, key: &str) -> String {
    let mut out = String::new();
    p.child(key).map(#[cold] |v| v.unescape_into(&mut out));
    out
}

/// 一次调用要跑了，给编辑器的：标题、参数一次报全，`view` 另写文件在哪，编辑器照它跟过去。标题照旧版写做的是什么：
/// Zed 里执行命令的卡片只画标题，模型写的说明放进去，人就看不到运行了什么命令。
#[lean]
pub fn started(session: &str, cwd: &Path, (id, name, args): (&str, &str, &str), out: &mut Vec<u8>) {
    let [path, command] = [("view", "path"), ("shell", "command")].map(#[cold] |(tool, key)| if name == tool { text(json::Raw(args.trim_start()), key) } else { String::new() });
    let command = command.trim();
    let line = command.lines().next().unwrap_or_default();
    let short = line.char_indices().nth(80).map_or(line, #[cold] |(n, _)| &line[..n]);
    let mut title = String::new();
    fmt::put(&mut title, &match () {
        _ if !path.is_empty() => [tx::VIEW.get(), " ", &path, ""],
        _ if !line.is_empty() => [tx::RUN_COMMAND.get(), " ", short, if short.len() < command.len() { "…" } else { "" }],
        _ => [name, "", "", ""],
    });
    open(session, out);
    call(id, name, &title, out);
    input(args, out);
    if !path.is_empty() {
        out.extend_from_slice(b",\"locations\":[{\"path\":");
        json::esc(&fsx::resolve(cwd, &path, Some(var_os)).to_string_lossy(), out);
        out.extend_from_slice(b"}]");
    }
    out.extend_from_slice(SHUT.as_bytes());
}

/// 一次调用完了，给编辑器的；没有字的不写内容。
#[cold]
pub fn finished(session: &str, id: &str, status: ToolStatus, text: &str, out: &mut Vec<u8>) {
    let text = Some(text).filter(|t| !t.is_empty());
    write_json(session, &Update::ToolCallUpdate { id, status, title: None, raw_input: None, delta: None, text }, out);
}

/// 一条更新的收尾。写成字节串的话，四个字节的会并进平常的只读段。
pub const SHUT: &str = apart!("cold", "}}}\n");

/// 会话 `session` 的每一条更新的开头，写到 `update` 那一格的值以前；末尾是 [`SHUT`]。
#[cold]
pub fn open(session: &str, out: &mut Vec<u8>) {
    head("session/update", session, out);
    out.extend_from_slice(b",\"update\":");
}

/// 一条 `kind` 的更新，写到它的头一格；后面接别的几格，收尾是 [`SHUT`]。
#[lean]
pub fn update(session: &str, kind: &str, out: &mut Vec<u8>) {
    open(session, out);
    out.extend_from_slice(b"{");
    kv(out, "sessionUpdate", kind);
}

/// 一条给人看的提示。
#[lean]
pub fn notice(session: &str, severity: &str, title: &str, out: &mut Vec<u8>) {
    update(session, "notice", out);
    kv(out, apart!("cold", "severity"), severity);
    kv(out, "title", title);
    out.extend_from_slice(SHUT.as_bytes());
}

/// `raw`（一个完整的 JSON 值）写成一行：模型会把参数分成几行写。字符串外面的换行、制表符换成空格；字符串里没有转义的补上转义。
#[lean]
pub fn on_one_line(raw: &str, out: &mut Vec<u8>) {
    let (mut inside, mut esc) = (false, false);
    for (i, &b) in raw.as_bytes().iter().enumerate() {
        if b < b' ' && inside {
            json::esc_inner(&raw[i..=i], out);
        } else {
            out.push(b.max(b' '));
        }
        inside ^= b == b'"' && !esc;
        esc = b == b'\\' && !esc;
    }
}

/// 一条更新写成一行 JSON-RPC（带行尾的换行）。
///
/// `session/update` 的那几种是通知；`TurnEnd` 写成 `session/prompt` 的回复的样子（这里没有请求编号，`id` 写 null）；
/// `TurnMeta`、`Retry`、`Unseen` 是扩展通知 `_yujian/turn_meta`、`_yujian/retry`、`_yujian/image_unread`。还不是完整 JSON 的参数片段放在 `_meta.yujian.rawInputDelta`（字符串）。
#[lean]
pub fn write_json(session: &str, u: &Update, out: &mut Vec<u8>) {
    match u {
        // `mi ask` 里没有后台命令。
        Update::JobUpdate { .. } | Update::Summary => return,
        Update::TurnEnd { stop, error } => {
            match error {
                Some(e) => rpc::fault("null", rpc::INTERNAL, e, &fmt::fill("{\"sessionId\":\"@\"}", &[fmt::Arg::S(session)]), out),
                None => {
                    rpc::reply("null", out);
                    out.extend_from_slice(b"{\"stopReason\":");
                    json::esc(stopped(*stop), out);
                    out.extend_from_slice(b",\"_meta\":{\"yujian\":{\"sessionId\":");
                    json::esc(session, out);
                    out.extend_from_slice(b"}}}}\n");
                }
            }
            return;
        }
        Update::TurnMeta { model, ms, usage: u, first_ms } => {
            head("_yujian/turn_meta", session, out);
            kv(out, "model", model);
            kn(out, "ms", *ms);
            // 对方没报的不写：写 0 像是真的没有用。
            if u.input + u.output > 0 {
                kn(out, "input", u.input);
                kn(out, "output", u.output);
                kn(out, "cacheRead", u.cache_read);
                kn(out, "cacheWrite", u.cache_write);
            }
            kn(out, "firstMs", *first_ms);
            out.extend_from_slice(b"}}\n");
            return;
        }
        Update::Retry { attempt, limit, wait_ms, message } => {
            head("_yujian/retry", session, out);
            kn(out, "attempt", *attempt as u64);
            kn(out, "limit", *limit as u64);
            kn(out, "waitMs", *wait_ms);
            kv(out, "message", message);
            out.extend_from_slice(b"}}\n");
            return;
        }
        Update::Unseen { message } => {
            head("_yujian/image_unread", session, out);
            kv(out, "message", message);
            out.extend_from_slice(b"}}\n");
            return;
        }
        _ => {}
    }
    open(session, out);
    match u {
        Update::UserMessageChunk { text } => chunk(out, "user_message_chunk", text),
        Update::AgentMessageChunk { text } => chunk(out, "agent_message_chunk", text),
        Update::AgentThoughtChunk { text } => chunk(out, "agent_thought_chunk", text),
        Update::ToolCall { id, name, title, raw_input, .. } => {
            call(id, name, title, out);
            if !raw_input.is_empty() {
                out.extend_from_slice(b",\"_meta\":{\"yujian\":{\"rawInputDelta\":");
                json::esc(raw_input, out);
                out.extend_from_slice(b"}}");
            }
            out.push(b'}');
        }
        Update::ToolCallUpdate { id, status: st, title, raw_input, delta, text } => {
            out.extend_from_slice(b"{\"sessionUpdate\":\"tool_call_update\"");
            kv(out, "toolCallId", id);
            kv(out, "status", status(*st));
            if let Some(t) = title {
                kv(out, "title", t);
            }
            input(raw_input.unwrap_or_default(), out);
            if let Some(t) = text {
                out.extend_from_slice(b",\"content\":[{\"type\":\"content\",\"content\":{\"type\":\"text\",\"text\":");
                json::esc(t, out);
                out.extend_from_slice(b"}}]");
                // 跑着时的输出是增量，和规范里「content 整个替换」的意思不同，标出来。
                if *st == ToolStatus::InProgress {
                    out.extend_from_slice(b",\"_meta\":{\"yujian\":{\"outputDelta\":true}}");
                }
            }
            if let Some(d) = delta {
                out.extend_from_slice(b",\"_meta\":{\"yujian\":{\"rawInputDelta\":");
                json::esc(d, out);
                out.extend_from_slice(b"}}");
            }
            out.push(b'}');
        }
        Update::UsageUpdate { used, size } => {
            out.extend_from_slice(b"{\"sessionUpdate\":\"usage_update\"");
            kn(out, "used", *used);
            kn(out, "size", *size);
            out.push(b'}');
        }
        Update::Compacted { line, before, after } => {
            out.extend_from_slice(b"{\"sessionUpdate\":\"compaction_update\",\"status\":\"completed\",\"compactionId\":\"");
            fmt::u64(*line as u64, out);
            out.extend_from_slice(b"\",\"_meta\":{\"yujian\":{\"before\":");
            fmt::u64(*before, out);
            kn(out, "after", *after);
            out.extend_from_slice(b"}}}");
        }
        Update::TurnEnd { .. } | Update::TurnMeta { .. } | Update::Retry { .. } | Update::JobUpdate { .. } | Update::Summary | Update::Unseen { .. } => {}
    }
    out.extend_from_slice(b"}}\n");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::acp::ToolKind;
    use crate::core::log::Usage;

    fn line(u: &Update) -> String {
        let mut v = Vec::new();
        write_json("s-1", u, &mut v);
        let s = String::from_utf8(v).unwrap();
        assert!(s.strip_suffix('\n').is_some_and(|l| l.bytes().all(|b| b >= b' ')) && json::valid(&s), "{s}");
        s
    }

    #[test]
    fn every_update_is_one_valid_json_line() {
        assert_eq!(
            line(&Update::AgentMessageChunk { text: "你好\"😀" }),
            "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"s-1\",\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"你好\\\"😀\"}}}}\n"
        );
        let s = line(&Update::ToolCall { id: "3/c1", name: "shell", title: "", kind: ToolKind::Execute, raw_input: "{\"comm" });
        assert_eq!(json::get(&s, &["params", "update", "status"]).unwrap().0, "\"in_progress\"");
        assert_eq!(json::get(&s, &["params", "update", "_meta", "yujian", "rawInputDelta"]).unwrap().0, r#""{\"comm""#);
        let s = line(&Update::ToolCallUpdate {
            id: "3/c1",
            status: ToolStatus::InProgress,
            title: Some("列目录"),
            raw_input: Some("{\"command\":\"ls\"}"),
            delta: None,
            text: None,
        });
        assert_eq!(json::get(&s, &["params", "update", "rawInput", "command"]).unwrap().0, "\"ls\"");
        // 模型把参数分成几行写的，还是一行；字符串里没有转义的换行补上转义，不丢。
        for (raw, want) in [
            ("{\n  \"command\":\r\n\t\"一\\n二😀\"\n}", r#"{   "command":   "一\n二😀" }"#),
            ("{\"a\\\"\n\":\"cd 甲\nls\t\u{1b}[m\\\\\"\n,\"b\":1}", r#"{"a\"\n":"cd 甲\nls\t\u001b[m\\" ,"b":1}"#),
        ] {
            let s = line(&Update::ToolCallUpdate { id: "3/c1", status: ToolStatus::InProgress, title: None, raw_input: Some(raw), delta: None, text: None });
            assert_eq!(json::get(&s, &["params", "update", "rawInput"]).unwrap().0, want);
        }
        let s = line(&Update::ToolCallUpdate { id: "3/c1", status: ToolStatus::Failed, title: None, raw_input: Some("不是 JSON"), delta: None, text: Some("Exit status 1\n") });
        assert!(json::get(&s, &["params", "update", "rawInput"]).is_none());
        assert_eq!(json::get(&s, &["params", "update", "content", "0", "content", "text"]).unwrap().0, r#""Exit status 1\n""#);
        line(&Update::UserMessageChunk { text: "排队的话😀" });
        line(&Update::AgentThoughtChunk { text: "想" });
        line(&Update::UsageUpdate { used: 10, size: 20 });
        assert!(line(&Update::Compacted { line: 185, before: 9, after: 8 }).ends_with(
            "\"update\":{\"sessionUpdate\":\"compaction_update\",\"status\":\"completed\",\"compactionId\":\"185\",\"_meta\":{\"yujian\":{\"before\":9,\"after\":8}}}}}\n"
        ));
        let s = line(&Update::TurnMeta { model: "模型😀", ms: 1, usage: Usage { input: 2, output: 3, cache_read: 4, ..Usage::default() }, first_ms: 5 });
        assert!(s.ends_with("\"model\":\"模型😀\",\"ms\":1,\"input\":2,\"output\":3,\"cacheRead\":4,\"cacheWrite\":0,\"firstMs\":5}}\n"), "{s}");
        let s = line(&Update::TurnMeta { model: "模型😀", ms: 1, usage: Usage::default(), first_ms: 5 });
        assert!(s.ends_with("\"model\":\"模型😀\",\"ms\":1,\"firstMs\":5}}\n"), "{s}");
        assert_eq!(
            line(&Update::Retry { attempt: 3, limit: 8, wait_ms: 4000, message: "HTTP 503: \"忙\"😀" }),
            "{\"jsonrpc\":\"2.0\",\"method\":\"_yujian/retry\",\"params\":{\"sessionId\":\"s-1\",\"attempt\":3,\"limit\":8,\"waitMs\":4000,\"message\":\"HTTP 503: \\\"忙\\\"😀\"}}\n"
        );
        assert_eq!(
            line(&Update::Unseen { message: "HTTP 503: \"忙\"😀" }),
            "{\"jsonrpc\":\"2.0\",\"method\":\"_yujian/image_unread\",\"params\":{\"sessionId\":\"s-1\",\"message\":\"HTTP 503: \\\"忙\\\"😀\"}}\n"
        );
        for (stop, why) in [(StopReason::Cancelled, "cancelled"), (StopReason::MaxRequests, "max_turn_requests"), (StopReason::EndTurn, "end_turn")] {
            assert!(line(&Update::TurnEnd { stop, error: None }).contains(&format!("\"stopReason\":\"{why}\"")));
        }
        assert!(line(&Update::TurnEnd { stop: StopReason::EndTurn, error: Some("HTTP 500") }).contains("\"code\":-32603"));
    }
}
