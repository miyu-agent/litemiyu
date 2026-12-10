//! 拿着会话的进程不抢接着那一句的前台（CI-1c，2026-12-10）：说完一句、后台命令还在跑，拿着会话的进程留着（它还在第一句那一组）。
//! 同一个终端再说一句，这一句的 `say` 接上它、在前台；这一句里它起的命令结束了，它被 `SIGCHLD` 叫醒、看一眼终端的前台：原来
//! 它之前拿过前台，见前台是别的组（第二句的 `say`）就当成被它起的命令抢了，起帮手把前台拿回自己那一组。Linux 上第二句的
//! `say` 马上又拿回去，留着的进程拿不回来，在终端最下面一行写「a command took over this terminal and it could not be taken back」；
//! macOS 上读钥匙串的子进程退出也会叫醒它，抢成了的话第二句的 `say` 收尾时被 `SIGTTOU` 停住（`stay.rs` 的 `/loop` 那一条在
//! macOS 26 上稳定红，shell 印 `Stopped(SIGTTOU)`）。现在只有前台是它自己起的组（子孙开的组、没人了的组）才拿回来。

use super::stay::{Runtime, Shell, background, kill};
use super::terminal;
use crate::cli::{Home, processes_with, serve, stream, until};
use crate::replies::{calls, says};

#[test]
fn a_command_ending_while_the_next_sentence_runs_does_not_stop_it() {
    // 第二句接上留着的进程（它在第一句那一组，前台是第二句的 `say`）；这一句里模型调了一条前台命令，命令结束时留着的进程
    // 被 `SIGCHLD` 叫醒、看前台。
    let quick =
        serde_json::json!({ "command": "echo quick-3027", "description": "Quick" }).to_string();
    let server = serve(vec![
        stream(calls("shell", &background("sleep 3027"))),
        stream(says(&["放到后台了"])),
        stream(calls("shell", &quick)),
        stream(says(&["第二句的回答"])),
        stream(says(&["看到它结束了"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let runtime = Runtime::new("next");
    let token = terminal("next");
    let mut shell = Shell::start(&home, &runtime, &token);
    let (code, shown) = shell.say("后台跑一下");
    assert_eq!(code, 0, "{shown:?}");
    let (code, shown) = shell.say("第二句话");
    assert_eq!(code, 0, "第二句照常说完，没被停住：{shown:?}");
    assert!(shown.contains("第二句的回答"), "{shown:?}");
    // 留着的进程不去抢：抢不回来时它在最下面一行写的那句说明（`terminal.rs` 的 `cannot_take_back`）不该出现。
    assert!(
        !shown.contains("took over this terminal") && !shown.contains("taking this terminal back"),
        "{shown:?}"
    );
    kill(&processes_with("sleep 3027"));
    until("AI 被叫醒了一轮", || server.talks().len() == 5);
    shell.close();
}
