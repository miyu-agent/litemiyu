//! 真的 bash、zsh、fish 里，一轮答完收尾的那一行（时刻、模型、用时）和下一个提示符之间空一行（SH-5，2026-12-07 项目主人：
//! 「AI 输出正文结尾的信息行下方增加一个空行」）。zsh、bash 的脚本原来就空一行，fish 的没有。提示符有两行（主人用的就是），
//! 不许多空、少空：收尾行下面正好一行空的，接着是提示符的第一行。答出错的那一轮同样。

use lm2_testkit::{Piece, Reply};

use super::real::{Kind, PROMPT, Real};
use super::stay::Runtime;
use crate::cli::{Home, serve, stream, until};
use crate::replies::says;

/// 两行的提示符的第一行（第二行是 [`PROMPT`]）。
const FIRST: &str = "LMP 上一行「沙箱」🙂";

/// 照 shell 写两行的提示符。
fn two_line_prompt(kind: Kind) -> String {
    match kind {
        Kind::Fish => format!("function fish_prompt; printf '%s\\n%s' '{FIRST}' '{PROMPT}'; end"),
        Kind::Bash | Kind::Zsh => format!("PS1=$'{FIRST}\\n{PROMPT}'"),
    }
}

/// 屏幕上 `answer` 那一行往下第一个收尾行（带「 · 」的）在第几行。
fn info_after(screen: &[String], answer: &str) -> usize {
    let at = screen
        .iter()
        .rposition(|line| line.contains(answer))
        .unwrap_or_else(|| panic!("屏幕上没有「{answer}」：{screen:#?}"));
    at + screen[at..]
        .iter()
        .position(|line| line.contains(" · "))
        .unwrap_or_else(|| panic!("「{answer}」下面没有收尾行：{screen:#?}"))
}

/// 收尾行下面正好空一行，接着是两行的提示符。
fn one_blank_then_prompt(screen: &[String], info: usize) {
    assert_eq!(
        screen.get(info + 1).map(String::as_str),
        Some(""),
        "收尾行下面空一行：{screen:#?}"
    );
    assert_eq!(
        screen.get(info + 2).map(String::as_str),
        Some(FIRST),
        "只空一行，接着是提示符的第一行：{screen:#?}"
    );
    assert!(
        screen
            .get(info + 3)
            .is_some_and(|l| l.starts_with(PROMPT.trim_end())),
        "提示符的第二行：{screen:#?}"
    );
}

fn a_blank_line_follows_the_closing_line(kind: Kind) {
    if !kind.here() {
        return;
    }
    // 400：不重试，当场说出错。
    let refused = Reply {
        status: 400,
        headers: vec![("Content-Type".into(), "application/json".into())],
        body: vec![Piece::Bytes(
            br#"{"error":{"message":"bad request on purpose","type":"invalid_request_error"}}"#
                .to_vec(),
        )],
    };
    let server = serve(vec![stream(says(&["第一轮的回答😀"])), refused]);
    let home = Home::new(Some(&server.base_url));
    let runtime = Runtime::new(&format!("5{}", &kind.name()[..1]));
    let shell = Real::start(&home, &runtime, kind, &two_line_prompt(kind));

    // 正常答完。
    let from = shell.len();
    shell.typed("你好，帮我看看这一句🙂");
    shell.enter();
    until("回答印出来、提示符回来", || {
        let after = shell.after(from);
        after
            .find("第一轮的回答😀")
            .is_some_and(|at| after[at..].contains(PROMPT))
    });
    let screen = shell.screen();
    one_blank_then_prompt(&screen, info_after(&screen, "第一轮的回答😀"));

    // 答出错的一轮：收尾那一行（出错的说明）下面同样空一行。
    let from = shell.len();
    shell.typed("再说一句，这次会出错");
    shell.enter();
    until("出错的说明印出来、提示符回来", || {
        let after = shell.after(from);
        after
            .find("on purpose")
            .is_some_and(|at| after[at..].contains(PROMPT))
    });
    let screen = shell.screen();
    let at = screen
        .iter()
        .rposition(|line| line.contains(PROMPT.trim_end()))
        .expect("有提示符");
    assert_eq!(screen[at - 1], FIRST, "{screen:#?}");
    assert_eq!(screen[at - 2], "", "出错的收尾下面空一行：{screen:#?}");
    assert_ne!(screen[at - 3], "", "只空一行：{screen:#?}");
}

#[test]
fn bash_leaves_a_blank_line_under_the_closing_line() {
    a_blank_line_follows_the_closing_line(Kind::Bash);
}

#[test]
fn zsh_leaves_a_blank_line_under_the_closing_line() {
    a_blank_line_follows_the_closing_line(Kind::Zsh);
}

#[test]
fn fish_leaves_a_blank_line_under_the_closing_line() {
    a_blank_line_follows_the_closing_line(Kind::Fish);
}
