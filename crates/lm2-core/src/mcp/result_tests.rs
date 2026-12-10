//! 结果换成交给模型的字：照旧程序 `mcp/result/tests.rs` 的断言。旧的交回几块字，这里交回照旧驱动的拼法接好的一段（几块之间
//! 一个换行），所以断言照接好的那一段写；图片照「不同处」写一行（见 `result.rs` 的说明）。

use super::*;

fn called(content: &str) -> J {
    J::parse(format!(r#"{{"content":{content}}}"#).as_bytes()).unwrap()
}

#[test]
fn text_is_kept_and_an_error_stays_an_error() {
    let mut result = called(r#"[{"type":"text","text":"one"},{"type":"text","text":"two"}]"#);
    result.set("isError", J::Bool(true));
    let done = done(&result);
    assert!(!done.ok);
    assert_eq!(done.output, "one\ntwo");
}

#[test]
fn pictures_and_sounds_are_named_by_their_size() {
    let done = done(&called(
        r#"[{"type":"text","text":"a picture"},{"type":"image","data":"aGk=","mimeType":"image/png"},
            {"type":"audio","data":"aGVsbG8=","mimeType":"audio/wav"}]"#,
    ));
    assert_eq!(
        done.output,
        "a picture\n[image/png, 2 bytes, not shown]\n[audio/wav, 5 bytes, not shown]"
    );
}

#[test]
fn links_resources_and_unknown_content_become_lines() {
    let done = done(&called(
        r#"[{"type":"resource_link","uri":"file:///notes.txt","name":"notes"},
            {"type":"resource_link","uri":"https://example.invalid/"},
            {"type":"resource","resource":{"uri":"file:///a.txt","mimeType":"text/plain","text":"inside"}},
            {"type":"resource","resource":{"uri":"file:///a.bin","blob":"AAAA"}},
            {"type":"resource","resource":{"uri":"file:///empty"}},
            {"type":"hologram","depth":3}]"#,
    ));
    assert_eq!(
        done.output,
        [
            "[notes](file:///notes.txt)",
            "https://example.invalid/",
            "inside",
            "[application/octet-stream, 3 bytes, not shown]",
            "file:///empty",
            r#"{"depth":3,"type":"hologram"}"#,
        ]
        .join("\n")
    );
}

#[test]
fn structured_content_stands_in_only_when_there_is_no_text() {
    let mut structured = called("[]");
    structured.set("structuredContent", J::parse(br#"{"answer":42}"#).unwrap());
    assert_eq!(done(&structured).output, r#"{"answer":42}"#);
    let mut both = called(r#"[{"type":"text","text":"42"}]"#);
    both.set("structuredContent", J::parse(br#"{"answer":42}"#).unwrap());
    assert_eq!(done(&both).output, "42");
    let empty = done(&called("[]"));
    assert_eq!(
        empty.output, "(no output)\n",
        "一个字都没有的照旧驱动写 (no output)"
    );
    assert!(empty.ok);
    assert!(done(&J::obj()).ok, "没有 content 的当空的，不算出错");
}

#[test]
fn long_text_is_cut_at_the_limit() {
    let text = |t: String| format!(r#"{{"type":"text","text":"{t}"}}"#);
    let one = done(&called(&format!("[{}]", text("x".repeat(LIMIT + 5)))));
    let (kept, said) = one.output.rsplit_once('\n').unwrap();
    assert_eq!(kept.chars().count(), LIMIT);
    assert_eq!(said, "[5 more characters were cut]");
    let many = done(&called(&format!(
        "[{},{},{}]",
        text("a".repeat(60_000)),
        text("字".repeat(60_000)),
        text("c".repeat(10))
    )));
    let parts: Vec<&str> = many.output.split('\n').collect();
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[1], "字".repeat(40_000));
    assert_eq!(parts[2], "[20010 more characters were cut]");
    let exact = done(&called(&format!("[{}]", text("y".repeat(LIMIT)))));
    assert!(!exact.output.contains('\n'), "正好在线上的不截");
}

#[test]
fn failures_say_what_happened() {
    let gone = failed("mcp__probe__die", 600_000, Failed::Closed);
    assert_eq!(
        gone.output,
        "The tool \"mcp__probe__die\" is not available right now.\n"
    );
    assert_eq!(
        gone.said.as_ref().map(|s| s.key),
        Some("core/tool-results/unavailable")
    );
    let slow = failed("mcp__a__b", 1_500, Failed::TimedOut);
    assert!(slow.output.contains("within 2 seconds"), "{}", slow.output);
    let said = failed(
        "mcp__a__b",
        1_000,
        Failed::Rpc {
            code: -32602,
            message: "Unknown tool: b".into(),
            data: None,
        },
    );
    assert_eq!(said.output, "Unknown tool: b");
    assert!(
        failed("mcp__a__b", 1_000, Failed::InputRequired)
            .output
            .contains("internal error")
    );
    assert!(!failed("mcp__a__b", 1_000, Failed::Stopped).ok);
}

/// 服务回的错太长的同正常结果一样截（清单戊 2）：截在字上、末尾写截掉了多少；不长的照原话 📝。
#[test]
fn a_long_rpc_error_is_cut_like_a_result() {
    let long = format!("开头🙂{}结尾", "错".repeat(LIMIT + 5));
    let said = failed(
        "mcp__a__b",
        1_000,
        Failed::Rpc {
            code: -32603,
            message: long,
            data: None,
        },
    );
    let (kept, note) = said.output.split_once('\n').expect("截了");
    assert_eq!(kept.chars().count(), LIMIT);
    assert!(kept.starts_with("开头🙂错"));
    assert_eq!(note, "[10 more characters were cut]");
    let short = failed(
        "mcp__a__b",
        1_000,
        Failed::Rpc {
            code: -32603,
            message: "坏了 💥".into(),
            data: None,
        },
    );
    assert_eq!(short.output, "坏了 💥");
}

/// 2026-12-08 帮手一百五十九（PX-1）：MCP 交回的图不再缩。最长边超过 2000、超过 5 MB 的不交给模型，照不是图的写一行（同以前超了
/// 上限的）；不超的原样交，字节一个不变。
#[test]
fn a_picture_over_the_limit_is_not_shown_and_one_within_it_is_kept_byte_for_byte() {
    use base64::Engine;
    let png = |w: u32, h: u32, pad: usize| {
        let mut b = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&h.to_be_bytes());
        b.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        b.resize(b.len() + pad, 0);
        b
    };
    let item = |bytes: &[u8]| {
        format!(
            r#"{{"type":"image","data":"{}","mimeType":"image/png"}}"#,
            base64::engine::general_purpose::STANDARD.encode(bytes)
        )
    };
    // 真的 3840×2160 PNG：改前会被缩成 2000×1125 交出去，现在不交。
    let wide = crate::drivers::tests_fitted::gray_png(3840, 2160);
    let heavy = png(10, 10, 5 * 1024 * 1024);
    let edge = png(2000, 2000, 7);
    let done = done(&called(&format!(
        "[{},{},{}]",
        item(&wide),
        item(&heavy),
        item(&edge)
    )));
    assert_eq!(
        done.output,
        format!(
            "[image/png, {} bytes, not shown]\n[image/png, {} bytes, not shown]",
            wide.len(),
            heavy.len()
        )
    );
    assert_eq!(done.images().len(), 1);
    assert_eq!(done.images()[0].bytes, edge, "不超的原样交");
    assert_eq!(
        (done.images()[0].width, done.images()[0].height),
        (2000, 2000)
    );
}
