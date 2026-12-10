//! 大段粘贴的字一个字节都不变（2026-12-01 帮手一百一十七把输入框洗字的 `clean` 改成一遍走完以后）：600 kB 一整段，带 `\r\n`、
//! 单独的 `\r`、制表符、控制字符、中文、表情，括号粘贴分两次到、断在一个字的中间。输入框里收成一块，发出去的是洗过的全文，
//! 输入历史文件里记块上的字和原文的开头一截（LM-14 的上限），翻回来还是那一块。

use crate::replies::says;
use crate::support::{DONE, Session, served};

/// 原来的洗法（改之前 `lm2-ui` 的 `input/editor.rs` 的 `clean`）：发出去的字以它为准。
fn cleaned(input: &str) -> String {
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

#[test]
fn a_600_kb_paste_split_inside_a_character_is_sent_byte_for_byte() {
    let mut body = String::new();
    let mut n = 0;
    while body.len() < 600 * 1024 {
        body.push_str(&format!("{n:06}\t中文的一段字 👍🏽 é\u{301}"));
        body.push_str(["\r\n", "\n", "\r"][n % 3]);
        if n % 97 == 0 {
            body.push_str("铃\x07退\x08删\x7f下一行\u{85}");
        }
        n += 1;
    }
    body.push_str("最后一行🙂");
    let want = cleaned(&body);
    let lines = want.split('\n').count();
    let server = served(vec![says(&["收到。"])]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("看看这一大段：");
    session.wait_for("❯ 看看这一大段：", "打的字");
    // 断在「中」字（三个字节）的第二个字节后面。
    let at = body.find('中').expect("有中文") + 2;
    let mut first = b"\x1b[200~".to_vec();
    first.extend_from_slice(&body.as_bytes()[..at]);
    session.press(&first);
    std::thread::sleep(std::time::Duration::from_millis(100));
    let mut rest = body.as_bytes()[at..].to_vec();
    rest.extend_from_slice(b"\x1b[201~");
    session.press(&rest);
    let label = format!("[已粘贴 {lines} 行]");
    session.wait_for(&format!("❯ 看看这一大段：{label}"), "收成一块");
    session.press_enter();
    session.wait_for(DONE, "发出去了");
    let sent: Vec<String> = server
        .requests()
        .into_iter()
        .filter(|r| r.method == "POST")
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .collect();
    assert_eq!(sent.len(), 1);
    let escaped = format!("看看这一大段：{}", want.replace('\n', r"\n"));
    assert!(
        sent[0].contains(&escaped),
        "发出去的不是洗过的全文（请求 {} 字节）",
        sent[0].len()
    );
    // 输入历史文件：块上的字照输入框里的样子，原文只记开头一截（LM-14：每块最多 64 kB）。
    let history = std::fs::read_to_string(session.state().join("history.jsonl")).expect("记了");
    assert!(
        history.contains(&format!(r#""text":"看看这一大段：{label}""#)),
        "{}",
        &history[..history.len().min(300)]
    );
    assert!(
        history.len() > 64 * 1024 && history.len() < 160 * 1024,
        "历史文件 {} 字节",
        history.len()
    );
    // 翻回来还是那一块（内存里的输入历史留着整份）。
    session.press(b"\x1b[A");
    session.wait_for(&format!("❯ 看看这一大段：{label}"), "翻回来还是一块");
}
