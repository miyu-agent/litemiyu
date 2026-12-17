//! Responses 的请求字节：照旧程序的测试（`lm-kernel/tests/drivers/openai_responses*.rs`）和它的样本
//! （`docs/designs/samples/drivers/openai-responses/`）逐字节比。每一次都另拿只数字节的写一遍核对长度。

use crate::drivers::anthropic::testing::{
    Lines, Owned, PNG, READ_TOOL, blob_dir, encode, lines, media, read, reply, with_images,
};
use crate::drivers::media::{self, Image, put_blob};
use crate::drivers::{Driver, Frame, Media};
use crate::record::{assistant, tool, user};

const TOOLS: &str = r#","tools":[{"type":"function","name":"read","description":"Read a text file.","parameters":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]},"strict":false}]"#;

fn frame<'a>(system: &'a str, tools: Option<&'a str>) -> Frame<'a> {
    Frame {
        model: "gpt-5.4",
        system: Some(system),
        tools,
        effort: None,
        max_output: None,
        temperature: None,
        thinks: false,
        stale_upto: None,
        drop_thinking: false,
    }
}

fn wire(frame: &Frame<'_>, items: &mut Lines) -> String {
    encode(Driver::Responses, frame, &media(false), items)
}

fn said(text: &str) -> Vec<u8> {
    assistant(&reply(text, "", &[], ""), "openai/gpt-5.4")
}

fn chat() -> Lines {
    lines(vec![
        user("你好", None),
        said("你好！"),
        user("怎么样？", Some("今天天气")),
    ])
}

#[test]
fn plain_text_and_the_output_limit() {
    let plain = r#"{"model":"gpt-5.4","instructions":"You are a helpful assistant.","input":[{"role":"user","content":"你好"},{"role":"assistant","content":"你好！"},{"role":"user","content":"今天天气\n怎么样？"}],"store":false,"stream":true"#;
    let mut f = frame("You are a helpful assistant.", None);
    assert_eq!(wire(&f, &mut chat()), format!("{plain}}}"));
    f.max_output = Some(4096);
    assert_eq!(
        wire(&f, &mut chat()),
        format!(r#"{plain},"max_output_tokens":4096}}"#)
    );
    // 空的系统提示不写；工具在 `input` 后面。
    f.system = Some("");
    f.tools = Some(READ_TOOL);
    let body = wire(&f, &mut chat());
    assert!(
        body.starts_with(r#"{"model":"gpt-5.4","input":["#),
        "{body}"
    );
    assert!(
        body.contains(&format!(
            r#"}}]{TOOLS},"store":false,"stream":true,"max_output_tokens":4096}}"#
        )),
        "{body}"
    );
}

#[test]
fn the_tools_are_sent_when_there_are_any_or_the_history_calls_them() {
    let mut called = lines(vec![
        user("看看", None),
        assistant(&reply("", "", &[("call_1_1", "read", "{}")], ""), "m"),
        tool("call_1_1", "read", true, "ok"),
    ]);
    assert_eq!(
        wire(&frame("You are a helpful assistant.", None), &mut called),
        r#"{"model":"gpt-5.4","instructions":"You are a helpful assistant.","input":[{"role":"user","content":"看看"},{"type":"function_call","call_id":"call_1_1","name":"read","arguments":"{}"},{"type":"function_call_output","call_id":"call_1_1","output":"ok"}],"tools":[],"store":false,"stream":true}"#
    );
}

#[test]
fn calls_and_text_go_in_the_order_they_came_and_bad_arguments_are_empty() {
    let kept = r#"{"family":"openai-responses","items":[{"text":9},{"text":15},{"call":0},{"call":1},{"text":12}]}"#;
    let calls = [
        ("call_abc", "read", r#"{"path":"a.txt"}"#),
        ("call_1_2", "read", "not json"),
    ];
    let mut items = lines(vec![
        user("读两个文件", None),
        assistant(&reply("好的，我读一下。读完了。", "", &calls, kept), "m"),
        tool("call_abc", "read", true, "A"),
        tool("call_1_2", "read", false, ""),
    ]);
    assert_eq!(
        wire(
            &frame("You are a helpful assistant.", Some(READ_TOOL)),
            &mut items
        ),
        format!(
            "{}{TOOLS}{}",
            r#"{"model":"gpt-5.4","instructions":"You are a helpful assistant.","input":[{"role":"user","content":"读两个文件"},{"role":"assistant","content":"好的，我读一下。"},{"type":"function_call","call_id":"call_abc","name":"read","arguments":"{\"path\":\"a.txt\"}"},{"type":"function_call","call_id":"call_1_2","name":"read","arguments":"{}"},{"role":"assistant","content":"读完了。"},{"type":"function_call_output","call_id":"call_abc","output":"A"},{"type":"function_call_output","call_id":"call_1_2","output":"(no output)\n"}]"#,
            r#","store":false,"stream":true}"#
        )
    );
    // 没有 `kept` 的：正文在前，调用跟着。
    let mut plain = lines(vec![
        user("读", None),
        assistant(&reply("好的。", "想过了", &calls[..1], ""), "m"),
    ]);
    assert!(wire(&frame("s", None), &mut plain).contains(r#"{"role":"user","content":"读"},{"role":"assistant","content":"好的。"},{"type":"function_call","call_id":"call_abc","name":"read","arguments":"{\"path\":\"a.txt\"}"}],"tools":[]"#));
}

/// 旧测试 `reasoning` 那一份：两项加密的思考（一项字是空的）、一项断了没加密的，中间夹着正文、一次调用。
const REASONING: &str = r#"{"family":"openai-responses","items":[{"reasoning":12,"id":"rs_1","encrypted_content":"gAAArs_1"},{"text":15},{"call":0},{"reasoning":0,"id":"rs_2","encrypted_content":"gAAArs_2"},{"reasoning":12},{"text":9}]}"#;

fn thought(kept: &str, effort: Option<&str>) -> String {
    let mut f = frame("You are Miyu.", Some(READ_TOOL));
    f.effort = effort;
    let answer = reply(
        "我看一下。好的。",
        "先看目录断在这里",
        &[("call_2_1", "read", "{}")],
        kept,
    );
    wire(
        &f,
        &mut lines(vec![
            user("想一想", None),
            assistant(&answer, "m"),
            user("接着", None),
        ]),
    )
}

#[test]
fn encrypted_thinking_goes_back_and_the_rest_is_dropped() {
    assert_eq!(
        thought(REASONING, None),
        format!(
            "{}{TOOLS}{}",
            r#"{"model":"gpt-5.4","instructions":"You are Miyu.","input":[{"role":"user","content":"想一想"},{"type":"reasoning","id":"rs_1","summary":[{"type":"summary_text","text":"先看目录"}],"encrypted_content":"gAAArs_1"},{"role":"assistant","content":"我看一下。"},{"type":"function_call","call_id":"call_2_1","name":"read","arguments":"{}"},{"type":"reasoning","id":"rs_2","summary":[],"encrypted_content":"gAAArs_2"},{"role":"assistant","content":"好的。"},{"role":"user","content":"接着"}]"#,
            r#","store":false,"stream":true}"#
        )
    );
    // 别家的 `kept` 当没有：思考不写，正文接成一项、调用跟着。
    let foreign = thought(&REASONING.replace("openai-responses", "anthropic"), None);
    assert!(foreign.contains(r#"{"role":"user","content":"想一想"},{"role":"assistant","content":"我看一下。好的。"},{"type":"function_call","call_id":"call_2_1","name":"read","arguments":"{}"},{"role":"user","content":"接着"}"#), "{foreign}");
}

#[test]
fn a_decoded_reply_goes_back_as_it_came() {
    let (got, _) = read(super::stream, include_str!("streams/reasoning-summary.sse"));
    let Ok(answer) = got else { panic!("读得完") };
    let body = wire(
        &frame("s", Some(READ_TOOL)),
        &mut lines(vec![
            user("看看", None),
            assistant(&answer, "m"),
            tool("call_abc", "read", true, "a"),
        ]),
    );
    assert!(
        body.contains(r#"{"role":"user","content":"看看"},{"type":"reasoning","id":"rs_1","summary":[{"type":"summary_text","text":"**看目录**\n\n用户想看目录。\n\n**先读 src**"}],"encrypted_content":"gAAAAABencrypted1"},{"type":"function_call","call_id":"call_abc","name":"read","arguments":"{\"path\":\"src\"}"},{"type":"function_call_output","call_id":"call_abc","output":"a"}]"#),
        "{body}"
    );
}

#[test]
fn effort_is_written_at_the_end() {
    let tail = |effort| {
        let body = thought("", effort);
        body[body.find(r#""store":false"#).expect("有 store")..].to_owned()
    };
    assert_eq!(tail(None), r#""store":false,"stream":true}"#);
    assert_eq!(tail(Some("on")), tail(None));
    assert_eq!(
        tail(Some("high")),
        r#""store":false,"stream":true,"reasoning":{"effort":"high","summary":"auto"},"include":["reasoning.encrypted_content"]}"#
    );
    assert_eq!(
        tail(Some("off")),
        r#""store":false,"stream":true,"reasoning":{"effort":"none"}}"#
    );
}

/// 会思考的模型（`Frame::thinks`，施工 PH-1）没定强度、`on` 也要加密的思考：只加 `include`，不发 `reasoning`；定了档位、`off` 的
/// 和以前一样。
#[test]
fn a_thinking_model_without_an_effort_asks_only_for_the_encrypted_thinking() {
    let tail = |effort, thinks| {
        let mut f = frame("You are Miyu.", Some(READ_TOOL));
        f.effort = effort;
        f.thinks = thinks;
        let body = wire(&f, &mut chat());
        body[body.find(r#""store":false"#).expect("有 store")..].to_owned()
    };
    let only = r#""store":false,"stream":true,"include":["reasoning.encrypted_content"]}"#;
    assert_eq!(tail(None, true), only);
    assert_eq!(tail(Some("on"), true), only);
    assert_eq!(tail(Some("high"), true), tail(Some("high"), false));
    assert_eq!(tail(Some("off"), true), tail(Some("off"), false));
    assert_eq!(tail(None, false), r#""store":false,"stream":true}"#);
    // Anthropic 不认它。
    let mut f = frame("s", Some(READ_TOOL));
    let plain = encode(Driver::Anthropic, &f, &media(false), &mut chat());
    f.thinks = true;
    assert_eq!(
        encode(Driver::Anthropic, &f, &media(false), &mut chat()),
        plain
    );
}

#[test]
fn the_summary_and_the_instruction_join_the_words() {
    let mut items = Lines(vec![
        Owned {
            line: None,
            before: Some(r#""<summary>早先的事</summary>""#.as_bytes().to_vec()),
            after: None,
        },
        Owned {
            line: Some(user("hi", Some("<env/>\n"))),
            before: Some(br#""<summary/>""#.to_vec()),
            after: Some(br#""Summarize.""#.to_vec()),
        },
    ]);
    assert!(wire(&frame("s", None), &mut items).contains(
        r#""input":[{"role":"user","content":"<summary>早先的事</summary>"},{"role":"user","content":"<summary/>\n<env/>\nhi\nSummarize."}]"#
    ));
}

#[test]
fn images_are_data_urls_or_the_placeholder_joined_into_the_words() {
    let dir = blob_dir("responses-images");
    let blob = put_blob(&dir, PNG).expect("存得下");
    let png = Image {
        blob,
        media_type: "image/png".into(),
        width: 800,
        height: 600,
        ..Image::default()
    };
    let named = Image {
        name: Some("晚霞.png".into()),
        ..png.clone()
    };
    let record = with_images(user("看看这些", Some("")), &[png.clone(), named.clone()]);
    let encode_with = |sees: bool| {
        let media = Media {
            sees,
            blobs: &dir,
            counting: false,
            replay: crate::models::Replay::Echo,
        };
        encode(
            Driver::Responses,
            &frame("s", None),
            &media,
            &mut lines(vec![record.clone()]),
        )
    };
    let picture =
        r#"{"type":"input_image","image_url":"data:image/png;base64,iVBORw0KGgoAAAANSUhEUg=="}"#;
    let (open, close) = media::tags(&named).expect("带名字的有标签");
    let text = |t: &str| format!(r#"{{"type":"input_text","text":{}}}"#, quoted(t));
    let body = encode_with(true);
    assert!(
        body.contains(&format!(
            r#""content":[{},{picture},{},{picture},{}]}}]"#,
            text("看看这些"),
            text(&open),
            text(&close)
        )),
        "{body}"
    );
    // 占位那一句带着文件末尾的换行（同旧程序），后一句直接接上。
    let words = format!(
        "看看这些\n{}{}",
        media::omitted(&png),
        media::omitted(&named)
    );
    let body = encode_with(false);
    assert!(
        body.contains(&format!(r#""content":{}}}]"#, quoted(&words))),
        "{body}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn quoted(t: &str) -> String {
    let mut out = Vec::new();
    crate::drivers::anthropic::common::literal(&mut out, t).expect("写进 Vec");
    String::from_utf8(out).expect("UTF-8")
}
