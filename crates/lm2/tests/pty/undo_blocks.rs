//! `/undo` 放回输入框的那句话里的块（RI-2，2026-12-17 项目主人报「/undo 后文件占位符会变成纯字符」）：图片块、文件块、长粘贴块
//! 各一种，发出去、`/undo`，放回输入框以后再回车，发出去的和头一次一样（图还是图、文件还是那个路径、粘贴还是原文），块上的字
//! 不当成字发出去。内容带中文、表情结尾。
//!
//! 剪贴板是假的（`attach.rs` 的 [`Clipboard`]），供应商是本机的假服务器，数据都在临时目录，不连外网。

use crate::attach::{Clipboard, config, png, posted};
use crate::support::{DONE, Session, served};

/// 粘进去的十二行（超过十行收成一块），最后一行表情结尾。
fn block() -> String {
    let mut text = String::new();
    for n in 1..=12 {
        text.push_str(&format!("第{n}行粘贴的字 line{n}"));
        text.push_str(if n == 12 { "🙂" } else { "\n" });
    }
    text
}

fn bracketed(text: &str) -> Vec<u8> {
    let mut paste = b"\x1b[200~".to_vec();
    paste.extend_from_slice(text.as_bytes());
    paste.extend_from_slice(b"\x1b[201~");
    paste
}

/// 说一句带着一块的话（`put` 放进那一块，`label` 是块上的字），答完以后 `/undo`、回车再发；交回头一次、第二次的请求体。
fn undo_and_resend(clipboard: &Clipboard, put: &dyn Fn(&Session), label: &str) -> (String, String) {
    let server = served(vec![crate::replies::says(&["你好", "！"]); 2]);
    let session = Session::launch_with(
        Some(&config("openai-chat", &server.base_url, true)),
        &[],
        &[],
        &clipboard.options(),
    );
    session.wait_for("❯", "输入框");
    session.type_text("看看这个：");
    session.wait_for("看看这个：", "打的字");
    put(&session);
    session.wait_for(label, "收成一块");
    session.type_text(" 结尾😀");
    session.wait_for("结尾😀", "打的字");
    session.press_enter();
    session.wait_done("你好！", "第一轮答完");
    session.type_text("/undo");
    session.wait_for("❯ /undo", "打进去了");
    session.press_enter();
    session.wait_for("↶ 已撤回", "撤了");
    session.wait_until("那一句放回输入框", |s| {
        s.screen()
            .lines()
            .any(|l| l.contains("❯ 看看这个：") && l.contains(label))
    });
    session.press_enter();
    session.wait_until("再发的答完", |s| {
        posted(&server).len() == 2 && s.screen().contains(DONE)
    });
    let sent = posted(&server);
    (sent[0].clone(), sent[1].clone())
}

/// 请求体最后一截（照字的边界切）。
fn tail(body: &str) -> &str {
    let mut at = body.len().saturating_sub(1500);
    while !body.is_char_boundary(at) {
        at += 1;
    }
    &body[at..]
}

/// 第二次请求里这几样在不在和头一次一样。
fn same(kind: &str, first: &str, second: &str, probes: &[&str]) {
    for probe in probes {
        assert_eq!(
            first.contains(probe),
            second.contains(probe),
            "{kind}：「{probe}」头一次 {}、再发 {}\n头一次：{}\n再发：{}",
            first.contains(probe),
            second.contains(probe),
            tail(first),
            tail(second)
        );
    }
}

#[test]
fn undo_puts_a_pasted_block_back_as_a_block() {
    let label = "[已粘贴 12 行]";
    let clipboard = Clipboard::holding("undo-paste", "image/png\n", &png(16));
    let (first, second) = undo_and_resend(&clipboard, &|s| s.press(&bracketed(&block())), label);
    assert!(first.contains(r"第7行粘贴的字 line7\n第8行"), "{first}");
    same(
        "粘贴块",
        &first,
        &second,
        &[r"第7行粘贴的字 line7\n第8行", label, "结尾😀"],
    );
}

#[test]
fn undo_puts_a_picture_back_as_a_picture() {
    let clipboard = Clipboard::holding("undo-image", "image/png\n", &png(16));
    let (first, second) = undo_and_resend(&clipboard, &|s| s.press(&[0x16]), "[图片 1]");
    assert!(first.contains("image_url"), "{first}");
    same(
        "图片块",
        &first,
        &second,
        &["image_url", "[图片 1]", "结尾😀"],
    );
}

#[test]
fn undo_puts_a_file_back_as_a_file() {
    // 剪贴板里是工作目录里一个文件的路径：`Ctrl+V` 收成文件块（`app/paste.rs` 的 `paste_files`，同 `pointer.rs`）。
    let clipboard = Clipboard::holding("undo-file", "text/plain\n", b"");
    let path = std::cell::RefCell::new(String::new());
    let put = |s: &Session| {
        let file = s.work().join("笔记🙂.txt");
        std::fs::write(&file, "文件里的字\n").expect("写得进");
        *path.borrow_mut() = file.to_string_lossy().into_owned();
        clipboard.hold("text/plain\n", path.borrow().as_bytes());
        s.press(&[0x16]);
    };
    let (first, second) = undo_and_resend(&clipboard, &put, "[笔记🙂.txt]");
    let path = path.into_inner();
    assert!(first.contains(&path), "{first}");
    same(
        "文件块",
        &first,
        &second,
        &[&path, "[笔记🙂.txt]", "结尾😀"],
    );
}
