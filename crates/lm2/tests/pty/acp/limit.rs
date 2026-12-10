//! 编辑器经 `session/prompt` 交来的图过上限（2026-12-08 帮手一百五十九，PX-1：大图不再缩）：最长边超过 2000 像素、超过 5 MB 的
//! 整句不发（回错，话里带原因码 `attachment_too_big`，Android 的应用照它认），模型一个请求都没收到；不超的发出去，请求里那张图的
//! 字节和交来的一模一样。握手的回答里带着这两个上限（`agentCapabilities._meta.litemiyu.picture`）。

use crate::support::base64::{self, Engine};
use serde_json::json;

use super::Editor;
use crate::cli::{Home, serve, stream};
use crate::replies::says;

/// 一张 `w`×`h` 的 PNG 的开头（量宽高只看它），后面垫 `pad` 个字节。
fn png(w: u32, h: u32, pad: usize) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    bytes.extend_from_slice(&w.to_be_bytes());
    bytes.extend_from_slice(&h.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    bytes.resize(bytes.len() + pad, 0);
    bytes
}

#[test]
fn a_picture_over_the_limit_is_refused_and_one_within_it_is_sent_byte_for_byte() {
    let server = serve(vec![stream(says(&["看到了"]))]);
    let home = Home::new(None);
    home.write_config(&format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\ninputs = [\"text\", \"image\"]\n\n[models]\nchat = \"fake/m1\"\n",
        server.base_url
    ));
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let encode = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
    for over in [png(4000, 3000, 0), png(10, 10, 5 * 1024 * 1024)] {
        let id = editor.request(
            "session/prompt",
            json!({"sessionId": session, "prompt": [
                {"type": "text", "text": "看看这张照片😀"},
                {"type": "image", "mimeType": "image/png", "data": encode(&over)}
            ]}),
        );
        let refused = editor.answer(id);
        let message = refused["error"]["message"].as_str().unwrap_or_default();
        assert!(message.ends_with("attachment_too_big"), "{refused}");
    }
    assert!(server.requests().is_empty(), "超了的整句不发");
    let edge = png(2000, 1125, 64);
    let id = editor.request(
        "session/prompt",
        json!({"sessionId": session, "prompt": [
            {"type": "text", "text": "这张呢😀"},
            {"type": "image", "mimeType": "image/png", "data": encode(&edge)}
        ]}),
    );
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let talks = server.talks();
    assert_eq!(talks.len(), 1);
    assert!(
        talks[0].contains(&format!("data:image/png;base64,{}", encode(&edge))),
        "请求里是原样的字节：{}",
        &talks[0][..talks[0].len().min(400)]
    );
    assert!(!talks[0].contains("看看这张照片"), "被拒的那两句没进上文");
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn the_handshake_tells_the_two_picture_limits() {
    let home = Home::new(None);
    let mut editor = Editor::start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    let hello = editor.answer(id);
    let caps = &hello["result"]["agentCapabilities"];
    assert_eq!(
        caps["_meta"]["litemiyu"]["picture"],
        json!({"maxBytes": 5_242_880, "maxSide": 2000}),
        "{hello}"
    );
    assert_eq!(
        caps["promptCapabilities"]["image"], true,
        "别的照旧：{hello}"
    );
    assert_eq!(caps["loadSession"], true, "{hello}");
    assert_eq!(editor.close(), Some(0));
}
