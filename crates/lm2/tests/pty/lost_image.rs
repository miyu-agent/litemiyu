//! 日志里的图的 blob 没有了（被删了）时接着说（FL-7）：全屏界面、`ask` 两个入口（ACP 的在 `acp/lost.rs`）。看得了图的模型照常
//! 发，那张图换成「文件已经不在」的那一句，这一句照常答完；原来请求不发、当场报「找不到请求要用的附件数据」，以后每一句都一样。
//! 界面上那一句照旧画着 `[图片 1]`（界面不读 blob）。

use crate::attach::{Clipboard, config, png, posted};
use crate::cli::{Home, Input, serve, stream};
use crate::replies::says;
use crate::support::{Session, served};

/// 文件已经不在的那一句的结尾（`resources/core/drivers/image-missing*.txt`）。
const GONE: &str = "but its file is no longer available.";

/// 删掉 `data` 下面 `blobs` 里的每一个文件，交回删了几个。
fn lose_blobs(data: &std::path::Path) -> usize {
    let mut stack = vec![data.join("blobs")];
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

#[test]
fn the_full_screen_keeps_talking_after_a_pasted_picture_is_lost() {
    // 贴一张图答完以后 blob 没了：同一个界面里接着说（记着的长度是图还在时数的），再退出、`-c` 重开接着说。
    let shot = png(16);
    let clipboard = Clipboard::holding("lost", "image/png\n", &shot);
    let server = served(vec![crate::replies::says(&["你好", "！"]); 3]);
    let options = clipboard.options();
    let session = Session::launch_with(
        Some(&config("openai-chat", &server.base_url, true)),
        &[],
        &[],
        &options,
    );
    session.wait_for("❯", "输入框");
    session.type_text("看看这张图 ");
    session.wait_for("看看这张图", "打的字");
    session.press(&[0x16]);
    session.wait_for("[图片 1]", "收成一块");
    session.press_enter();
    session.wait_until("回答了", |s| s.screen().matches("你好！").count() == 1);
    let data = crate::support::paths::Paths::under(session.data()).data;
    assert_eq!(lose_blobs(&data), 1, "存了一张");
    session.type_text("第二句，结尾是表情🙂");
    session.wait_for("第二句", "打的字");
    session.press_enter();
    session.wait_until("第二句答了", |s| {
        s.screen().matches("你好！").count() == 2
    });
    let screen = session.screen();
    assert!(!screen.contains("找不到请求要用的附件数据"), "{screen}");
    assert!(
        screen.contains("看看这张图 [图片 1]"),
        "那一句照旧画着：\n{screen}"
    );
    session.type_text("/exit");
    session.wait_for("/exit", "打了命令");
    session.press_enter();
    assert!(session.wait_exit(), "退出码 0");
    let again = session.another_with(&["-c"], &options);
    again.wait_for("看看这张图 [图片 1]", "补发了那一句");
    again.type_text("第三句");
    again.wait_for("第三句", "打的字");
    again.press_enter();
    again.wait_until("第三句答了", |s| {
        s.screen().matches("你好！").count() == 3
    });
    let sent = posted(&server);
    assert_eq!(sent.len(), 3, "{sent:?}");
    for body in &sent[1..] {
        assert!(
            body.contains(GONE),
            "那张图换成文件已经不在的那一句：{body}"
        );
        assert!(!body.contains("image_url"), "{body}");
    }
    assert!(sent[2].contains("第三句"), "{}", sent[2]);
}

#[test]
fn ask_continues_an_old_session_whose_picture_is_lost() {
    // 旧会话里附过一张图（带名字），blob 没有了；`ask -c` 用看得了图的模型接着说。
    let server = serve(vec![
        stream(says(&["第一句的回答"])),
        stream(says(&["接着说。"])),
        stream(says(&["标题"])),
        stream(says(&["标题"])),
    ]);
    let home = Home::new(None);
    home.write_config(&config("openai-chat", &server.base_url, true));
    let out = home.run(&["ask", "第一句"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let session = home.sessions().first().cloned().expect("有会话");
    let log = home
        .data
        .join("data")
        .join("sessions")
        .join(&session)
        .join("log.jsonl");
    let mut text = std::fs::read_to_string(&log).expect("读得了日志");
    let lost = "ab".repeat(32);
    text.push_str(&format!(
        "{{\"k\":\"user\",\"text\":\"看看这张图\",\"images\":[{{\"blob\":\"{lost}\",\"type\":\"image/png\",\"name\":\"截图.png\",\"width\":3,\"height\":2}}]}}\n\
         {{\"k\":\"assistant\",\"text\":\"是一张图。\",\"model\":\"fake/m1\"}}\n{{\"k\":\"end\",\"reason\":\"completed\"}}\n"
    ));
    std::fs::write(&log, text).expect("写得进");
    let out = home.run(&["ask", "-c", "第二句，结尾是中文"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(out.stdout, "接着说。\n", "{out:?}");
    let talks = server.talks();
    let last = talks.last().expect("有请求");
    assert!(
        last.contains(
            "An image was attached here (截图.png), but its file is no longer available."
        ),
        "{last}"
    );
    assert!(last.contains("第二句，结尾是中文"), "{last}");
}
