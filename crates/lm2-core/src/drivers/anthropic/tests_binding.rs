//! 思考块回传哪几条（CT-7a1，`encode.rs` 的 `Replay`）：记的指纹和这一次的不一样、没记的、压缩以前产生的不回传，只从最前面
//! 连续去掉；重发时一个思考块都没带的那一条前面的全部去掉；兜底的一个都不回传。每一次都另数一遍字节核对长度（[`encode`]），
//! 打点照去掉以后的位置打。

use super::testing::{Lines, READ_TOOL, encode, lines, media, reply};
use crate::drivers::{Driver, Frame};
use crate::record::{Timing, assistant_timed, tool, user};

fn frame(system: &str) -> Frame<'_> {
    Frame {
        model: "claude-opus-5-5",
        system: Some(system),
        tools: Some(READ_TOOL),
        ..Frame::default()
    }
}

/// 一条带一块思考（签名 `sig`）和正文的回答，记着 `bound`、`seen`、`alone`。
fn thought(text: &str, sig: &str, bound: Option<String>, seen: u64, alone: bool) -> Vec<u8> {
    let kept = format!(
        r#"{{"family":"anthropic","blocks":[{{"reasoning":{},"signature":"{sig}"}},{{"text":{}}}]}}"#,
        "想😀".len(),
        text.len()
    );
    let timing = Timing {
        seen,
        bound,
        alone,
        ..Timing::default()
    };
    assistant_timed(&reply(text, "想😀", &[], &kept), "m", Some(&timing))
}

/// 三轮：每一轮你说一句、回答一条（`replies` 照先后）、最后你再说一句。
fn three(replies: [Vec<u8>; 3]) -> Lines {
    let [a, b, c] = replies;
    lines(vec![
        user("一", None),
        a,
        user("二\r\n", None),
        b,
        user("三", None),
        c,
        user("四😀", None),
    ])
}

/// 请求里回传了的签名，照先后（测试里的签名不带引号和反斜杠）。
fn signatures(body: &str) -> Vec<String> {
    body.split(r#""signature":""#)
        .skip(1)
        .map(|rest| rest[..rest.find('"').expect("签名有结尾")].to_owned())
        .collect()
}

fn wire(frame: &Frame<'_>, items: &mut Lines) -> String {
    encode(Driver::Anthropic, frame, &media(false), items)
}

#[test]
fn only_the_replies_bound_to_this_system_and_these_tools_send_their_thinking_back() {
    let f = frame("新的提示词😀");
    let now = Some(super::fingerprint(&f));
    let old = Some(super::fingerprint(&frame("旧的提示词")));
    // 以前的程序写的（没有指纹）、换提示词以前的、这一份的：只有最后一条回传。
    let body = wire(
        &f,
        &mut three([
            thought("甲", "sig-1", None, 1, false),
            thought("乙", "sig-2", old.clone(), 3, false),
            thought("丙", "sig-3", now.clone(), 5, false),
        ]),
    );
    assert_eq!(signatures(&body), ["sig-3"]);
    // 正文照旧都在；打点照旧是三处（system、上一次的末尾、这一次的末尾）。
    for text in ["甲", "乙", "丙"] {
        assert!(
            body.contains(&format!(r#"{{"type":"text","text":"{text}"}}"#)),
            "{body}"
        );
    }
    assert_eq!(body.matches("cache_control").count(), 3, "{body}");
    assert!(
        body.contains(r#"{"type":"text","text":"三","cache_control":{"type":"ephemeral"}}"#),
        "{body}"
    );
    // 都是这一份的：全部回传，同改以前。
    let body = wire(
        &f,
        &mut three([
            thought("甲", "sig-1", now.clone(), 1, false),
            thought("乙", "sig-2", now.clone(), 3, false),
            thought("丙", "sig-3", now.clone(), 5, false),
        ]),
    );
    assert_eq!(signatures(&body), ["sig-1", "sig-2", "sig-3"]);
    // 工具换了（工具说明的字变了）也算换了。
    let other = READ_TOOL.replace("Read a text file.", "Read a file😀.");
    let g = Frame {
        tools: Some(&other),
        ..frame("新的提示词😀")
    };
    let body = wire(
        &g,
        &mut three([
            thought("甲", "sig-1", now.clone(), 1, false),
            thought("乙", "sig-2", now.clone(), 3, false),
            thought("丙", "sig-3", Some(super::fingerprint(&g)), 5, false),
        ]),
    );
    assert_eq!(signatures(&body), ["sig-3"]);
}

#[test]
fn a_stale_reply_after_a_fresh_one_drops_everything_up_to_it() {
    let f = frame("提示词");
    let now = Some(super::fingerprint(&f));
    let old = Some(super::fingerprint(&frame("旧的")));
    // 过期的不是最前面连续的一段：从头去到最后一条过期的，后面的照旧回传，仍旧是最前面连续的一段。
    let body = wire(
        &f,
        &mut three([
            thought("甲", "sig-1", now.clone(), 1, false),
            thought("乙", "sig-2", old.clone(), 3, false),
            thought("丙", "sig-3", now.clone(), 5, false),
        ]),
    );
    assert_eq!(signatures(&body), ["sig-3"]);
    // 最后一条也过期：一个都不回传。
    let body = wire(
        &f,
        &mut three([
            thought("甲", "sig-1", now.clone(), 1, false),
            thought("乙", "sig-2", now.clone(), 3, false),
            thought("丙", "sig-3", old, 5, false),
        ]),
    );
    assert!(signatures(&body).is_empty(), "{body}");
}

#[test]
fn a_reply_made_without_any_thinking_drops_everything_before_it() {
    let f = frame("提示词");
    let now = Some(super::fingerprint(&f));
    let body = wire(
        &f,
        &mut three([
            thought("甲", "sig-1", now.clone(), 1, false),
            thought("乙", "sig-2", now.clone(), 3, true),
            thought("丙", "sig-3", now.clone(), 5, false),
        ]),
    );
    assert_eq!(signatures(&body), ["sig-2", "sig-3"]);
}

#[test]
fn replies_from_before_the_compaction_and_the_fallback_send_no_thinking() {
    let mut f = frame("提示词");
    let now = Some(super::fingerprint(&f));
    let all = || {
        three([
            thought("甲", "sig-1", now.clone(), 1, false),
            thought("乙", "sig-2", now.clone(), 3, false),
            thought("丙", "sig-3", now.clone(), 5, false),
        ])
    };
    // 压缩记在第 4 行：带上的日志不到 4 行的那两条是压缩以前产生的。
    f.stale_upto = Some(4);
    assert_eq!(signatures(&wire(&f, &mut all())), ["sig-3"]);
    f.stale_upto = None;
    f.drop_thinking = true;
    let body = wire(&f, &mut all());
    assert!(signatures(&body).is_empty(), "{body}");
}

#[test]
fn a_reply_left_with_nothing_is_not_sent_and_the_marks_follow() {
    // 只有思考块的回答（工具结果前面的那一条也一样）去掉以后一块都不剩：不发，前后你说的合成一条，打点照合好的位置打。
    let f = frame("提示词");
    let old = Some(super::fingerprint(&frame("旧的")));
    let only = |seen| {
        let kept = r#"{"family":"anthropic","blocks":[{"reasoning":3,"signature":"sig-0"}]}"#;
        let timing = Timing {
            seen,
            bound: old.clone(),
            ..Timing::default()
        };
        assistant_timed(&reply("", "想", &[], kept), "m", Some(&timing))
    };
    let mut items = lines(vec![
        user("一", None),
        only(1),
        user("二😀", None),
        assistant_timed(
            &reply("", "", &[("toolu_1", "read", r#"{"path":"a"}"#)], ""),
            "m",
            None,
        ),
        tool("toolu_1", "read", true, "A\r\n"),
    ]);
    let body = wire(&f, &mut items);
    assert!(
        body.contains(r#""messages":[{"role":"user","content":[{"type":"text","text":"一"},{"type":"text","text":"二😀","cache_control":{"type":"ephemeral"}}]},{"role":"assistant","content":[{"type":"tool_use""#),
        "{body}"
    );
    assert_eq!(body.matches("cache_control").count(), 3, "{body}");
}

#[test]
fn the_fingerprint_and_alone_are_read_back_from_the_log() {
    let timing = Timing {
        seen: 4,
        bound: Some("0123456789abcdef".into()),
        alone: true,
        ..Timing::default()
    };
    let line = assistant_timed(&reply("好😀", "", &[], ""), "m", Some(&timing));
    let back = crate::record::Record::parse(&line, false).expect("读得懂");
    assert_eq!(back.timing, Some(timing));
}
