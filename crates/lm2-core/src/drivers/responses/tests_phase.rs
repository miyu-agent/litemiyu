//! Responses 接口 assistant 正文的 `phase`（施工 PH-1，照 Miyu ME-2 的测试清单）：解码时照原样记进 `kept`，编码时带着它的写成完整
//! 的 `message` 项；`phase` 不一样的不接；同一条回答里落在调用后面的 `commentary` 不写 `phase`；不带的（以前的会话）逐字节照旧；
//! 工具结果照日志的先后（就是调用的先后）回传。
//!
//! 流的样本 `streams/phase.sse` 拷自 Miyu（`internal/designs/samples/drivers/openai-responses/streams/phase.sse`）：2026-12-10 经
//! opencode go 录下的 muse-ember-1.1-free 的真实的流，编号、加密的思考换成了假的，网关的计费明细去掉了。

use super::stream;
use crate::drivers::Driver;
use crate::drivers::anthropic::testing::{READ_TOOL, encode, lines, media, read, reply};
use crate::openai::Reply;
use crate::record::{assistant, tool, user};

fn decoded(sse: &str) -> Reply {
    match read(stream, sse).0 {
        Ok(r) => r,
        Err(e) => panic!("该读得完：{}", e.1),
    }
}

fn kept(r: &Reply) -> String {
    String::from_utf8(r.kept.clone()).expect("UTF-8")
}

/// 一条回答编进请求，交回两句话中间的那几项（`input` 里的原文）。
fn replayed(answer: &Reply, results: &[Vec<u8>]) -> String {
    let mut records = vec![user("看看", None), assistant(answer, "m")];
    records.extend(results.iter().cloned());
    records.push(user("接着", None));
    let frame = crate::drivers::Frame {
        model: "m",
        system: Some("s"),
        tools: Some(READ_TOOL),
        ..crate::drivers::Frame::default()
    };
    let body = encode(
        Driver::Responses,
        &frame,
        &media(false),
        &mut lines(records),
    );
    let from = body
        .find(r#"{"role":"user","content":"看看"},"#)
        .expect("有头一句")
        + r#"{"role":"user","content":"看看"},"#.len();
    let to = body
        .find(r#",{"role":"user","content":"接着"}"#)
        .expect("有后一句");
    body[from..to].to_owned()
}

/// 真实的流：`message` 项带 `phase:"commentary"`，记进 `kept` 的那一项；拼回请求写成完整的 `message` 项，带着加密的思考、调用。
#[test]
fn a_message_with_a_phase_keeps_it_and_goes_back_as_a_whole_item() {
    let r = decoded(include_str!("streams/phase.sse"));
    assert_eq!(r.text, "查看当前目录并读取 README.md");
    assert_eq!(
        kept(&r),
        r#"{"family":"openai-responses","items":[{"reasoning":0,"id":"rs_01","encrypted_content":"gAAAA-fake-encrypted-reasoning"},{"text":37,"phase":"commentary"},{"call":0}]}"#
    );
    assert_eq!(
        replayed(&r, &[tool("call_01", "read", true, "a")]),
        r#"{"type":"reasoning","id":"rs_01","summary":[],"encrypted_content":"gAAAA-fake-encrypted-reasoning"},{"type":"message","role":"assistant","phase":"commentary","content":[{"type":"output_text","text":"查看当前目录并读取 README.md"}]},{"type":"function_call","call_id":"call_01","name":"read","arguments":"{\"file_path\":\".\"}"},{"type":"function_call_output","call_id":"call_01","output":"a"}"#
    );
}

/// 只在 `output_item.done` 给 `phase` 的也收；值照原样，不只认 `commentary`；不带的、空的、不是字符串的不记。没有加密的思考、只有
/// 带 `phase` 的正文的回答也留 `kept`。
#[test]
fn the_phase_is_kept_as_written_wherever_it_comes() {
    let sse = [
        r#"{"type":"response.output_item.added","output_index":0,"item":{"id":"msg_1","type":"message","role":"assistant","content":[]}}"#,
        r#"{"type":"response.output_text.delta","output_index":0,"delta":"答完了。"}"#,
        r#"{"type":"response.output_item.done","output_index":0,"item":{"id":"msg_1","type":"message","role":"assistant","phase":"final_answer","content":[{"type":"output_text","text":"答完了。"}]}}"#,
        r#"{"type":"response.output_item.added","output_index":1,"item":{"id":"msg_2","type":"message","role":"assistant","phase":"","content":[]}}"#,
        r#"{"type":"response.output_text.delta","output_index":1,"delta":"没写。"}"#,
        r#"{"type":"response.output_item.done","output_index":1,"item":{"id":"msg_2","type":"message","role":"assistant","phase":"","content":[{"type":"output_text","text":"没写。"}]}}"#,
        r#"{"type":"response.output_item.added","output_index":2,"item":{"id":"msg_3","type":"message","role":"assistant","phase":"later_phase","content":[]}}"#,
        r#"{"type":"response.output_item.done","output_index":2,"item":{"id":"msg_3","type":"message","role":"assistant","phase":"later_phase","content":[{"type":"output_text","text":"整段的。"}]}}"#,
        r#"{"type":"response.output_item.added","output_index":3,"item":{"id":"msg_4","type":"message","role":"assistant","phase":7,"content":[]}}"#,
        r#"{"type":"response.output_text.delta","output_index":3,"delta":"数。"}"#,
        r#"{"type":"response.completed","response":{"usage":{"input_tokens":10,"output_tokens":3}}}"#,
    ]
    .map(|d| format!("data: {d}\n\n"))
    .concat();
    let r = decoded(&sse);
    assert_eq!(r.text, "答完了。没写。整段的。数。");
    assert_eq!(
        kept(&r),
        r#"{"family":"openai-responses","items":[{"text":12,"phase":"final_answer"},{"text":9},{"text":12,"phase":"later_phase"},{"text":6}]}"#
    );
    // 一项都不带的照旧没有 `kept`。
    let plain = decoded(
        &sse.replace(r#""phase":"final_answer","#, "")
            .replace(r#""phase":"later_phase","#, ""),
    );
    assert!(plain.kept.is_empty(), "{}", kept(&plain));
}

/// 带 `phase` 的正文写成完整的 `message` 项；连着的同一种接成一项，不同的不接；不带的照旧写短的那种；`phase` 里要转义的照原样。
#[test]
fn a_phased_text_goes_back_as_a_whole_message_item() {
    let answer = reply(
        "我先看一下目录。顺便说一句。",
        "",
        &[("call_a", "read", "{}")],
        r#"{"family":"openai-responses","items":[{"text":9,"phase":"commentary"},{"text":15,"phase":"commentary"},{"text":18},{"call":0}]}"#,
    );
    assert_eq!(
        replayed(&answer, &[]),
        r#"{"type":"message","role":"assistant","phase":"commentary","content":[{"type":"output_text","text":"我先看一下目录。"}]},{"role":"assistant","content":"顺便说一句。"},{"type":"function_call","call_id":"call_a","name":"read","arguments":"{}"}"#
    );
    let odd = reply(
        "甲乙",
        "",
        &[],
        r#"{"family":"openai-responses","items":[{"text":3,"phase":"a\"b"},{"text":3,"phase":"c"}]}"#,
    );
    assert_eq!(
        replayed(&odd, &[]),
        r#"{"type":"message","role":"assistant","phase":"a\"b","content":[{"type":"output_text","text":"甲"}]},{"type":"message","role":"assistant","phase":"c","content":[{"type":"output_text","text":"乙"}]}"#
    );
}

/// 同一条回答里落在调用后面的 `commentary` 不写 `phase`，字留在原处（opencode PR #65774：Muse 收到会 400）；别的值照写，前面
/// 没有调用的照写。去掉了 `phase` 的和后面不带的连着就接成一项。
#[test]
fn commentary_after_a_call_in_the_same_reply_loses_its_phase() {
    let answer = reply(
        "先读 a。再读 b。还有。都读完了。",
        "",
        &[("call_a", "read", "{}"), ("call_b", "read", "{}")],
        r#"{"family":"openai-responses","items":[{"text":11,"phase":"commentary"},{"call":0},{"text":11,"phase":"commentary"},{"text":9},{"call":1},{"text":15,"phase":"final_answer"}]}"#,
    );
    assert_eq!(
        replayed(&answer, &[]),
        r#"{"type":"message","role":"assistant","phase":"commentary","content":[{"type":"output_text","text":"先读 a。"}]},{"type":"function_call","call_id":"call_a","name":"read","arguments":"{}"},{"role":"assistant","content":"再读 b。还有。"},{"type":"function_call","call_id":"call_b","name":"read","arguments":"{}"},{"type":"message","role":"assistant","phase":"final_answer","content":[{"type":"output_text","text":"都读完了。"}]}"#
    );
}

/// 以前的会话（正文没有 `phase`）编出来的字节和以前一样：没有 `kept` 的、`kept` 只记着思考的、别家的 `kept` 里写了 `phase` 的，都是
/// 短的那种。
#[test]
fn an_old_log_without_a_phase_replays_byte_for_byte() {
    let calls = [("call_a", "read", "{}")];
    let none = reply("我看一下。", "", &calls, "");
    assert_eq!(
        replayed(&none, &[]),
        r#"{"role":"assistant","content":"我看一下。"},{"type":"function_call","call_id":"call_a","name":"read","arguments":"{}"}"#
    );
    let thought = reply(
        "我看一下。",
        "想",
        &calls,
        r#"{"family":"openai-responses","items":[{"reasoning":3,"id":"rs_1","encrypted_content":"gA=="},{"text":15},{"call":0}]}"#,
    );
    assert_eq!(
        replayed(&thought, &[]),
        r#"{"type":"reasoning","id":"rs_1","summary":[{"type":"summary_text","text":"想"}],"encrypted_content":"gA=="},{"role":"assistant","content":"我看一下。"},{"type":"function_call","call_id":"call_a","name":"read","arguments":"{}"}"#
    );
    let foreign = reply(
        "我看一下。",
        "",
        &calls,
        r#"{"family":"anthropic","blocks":[{"text":15,"phase":"commentary"},{"call":0}]}"#,
    );
    assert_eq!(replayed(&foreign, &[]), replayed(&none, &[]));
}

/// 工具结果照日志的先后回传：回合照调用的先后一次跑一个、写一条（`turn.rs`），排请求时不挪（`body/plan.rs`），这里只核编码器
/// 照记录的先后写、和调用的先后一样。
#[test]
fn tool_results_go_back_in_the_order_of_the_calls() {
    let answer = reply(
        "",
        "",
        &[
            ("call_1", "read", "{}"),
            ("call_2", "read", "{}"),
            ("call_3", "read", "{}"),
        ],
        "",
    );
    let results = [
        tool("call_1", "read", true, "一"),
        tool("call_2", "read", true, "二"),
        tool("call_3", "read", true, "三"),
    ];
    let wire = replayed(&answer, &results);
    let at = |id: &str| {
        wire.find(&format!(
            r#"{{"type":"function_call_output","call_id":"{id}""#
        ))
        .expect("有这个结果")
    };
    assert!(
        at("call_1") < at("call_2") && at("call_2") < at("call_3"),
        "{wire}"
    );
}
