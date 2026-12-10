//! 估用量的数法（旧程序内核 `estimate.rs`）：数字，不数结构；图照 2000；工具面照规范的 JSON。

use std::io::Write;

use super::{Content, IMAGE_BYTES, face, literal, private, tokens};
use crate::drivers::Driver;

fn words(json: &str) -> u64 {
    let mut c = Content::new();
    // 分成几段写：跨着写的也接得上。
    for chunk in json.as_bytes().chunks(3) {
        c.write_all(chunk).unwrap();
    }
    c.bytes
}

#[test]
fn only_the_words_are_counted_not_the_keys_or_ids() {
    assert_eq!(words(r#"{"role":"user","content":"ab中"}"#), 5);
    assert_eq!(
        words(r#"{"role":"tool","tool_call_id":"call_1","content":"hi\n"}"#),
        3
    );
    // 思考的字不在编好的这一条里数（2026-11-28 帮手六十四）：它照记录的原文数（[`private`]），不管这一家回传时写进哪一格、
    // 回不回传。
    let reply = r#"{"role":"assistant","content":null,"reasoning_content":"想","tool_calls":[{"id":"call_1","type":"function","function":{"name":"shell","arguments":"{\"command\":\"ls\"}"}}]}"#;
    assert_eq!(words(reply), 5 + 16);
}

#[test]
fn escapes_count_as_the_bytes_they_stand_for() {
    // `"`、换行各一个字节，é 两个，😀（一对代理项）四个。
    assert_eq!(words(r#"{"content":"a\"b\né😀"}"#), 1 + 1 + 1 + 1 + 2 + 4);
    assert_eq!(literal(br#""a\\b""#), 3);
}

#[test]
fn a_picture_is_a_flat_two_thousand() {
    let user = r#"{"role":"user","content":[{"type":"text","text":"看图"},{"type":"image_url","image_url":{"url":"data:image/png;base64,AAAA"}}]}"#;
    assert_eq!(words(user), 6 + IMAGE_BYTES);
    assert_eq!(tokens(6 + IMAGE_BYTES), 2 + 2000);
}

#[test]
fn the_tool_face_is_counted_without_the_chat_wrapper() {
    let inner = [
        r#"{"name":"read","description":"Read.","parameters":{"type":"object"}}"#,
        r#"{"name":"write","description":"W","parameters":{}}"#,
    ];
    let wire = format!(
        "[{}]",
        inner
            .iter()
            .map(|f| format!(r#"{{"type":"function","function":{f}}}"#))
            .collect::<Vec<_>>()
            .join(",")
    );
    let canonical = format!("[{}]", inner.join(","));
    assert_eq!(face(&wire), tokens(canonical.len() as u64));
    assert_eq!(face("[]"), 0);
}

/// 旧程序内核数进去的思考和私有数据（`estimate.rs` 的 `blocks_of`）：思考的字照记录的原文；Anthropic 的签名、加密的思考，
/// Responses 加密的思考照旧程序记成私有数据的样子；是哪一家的照 `kept` 的 `family`，不照现在连着的接口。思考里有中文、表情。
#[test]
fn reasoning_and_its_private_data_are_counted_like_the_old_kernel() {
    let thought = r#""想一想 😀""#;
    let thought_bytes = "想一想 😀".len() as u64;
    let anthropic = format!(
        r#"{{"k":"assistant","text":"好","reasoning":{thought},"calls":[{{"id":"toolu_1","name":"shell","args":"{{}}"}}],"kept":{{"family":"anthropic","blocks":[{{"reasoning":14,"signature":"c2ln+/="}},{{"redacted":"ZGF0YQ=="}},{{"text":3}},{{"call":0}}]}}}}"#
    );
    let expected = thought_bytes
        + (r#"{"id":"toolu_1"}"#.len()
            + r#"{"signature":"c2ln+/="}"#.len()
            + r#"{"redacted":"ZGF0YQ=="}"#.len()) as u64;
    for driver in [Driver::Chat, Driver::Anthropic, Driver::Responses] {
        assert_eq!(
            private(anthropic.as_bytes(), driver),
            expected,
            "{driver:?}"
        );
    }
    // 两项思考，只有头一项有加密的内容；调用的编号照 Responses 记成 `call_id`。
    let responses = format!(
        r#"{{"k":"assistant","reasoning":{thought},"calls":[{{"id":"call_9","name":"shell","args":"{{}}"}}],"kept":{{"family":"openai-responses","items":[{{"reasoning":7,"id":"rs_1","encrypted_content":"gAAA=="}},{{"reasoning":7}},{{"call":0}}]}}}}"#
    );
    let expected = thought_bytes
        + (r#"{"call_id":"call_9"}"#.len() + r#"{"id":"rs_1","encrypted_content":"gAAA=="}"#.len())
            as u64;
    assert_eq!(private(responses.as_bytes(), Driver::Chat), expected);
    // OpenAI Chat：没有 `kept` 的照现在连着的接口；有思考的另记思考从哪一格来。
    let chat = format!(
        r#"{{"k":"assistant","reasoning":{thought},"calls":[{{"id":"call_1","name":"shell","args":"{{}}"}}]}}"#
    );
    let expected = thought_bytes
        + (r#"{"id":"call_1"}"#.len() + r#"{"field":"reasoning_content"}"#.len()) as u64;
    assert_eq!(private(chat.as_bytes(), Driver::Chat), expected);
    // 同一条照 Anthropic 连着的：没有来路那一格，编号的样子一样。
    assert_eq!(
        private(chat.as_bytes(), Driver::Anthropic),
        thought_bytes + r#"{"id":"call_1"}"#.len() as u64
    );
    // 没有思考、没有调用的什么都不另算。
    assert_eq!(
        private(r#"{"k":"assistant","text":"好"}"#.as_bytes(), Driver::Chat),
        0
    );
}

/// 带 `phase` 的正文（施工 PH-1，同 Miyu ME-2 的 `a_text_s_private_data_is_counted`）：照正文块的私有数据 `{"phase":"…"}` 算进去；
/// 不带的什么都不另算。
#[test]
fn a_text_s_phase_is_counted() {
    let phased = r#"{"k":"assistant","text":"我看一下。","kept":{"family":"openai-responses","items":[{"text":15,"phase":"commentary"}]}}"#;
    assert_eq!(
        private(phased.as_bytes(), Driver::Responses),
        r#"{"phase":"commentary"}"#.len() as u64
    );
    let plain = r#"{"k":"assistant","text":"我看一下。","kept":{"family":"openai-responses","items":[{"text":15}]}}"#;
    assert_eq!(private(plain.as_bytes(), Driver::Responses), 0);
}

/// 没有转义的字走快的那一路：和一个字节一个字节地数一样多（中文、表情都照 UTF-8 字节）。
#[test]
fn a_literal_without_escapes_counts_the_same_on_the_fast_path() {
    for text in [r#""""#, r#""a""#, r#""想一想 😀""#, r#""末尾是表情😀""#] {
        let mut c = Content::text();
        c.write_all(text.as_bytes()).unwrap();
        assert_eq!(literal(text.as_bytes()), c.bytes, "{text}");
    }
    assert_eq!(literal(r#""a\n想""#.as_bytes()), 1 + 1 + 3);
}
