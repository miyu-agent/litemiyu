//! 程序文件在运行中被挪走、删掉（升级时）以后再跑命令（2026-11-28 帮手六十四）：工具起的命令经跳板起（`lm2-core/src/tools/
//! shell/alone.rs`），Linux 上跳板是 `/proc/self/exe`，文件没了也还是正在跑的这一份，命令照常跑完。程序用链到测试目录里的一份，
//! 第一条命令自己把它挪走（或删掉），第二条命令照常跑、输出交给模型。

// 整个文件只在 Linux 上有测试（照 `/proc` 数、`/proc/self/exe` 跳板）：别的系统上不编，不然帮手函数、导入在 clippy 里算没用到。
#![cfg(target_os = "linux")]

use crate::cli::{Home, Input, serve, stream};
use crate::replies::says;

/// 调一次 `shell` 跑 `command`（调用的编号是 `id`）。
fn shell(id: &str, command: &str) -> String {
    let args = serde_json::json!({"command": command, "description": "Test"}).to_string();
    let delta = serde_json::json!({
        "role": "assistant",
        "tool_calls": [{"index": 0, "id": id, "type": "function", "function": {"name": "shell", "arguments": args}}]
    });
    let first =
        serde_json::json!({"choices": [{"index": 0, "delta": delta, "finish_reason": null}]});
    format!(
        "data: {first}\n\ndata: {{\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"tool_calls\"}}]}}\n\ndata: [DONE]\n\n"
    )
}

/// 链一份程序到 `home` 的 `bin/` 里起 `ask`；第一条命令照 `away` 把它弄走，第二条命令再跑。交回模型拿到的第二条命令的结果。
fn after(away: &str) -> String {
    let server = serve(vec![
        stream(shell("call_1", away)),
        stream(shell("call_2", "echo 还能跑-✓ && echo \"$((6 * 7))\"")),
        stream(says(&["好了"])),
        stream(says(&["标题"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let bin = home.work.parent().expect("有上一层").join("bin");
    std::fs::create_dir_all(&bin).expect("建得了目录");
    let copy = bin.join("litemiyu");
    // 用硬链接，不拷：拷的时候写的那一头会被同时在起子进程的别的测试线程带进子进程里，紧接着起它报「Text file busy」（全量
    // 门禁里撞上过一次）。链接也是一个单独的路径，挪走、删掉它和挪走、删掉程序文件一样；不在一个文件系统上的才拷。
    if std::fs::hard_link(env!("CARGO_BIN_EXE_litemiyu"), &copy).is_err() {
        std::fs::copy(env!("CARGO_BIN_EXE_litemiyu"), &copy).expect("拷得了程序");
    }
    let mut command = home.command(&["ask", "--yes", "跑两条命令"]);
    command.env("LM2_BIN", &copy);
    // 换成拷的那一份：别的照 `Home::command`。
    let mut moved = std::process::Command::new(&copy);
    moved.args(command.get_args());
    moved.env_clear();
    for (name, value) in command.get_envs() {
        if let Some(value) = value {
            moved.env(name, value);
        }
    }
    moved.current_dir(&home.work);
    let out = crate::cli::run(&mut moved, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(!copy.exists(), "第一条命令把程序文件弄走了");
    assert_eq!(out.stdout, "好了\n");
    let talks = server.talks();
    assert_eq!(talks.len(), 3, "{talks:?}");
    talks[2].clone()
}

#[test]
#[cfg(target_os = "linux")]
fn a_command_still_runs_after_the_program_file_was_moved() {
    let last = after("mv \"$LM2_BIN\" \"$LM2_BIN.old\" && echo 挪走了");
    assert!(
        last.contains("还能跑-✓\\n42\\n"),
        "第二条命令照常跑完：{last}"
    );
    assert!(!last.contains("Could not run"), "{last}");
}

#[test]
#[cfg(target_os = "linux")]
fn a_command_still_runs_after_the_program_file_was_deleted() {
    let last = after("rm -f \"$LM2_BIN\" && echo 删掉了");
    assert!(
        last.contains("还能跑-✓\\n42\\n"),
        "第二条命令照常跑完：{last}"
    );
    assert!(!last.contains("Could not run"), "{last}");
}
