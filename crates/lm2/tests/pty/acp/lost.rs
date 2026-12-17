//! 日志里的图的 blob 没有了（被删了、断电留下半截）时接着说（FL-7）：看得了图的模型照常发，那张图换成「文件已经不在」的那一句，
//! 这一句照常答完；原来请求不发、这一句当场报「找不到请求要用的附件数据」，以后每一句都一样。看不了图、配了转述模型的，不再
//! 拿丢了的图去转述，同样换成那一句。

use serde_json::{Value, json};

use super::{Editor, prompt};
use crate::cli::{Home, serve, stream};
use crate::replies::says;

const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgYGBgAAAABQABh6FO1AAAAABJRU5ErkJggg==";

/// 文件已经不在的那一句的结尾（`resources/core/drivers/image-missing*.txt`）。
const GONE: &str = "but its file is no longer available.";

/// `m1` 收不收图；`vision` 是 `[models]` 里另加的一行。
fn config(base_url: &str, sees: bool, vision: &str) -> String {
    let inputs = if sees {
        r#"["text", "image"]"#
    } else {
        r#"["text"]"#
    };
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\ninputs = {inputs}\n\n[providers.fake.models.\"eye\"]\ninputs = [\"text\", \"image\"]\n\n\
         [models]\nchat = \"fake/m1\"\n{vision}"
    )
}

fn picture(session: &str, text: &str) -> Value {
    json!({"sessionId": session, "prompt": [
        {"type": "text", "text": text},
        {"type": "image", "mimeType": "image/png", "data": PIXEL}
    ]})
}

/// 删掉数据目录里的每一个 blob，交回删了几个。
fn lose_blobs(home: &Home) -> usize {
    let mut stack = vec![home.data.join("data").join("blobs")];
    let mut lost = 0;
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                std::fs::remove_file(&path).expect("删得了");
                lost += 1;
            }
        }
    }
    lost
}

/// 说一句，等它收尾；出错的回答当场报出来。
fn said(editor: &mut Editor, session: &str, text: &str) {
    let id = editor.request("session/prompt", prompt(session, text));
    let done = editor.answer(id);
    assert_eq!(
        done["result"]["stopReason"], "end_turn",
        "这一句照常答完：{done}"
    );
}

#[test]
fn a_lost_picture_in_an_old_session_goes_to_a_seeing_model_as_a_note() {
    // 旧会话：看不了图的模型时附的图（占位那一句），之后图的 blob 没了；换成看得了图的模型重开，接着说两句（同一个连接上第二句
    // 照记着的长度编）。
    let server = serve(vec![
        stream(says(&["主回答"])),
        stream(says(&["接着说。"])),
        stream(says(&["再接着。"])),
    ]);
    let home = Home::new(None);
    home.write_config(&config(&server.base_url, false, ""));
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", picture(&session, "看看这个🙂"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    assert_eq!(editor.close(), Some(0));
    assert_eq!(lose_blobs(&home), 1, "存了一张");
    home.write_config(&config(&server.base_url, true, ""));
    let mut editor = Editor::start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    editor.answer(id);
    let id = editor.request(
        "session/load",
        json!({"sessionId": session, "cwd": home.work.display().to_string(), "mcpServers": []}),
    );
    let loaded = editor.answer(id);
    assert!(loaded.get("error").is_none(), "{loaded}");
    said(&mut editor, &session, "接着说，结尾是中文。");
    said(&mut editor, &session, "再来一句");
    let talks = server.talks();
    assert_eq!(talks.len(), 3, "{talks:?}");
    for main in &talks[1..] {
        assert!(
            main.contains(GONE),
            "那张图换成文件已经不在的那一句：{main}"
        );
        assert!(!main.contains("image_url"), "{main}");
        assert!(!main.contains("cannot view images"), "{main}");
    }
    assert!(talks[2].contains("再来一句"), "{}", talks[2]);
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn a_lost_picture_is_not_sent_to_the_vision_model_and_goes_as_a_note() {
    // 看不了图、配了转述模型：附图的那一句以前 blob 就没了（转述以前删掉：先附在看不了图、没配转述的会话里）。
    let server = serve(vec![stream(says(&["主回答"])), stream(says(&["接着说。"]))]);
    let home = Home::new(None);
    home.write_config(&config(&server.base_url, false, ""));
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", picture(&session, "看看这个"));
    editor.answer(id);
    assert_eq!(editor.close(), Some(0));
    assert_eq!(lose_blobs(&home), 1);
    home.write_config(&config(&server.base_url, false, "vision = \"fake/eye\"\n"));
    let mut editor = Editor::start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    editor.answer(id);
    let id = editor.request(
        "session/load",
        json!({"sessionId": session, "cwd": home.work.display().to_string(), "mcpServers": []}),
    );
    editor.answer(id);
    said(&mut editor, &session, "接着说");
    let eyes = server
        .requests()
        .iter()
        .filter(|b| b.contains(r#""model":"eye""#))
        .count();
    assert_eq!(eyes, 0, "丢了的图不拿去转述");
    let talks = server.talks();
    let last = talks.last().expect("有请求");
    assert!(last.contains(GONE), "{last}");
    assert!(!last.contains("cannot view images"), "{last}");
    assert_eq!(editor.close(), Some(0));
}
