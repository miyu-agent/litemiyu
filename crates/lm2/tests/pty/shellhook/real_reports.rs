//! 真的 bash、zsh、fish 里后台回报当场印出来（2026-11-30 帮手九十五）：一句话放了后台命令，命令结束以后 AI 被叫醒说的话，不用
//! 再说一句就印在终端上（zsh、fish 什么都不敲，bash 敲一条别的命令）（留着的进程给 shell 发 `SIGUSR1`，脚本收到跑 `shellhook report`）。macOS 的 `ps` 没有 `caught` 这一栏，
//! 原来程序认不出 shell 接着这个信号，一次都不发，要等下一句话才一起印；现在照脚本装好 trap 以后留的记号认（`lm2-ui` 的
//! `shellhook/listens.rs`）。

use std::time::Duration;

use super::real::{Kind, PROMPT, Real, within};
use super::stay::Runtime;
use crate::cli::{Home, processes_with, serve, stream, until};
use crate::replies::{calls, says};

/// 一条后台命令（`marker` 是它本身，例如 `sleep 3041`）。
fn background(marker: &str) -> String {
    serde_json::json!({
        "command": format!("{marker}; true"),
        "description": "Wait",
        "run_in_background": true,
    })
    .to_string()
}

fn a_report_is_printed_without_typing(kind: Kind) {
    if !kind.here() {
        return;
    }
    let marker = match kind {
        Kind::Bash => "sleep 3141",
        Kind::Zsh => "sleep 3151",
        Kind::Fish => "sleep 3161",
    };
    let server = serve(vec![
        stream(calls("shell", &background(marker))),
        stream(says(&["放到后台了🙂"])),
        stream(says(&["看到它结束了-中文🙂"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let runtime = Runtime::new(&format!("5{}", &kind.name()[..1]));
    let mut shell = Real::start(&home, &runtime, kind, "");
    let from = shell.len();
    shell.typed("后台跑一下吧");
    shell.enter();
    until(
        "回答「放到后台了🙂」印出来、提示符回来",
        || {
            let after = shell.after(from);
            after
                .find("放到后台了🙂")
                .is_some_and(|at| after[at..].contains(PROMPT))
        },
    );
    let from = shell.len();
    for pid in processes_with(marker) {
        drop(
            std::process::Command::new("kill")
                .arg(pid.to_string())
                .stderr(std::process::Stdio::null())
                .status(),
        );
    }
    // zsh、fish 停在提示符上当场印；bash 停在提示符上不办信号，要等下一次回车（`hook.bash` 的说明），这里等 AI 被叫醒说完再敲
    // 一条不交给 AI 的命令。没发信号的话哪一种都印不出来。
    if kind == Kind::Bash {
        until("后台命令结束以后 AI 被叫醒了一轮", || {
            server.talks().len() == 3
        });
        shell.typed("true");
        shell.enter();
    }
    let shown = within(Duration::from_secs(60), || {
        shell.after(from).contains("看到它结束了-中文🙂")
    });
    assert!(
        shown,
        "{kind:?}：后台命令结束以后 AI 说的话不用敲字就印了出来（请求 {} 个）：{:#?}",
        server.talks().len(),
        shell.screen()
    );
    assert!(shell.alive(), "{kind:?}：shell 还在");
}

#[test]
fn bash_prints_a_background_report_without_typing() {
    a_report_is_printed_without_typing(Kind::Bash);
}

#[test]
fn zsh_prints_a_background_report_without_typing() {
    a_report_is_printed_without_typing(Kind::Zsh);
}

#[test]
fn fish_prints_a_background_report_without_typing() {
    a_report_is_printed_without_typing(Kind::Fish);
}
