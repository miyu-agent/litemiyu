//! 看不了图的模型交给 `models.vision` 转述（帮手四十五，2026-11-27；照旧程序 `kernel/session/sight.rs`、`assemble/vision.rs`）：
//! 发主请求以前先发一次转述的请求（不带 system、工具，一条 user：指令、人最近说的那一句、这张图），转述记进日志，主请求里
//! 图换成 `<image-description>` 包着的转述；下一句不再转；看图的模型用不上的照占位那一句发。期望照发行版 2026.11.2 的请求写
//! （帮手四十五的对照脚本 `tui_scenes.py` 的 `t_clip_image_vision`，全屏贴图那一路和这里同一段代码）。

use serde_json::{Value, json};

use super::{Editor, prompt};
use crate::cli::{Home, serve, stream};
use crate::replies::says;

const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgYGBgAAAABQABh6FO1AAAAABJRU5ErkJggg==";

fn config(base_url: &str, vision: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\ninputs = [\"text\"]\n\n[providers.fake.models.\"eye\"]\ninputs = [\"text\", \"image\"]\n\n\
         [models]\nchat = \"fake/m1\"\n{vision}"
    )
}

fn picture(session: &str, text: &str) -> Value {
    json!({"sessionId": session, "prompt": [
        {"type": "text", "text": text},
        {"type": "image", "mimeType": "image/png", "data": PIXEL}
    ]})
}

#[test]
fn a_blind_model_gets_the_vision_model_s_description_once() {
    // 转述的请求不带工具：假服务器当它是旁路的，回一句「题」，所以转述就是「题」。
    let server = serve(vec![stream(says(&["主回答"])), stream(says(&["第二句"]))]);
    let home = Home::new(None);
    home.write_config(&config(&server.base_url, "vision = \"fake/eye\"\n"));
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", picture(&session, "what is this"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let id = editor.request("session/prompt", prompt(&session, "and then"));
    editor.answer(id);
    let bodies: Vec<Value> = server
        .requests()
        .iter()
        .filter_map(|b| serde_json::from_str(b).ok())
        .filter(|v: &Value| v["model"] == "m1" && v.get("tools").is_some() || v["model"] == "eye")
        .collect();
    let eye: Vec<&Value> = bodies.iter().filter(|v| v["model"] == "eye").collect();
    assert_eq!(eye.len(), 1, "只转述一次：{bodies:?}");
    assert!(
        eye[0].get("tools").is_none() && eye[0]["messages"].as_array().map(Vec::len) == Some(1)
    );
    let asked = &eye[0]["messages"][0];
    assert_eq!(asked["role"], "user");
    assert_eq!(
        asked["content"][0]["text"],
        "Describe what this image shows for someone who cannot see it. Copy all text in it exactly as written. Reply with the description only.\n\nThe user's latest message, so you know what matters most:\nwhat is this"
    );
    assert_eq!(asked["content"][1]["type"], "image_url");
    let mains: Vec<String> = bodies
        .iter()
        .filter(|v| v["model"] == "m1")
        .map(|v| v["messages"].to_string())
        .collect();
    assert_eq!(mains.len(), 2, "{mains:?}");
    for main in &mains {
        assert!(
            main.contains(
                r#"<image-description name=\"image-1.png\">\n题\n</image-description>\n"#
            ),
            "{main}"
        );
        assert!(!main.contains("cannot view images"), "{main}");
    }
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn without_a_usable_vision_model_the_image_stays_a_placeholder() {
    let server = serve(vec![stream(says(&["主回答"])), stream(says(&["题"]))]);
    let home = Home::new(None);
    home.write_config(&config(&server.base_url, "vision = \"nobody/eye\"\n"));
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", picture(&session, "what is this"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let talks = server.talks();
    assert_eq!(talks.len(), 1, "没有转述的请求：{talks:?}");
    assert!(
        talks[0].contains("but this model cannot view images."),
        "{}",
        talks[0]
    );
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn a_reopened_session_keeps_the_description_from_its_log() {
    // 头一个进程转述过的图记在日志里：重开以后接着说，不再转，照记下的转述发（同旧程序照 `image.described` 换）。
    let server = serve(vec![stream(says(&["主回答"])), stream(says(&["接着说"]))]);
    let home = Home::new(None);
    home.write_config(&config(&server.base_url, "vision = \"fake/eye\"\n"));
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", picture(&session, "what is this"));
    editor.answer(id);
    assert_eq!(editor.close(), Some(0));
    let mut editor = Editor::start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    editor.answer(id);
    let id = editor.request(
        "session/load",
        json!({"sessionId": session, "cwd": home.work.display().to_string(), "mcpServers": []}),
    );
    let loaded = editor.answer(id);
    assert!(loaded.get("error").is_none(), "{loaded}");
    let id = editor.request("session/prompt", prompt(&session, "and then"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    let eyes = server
        .requests()
        .iter()
        .filter(|b| b.contains(r#""model":"eye""#))
        .count();
    assert_eq!(eyes, 1, "重开以后不再转述");
    let talks = server.talks();
    let last = talks.last().expect("有请求");
    assert!(
        last.contains("and then") && last.contains("</image-description>"),
        "{last}"
    );
    assert_eq!(editor.close(), Some(0));
}
