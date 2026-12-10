//! 粘贴、打进来的字怎么洗（`editor.rs` 的 `clean`，2026-12-01 帮手一百一十七）：一遍走完、不逐字分配，洗出来的字和原来的写法
//! 一个字节都不差，容量不比内容多出一截；大段粘贴发出去以后，输入框、输入历史、没发出去时放回的那一份共用一块。

use super::paste::{folding, submit};
use crate::input::editor::clean;

/// 原来的写法（改之前 `editor.rs` 的 `clean`）：洗出来的字以它为准。
fn reference(input: &str) -> String {
    input
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter_map(|c| match c {
            '\t' => Some("    ".to_string()),
            '\n' => Some("\n".to_string()),
            c if c.is_control() => None,
            c => Some(c.to_string()),
        })
        .collect()
}

/// 一段 600 kB 上下的粘贴：每一行带中文、表情、制表符，行尾轮着是 `\r\n`、`\n`、单独的 `\r`，夹着几样控制字符，结尾是表情。
fn big() -> String {
    let mut out = String::new();
    let mut n = 0;
    while out.len() < 600 * 1024 {
        out.push_str(&format!("{n:06}\tcargo build 中文的一段字 👍🏽 é\u{301}"));
        out.push_str(["\r\n", "\n", "\r"][n % 3]);
        if n % 97 == 0 {
            out.push_str("\x1b[31m红\x1b[0m\x07\x08\x7f\u{85}\u{9b}\u{200b}");
        }
        n += 1;
    }
    out.push_str("最后一行🙂");
    out
}

#[test]
fn cleaning_gives_the_same_bytes_as_before() {
    // 每一个 0～0xFF 的字（C0、DEL、C1 控制字符都在里面），单独的和两两挨着的。
    let singles: Vec<char> = (0u32..=0x100).filter_map(char::from_u32).collect();
    for &a in &singles {
        let one = a.to_string();
        assert_eq!(clean(&one), reference(&one), "{:?}", one);
        for &b in &singles {
            let two: String = [a, b].iter().collect();
            assert_eq!(clean(&two), reference(&two), "{:?}", two);
        }
    }
    for text in [
        "",
        "甲\r\n乙",
        "甲\r乙\r\n丙",
        "\r\r\n\n\r",
        "\n\r\n\r",
        "a\tb\t\t中",
        "\x1b[1;31m错\x1b[0m了\x00\x07",
        "末尾单独的回车\r",
        "末尾是表情👨‍👩‍👧",
        "\u{85}NEL\u{9b}CSI\u{9f}",
        "\u{feff}零宽\u{200d}连接\u{2028}行分隔",
        "中文的一段字。🙂",
    ] {
        assert_eq!(clean(text), reference(text), "{text:?}");
    }
    let big = big();
    assert_eq!(clean(&big), reference(&big), "600 kB 一整段");
}

#[test]
fn cleaned_text_holds_no_spare_room() {
    // 原来一个字一个 `String` 拼起来，600 kB 的结果容量翻倍到 1 MB，记进输入历史以后一直留着。
    let big = big();
    let cleaned = clean(&big);
    assert!(
        cleaned.capacity() <= cleaned.len() + 64,
        "长 {}，容量 {}",
        cleaned.len(),
        cleaned.capacity()
    );
    for short in ["a", "中", "👍🏽", "\t", "\r\n"] {
        let cleaned = clean(short);
        assert!(
            cleaned.capacity() <= 16,
            "{short:?}：{}",
            cleaned.capacity()
        );
    }
}

#[test]
fn a_big_paste_is_kept_once() {
    // 粘 600 kB、发出去：输入框里那一块的原文、记进输入历史的、翻回来的、没发出去时放回输入框的那一份是同一块，不各拷一份
    // （正文里那一块见 `app/paste_tests.rs`）。
    let big = big();
    let mut i = folding();
    i.editor.insert("看看这一大段：");
    i.paste(&big);
    let pasted = i.editor.draft().blocks[0].text.as_ptr();
    let draft = submit(&mut i);
    assert_eq!(draft.blocks[0].text.as_ptr(), pasted, "拿走的就是那一块");
    let kept = draft.clone();
    assert_eq!(kept.blocks[0].text.as_ptr(), pasted, "放回用的那一份共用");
    i.remember(draft);
    i.key(crate::term::event::KeyEvent::new(
        crate::term::event::KeyCode::Up,
        crate::term::event::KeyModifiers::NONE,
    ));
    assert_eq!(
        i.draft().blocks[0].text.as_ptr(),
        pasted,
        "输入历史里的、翻回来的共用"
    );
    assert_eq!(
        i.draft().expand(),
        format!("看看这一大段：{}", reference(&big)),
        "发出去的全文不变"
    );
}

#[test]
fn the_sent_text_is_built_without_spare_room() {
    // 发出去的全文（`Draft::expand`）原来照输入框里的长短起头、边接边翻倍。
    let big = big();
    let mut i = folding();
    i.editor.insert("看看：");
    i.paste(&big);
    i.editor.insert("，再看看：");
    i.paste(&big);
    let full = submit(&mut i).expand();
    let want = format!("看看：{0}，再看看：{0}", reference(&big));
    assert_eq!(full, want);
    assert!(
        full.capacity() == full.len(),
        "长 {}，容量 {}",
        full.len(),
        full.capacity()
    );
}
