//! SH-5（2026-12-04 项目主人让和 Miyu 终端互通）：设置里思考照展开时，shell 里展开的思考和预览一样左边一条暗色竖线，上下不再
//! 各垫一行空行（全屏界面靠底色区分，shell 里不铺底色）；链接的标题标成可点（OSC 8），后面照旧跟 ` <地址>`。

use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use lm2_testkit::{Piece, Reply};

use super::{nothing, say, terminal};
use crate::cli::{Home, config, serve, stream};
use crate::replies::says;

/// 思考的三段：中文、表情放在开头、结尾。
const THOUGHT: [&str; 3] = ["😀先想一想要什么", "第二段思考", "最后一段结尾是中文😀"];

/// 一段思考（`reasoning_content`）的事件。
fn thinking(text: &str) -> String {
    let event = serde_json::json!({
        "choices": [{ "index": 0, "delta": { "reasoning_content": text }, "finish_reason": null }]
    });
    format!("data: {event}\n\n")
}

/// 照终端收到的字节画出来的样子：每一行，和光标停在第几行（活动区画完停在它的最后一行）。
fn screen(raw: &str) -> (Vec<String>, usize) {
    let mut terminal = vt100::Parser::new(200, 120, 0);
    terminal.process(raw.as_bytes());
    let lines = terminal
        .screen()
        .contents()
        .lines()
        .map(|line| line.trim_end().to_string())
        .collect();
    (lines, usize::from(terminal.screen().cursor_position().0))
}

#[test]
fn an_expanded_thought_in_the_shell_has_a_rail_and_no_padding() {
    let gate = Arc::new(Barrier::new(2));
    // 停在思考完、正文还没来的时候（`cli::serve` 不认闸，用伪终端测试那一份服务器）。
    let server = crate::support::served_replies(vec![Reply::stream(vec![
        Piece::Bytes(thinking(&THOUGHT.join("\n\n")).into_bytes()),
        Piece::Gate(Arc::clone(&gate)),
        Piece::Bytes(says(&["说完了😀"]).into_bytes()),
    ])]);
    let home = Home::new(Some(&server.base_url));
    home.write_config(&format!(
        "{}\n[tui]\ntimeline_expand_thought = true\n",
        config(&server.base_url)
    ));
    let mut seen = Vec::new();
    let mut cursor = 0;
    let said = say(
        &home,
        &home.work,
        ("想一想😀", &terminal("rails"), None),
        &[],
        |_, shown| {
            let deadline = Instant::now() + Duration::from_secs(30);
            while !screen(&shown()).0.iter().any(|l| l.contains(THOUGHT[2])) {
                assert!(Instant::now() < deadline, "30 秒内没画出思考：{}", shown());
                std::thread::sleep(Duration::from_millis(20));
            }
            (seen, cursor) = screen(&shown());
            gate.wait();
        },
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let first = seen
        .iter()
        .position(|l| l.contains(THOUGHT[0]))
        .expect("画着思考");
    let last = seen
        .iter()
        .position(|l| l.contains(THOUGHT[2]))
        .expect("画着思考");
    for line in &seen[first..=last] {
        assert!(
            line.starts_with("  │"),
            "思考的每一行左边是竖线：{line:?}\n{seen:#?}"
        );
    }
    assert!(
        seen[first - 1].contains("思考"),
        "思考的标题下面直接是内容，没有空行：{seen:#?}"
    );
    // 活动区最下面是答话时的输入行，前面空一行（`shellhook/run/frame.rs` 的 `below`），光标停在输入行：思考的最后一行下面
    // 只有那一个空行，没有为铺底色垫的空行。
    assert_eq!(cursor, last + 2, "思考下面没有垫的空行：{seen:#?}");
    assert!(seen.get(last + 1).is_none_or(String::is_empty), "{seen:#?}");
    assert!(
        said.lines(120).iter().any(|l| l.contains("说完了😀")),
        "{:?}",
        said.shown
    );
}

#[test]
fn link_titles_in_the_shell_are_marked_and_closed_on_each_line() {
    let long = "一个标题很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长的链接😀";
    let server = serve(vec![stream(says(&[&format!(
        "资料：\n\n- [Rust 官方文档😀](https://example.invalid/rust-docs)：入门\n- [{long}](https://example.invalid/long)：折行\n- [坏地址](https://example.invalid/a\u{1b}]8;;x\u{7}b)：地址里有 ESC、BEL\n\n说完了😀"
    )]))]);
    let home = Home::new(Some(&server.base_url));
    let said = say(
        &home,
        &home.work,
        ("给几个链接😀", &terminal("osc8"), None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let raw = String::from_utf8_lossy(&said.raw).into_owned();
    let close = "\u{1b}]8;;\u{1b}\\";
    assert!(
        raw.contains(&format!(
            "\u{1b}]8;;https://example.invalid/rust-docs\u{1b}\\Rust 官方文档😀{close}"
        )),
        "标题前后标好：{raw:?}"
    );
    // 每一个开头里的地址都只有 32～126 的字节；每一行开了几个就收几个。
    for piece in raw.split("\u{1b}]8;;").skip(1) {
        let uri = piece.split('\u{1b}').next().unwrap_or_default();
        assert!(
            uri.bytes().all(|b| (32..=126).contains(&b)),
            "地址洗过：{uri:?}"
        );
    }
    for line in raw.split("\r\n") {
        let opened = line.matches("\u{1b}]8;;").count() - line.matches(close).count();
        assert_eq!(
            opened,
            line.matches(close).count(),
            "一行开了的一行里收尾：{line:?}"
        );
    }
    // 标题长过一行：折成的每一行（带着「很长」的）各自开、各自收。
    let open_long = "\u{1b}]8;;https://example.invalid/long\u{1b}\\";
    let folded: Vec<&str> = raw
        .split("\r\n")
        .filter(|l| l.contains("很长很长"))
        .collect();
    assert!(folded.len() >= 2, "长标题折成了几行：{raw:?}");
    for line in folded {
        assert!(
            line.contains(open_long) && line.contains(close),
            "折下来的每一行各自标好：{line:?}"
        );
    }
    // 画出来的字照旧：标题后面跟地址。
    let lines = said.lines(120);
    assert!(
        lines
            .iter()
            .any(|l| l.contains("Rust 官方文档😀 <https://example.invalid/rust-docs>：入门")),
        "{lines:#?}"
    );
    assert!(lines.iter().any(|l| l.contains("说完了😀")), "{lines:#?}");
}

/// SH-5b（同 Miyu 终端）：「 <地址>」里的地址也标上，尖括号和前面的空格不标；窄的终端里地址被折成两行，两截各自标好、各自收尾。
#[test]
fn a_long_address_folded_in_a_narrow_terminal_is_marked_on_each_line() {
    let url = "https://example.invalid/文档/很长很长很长的路径/第二段/page-1";
    let server = serve(vec![stream(says(&[&format!(
        "看这里：\n\n- [中文的标题😀]({url})：说明\n\n说完了😀"
    )]))]);
    let home = Home::new(Some(&server.base_url));
    let said = super::say_sized(
        &home,
        &home.work,
        (40, 50),
        ("给一个长地址😀", &terminal("osc8-fold"), None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let raw = String::from_utf8_lossy(&said.raw).into_owned();
    let open = "\u{1b}]8;;https://example.invalid/%E6%96%87%E6%A1%A3/";
    let close = "\u{1b}]8;;\u{1b}\\";
    // 标题一段：中文、表情结尾。
    assert!(raw.contains(&format!("中文的标题😀{close}")), "{raw:?}");
    // 地址那一截紧跟着开头：尖括号在外面。
    let first: Vec<&str> = raw
        .split("\r\n")
        .filter(|l| l.contains("<") && l.contains("https://example.invalid/文档"))
        .collect();
    assert!(!first.is_empty(), "{raw:?}");
    for line in &first {
        let at = line.find("https://example.invalid/文档").unwrap_or(0);
        let before = &line[..at];
        assert!(
            before.ends_with('\\') && before.contains(open),
            "地址前面是开头：{line:?}"
        );
        assert!(
            !before[before.rfind(open).unwrap_or(0)..].contains('<'),
            "尖括号不在里面：{line:?}"
        );
    }
    // 折下来的那一截（带着「page-1」、不带「<」）自己开、自己收，`>` 在收尾后面。
    let rest: Vec<&str> = raw
        .split("\r\n")
        .filter(|l| l.contains("page-1") && !l.contains("example.invalid/文档"))
        .collect();
    assert!(!rest.is_empty(), "地址折成了两行：{raw:?}");
    for line in &rest {
        assert!(line.contains(open), "折下来的一截自己开：{line:?}");
        let end = line.rfind(close).unwrap_or(0);
        assert!(line[end..].contains('>'), "收尾在尖括号前面：{line:?}");
    }
    for line in raw.split("\r\n") {
        let closes = line.matches(close).count();
        assert_eq!(
            line.matches("\u{1b}]8;;").count(),
            closes * 2,
            "开收配对：{line:?}"
        );
    }
    assert!(said.lines(50).iter().any(|l| l.contains("说完了😀")));
}
