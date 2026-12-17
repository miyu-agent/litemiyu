//! Anthropic 的请求字节：照旧程序的测试（`lm-kernel/tests/drivers/anthropic*.rs`）和它的样本
//! （`docs/designs/samples/drivers/anthropic/`）逐字节比。每一次都另拿只数字节的写一遍核对长度（[`encode`]）。

use super::testing::{
    Lines, Owned, PNG, READ_TOOL, blob_dir, bound_to, encode, lines, media, reply, with_images,
};
use crate::drivers::media::{self, Image, put_blob};
use crate::drivers::{Driver, Frame, Media};
use crate::record::{assistant, tool, user};

const HEAD: &str = r#"{"model":"claude-opus-5","max_tokens":8192,"system":[{"type":"text","text":"You are a helpful assistant.","cache_control":{"type":"ephemeral"}}]"#;
const MIYU: &str = r#"{"model":"claude-opus-5","max_tokens":8192,"system":[{"type":"text","text":"You are Miyu.","cache_control":{"type":"ephemeral"}}]"#;
const TOOLS: &str = r#","tools":[{"name":"read","description":"Read a text file.","input_schema":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}}]"#;

fn frame<'a>(system: &'a str, tools: Option<&'a str>) -> Frame<'a> {
    Frame {
        model: "claude-opus-5",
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
    encode(Driver::Anthropic, frame, &media(false), items)
}

fn said(text: &str) -> Vec<u8> {
    assistant(&reply(text, "", &[], ""), "anthropic/claude-opus-5")
}

fn chat() -> Lines {
    lines(vec![
        user("你好", None),
        said("你好！"),
        user("今天天气怎么样？", None),
    ])
}

#[test]
fn plain_text_and_the_fallback_limit() {
    let mut f = frame("You are a helpful assistant.", None);
    f.max_output = Some(4096);
    assert_eq!(
        wire(&f, &mut chat()),
        r#"{"model":"claude-opus-5","max_tokens":4096,"system":[{"type":"text","text":"You are a helpful assistant.","cache_control":{"type":"ephemeral"}}],"messages":[{"role":"user","content":[{"type":"text","text":"你好","cache_control":{"type":"ephemeral"}}]},{"role":"assistant","content":[{"type":"text","text":"你好！"}]},{"role":"user","content":[{"type":"text","text":"今天天气怎么样？","cache_control":{"type":"ephemeral"}}]}],"stream":true}"#
    );
    f.max_output = None;
    assert!(wire(&f, &mut chat()).starts_with(HEAD));
    // 空的系统提示不写。
    f.system = Some("");
    assert!(
        wire(&f, &mut chat())
            .starts_with(r#"{"model":"claude-opus-5","max_tokens":8192,"messages":"#)
    );
}

#[test]
fn the_tools_are_sent_when_there_are_any_or_the_history_calls_them() {
    let with = wire(
        &frame("You are a helpful assistant.", Some(READ_TOOL)),
        &mut chat(),
    );
    assert!(
        with.starts_with(&format!("{HEAD}{TOOLS},\"messages\":")),
        "{with}"
    );
    let mut called = lines(vec![
        user("看看", None),
        assistant(&reply("", "", &[("call_1_1", "read", "{}")], ""), "m"),
        tool("call_1_1", "read", true, "ok"),
    ]);
    assert_eq!(
        wire(&frame("You are a helpful assistant.", None), &mut called),
        format!(
            "{HEAD}{}",
            r#","tools":[],"messages":[{"role":"user","content":[{"type":"text","text":"看看","cache_control":{"type":"ephemeral"}}]},{"role":"assistant","content":[{"type":"tool_use","id":"call_1_1","name":"read","input":{}}]},{"role":"user","content":[{"type":"tool_result","tool_use_id":"call_1_1","content":[{"type":"text","text":"ok"}],"cache_control":{"type":"ephemeral"}}]}],"stream":true}"#
        )
    );
}

#[test]
fn tool_calls_keep_their_arguments_and_results_say_errors_and_no_output() {
    let calls = [
        ("toolu_01A", "read", r#"{"path":"a.txt"}"#),
        ("call_1_2", "read", r#"{"path":"b.txt"}"#),
        ("call_1_3", "read", "not json"),
        ("call_1_4", "read", "[1,2]"),
    ];
    let mut items = lines(vec![
        user("读两个文件", None),
        assistant(&reply("好的。", "", &calls, ""), "m"),
        tool("toolu_01A", "read", true, "A"),
        tool("call_1_2", "read", false, "no such file"),
        tool("call_1_3", "read", true, ""),
        tool("call_1_4", "read", true, ""),
    ]);
    assert_eq!(
        wire(
            &frame("You are a helpful assistant.", Some(READ_TOOL)),
            &mut items
        ),
        format!(
            "{HEAD}{TOOLS}{}",
            r#","messages":[{"role":"user","content":[{"type":"text","text":"读两个文件","cache_control":{"type":"ephemeral"}}]},{"role":"assistant","content":[{"type":"text","text":"好的。"},{"type":"tool_use","id":"toolu_01A","name":"read","input":{"path":"a.txt"}},{"type":"tool_use","id":"call_1_2","name":"read","input":{"path":"b.txt"}},{"type":"tool_use","id":"call_1_3","name":"read","input":{}},{"type":"tool_use","id":"call_1_4","name":"read","input":{}}]},{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_01A","content":[{"type":"text","text":"A"}]},{"type":"tool_result","tool_use_id":"call_1_2","content":[{"type":"text","text":"no such file"}],"is_error":true},{"type":"tool_result","tool_use_id":"call_1_3","content":[{"type":"text","text":"(no output)\n"}]},{"type":"tool_result","tool_use_id":"call_1_4","content":[{"type":"text","text":"(no output)\n"}],"cache_control":{"type":"ephemeral"}}]}],"stream":true}"#
        )
    );
    // 参数的原文一个字节不差地嵌进去；前后的空白不算。
    let args = r#"{ "path" : "a.txt",  "n":1.50 }"#;
    for (given, want) in [(args, args), (" {\"a\":1}\n", r#"{"a":1}"#)] {
        let mut items = lines(vec![
            user("读", None),
            assistant(&reply("", "", &[("call_1_1", "read", given)], ""), "m"),
            tool("call_1_1", "read", true, "A"),
        ]);
        let body = wire(&frame("s", Some(READ_TOOL)), &mut items);
        assert!(body.contains(&format!(r#""input":{want}}}"#)), "{body}");
    }
}

#[test]
fn neighbours_with_the_same_role_are_merged_and_empty_messages_are_left_out() {
    let mut items = lines(vec![
        user("读一下", None),
        assistant(
            &reply(
                "",
                "",
                &[("call_1_1", "read", "{}"), ("call_1_2", "read", "{}")],
                "",
            ),
            "m",
        ),
        tool("call_1_1", "read", true, "A"),
        tool("call_1_2", "read", true, "B"),
        user("还有，", None),
        said(""),
        user("快一点", Some("")),
    ]);
    assert_eq!(
        wire(
            &frame("You are a helpful assistant.", Some(READ_TOOL)),
            &mut items
        ),
        format!(
            "{HEAD}{TOOLS}{}",
            r#","messages":[{"role":"user","content":[{"type":"text","text":"读一下","cache_control":{"type":"ephemeral"}}]},{"role":"assistant","content":[{"type":"tool_use","id":"call_1_1","name":"read","input":{}},{"type":"tool_use","id":"call_1_2","name":"read","input":{}}]},{"role":"user","content":[{"type":"tool_result","tool_use_id":"call_1_1","content":[{"type":"text","text":"A"}]},{"type":"tool_result","tool_use_id":"call_1_2","content":[{"type":"text","text":"B"}]},{"type":"text","text":"还有，"},{"type":"text","text":"快一点","cache_control":{"type":"ephemeral"}}]}],"stream":true}"#
        )
    );
}

/// 旧测试 `thinking` 那一份：两块带签名的思考（一块字是空的）、一块加密的、一块断了没签名的，然后正文。
const THINKING: &str = r#"{"family":"anthropic","blocks":[{"reasoning":12,"signature":"sig-A"},{"reasoning":0,"signature":"sig-B"},{"redacted":"ENCRYPTED"},{"reasoning":12},{"text":9}]}"#;

/// 回答记着「You are Miyu.」、没有工具那一份的指纹（CT-7a1：同这几条测试发的，思考块照旧回传）。
fn thought(reply: &crate::openai::Reply) -> Lines {
    lines(vec![
        user("想一想", None),
        bound_to(assistant(reply, "m"), &frame("You are Miyu.", None)),
        user("接着", None),
    ])
}

#[test]
fn thinking_goes_back_with_its_signature_and_the_rest_is_dropped() {
    let mut items = thought(&reply("好的。", "先看目录断在这里", &[], THINKING));
    assert_eq!(
        wire(&frame("You are Miyu.", None), &mut items),
        format!(
            "{MIYU}{}",
            r#","messages":[{"role":"user","content":[{"type":"text","text":"想一想","cache_control":{"type":"ephemeral"}}]},{"role":"assistant","content":[{"type":"thinking","thinking":"先看目录","signature":"sig-A"},{"type":"thinking","thinking":"","signature":"sig-B"},{"type":"redacted_thinking","data":"ENCRYPTED"},{"type":"text","text":"好的。"}]},{"role":"user","content":[{"type":"text","text":"接着","cache_control":{"type":"ephemeral"}}]}],"stream":true}"#
        )
    );
    // 别家的 `kept`、长度对不上的 `kept` 当没有：思考不写。
    for kept in [
        THINKING.replace(r#""anthropic""#, r#""openai-responses""#),
        THINKING.replace(r#"{"reasoning":12},"#, r#"{"reasoning":13},"#),
    ] {
        let body = wire(
            &frame("You are Miyu.", None),
            &mut thought(&reply("好的。", "先看目录断在这里", &[], &kept)),
        );
        assert!(
            body.contains(r#"{"role":"assistant","content":[{"type":"text","text":"好的。"}]}"#),
            "{body}"
        );
    }
    // 回答一块都没剩：不发，前后两条 user 合成一条。
    let body = wire(
        &frame("You are Miyu.", None),
        &mut thought(&reply("", "断在这里", &[], "")),
    );
    assert_eq!(
        body,
        format!(
            "{MIYU}{}",
            r#","messages":[{"role":"user","content":[{"type":"text","text":"想一想"},{"type":"text","text":"接着","cache_control":{"type":"ephemeral"}}]}],"stream":true}"#
        )
    );
}

#[test]
fn a_decoded_reply_goes_back_as_it_came() {
    let (got, _) = super::testing::read(
        super::stream,
        include_str!("streams/thinking-signature.sse"),
    );
    let Ok(answer) = got else { panic!("读得完") };
    let mut items = lines(vec![
        user("看看目录", None),
        bound_to(
            assistant(&answer, "m"),
            &frame("You are Miyu.", Some(READ_TOOL)),
        ),
        tool("toolu_01ABC", "read", true, "a\nb"),
    ]);
    let body = wire(&frame("You are Miyu.", Some(READ_TOOL)), &mut items);
    assert!(
        body.contains(r#"{"role":"assistant","content":[{"type":"thinking","thinking":"用户想看目录。","signature":"EqQBCgIYAhIM1gbcDa9GJwZA2b3hGgxBdjrkzLoky3dl1pkiMOYds"},{"type":"text","text":"我先看一下目录。"},{"type":"tool_use","id":"toolu_01ABC","name":"read","input":{"path":"src"}}]},{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_01ABC","content":[{"type":"text","text":"a\nb"}],"cache_control":{"type":"ephemeral"}}]}]"#),
        "{body}"
    );
}

#[test]
fn effort_is_written_at_the_end() {
    let mut f = frame("You are Miyu.", None);
    let tail = |f: &Frame<'_>| {
        let body = wire(f, &mut thought(&reply("好的。", "", &[], "")));
        body[body.find(r#""stream":true"#).expect("有 stream")..].to_owned()
    };
    assert_eq!(tail(&f), r#""stream":true}"#);
    f.effort = Some("high");
    assert_eq!(
        tail(&f),
        r#""stream":true,"thinking":{"type":"adaptive","display":"summarized"},"output_config":{"effort":"high"}}"#
    );
    f.effort = Some("off");
    assert_eq!(tail(&f), r#""stream":true,"thinking":{"type":"disabled"}}"#);
    f.effort = Some("on");
    assert_eq!(
        tail(&f),
        r#""stream":true,"thinking":{"type":"adaptive","display":"summarized"}}"#
    );
}

/// 回答记着 `bound` 的指纹（CT-7a1：同发的那一份，思考块照旧回传）。
fn tool_loop(bound: &Frame<'_>) -> Lines {
    lines(vec![
        user("示范：读文件", None),
        said("示范：好的"),
        user("读 a.txt", Some("<fact>now</fact>\n")),
        bound_to(
            assistant(
                &reply(
                    "",
                    "先读",
                    &[("toolu_1", "read", r#"{"path":"a.txt"}"#)],
                    r#"{"family":"anthropic","blocks":[{"reasoning":6,"signature":"sig-1"},{"call":0}]}"#,
                ),
                "m",
            ),
            bound,
        ),
        tool("toolu_1", "read", true, "A"),
    ])
}

#[test]
fn without_a_system_prompt_the_first_mark_goes_on_the_last_tool() {
    let mut f = frame("", Some(READ_TOOL));
    f.system = None;
    let messages = r#""messages":[{"role":"user","content":[{"type":"text","text":"示范：读文件"}]},{"role":"assistant","content":[{"type":"text","text":"示范：好的"}]},{"role":"user","content":[{"type":"text","text":"<fact>now</fact>\n"},{"type":"text","text":"读 a.txt","cache_control":{"type":"ephemeral"}}]},{"role":"assistant","content":[{"type":"thinking","thinking":"先读","signature":"sig-1"},{"type":"tool_use","id":"toolu_1","name":"read","input":{"path":"a.txt"}}]},{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_1","content":[{"type":"text","text":"A"}],"cache_control":{"type":"ephemeral"}}]}],"stream":true}"#;
    assert_eq!(
        wire(&f, &mut tool_loop(&f)),
        format!(
            "{}{messages}",
            r#"{"model":"claude-opus-5","max_tokens":8192,"tools":[{"name":"read","description":"Read a text file.","input_schema":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]},"cache_control":{"type":"ephemeral"}}],"#
        )
    );
    // 工具也没有：只剩消息里的两处。
    f.tools = None;
    let body = wire(&f, &mut tool_loop(&f));
    assert!(body.ends_with(messages), "{body}");
    assert_eq!(body.matches("cache_control").count(), 2);
}

#[test]
fn a_thinking_block_is_never_marked_the_mark_walks_back() {
    let last = |kept: &str, text: &str| {
        let mut items = lines(vec![
            user("问", None),
            bound_to(
                assistant(&reply(text, "想", &[], kept), "m"),
                &frame("s", None),
            ),
        ]);
        wire(&frame("s", None), &mut items)
    };
    let body = last(
        r#"{"family":"anthropic","blocks":[{"text":6},{"reasoning":3,"signature":"sig-0"}]}"#,
        "好的",
    );
    assert!(
        body.contains(r#"{"role":"assistant","content":[{"type":"text","text":"好的","cache_control":{"type":"ephemeral"}},{"type":"thinking","thinking":"想","signature":"sig-0"}]}"#),
        "{body}"
    );
    // 整条都没有能打的：这一处不打（上一次请求的末尾那一处还在）。
    let body = last(
        r#"{"family":"anthropic","blocks":[{"reasoning":3,"signature":"sig-0"}]}"#,
        "",
    );
    assert!(
        body.contains(r#"{"type":"thinking","thinking":"想","signature":"sig-0"}]}"#),
        "{body}"
    );
    assert_eq!(body.matches("cache_control").count(), 2);
}

#[test]
fn the_summary_and_the_instruction_are_blocks_of_their_own() {
    let mut items = Lines(vec![
        Owned {
            line: None,
            before: Some(r#""<summary>早先的事</summary>""#.as_bytes().to_vec()),
            after: None,
        },
        Owned {
            line: Some(said("嗯")),
            ..Owned::default()
        },
        Owned {
            line: Some(user("hi", Some("<env/>\n"))),
            before: Some(br#""<summary/>""#.to_vec()),
            after: Some(br#""Summarize.""#.to_vec()),
        },
    ]);
    let body = wire(&frame("s", None), &mut items);
    assert!(
        body.contains(r#""messages":[{"role":"user","content":[{"type":"text","text":"<summary>早先的事</summary>","cache_control":{"type":"ephemeral"}}]},{"role":"assistant","content":[{"type":"text","text":"嗯"}]},{"role":"user","content":[{"type":"text","text":"<summary/>"},{"type":"text","text":"<env/>\n"},{"type":"text","text":"hi"},{"type":"text","text":"Summarize.","cache_control":{"type":"ephemeral"}}]}]"#),
        "{body}"
    );
}

#[test]
fn images_are_sent_as_base64_or_replaced_by_the_placeholder() {
    let dir = blob_dir("anthropic-images");
    let blob = put_blob(&dir, PNG).expect("存得下");
    let png = Image {
        blob: blob.clone(),
        media_type: "image/png".into(),
        width: 800,
        height: 600,
        ..Image::default()
    };
    let bmp = Image {
        media_type: "image/bmp".into(),
        ..png.clone()
    };
    let named = Image {
        name: Some("晚霞.png".into()),
        ..png.clone()
    };
    let record = with_images(
        user("看看这些", None),
        &[png.clone(), bmp.clone(), named.clone()],
    );
    let encode_with = |sees: bool| {
        let media = Media {
            sees,
            blobs: &dir,
            counting: false,
            replay: crate::models::Replay::Echo,
        };
        encode(
            Driver::Anthropic,
            &frame("s", None),
            &media,
            &mut lines(vec![record.clone()]),
        )
    };
    let picture = r#"{"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw0KGgoAAAANSUhEUg=="}}"#;
    let (open, close) = media::tags(&named).expect("带名字的有标签");
    let text = |t: &str| format!(r#"{{"type":"text","text":{}}}"#, quoted(t));
    let last = |t: &str| {
        format!(
            r#"{{"type":"text","text":{},"cache_control":{{"type":"ephemeral"}}}}"#,
            quoted(t)
        )
    };
    assert!(encode_with(true).contains(&format!(
        r#""content":[{},{picture},{},{},{picture},{}]}}]"#,
        text("看看这些"),
        text(&media::omitted(&bmp)),
        text(&open),
        last(&close)
    )));
    assert!(encode_with(false).contains(&format!(
        r#""content":[{},{},{},{}]}}]"#,
        text("看看这些"),
        text(&media::omitted(&png)),
        text(&media::omitted(&bmp)),
        last(&media::omitted(&named))
    )));
    let _ = std::fs::remove_dir_all(&dir);
}

fn quoted(t: &str) -> String {
    let mut out = Vec::new();
    super::common::literal(&mut out, t).expect("写进 Vec");
    String::from_utf8(out).expect("UTF-8")
}
