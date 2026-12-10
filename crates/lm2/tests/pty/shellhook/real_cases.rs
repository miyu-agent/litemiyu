//! 真的 bash、zsh、fish 里的几条（2026-11-28 帮手八十六，另一个会话实测报来的 F1、F3、F4、F7）：
//!
//! - F1：提示符、`PROMPT_COMMAND`、precmd、命令替换、启动文件里找不到的命令不交给 AI，照 shell 原样报；人敲回车交出去的那一行
//!   照旧交给 AI。
//! - F3：找不到命令那条路上 AI 答话时提前敲的字，答完回到命令行上（zsh 的处理函数跑在 fork 出来的子进程里，`print -z` 推不
//!   回去；bash 的也在子 shell 里）。
//! - F4：人 `exec` 换成了没装钩子的程序以后，后台任务结束的回报信号不把它结束掉。
//! - F7：`/tui` 打开的全屏里按一次 `Ctrl+Z` 就回到提示符，`fg` 回来全屏照常。

use std::time::Duration;

use lm2_testkit::{Piece, Reply};

use super::real::{Kind, PROMPT, Real, within};
use super::stay::Runtime;
use crate::cli::{Home, processes_with, serve, stream, until};
use crate::replies::{calls, says};

/// 一条后台命令（`marker` 是它本身，例如 `sleep 3021`）。
fn background(marker: &str) -> String {
    serde_json::json!({
        "command": format!("{marker}; true"),
        "description": "Wait",
        "run_in_background": true,
    })
    .to_string()
}

/// 结束命令行里带着 `marker` 的进程。
fn kill_with(marker: &str) {
    for pid in processes_with(marker) {
        drop(
            std::process::Command::new("kill")
                .arg(pid.to_string())
                .stderr(std::process::Stdio::null())
                .status(),
        );
    }
}

/// 等这一句的回答 `answer` 印出来、提示符回来。
fn answered(shell: &Real, from: usize, answer: &str) {
    until(
        &format!("回答「{answer}」印出来、提示符回来"),
        || {
            let after = shell.after(from);
            after
                .find(answer)
                .is_some_and(|at| after[at..].contains(PROMPT))
        },
    );
}

fn outside_the_typed_line_is_not_talk(kind: Kind) {
    if !kind.here() {
        return;
    }
    // 回答备足：原来的毛病里每个提示符都调一次，回答不够的话它卡在等回答上，测试只能等到超时。
    let server = serve(
        std::iter::repeat_with(|| stream(says(&["交给 AI 的回答🙂"])))
            .take(12)
            .collect(),
    );
    let home = Home::new(Some(&server.base_url));
    let runtime = Runtime::new(&format!("1{}", &kind.name()[..1]));
    // 钩子后面：启动文件里 eval 一个没装的工具、提示符里调没装的命令、每个提示符以前的钩子调没装的命令。
    let after = match kind {
        Kind::Bash => concat!(
            "eval \"$(nosuchtool_rc init bash)\"\n",
            "PROMPT_COMMAND=\"${PROMPT_COMMAND};nosuchhook_pc\"\n",
            "PS1='$(nosuchgit_ps1 2>/dev/null)LMP$ '",
        ),
        Kind::Zsh => concat!(
            "eval \"$(nosuchtool_rc init zsh)\"\n",
            "__t_pc() { nosuchhook_pc; }\nprecmd_functions+=(__t_pc)\n",
            "setopt prompt_subst\nPS1='$(nosuchgit_ps1 2>/dev/null)LMP$ '",
        ),
        Kind::Fish => concat!(
            "nosuchtool_rc init fish | source\n",
            "function fish_prompt; nosuchgit_ps1 2>/dev/null; printf 'LMP$ '; end\n",
            "function __t_pc --on-event fish_postexec; nosuchhook_pc; end",
        ),
    };
    let mut shell = Real::start(&home, &runtime, kind, after);
    // 命令行上的命令替换里找不到的：照 shell 原样报，`$out` 是空的（原来收进钩子自己印的 `ESC[?25h`）。
    let subst = match kind {
        Kind::Fish => "set out (gti_subst log); echo \"[$out]\"",
        Kind::Bash | Kind::Zsh => "out=$(gti_subst log); echo \"[$out]\"",
    };
    let shown = shell.run(subst);
    shell.run("true");
    shell.run("echo 第三个提示符🙂");
    assert!(
        server.talks().is_empty(),
        "{kind:?}：提示符、钩子、命令替换、启动文件里找不到的命令不交给 AI：{:#?}",
        server.talks()
    );
    assert!(shown.contains("[]"), "{kind:?}：{shown:?}");
    // 人敲回车交出去的一句（首词带 `%`，回车钩子判不出来，走找不到命令那条路）照旧交给 AI。
    let from = shell.len();
    shell.typed("100%确定 你好");
    shell.enter();
    answered(&shell, from, "交给 AI 的回答🙂");
    let talks = server.talks();
    assert_eq!(talks.len(), 1, "{kind:?}：{talks:#?}");
    assert!(talks[0].contains("100%确定 你好"), "{kind:?}：{}", talks[0]);
}

#[test]
fn bash_does_not_hand_missing_commands_outside_the_typed_line_to_ai() {
    outside_the_typed_line_is_not_talk(Kind::Bash);
}

#[test]
fn zsh_does_not_hand_missing_commands_outside_the_typed_line_to_ai() {
    outside_the_typed_line_is_not_talk(Kind::Zsh);
}

#[test]
fn fish_does_not_hand_missing_commands_outside_the_typed_line_to_ai() {
    outside_the_typed_line_is_not_talk(Kind::Fish);
}

fn typed_ahead_comes_back(kind: Kind) {
    if !kind.here() {
        return;
    }
    // 回答晚 3 秒才来：这期间敲的字是拿着会话的进程读走的。
    let server = serve(vec![Reply::stream(vec![
        Piece::HoldHead(Duration::from_secs(3)),
        Piece::Bytes(says(&["答完了🙂"]).into_bytes()),
    ])]);
    let home = Home::new(Some(&server.base_url));
    let runtime = Runtime::new(&format!("3{}", &kind.name()[..1]));
    let shell = Real::start(&home, &runtime, kind, "");
    let from = shell.len();
    shell.typed("100%确定 你好");
    shell.enter();
    until("这一句交给了 AI", || server.talks().len() == 1);
    shell.typed("echo ty''ped-中文🙂");
    answered(&shell, from, "答完了🙂");
    shell.enter();
    assert!(
        within(Duration::from_secs(20), || shell.shows_line("typed-中文🙂")),
        "{kind:?}：答话时提前敲的字回到了命令行上，回车照常执行：{:#?}",
        shell.screen()
    );
}

#[test]
fn bash_keeps_keys_typed_ahead_on_the_not_found_path() {
    typed_ahead_comes_back(Kind::Bash);
}

#[test]
fn zsh_keeps_keys_typed_ahead_on_the_not_found_path() {
    typed_ahead_comes_back(Kind::Zsh);
}

#[test]
fn fish_keeps_keys_typed_ahead_on_the_not_found_path() {
    typed_ahead_comes_back(Kind::Fish);
}

fn exec_away_survives_the_report(kind: Kind) {
    if !kind.here() {
        return;
    }
    let marker = match kind {
        Kind::Bash => "sleep 3117",
        Kind::Zsh => "sleep 3127",
        Kind::Fish => "sleep 3137",
    };
    let server = serve(vec![
        stream(calls("shell", &background(marker))),
        stream(says(&["放到后台了🙂"])),
        stream(says(&["看到它结束了🙂"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let runtime = Runtime::new(&format!("4{}", &kind.name()[..1]));
    let mut shell = Real::start(&home, &runtime, kind, "");
    let from = shell.len();
    shell.typed("后台跑一下吧");
    shell.enter();
    answered(&shell, from, "放到后台了🙂");
    let worker = format!("--shell-pid {} ", shell.pid);
    assert!(!processes_with(&worker).is_empty(), "拿着会话的进程留着");
    // 同一个终端里换成没装钩子的程序（进程号不变）。
    let target = match kind {
        Kind::Zsh => "exec zsh -f -d",
        Kind::Bash | Kind::Fish => "exec bash --norc --noprofile",
    };
    shell.typed(target);
    shell.enter();
    shell.typed("echo ex''eced-中文🙂\r");
    until("换进去的程序起来了", || {
        shell.shows_line("execed-中文🙂")
    });
    // 后台任务结束：留着的进程叫醒 AI 开一轮，有了没印过的回报。
    kill_with(marker);
    assert!(
        within(Duration::from_secs(60), || server.talks().len() == 3),
        "{kind:?}：后台任务结束以后 AI 被叫醒了一轮（请求 {} 个）：{:#?}",
        server.talks().len(),
        shell.screen()
    );
    let gone = within(Duration::from_secs(60), || {
        processes_with(&worker).is_empty() || !shell.alive()
    });
    assert!(gone, "{kind:?}：拿着会话的进程没有要等的了，退出");
    assert!(
        shell.alive(),
        "{kind:?}：exec 换进去的程序没有被回报的信号结束：{:#?}",
        shell.screen()
    );
    shell.typed("echo al''ive-中文🙂\r");
    assert!(
        within(Duration::from_secs(20), || shell.shows_line("alive-中文🙂")),
        "{kind:?}：{:#?}",
        shell.screen()
    );
}

#[test]
fn bash_exec_ed_into_an_unhooked_program_is_not_ended_by_the_report_signal() {
    exec_away_survives_the_report(Kind::Bash);
}

#[test]
fn zsh_exec_ed_into_an_unhooked_program_is_not_ended_by_the_report_signal() {
    exec_away_survives_the_report(Kind::Zsh);
}

#[test]
fn fish_exec_ed_into_an_unhooked_program_is_not_ended_by_the_report_signal() {
    exec_away_survives_the_report(Kind::Fish);
}

/// fish 起的这一组是孤儿进程组，内核把 `SIGTSTP` 丢掉，全屏界面停不下来（这一条本来就不成立），只测 bash、zsh。停下以后
/// `jobs` 看得到它、`fg` 回到全屏照常用、正常退出以后照旧；zsh 不再把命令行上的 `/tui` 又执行一遍。
fn ctrl_z_in_tui_gives_the_prompt_back(kind: Kind) {
    if !kind.here() {
        return;
    }
    let server = serve(Vec::new());
    let home = Home::new(Some(&server.base_url));
    let runtime = Runtime::new(&format!("7{}", &kind.name()[..1]));
    let mut shell = Real::start(&home, &runtime, kind, "");
    let from = shell.len();
    shell.typed("/tui");
    shell.enter();
    until("进了全屏", || {
        let after = shell.after(from);
        after
            .find("\u{1b}[?1049h")
            .is_some_and(|at| after[at..].contains('❯'))
    });
    let from = shell.len();
    shell.typed("\u{1a}");
    assert!(
        within(Duration::from_secs(15), || shell
            .after(from)
            .contains(PROMPT)),
        "{kind:?}：按一次 Ctrl+Z 就回到提示符：{:?}",
        shell.after(from)
    );
    let jobs = shell.run("jobs");
    assert!(
        jobs.contains("[1]"),
        "{kind:?}：jobs 看得到停下的全屏：{jobs:?}"
    );
    assert!(
        shell
            .screen()
            .iter()
            .filter(|line| line.as_str() == "LMP$ /tui")
            .count()
            == 1,
        "{kind:?}：命令行上的 /tui 没有被又执行一遍：{:#?}",
        shell.screen()
    );
    // `fg` 回来：全屏照常，能退出。
    let from = shell.len();
    shell.typed("fg");
    shell.enter();
    let back = within(Duration::from_secs(30), || {
        let after = shell.after(from);
        after
            .find("\u{1b}[?1049h")
            .is_some_and(|at| after[at..].contains('❯'))
    });
    assert!(
        back,
        "{kind:?}：fg 回到了全屏：{:?}\n{:#?}",
        shell.after(from),
        shell.screen()
    );
    let from = shell.len();
    shell.typed("/exit");
    shell.enter();
    until("退出全屏、回到提示符", || {
        let after = shell.after(from);
        after
            .find("\u{1b}[?1049l")
            .is_some_and(|at| after[at..].contains(PROMPT))
    });
    let shown = shell.run("echo 回来了🙂");
    assert!(shown.contains("回来了🙂"), "{kind:?}：{shown:?}");
}

#[test]
fn bash_ctrl_z_in_tui_gives_the_prompt_back_at_once() {
    ctrl_z_in_tui_gives_the_prompt_back(Kind::Bash);
}

#[test]
fn zsh_ctrl_z_in_tui_gives_the_prompt_back_at_once() {
    ctrl_z_in_tui_gives_the_prompt_back(Kind::Zsh);
}
