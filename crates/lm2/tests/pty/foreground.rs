//! 工具起的命令抢了终端的前台以后（2026-11-27 帮手五十五，`crates/lm2-ui/src/term/front.rs`）：litemiyu 不许被停住、不许因此
//! 退出、不许把终端留在坏的状态；命令做完以后按键、鼠标照常，屏幕没有花掉的字，终端还在原始模式。
//!
//! 用户在 macOS 的 zsh 里碰到的：模型跑了 `zsh -lic …`（登录式加交互式的 zsh，启动时把自己的组设成终端的前台组，退出时还给
//! 命令那一组，那一组随后被整组杀掉），之后 litemiyu 一读终端就收到 `SIGTTIN` 停住，外面的 zsh 收回终端、打出
//! `suspended (tty input)`，全屏、鼠标上报、原始模式都还开着。自己是会话的头的时候（终端直接起 litemiyu）读终端得 `EIO`，原来
//! 当成终端断了退出。
//!
//! 两种起法：伪终端里先起一层带作业控制的 shell（`zsh -f`、`bash --norc --noprofile`，不读任何配置；再在里面敲命令起
//! litemiyu），和 litemiyu 自己当会话的头（平常的 [`Session::start_with`]）。被测的命令里的 shell 读的配置都在测试自己的家目录
//! （`HOME`、`ZDOTDIR` 都是它，里面是空的）；系统的 `/etc` 那几份照读。机器上没有那个 shell 的不测。

use std::time::{Duration, Instant};

use crate::replies::{calls, says};
use crate::support::{Options, Session, served};

/// 外面一层带作业控制的 shell：`$0` 是 litemiyu，记进 `LM`；`ZDOTDIR` 指测试自己的家目录。
const IN_ZSH: &str = r#"LM="$0" ZDOTDIR="$HOME" exec zsh -f -i"#;
const IN_BASH: &str = r#"LM="$0" ZDOTDIR="$HOME" exec bash --norc --noprofile -i"#;

/// 怎么起 litemiyu。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outer {
    Zsh,
    Bash,
    /// 自己当会话的头。
    Direct,
}

/// 系统里有没有 `name`（测试的 `PATH` 只有 `/usr/bin:/bin`）。
pub(crate) fn has(name: &str) -> bool {
    ["/usr/bin", "/bin"]
        .iter()
        .any(|dir| std::path::Path::new(dir).join(name).is_file())
}

/// 系统里有 `name`，而且 shell 集成的钩子在它上面跑得了：bash 的钩子要 4.4 起（`bind -x` 里的 `READLINE_LINE`、`${PS1@P}`），
/// macOS 自带的 `/bin/bash` 是 3.2，上面整份钩子都跑不了，照没装算。别的照 [`has`]。
pub(crate) fn hookable(name: &str) -> bool {
    if name != "bash" {
        return has(name);
    }
    ["/usr/bin", "/bin"]
        .iter()
        .map(|dir| std::path::Path::new(dir).join(name))
        .find(|path| path.is_file())
        .is_some_and(|bash| {
            std::process::Command::new(bash)
                .args([
                    "-c",
                    "(( BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] >= 404 ))",
                ])
                .status()
                .is_ok_and(|status| status.success())
        })
}

/// 一次：照 `outer` 起 litemiyu，打一句话，模型调 `shell`（参数 `arguments`），等回答 `answer`。交回会话、litemiyu 的进程号、
/// 模型收到的请求。
pub(crate) struct Run {
    pub session: Session,
    pub pid: u32,
    pub server: crate::support::Served,
}

impl Drop for Run {
    /// 外面有一层 shell 的，会话收尾只杀那层 shell，litemiyu 还在：这里先杀掉它（它起的命令跟着看门的进程没）。
    fn drop(&mut self) {
        if let Some(pid) = i32::try_from(self.pid)
            .ok()
            .and_then(rustix::process::Pid::from_raw)
        {
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        }
    }
}

/// 照 `outer` 起会话（外面有一层 shell 的只起到那层 shell 的提示符，提示符换成 `SH$ `，litemiyu 还没起），假模型照先后回
/// `bodies`，另设 `env`。
pub(crate) fn shell_up(
    outer: Outer,
    bodies: Vec<String>,
    env: Vec<(&'static str, &'static str)>,
) -> (Session, crate::support::Served) {
    let server = served(bodies);
    let script = match outer {
        Outer::Zsh => Some(IN_ZSH),
        Outer::Bash => Some(IN_BASH),
        Outer::Direct => None,
    };
    let options = Options {
        stdin: script,
        env,
        ..Options::default()
    };
    let session = Session::start_with(&server.base_url, &[], &options);
    if script.is_some() {
        // 等外面的 shell 打出提示符（zsh -f 的以 `% ` 结尾，bash 的以 `$ ` 结尾）再敲。
        session.wait_until("外面的 shell 的提示符", |s| {
            let raw = s.raw();
            crate::support::contains(&raw, b"% ") || crate::support::contains(&raw, b"$ ")
        });
        let mark = session.raw().len();
        session.type_text("PS1='SH$ '");
        session.press_enter();
        session.wait_until("换好的提示符", |s| {
            crate::support::contains(&s.raw()[mark..], b"SH$ ")
        });
    }
    (session, server)
}

fn start(outer: Outer, arguments: &str, replies: Vec<String>) -> Run {
    start_with(outer, arguments, replies, Vec::new())
}

/// 同 [`start`]，另设 `env`。
pub(crate) fn start_with(
    outer: Outer,
    arguments: &str,
    replies: Vec<String>,
    env: Vec<(&'static str, &'static str)>,
) -> Run {
    let mut bodies = vec![calls("shell", arguments)];
    bodies.extend(replies);
    let (session, server) = shell_up(outer, bodies, env);
    if outer != Outer::Direct {
        session.type_text("\"$LM\"");
        session.press_enter();
    }
    session.wait_for("❯", "输入框");
    let pid = litemiyu_pid(&session);
    Run {
        session,
        pid,
        server,
    }
}

/// litemiyu 的进程号：直接起的是会话的进程本身；外面有一层 shell 的，是那层 shell 起的、命令行里有 `litemiyu` 的那一个。
pub(crate) fn litemiyu_pid(session: &Session) -> u32 {
    let top = session.pid().expect("有进程号");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let table = crate::support::process::table();
        // 直接起的：会话的进程自己就是 litemiyu。
        if table
            .iter()
            .any(|(pid, _, line)| *pid == top && line.contains("litemiyu"))
        {
            return top;
        }
        if let Some((pid, _, _)) = table
            .iter()
            .find(|(_, ppid, line)| *ppid == top && line.contains("litemiyu"))
        {
            return *pid;
        }
        assert!(
            Instant::now() < deadline,
            "找不到 litemiyu 的进程：{table:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// 进程的状态（`ps -o stat=` 的第一个字：`T` 是停住了，`Z` 是退出了没收尸）；没有了的是 `None`。
pub(crate) fn state(pid: u32) -> Option<char> {
    let out = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().chars().next()
}

/// 终端在不在原始模式（不回显、不攒整行）：照 litemiyu 的标准输入那个伪终端读（Linux 上照 `/proc/<号>/fd/0` 开它，不当
/// 控制终端）。别的系统上读不到，交回 `None`（按键的检查已经管着：不在原始模式时打的字到不了输入框）。
fn raw_mode(pid: u32) -> Option<bool> {
    use std::os::unix::fs::OpenOptionsExt;
    let device = std::fs::read_link(format!("/proc/{pid}/fd/0")).ok()?;
    let flags = rustix::fs::OFlags::NOCTTY | rustix::fs::OFlags::NONBLOCK;
    let tty = std::fs::File::options()
        .read(true)
        .custom_flags(i32::try_from(flags.bits()).ok()?)
        .open(device)
        .ok()?;
    let modes = rustix::termios::tcgetattr(&tty).ok()?;
    let local = modes.local_modes;
    Some(
        !local.contains(rustix::termios::LocalModes::ICANON)
            && !local.contains(rustix::termios::LocalModes::ECHO),
    )
}

/// 命令做完、回答出来以后：litemiyu 没停住、没退出，按键、鼠标有回应，屏幕上没有外面 shell 的字和花掉的鼠标上报，终端还在
/// 原始模式。`what` 写进报错。
pub(crate) fn still_usable(run: &Run, what: &str) {
    let Run { session, pid, .. } = run;
    // 先动一下鼠标、再打字：litemiyu 被停住、终端回到外面的 shell 的话，鼠标上报会当成字回显出来（`35;10;10M`），打的字到不了
    // 输入框。
    session.press(b"\x1b[<35;10;10M");
    session.type_text("abc");
    session.wait_for("❯ abc", &format!("{what}：做完以后打的字上了输入框"));
    let screen = session.screen();
    assert_ne!(
        state(*pid),
        Some('T'),
        "{what}：litemiyu 被停住了：\n{screen}"
    );
    assert!(
        !matches!(state(*pid), None | Some('Z')),
        "{what}：litemiyu 退出了：\n{screen}"
    );
    for garbage in ["suspended", "Stopped", "SH$", "35;10;10M", "[<35"] {
        assert!(
            !screen.contains(garbage),
            "{what}：屏幕上有「{garbage}」：\n{screen}"
        );
    }
    if let Some(raw) = raw_mode(*pid) {
        assert!(raw, "{what}：终端不在原始模式了：\n{screen}");
    }
    // 回车把这一句交出去以前删掉：只看到按键能删字（还在读、还在认）。
    session.press(b"\x7f\x7f\x7f");
    session.wait_until(&format!("{what}：删得掉打的字"), |s| {
        !s.screen().contains("❯ abc")
    });
}

/// 跑 `command`（`timeout` 毫秒，0 的照默认）：模型收到结果以后说「好的。」。交回这一次（`still_usable` 已经查过）。
fn runs(outer: Outer, command: &str, timeout: u64) -> Run {
    let mut arguments = serde_json::json!({ "command": command, "description": "T" });
    if timeout > 0 {
        arguments["timeout"] = timeout.into();
    }
    let run = start(outer, &arguments.to_string(), vec![says(&["好的。"])]);
    run.session.type_text("go");
    run.session.press_enter();
    run.session
        .wait_for("好的。", &format!("{outer:?} {command}：回答"));
    still_usable(&run, &format!("{outer:?} {command}"));
    run
}

/// 模型拿到的这一条命令的结果。
fn result(run: &Run) -> String {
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

/// 这一种起法要的 shell 在不在。
fn outer_present(outer: Outer) -> bool {
    match outer {
        Outer::Zsh => has("zsh"),
        Outer::Bash => has("bash"),
        Outer::Direct => true,
    }
}

const ALL: [Outer; 3] = [Outer::Zsh, Outer::Bash, Outer::Direct];

/// 用户碰到的那一种：`zsh -lic`，命令照常跑完、输出照常拿到（不卡到时限）。
#[test]
fn zsh_lic_neither_stops_us_nor_loses_its_output() {
    if !has("zsh") {
        return;
    }
    for outer in ALL.into_iter().filter(|o| outer_present(*o)) {
        let begun = Instant::now();
        let run = runs(outer, "zsh -lic 'sleep 1; echo OUT-OK'", 0);
        assert_eq!(result(&run), "OUT-OK\n", "{outer:?}：命令的输出");
        assert!(
            begun.elapsed() < Duration::from_secs(60),
            "{outer:?}：命令没卡到时限"
        );
        let run = runs(outer, "zsh -lic true", 0);
        assert_eq!(result(&run), "No output\n", "{outer:?}：zsh -lic true");
    }
}

#[test]
fn interactive_zsh_does_not_stop_us() {
    if !has("zsh") {
        return;
    }
    for outer in ALL.into_iter().filter(|o| outer_present(*o)) {
        runs(outer, "zsh -i -c true", 0);
        let run = runs(outer, "zsh -i -c 'sleep 1'", 0);
        assert_eq!(result(&run), "No output\n", "{outer:?}");
    }
}

/// 交互式的 bash：litemiyu 照常。原来 bash 不在前台时自己停住、等人 `fg`（bash 的作业控制就是这样），命令到时限挪到后台；命令
/// 起在新的会话里以后（2026-11-27 帮手五十九）它没有终端、照常跑完，见 [`bash_lic_finishes_with_its_output`]。
#[test]
fn interactive_bash_does_not_stop_us() {
    if !has("bash") {
        return;
    }
    for outer in ALL.into_iter().filter(|o| outer_present(*o)) {
        runs(outer, "bash -i -c true", 2000);
        runs(outer, "bash -lic 'echo OUT-OK'", 2000);
    }
}

/// 模型照「用户平时的环境」爱用 `bash -lic`：命令要照常跑完、输出照常拿到。交互式的 bash 不在终端的前台就把自己停住，命令
/// 还开得了我们的终端就躲不开；第二层（命令起在新的会话里，2026-11-27 帮手五十九）以后它开不了终端、照常跑完。
#[test]
fn bash_lic_finishes_with_its_output() {
    if !has("bash") {
        return;
    }
    for outer in ALL.into_iter().filter(|o| outer_present(*o)) {
        let run = runs(outer, "bash -lic 'echo OUT-OK'", 0);
        assert!(
            result(&run).ends_with("OUT-OK\n"),
            "{outer:?}：{}",
            result(&run)
        );
    }
}

#[test]
fn interactive_fish_does_not_stop_us() {
    if !has("fish") {
        return;
    }
    for outer in ALL.into_iter().filter(|o| outer_present(*o)) {
        runs(outer, "fish -i -c true", 0);
    }
}

/// 打开 `/dev/tty` 改终端模式（`stty sane`）：litemiyu 的终端模式不变。原来命令在后台组里被停住、到时限挪到后台；命令起在新的
/// 会话里以后开不了 `/dev/tty`，当场失败（`new_session.rs`）。
#[test]
fn a_command_changing_the_terminal_modes_does_not_stop_us() {
    let flag = if cfg!(target_os = "linux") {
        "-F"
    } else {
        "-f"
    };
    let command = format!("stty {flag} /dev/tty sane; echo OUT-OK");
    for outer in ALL.into_iter().filter(|o| outer_present(*o)) {
        runs(outer, &command, 2000);
    }
}

/// 打开 `/dev/tty` 读：不卡住我们、不偷走按键（`still_usable` 打的字照样到了输入框）。原来到时限挪到后台；命令起在新的会话里
/// 以后开不了 `/dev/tty`，当场失败（`new_session.rs`）。
#[test]
fn a_command_reading_the_terminal_neither_hangs_us_nor_steals_keys() {
    for outer in ALL.into_iter().filter(|o| outer_present(*o)) {
        let run = runs(outer, "sh -c 'read x </dev/tty; echo READ=$x'", 2000);
        assert!(
            !result(&run).contains("READ=abc"),
            "{outer:?}：按键被命令读走了"
        );
    }
}

/// 后台命令（jobs 那一路）里的 `zsh -lic`：做完、叫醒会话以后照常。
#[test]
fn a_background_zsh_lic_does_not_stop_us() {
    if !has("zsh") {
        return;
    }
    for outer in ALL.into_iter().filter(|o| outer_present(*o)) {
        let arguments = r#"{"command":"zsh -lic 'sleep 1; echo OUT-OK'","description":"T","run_in_background":true}"#;
        let run = start(
            outer,
            arguments,
            vec![says(&["放到后台了。"]), says(&["好的。"])],
        );
        run.session.type_text("go");
        run.session.press_enter();
        run.session
            .wait_for("好的。", &format!("{outer:?}：后台命令做完以后的回答"));
        still_usable(&run, &format!("{outer:?} 后台的 zsh -lic"));
    }
}
