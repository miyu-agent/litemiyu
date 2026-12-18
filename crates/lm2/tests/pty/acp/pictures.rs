//! 载入旧会话时重放你发过的图（2026-12-03 帮手二十八）：你说的话里附的图一张一条 `user_message_chunk`，跟在那一句的字后面；
//! 只有图、没有字的那一句也照样报。原来图不报，只有图的那一句整句不报，它后面的步骤、回答在编辑器看来接在上一句你说的话下面。
//! 图报成 `resource_link`（指向核心存在会话 `attachments/` 下的那一份，带名字、媒体类型、大小），不带 base64 的内容；文件被挪
//! 走了的照样报，只是不带大小。

use serde_json::{Value, json};

use super::Editor;
use crate::cli::{Home, serve, stream};
use crate::replies::says;

/// 1×1 的 PNG、GIF。
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgYGBgAAAABQABh6FO1AAAAABJRU5ErkJggg==";
const GIF: &str = "R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";

fn text(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

fn image(mime: &str, data: &str) -> Value {
    json!({"type": "image", "mimeType": mime, "data": data})
}

/// `file://` 地址照 URI 的规矩还原成路径（`%XX` 换回字节）。
fn path_of(uri: &str) -> std::path::PathBuf {
    let raw = uri.strip_prefix("file://").expect("是 file:// 地址");
    let mut bytes = Vec::new();
    let mut rest = raw.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        if b == b'%' {
            let hex = std::str::from_utf8(&tail[..2]).expect("两位十六进制");
            bytes.push(u8::from_str_radix(hex, 16).expect("十六进制"));
            rest = &tail[2..];
        } else {
            assert!(
                b.is_ascii_alphanumeric() || b"-._~/".contains(&b),
                "没转义的 {}：{uri}",
                char::from(b)
            );
            bytes.push(b);
            rest = tail;
        }
    }
    std::path::PathBuf::from(String::from_utf8(bytes).expect("路径是 UTF-8"))
}

/// 重放出来的你说的话和回答，照先后写成一行行好比的字：字照原样，图写名字、媒体类型、大小（不带的写「-」）；另交回图的路径。
fn talk(updates: &[Value]) -> (Vec<String>, Vec<std::path::PathBuf>) {
    let mut paths = Vec::new();
    let lines = updates
        .iter()
        .filter_map(|update| {
            let content = &update["content"];
            let who = match update["sessionUpdate"].as_str()? {
                "user_message_chunk" => "你",
                "agent_message_chunk" => "答",
                _ => return None,
            };
            Some(match content["type"].as_str() {
                Some("text") => format!("{who}：{}", content["text"].as_str().unwrap_or("?")),
                Some("resource_link") => {
                    paths.push(path_of(content["uri"].as_str().unwrap_or("?")));
                    let size = content["size"]
                        .as_u64()
                        .map_or("-".into(), |n| n.to_string());
                    format!(
                        "{who}：图 {} {} {size}",
                        content["name"].as_str().unwrap_or("?"),
                        content["mimeType"].as_str().unwrap_or("?")
                    )
                }
                _ => format!("{who}：{content}"),
            })
        })
        .collect();
    (lines, paths)
}

/// 载入 `session`，交回重放出来的更新。
fn load(home: &Home, session: &str) -> Vec<Value> {
    let mut editor = Editor::start(home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    editor.answer(id);
    let id = editor.request(
        "session/load",
        json!({"sessionId": session, "cwd": home.work.display().to_string(), "mcpServers": []}),
    );
    let loaded = editor.answer(id);
    assert!(loaded.get("error").is_none(), "{loaded}");
    let updates = editor.updates();
    assert_eq!(editor.close(), Some(0));
    updates
}

#[test]
fn loading_a_session_replays_the_pictures_you_sent() {
    let server = serve(vec![
        stream(says(&["一"])),
        stream(says(&["二"])),
        stream(says(&["三"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let mut first = Editor::start(&home);
    let session = first.session(&home);
    let said = [
        vec![text("只有字")],
        vec![
            text("字和两张图"),
            image("image/png", PNG),
            image("image/gif", GIF),
        ],
        vec![image("image/png", PNG)],
    ];
    for prompt in said {
        let id = first.request(
            "session/prompt",
            json!({"sessionId": session, "prompt": prompt}),
        );
        let done = first.answer(id);
        assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    }
    assert_eq!(first.close(), Some(0));

    let png = lm2_core::attach::from_base64(PNG).expect("是 base64");
    let gif = lm2_core::attach::from_base64(GIF).expect("是 base64");
    let updates = load(&home, &session);
    let (lines, paths) = talk(&updates);
    let (p, g) = (png.len(), gif.len());
    assert_eq!(
        lines,
        [
            "你：只有字".to_owned(),
            "答：一".to_owned(),
            "你：字和两张图".to_owned(),
            format!("你：图 image-1.png image/png {p}"),
            format!("你：图 image-2.gif image/gif {g}"),
            "答：二".to_owned(),
            format!("你：图 image-1.png image/png {p}"),
            "答：三".to_owned(),
        ],
        "{updates:?}"
    );
    // 地址指着会话目录里存的那一份，内容就是发出去的图。
    assert_eq!(std::fs::read(&paths[0]).expect("读得到"), png);
    assert_eq!(std::fs::read(&paths[1]).expect("读得到"), gif);
    let attachments = paths[0].parent().expect("在附件目录里");
    assert!(
        attachments.ends_with(format!("{session}/attachments")),
        "{attachments:?}"
    );

    // 会话目录被动过、附件不在了：照样报，只是不带大小；后面的回答不接错。
    std::fs::remove_dir_all(attachments).expect("删得了");
    let (lines, _) = talk(&load(&home, &session));
    assert_eq!(
        lines[2..],
        [
            "你：字和两张图",
            "你：图 image-1.png image/png -",
            "你：图 image-2.gif image/gif -",
            "答：二",
            "你：图 image-1.png image/png -",
            "答：三",
        ]
    );
}
