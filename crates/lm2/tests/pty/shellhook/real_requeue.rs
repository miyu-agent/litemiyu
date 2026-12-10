//! 真的 bash、zsh、fish 里：回答进行中排了话、`Ctrl+C` 打断，排着的话回到命令行；紧接着回车把它发出去，答完命令行是空的，
//! 不再放回一份（SH-8，2026-12-07 项目主人报：「那些消息发送给了 ai，但是同时又出现了一份到输入区域」）。
//!
//! 原来的毛病：退回的话在会话日志里记成一条 `withdraw`；下一句起来的后台进程打开这个会话、照日志补发时，又把它当成刚退回的话
//! 放进输入框，这一句办完写给脚本放回命令行。

use lm2_testkit::{Piece, Reply};

use std::time::Duration;

use super::real::{Kind, PROMPT, Real, within};
use super::stay::Runtime;
use crate::cli::{Home, serve, stream, until};
use crate::replies::says;

/// 排着的话。
const QUEUED: &str = "排着的话😀，还有中文";

/// 先说一截、停住不动的回答（`said` 是空的：一个字都还没说）。
fn stalled(said: &str) -> Reply {
    let mut body = Vec::new();
    if !said.is_empty() {
        let whole = says(&[said]);
        let end = whole
            .rfind("data: {\"choices\":[{\"index\":0,\"delta\":{},")
            .expect("有收尾的那一条");
        body.push(Piece::Bytes(whole.as_bytes()[..end].to_vec()));
    }
    body.push(Piece::Stall);
    Reply::stream(body)
}

/// 命令行（屏幕上最后一个提示符那一行，提示符后面的字）。
fn command_line(shell: &Real) -> String {
    let screen = shell.screen();
    let line = screen
        .iter()
        .rev()
        .find(|line| line.starts_with(PROMPT.trim_end()))
        .cloned()
        .unwrap_or_default();
    line[PROMPT.trim_end().len()..].trim().to_string()
}

fn queued_then_interrupted_comes_back_once(kind: Kind, said: &str) {
    if !kind.here() {
        return;
    }
    let server = serve(vec![
        stalled(said),
        stream(says(&["对排着的话的回答🙂"])),
        stream(says(&["第三句的回答"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let runtime = Runtime::new(&format!("8{}{}", &kind.name()[..1], said.len()));
    let shell = Real::start(&home, &runtime, kind, "");

    let from = shell.len();
    shell.typed("你好，请慢慢说");
    shell.enter();
    until("请求发出去了", || server.talks().len() == 1);
    if !said.is_empty() {
        until("说了一截", || shell.after(from).contains(said));
    }
    shell.typed(QUEUED);
    shell.enter();
    until("排上了", || {
        shell.screen().iter().any(|l| l.contains(QUEUED))
    });
    shell.typed("\u{3}");
    within(Duration::from_secs(30), || command_line(&shell) == QUEUED);
    assert_eq!(
        command_line(&shell),
        QUEUED,
        "打断以后排着的话回到命令行：{:#?}",
        shell.screen()
    );

    // 紧接着回车：发出去，答完命令行是空的。
    let from = shell.len();
    shell.enter();
    until("回答印出来、提示符回来", || {
        let after = shell.after(from);
        after
            .find("对排着的话的回答🙂")
            .is_some_and(|at| after[at..].contains(PROMPT))
    });
    // 放回命令行的那一份是答完、画提示符的时候到的：多等一会儿再看。
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(
        command_line(&shell),
        "",
        "{kind:?}：发出去的话不再放回命令行：{:#?}",
        shell.screen()
    );
    let talks = server.talks();
    assert_eq!(talks.len(), 2, "{talks:#?}");
    assert!(talks[1].contains("排着的话😀"), "发出去的是排着的话");

    // 再说一句别的：也不带出以前退回过的话。
    let from = shell.len();
    shell.typed("第三句话");
    shell.enter();
    until("第三句答完", || {
        let after = shell.after(from);
        after
            .find("第三句的回答")
            .is_some_and(|at| after[at..].contains(PROMPT))
    });
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(command_line(&shell), "", "{:#?}", shell.screen());
}

#[test]
fn fish_sends_requeued_words_once() {
    queued_then_interrupted_comes_back_once(Kind::Fish, "先说的一截🙂");
}

#[test]
fn zsh_sends_requeued_words_once() {
    queued_then_interrupted_comes_back_once(Kind::Zsh, "先说的一截🙂");
}

#[test]
fn bash_sends_requeued_words_once() {
    queued_then_interrupted_comes_back_once(Kind::Bash, "先说的一截🙂");
}
