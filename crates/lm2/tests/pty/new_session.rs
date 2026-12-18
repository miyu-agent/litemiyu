//! 工具起的命令起在新的会话里（2026-11-27 帮手五十九，`lm2-core/src/tools/shell/alone.rs`，「工具起的
//! 命令抢了终端的前台」的第二层）：命令没有控制终端。交互式的 shell（`bash -lic`、`bash -i`、`zsh -lic`、`fish -i`）照常跑完、
//! 输出照常拿到；要终端的（读 `/dev/tty`、`stty -F /dev/tty`）当场失败、报错交给模型，不卡到时限。要密码的 `sudo` 不在这里测（门禁里不跑 `sudo`；
//! 没设免密的机器上它照同一个道理当场报「需要终端」，设了免密的会真的以 root 跑）。
//!
//! 每一种命令三种起法（外面一层 zsh、外面一层 bash、litemiyu 自己当会话的头，零件同 `foreground.rs`），前台、后台各一遍；
//! 另有一条直接看命令的会话号、进程组、控制终端（模型调的前台、后台命令和人用 `!` 打的命令）。

use std::time::{Duration, Instant};

use crate::foreground::{Outer, Run, has, start_with, still_usable};
use crate::replies::says;

const ALL: [Outer; 3] = [Outer::Zsh, Outer::Bash, Outer::Direct];

/// 这一种起法要的 shell 在不在。
fn present(outer: Outer) -> bool {
    match outer {
        Outer::Zsh => has("zsh"),
        Outer::Bash => has("bash"),
        Outer::Direct => true,
    }
}

/// 模型拿到的后台命令的回报（带着它的那一次请求里 `<command-ended …>` 到 `</command-ended>` 那一段：跟着第二次请求一起带上的，
/// 或者结束以后叫醒她的那第三次请求，见 [`ran`]）。
fn report(run: &Run) -> String {
    let bodies = run.server.received();
    let text = bodies
        .iter()
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .find(|t| t.contains("<command-ended"))
        .unwrap_or_else(|| String::from_utf8_lossy(bodies.last().expect("有请求")).into_owned());
    let last: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    let all = last["messages"]
        .as_array()
        .expect("有消息")
        .iter()
        .filter_map(|m| m["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let start = all
        .find("<command-ended")
        .unwrap_or_else(|| panic!("没有回报：{all}"));
    let end = all[start..]
        .find("</command-ended>")
        .map_or(all.len(), |e| start + e);
    all[start..end].to_owned()
}

/// 前台命令的结果（最后一条工具消息）。
fn tool_result(run: &Run) -> String {
    let bodies = run.server.received();
    let last: serde_json::Value =
        serde_json::from_slice(bodies.last().expect("有请求")).expect("JSON");
    last["messages"]
        .as_array()
        .expect("有消息")
        .iter()
        .rev()
        .find(|m| m["role"] == "tool")
        .and_then(|m| m["content"].as_str())
        .unwrap_or_default()
        .to_owned()
}

/// 照 `outer` 起 litemiyu，模型调一次 `shell` 跑 `command`（`background` 的放到后台），等回答说完（后台的等回报叫醒的那一轮）。
/// 前台的交回工具结果，后台的交回带着回报的那一次请求；都查过 litemiyu 照常能用、没有卡到时限（时限 60 秒，测试的等最多 30 秒）。
fn ran(outer: Outer, command: &str, background: bool) -> (Run, String) {
    let mut arguments =
        serde_json::json!({ "command": command, "description": "T", "timeout": 60000 });
    let replies = if background {
        arguments["run_in_background"] = true.into();
        vec![says(&["放到后台了。"]), says(&["好的。"])]
    } else {
        vec![says(&["好的。"])]
    };
    let run = start_with(outer, &arguments.to_string(), replies, Vec::new());
    let begun = Instant::now();
    run.session.type_text("go");
    run.session.press_enter();
    let what = format!("{outer:?} {command}（后台 {background}）");
    if background {
        // 回报带给模型的那一次请求，回答画出来（2026-11-28 帮手七十一）。命令很快就结束的（`true`、当场失败的那几种），回报
        // 可能在「放到后台了」那一次请求拼好以前就到了：它跟着那一次请求一起带给模型（`Event::Request` 收掉 `wakers`，程序照
        // 设计如此：这一轮还没完时到的回报下一次请求带上），模型回的「放到后台了。」就是看过回报的回答，不会再有第三次请求。原来
        // 只等第三次请求的回答「好的。」，机器慢、模拟器里命令相对跑得快的时候就等满 30 秒（armv7、aarch64、riscv64 的模拟器里
        // 每次都这样；另一台测试机上忙的时候也红过，`bash_i_finishes_in_its_own_session` 等三条）。现在等的是这一步做完的结果：
        // 哪一次请求带着回报，就等那一次请求的回答画出来。
        let answer = ["放到后台了。", "好的。"];
        run.session.wait_until(
            &format!("{what}：带着回报的那一次请求的回答"),
            |s| {
                let bodies = run.server.received();
                let at = bodies
                    .iter()
                    .position(|b| String::from_utf8_lossy(b).contains("<command-ended"));
                at.is_some_and(|i| i >= 1 && s.screen().contains(answer[(i - 1).min(1)]))
            },
        );
    } else {
        run.session.wait_for("好的。", &format!("{what}：回答"));
    }
    still_usable(&run, &what);
    assert!(
        begun.elapsed() < Duration::from_secs(55),
        "{what}：卡到了时限"
    );
    let got = if background {
        report(&run)
    } else {
        tool_result(&run)
    };
    assert!(
        !got.contains("timeout can go up to"),
        "{what}：卡到了时限：{got}"
    );
    (run, got)
}

/// 照常跑完：输出以 `OUT-OK` 结尾（前面可能有 shell 没有终端时打的警告），正常退出。
fn finishes(command: &str) {
    for outer in ALL.into_iter().filter(|o| present(*o)) {
        for background in [false, true] {
            let (_run, got) = ran(outer, command, background);
            assert!(
                got.contains("OUT-OK\n"),
                "{outer:?} {command}（后台 {background}）：输出：{got}"
            );
            // 前台的正常退出不写退出码；后台的回报写「Exit status 0.」。
            let clean = if background {
                got.contains("Exit status 0.")
            } else {
                !got.contains("Exit status")
            };
            assert!(
                clean,
                "{outer:?} {command}（后台 {background}）：不是正常退出：{got}"
            );
        }
    }
}

/// 当场失败：报错交给模型（含 `needle`），退出码不是 0，没有卡到时限。
fn fails_at_once(command: &str, needle: &str) {
    for outer in ALL.into_iter().filter(|o| present(*o)) {
        for background in [false, true] {
            let (_run, got) = ran(outer, command, background);
            let what = format!("{outer:?} {command}（后台 {background}）");
            assert!(got.contains(needle), "{what}：报错：{got}");
            assert!(
                got.contains("Exit status") && !got.contains("Exit status 0."),
                "{what}：退出码：{got}"
            );
        }
    }
}

#[test]
fn bash_lic_finishes_in_its_own_session() {
    if has("bash") {
        finishes("bash -lic 'echo OUT-OK'");
    }
}

#[test]
fn bash_i_finishes_in_its_own_session() {
    if has("bash") {
        finishes("bash -i -c true; echo OUT-OK");
    }
}

#[test]
fn zsh_lic_finishes_in_its_own_session() {
    if has("zsh") {
        finishes("zsh -lic 'echo OUT-OK'");
    }
}

#[test]
fn fish_i_finishes_in_its_own_session() {
    if has("fish") {
        finishes("fish -i -c true; echo OUT-OK");
    }
}

#[test]
fn reading_the_terminal_fails_at_once() {
    fails_at_once("sh -c 'read x </dev/tty'", "/dev/tty");
}

/// 不断言报错里有 `/dev/tty`：两种 stty 实现的措辞不同（GNU coreutils 报 `stty: /dev/tty: No such device or address`，uutils 报 `stty: No such device or address`），只断言两者共有的 `stty: `。
#[test]
fn changing_the_terminal_modes_fails_at_once() {
    let flag = if cfg!(target_os = "linux") {
        "-F"
    } else {
        "-f"
    };
    fails_at_once(&format!("stty {flag} /dev/tty sane"), "stty: ");
}

/// 命令打出自己的进程号、进程组、`ps` 的状态（带 `s` 的是会话的头，Linux 的 procps 和 macOS 的 `ps` 都这么写）、控制终端、
/// `/dev/tty` 开不开得了，Linux 上另打会话号（`/proc/<号>/stat` 第 6 格；macOS 的 `ps` 没有会话号那一栏）。
const PROBE: &str = r#"echo "PID=$$ PGID=$(ps -o pgid= -p $$ | tr -d ' ') STAT=$(ps -o stat= -p $$ | tr -d ' ') TTY=$(ps -o tty= -p $$ | tr -d ' ') SID=$(if [ -r /proc/$$/stat ]; then cut -d' ' -f6 /proc/$$/stat; else echo none; fi) DEVTTY=$(if (: </dev/tty) 2>/dev/null; then echo open; else echo closed; fi)""#;

/// 屏幕上 `key` 后面紧跟着数、字母或 `?` 的那一行（不是命令原文那一行）。
fn output_line(screen: &str, key: &str) -> Option<String> {
    screen
        .lines()
        .find(|l| {
            l.match_indices(key).any(|(at, _)| {
                l[at + key.len()..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '?')
            })
        })
        .map(str::to_owned)
}

/// 从 [`PROBE`] 的输出里取 `key=` 后面的那一格。
fn field<'a>(out: &'a str, key: &str) -> &'a str {
    let at = out
        .find(&format!("{key}="))
        .unwrap_or_else(|| panic!("输出里没有 {key}：{out}"));
    out[at + key.len() + 1..]
        .split(|c: char| c.is_whitespace() || c == '"')
        .next()
        .unwrap_or_default()
}

/// litemiyu 的会话号（Linux 上读 `/proc`；别的系统 `None`）。
fn session_of(pid: u32) -> Option<String> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let after = stat.rsplit_once(") ")?.1;
    after.split(' ').nth(3).map(str::to_owned)
}

/// 命令自成一组、组长是它自己，是新会话的头（`ps` 的状态带 `s`：会话号就是它自己的进程号，不会是 litemiyu 的），没有控制终端
/// （`ps` 的 tty 是 `?`，macOS 上是 `??`），开不了 `/dev/tty`；Linux 上另比会话号，和 litemiyu 的不一样。
fn alone(out: &str, litemiyu: u32, what: &str) {
    assert_eq!(
        field(out, "PGID"),
        field(out, "PID"),
        "{what}：自成一组：{out}"
    );
    assert!(
        field(out, "STAT").contains('s'),
        "{what}：新会话的头：{out}"
    );
    assert!(
        matches!(field(out, "TTY"), "?" | "??"),
        "{what}：没有控制终端：{out}"
    );
    assert_eq!(
        field(out, "DEVTTY"),
        "closed",
        "{what}：开不了 /dev/tty：{out}"
    );
    if let Some(ours) = session_of(litemiyu) {
        assert_eq!(
            field(out, "SID"),
            field(out, "PID"),
            "{what}：新会话的头：{out}"
        );
        assert_ne!(field(out, "SID"), ours, "{what}：和我们不在一个会话：{out}");
    }
}

#[test]
fn a_command_has_no_terminal_and_its_own_session() {
    for outer in ALL.into_iter().filter(|o| present(*o)) {
        for background in [false, true] {
            let (run, got) = ran(outer, PROBE, background);
            alone(&got, run.pid, &format!("{outer:?}（后台 {background}）"));
        }
        // 人用 `!` 打的命令（`bang.rs`，同一个起法）：输出画在时间线上。
        let run = start_with(
            outer,
            r#"{"command":"true","description":"T"}"#,
            Vec::new(),
            Vec::new(),
        );
        // `!` 单敲一下进跑命令的模式，命令再敲（2026-11-28：一口气敲进来的一长串和粘贴分不出来，贴进来的字不进命令模式，
        // 原来一次敲 `!` 加整条命令的写法因此成了一句普通的话；同 `commands.rs` 的敲法）。
        run.session.type_text("!");
        run.session
            .wait_for("输入要运行的命令", &format!("{outer:?} !：跑命令的模式"));
        run.session.type_text(PROBE);
        run.session.press_enter();
        run.session.wait_for("PGID=", &format!("{outer:?} !：命令"));
        // 时间线上先画命令原文（也带着 `PID=`），输出那一行的 `PGID=` 后面是数。
        run.session
            .wait_until(&format!("{outer:?} !：输出那一行"), |s| {
                output_line(&s.screen(), "PGID=").is_some()
            });
        let screen = run.session.screen();
        let line = output_line(&screen, "PGID=").unwrap_or_default();
        alone(&line, run.pid, &format!("{outer:?} !"));
    }
}
