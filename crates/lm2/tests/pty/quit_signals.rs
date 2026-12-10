//! 全屏界面收到要结束的信号（2026-11-27 帮手四十七）：先还原终端（回显、行缓冲开回来，离开备用屏，
//! 光标显示），再在总期限里收尾，到点照退；退出码照 shell 的惯例（SIGTERM 143、SIGHUP 129、SIGINT 130）；收尾时再来一个直接退。
//! 这一步以前全屏不接这几个信号，照系统默认当场结束：伪终端停在原始模式、留在备用屏里（帮手三十二量过）。
//!
//! 程序由一段 `/bin/sh` 起（[`WRAP`]）：程序退出以后它把退出码写进临时目录、换成一个 `sleep` 拿着伪终端，测试再照设备名用
//! `stty` 读伪终端的 termios（伪终端还开着才读得到）。信号只发给程序本身（照进程表找 `sh` 的那个子进程，不照名字找）。
//!
//! 卡住落盘用的不是掐时间：会话目录里的 `meta.json` 换成一个同名的命名管道（`store/meta.rs` 收尾时原地盖写它，2026-11-27
//! 帮手五十六以前是先写旁边的 `meta.json.tmp`），收尾时写它的那一下打开就一直等着（没人来读），程序只能照期限退。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use lm2_testkit::{Piece, Reply};

use crate::replies::says;
use crate::support::{Options, Session, served_replies};

/// 起程序的那一段 `sh`：程序是 `$0`，命令行是 `"$@"`；退出码写进 `../exit-code`，然后换成 `sleep` 拿着伪终端（测试放下窗口时
/// 杀掉它）。
const WRAP: &str = "\"$0\" \"$@\"; echo $? > ../exit-code; exec sleep 60";

/// 等程序退出最多多久：收尾的总期限是 1 秒，这里放得很宽，机器忙的时候也不误报；卡住的（这一步以前一直不退的）等满了报。
const EXIT_WAIT: Duration = Duration::from_secs(30);

/// 伪终端里跑着的程序：窗口、程序本身的进程号、伪终端的设备名。
struct Running {
    session: Session,
    pid: u32,
    tty: String,
}

/// 照 `replies` 起一个窗口（`env` 是另设的环境变量），等到输入框。
fn launch(
    replies: Vec<Reply>,
    env: Vec<(&'static str, &'static str)>,
) -> (Running, crate::support::Served) {
    let server = served_replies(replies);
    let options = Options {
        stdin: Some(WRAP),
        env,
        ..Options::default()
    };
    let session = Session::launch_with(
        Some(&crate::cli::config(&server.base_url)),
        &[],
        &[],
        &options,
    );
    session.wait_for("❯", "输入框");
    let sh = session.pid().expect("窗口有进程号");
    let pid = crate::support::process::table()
        .into_iter()
        .find(|(_, parent, line)| *parent == sh && line.contains("litemiyu"))
        .map(|(pid, _, _)| pid)
        .expect("找得到 sh 起的程序");
    let tty = std::process::Command::new("ps")
        .args(["-o", "tty=", "-p", &pid.to_string()])
        .output()
        .expect("ps 跑得了");
    let tty = format!("/dev/{}", String::from_utf8_lossy(&tty.stdout).trim());
    (Running { session, pid, tty }, server)
}

impl Running {
    /// 给程序本身发 `signal`（`TERM`、`HUP`、`INT`）。
    fn kill(&self, signal: &str) {
        let sent = std::process::Command::new("kill")
            .args([&format!("-{signal}"), &self.pid.to_string()])
            .status()
            .expect("跑得了 kill");
        assert!(sent.success(), "发不了 SIG{signal}");
    }

    /// 等程序退出（`sh` 写下了退出码），交回退出码；[`EXIT_WAIT`] 内没退的报。
    fn exit_code(&self) -> i32 {
        let file = self.session.work().join("../exit-code");
        let deadline = Instant::now() + EXIT_WAIT;
        loop {
            if let Ok(text) = std::fs::read_to_string(&file)
                && text.ends_with('\n')
            {
                return text.trim().parse().expect("退出码是个数");
            }
            assert!(
                Instant::now() < deadline,
                "{EXIT_WAIT:?} 内没退出：\n{}",
                self.session.screen()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// 伪终端的 termios 里回显、行缓冲（规范模式）开着没有（`stty -a`）。
    fn echo_and_canonical(&self) -> (bool, bool) {
        let flag = if cfg!(target_os = "linux") {
            "-F"
        } else {
            "-f"
        };
        let out = std::process::Command::new("stty")
            .args(["-a", flag, &self.tty])
            .output()
            .expect("stty 跑得了");
        assert!(out.status.success(), "stty 读不了 {}：{out:?}", self.tty);
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let has = |word: &str| {
            text.split(|c: char| c.is_whitespace() || c == ';')
                .any(|token| token == word)
        };
        (has("echo"), has("icanon"))
    }

    /// 输出里最后一次是离开了备用屏、光标是显示着的。
    fn left_the_screen(&self) -> (bool, bool) {
        let raw = self.session.raw();
        let last = |needle: &[u8]| raw.windows(needle.len()).rposition(|w| w == needle);
        let left = last(b"\x1b[?1049l") > last(b"\x1b[?1049h");
        let shown = last(b"\x1b[?25h") > last(b"\x1b[?25l");
        (left, shown)
    }

    /// 会话目录（数据目录下有 `meta.json` 的、不是子代理的那一个）。
    fn session_dir(&self) -> PathBuf {
        let sessions = crate::support::paths::Paths::under(self.session.data()).sessions();
        let deadline = Instant::now() + EXIT_WAIT;
        loop {
            let found = std::fs::read_dir(&sessions).ok().and_then(|dir| {
                dir.flatten()
                    .map(|entry| entry.path())
                    .find(|path| path.join("meta.json").exists())
            });
            if let Some(dir) = found {
                return dir;
            }
            assert!(Instant::now() < deadline, "没有会话目录");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// 写 `meta.json` 的那一下卡住：把它换成一个同名的命名管道（这时一轮正在跑，没有别的在写它）。
    fn stick_saving(&self) -> PathBuf {
        let meta = self.session_dir().join("meta.json");
        std::fs::remove_file(&meta).expect("删得掉 meta.json");
        let made = std::process::Command::new("mkfifo")
            .arg(&meta)
            .status()
            .expect("mkfifo 跑得了");
        assert!(made.success(), "建不了命名管道");
        meta
    }

    /// 同一个数据目录、工作目录里 `-c` 重开，说一句、等到 `answer`。
    fn reopen_and_talk(&self, answer: &str) {
        let data = self.session.data().to_path_buf();
        let home = data.parent().expect("在临时目录里").join("home");
        let again = Session::spawn_at(
            (data, home, self.session.work()),
            &["-c"],
            &Options::default(),
        );
        again.wait_for("❯", "重开以后的输入框");
        again.type_text("还在吗");
        again.press_enter();
        again.wait_for(answer, "重开以后说一句的回答");
    }
}

/// 会话日志（`*.jsonl`）每一份最后一行都完整（以换行结尾、读得懂）。
fn logs_complete(data: &Path) {
    let sessions = crate::support::paths::Paths::under(data).sessions();
    let mut seen = 0;
    for dir in std::fs::read_dir(&sessions).expect("有会话目录").flatten() {
        for file in std::fs::read_dir(dir.path())
            .expect("读得了会话目录")
            .flatten()
        {
            let path = file.path();
            if path.extension().is_none_or(|e| e != "jsonl") {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("读得了日志");
            assert!(text.ends_with('\n'), "{} 最后一行不完整", path.display());
            for line in text.lines() {
                assert!(
                    serde_json::from_str::<serde_json::Value>(line).is_ok(),
                    "{} 有一行读不懂：{line}",
                    path.display()
                );
            }
            seen += 1;
        }
    }
    assert!(seen > 0, "一份日志都没有");
}

/// 一段说到一半就停住的回答（流式中）。
fn half_then_stall(text: &str) -> Reply {
    let event = format!(
        "data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"content\":{}}},\"finish_reason\":null}}]}}\n\n",
        serde_json::json!(text)
    );
    Reply::stream(vec![Piece::Bytes(event.into_bytes()), Piece::Stall])
}

/// 一轮在跑一条前台命令（`sh -c 'sleep 30'`：顶层不是 `sleep`，前台照跑；修坏了也在 30 秒里自己结束）。
fn foreground_command() -> Reply {
    let args =
        serde_json::json!({"command": "sh -c 'sleep 30'", "description": "Wait"}).to_string();
    crate::cli::stream(crate::replies::calls("shell", &args))
}

/// 照 `signal` 退以后核对：退出码、终端还原了、日志完整、不留进程、重开能接着说。
fn quits_cleanly(running: &Running, signal: &str, code: i32, before: &[(u32, String)]) {
    running.kill(signal);
    assert_eq!(running.exit_code(), code, "SIG{signal} 的退出码");
    assert_eq!(
        running.echo_and_canonical(),
        (true, true),
        "SIG{signal} 以后回显、行缓冲开回来了"
    );
    assert_eq!(
        running.left_the_screen(),
        (true, true),
        "SIG{signal} 以后离开了备用屏、光标显示"
    );
    logs_complete(running.session.data());
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut left = crate::support::process::still_running(before);
    while !left.is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
        left = crate::support::process::still_running(before);
    }
    assert!(left.is_empty(), "SIG{signal} 以后还留着：{left:?}");
}

#[test]
fn sigterm_while_streaming_restores_the_terminal_and_the_session_reopens() {
    let (running, _server) = launch(
        vec![
            half_then_stall("一半的回答"),
            crate::cli::stream(says(&["接着说好了"])),
        ],
        vec![],
    );
    running.session.type_text("说一段");
    running.session.press_enter();
    running.session.wait_for("一半的回答", "流式出了一半");
    let before = crate::support::process::descendants(running.pid);
    quits_cleanly(&running, "TERM", 143, &before);
    running.reopen_and_talk("接着说好了");
}

#[test]
fn sighup_while_a_foreground_command_runs_restores_the_terminal_and_leaves_nothing() {
    let (running, _server) = launch(
        vec![
            foreground_command(),
            crate::cli::stream(says(&["接着说好了"])),
        ],
        vec![],
    );
    running.session.type_text("跑一下");
    running.session.press_enter();
    let deadline = Instant::now() + EXIT_WAIT;
    let before = loop {
        let mine = crate::support::process::descendants(running.pid);
        if mine.iter().any(|(_, line)| line.contains("sleep 30")) {
            break mine;
        }
        assert!(
            Instant::now() < deadline,
            "前台命令没起来：\n{}",
            running.session.screen()
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    quits_cleanly(&running, "HUP", 129, &before);
    running.reopen_and_talk("接着说好了");
}

#[test]
fn sigint_from_elsewhere_after_a_turn_restores_the_terminal() {
    let (running, _server) = launch(
        vec![
            crate::cli::stream(says(&["好。"])),
            crate::cli::stream(says(&["接着说好了"])),
        ],
        vec![],
    );
    running.session.type_text("说一句");
    running.session.press_enter();
    running.session.wait_for("好。", "答完");
    let before = crate::support::process::descendants(running.pid);
    quits_cleanly(&running, "INT", 130, &before);
    running.reopen_and_talk("接着说好了");
}

#[test]
fn closing_stops_at_the_deadline_when_saving_is_stuck() {
    let (running, _server) = launch(vec![half_then_stall("一半的回答")], vec![]);
    running.session.type_text("说一段");
    running.session.press_enter();
    running.session.wait_for("一半的回答", "流式出了一半");
    let stuck = running.stick_saving();
    running.kill("TERM");
    assert_eq!(running.exit_code(), 143, "到点照退");
    assert_eq!(
        running.echo_and_canonical(),
        (true, true),
        "回显、行缓冲开回来了"
    );
    assert_eq!(
        running.left_the_screen(),
        (true, true),
        "离开了备用屏、光标显示"
    );
    // 没人读过那个命名管道：程序没有等它写完，是到点退的。
    assert!(
        !running.session_dir().join("meta.json").is_file(),
        "管道还是管道"
    );
    assert!(stuck.exists(), "管道还在");
    logs_complete(running.session.data());
}

#[test]
fn a_second_signal_quits_at_once_while_closing_is_stuck() {
    // 期限放到一分钟：一分钟以内退了的，是第二次信号退的，不是到点退的。
    let (running, _server) = launch(
        vec![half_then_stall("一半的回答")],
        vec![("LITEMIYU_TEST_QUIT_BY_MS", "60000")],
    );
    running.session.type_text("说一段");
    running.session.press_enter();
    running.session.wait_for("一半的回答", "流式出了一半");
    running.stick_saving();
    running.kill("TERM");
    // 头一次：先还原了终端，接着卡在写 `meta.json` 上。
    running
        .session
        .wait_for_raw(b"\x1b[?1049l", "头一次信号以后还原终端");
    running.kill("TERM");
    assert_eq!(running.exit_code(), 143, "第二次直接退");
    assert_eq!(
        running.echo_and_canonical(),
        (true, true),
        "回显、行缓冲开回来了"
    );
}

#[test]
fn a_second_signal_is_ended_by_the_kernel_when_no_thread_of_ours_sees_it() {
    // 读按键的线程不等信号（测试的口子），演内存饿到极点、程序自己的线程都排不上：头一次信号没人办，第二次由处理函数照系统默认
    // 的动作结束（2026-11-28 帮手四十九）。这一步以前第二次也要那条线程看到，一直不退。发两种信号：同一种连着发，头一次还没递到
    // 时内核会把两次并成一次。
    let (running, _server) = launch(
        vec![half_then_stall("一半的回答")],
        vec![("LITEMIYU_TEST_SIGNALS_UNSEEN", "1")],
    );
    running.session.type_text("说一段");
    running.session.press_enter();
    running.session.wait_for("一半的回答", "流式出了一半");
    running.kill("TERM");
    running.kill("HUP");
    let code = running.exit_code();
    assert!(
        code == 143 || code == 129,
        "第二次信号照默认动作结束：{code}"
    );
}

#[test]
fn a_sigterm_while_the_editor_is_open_closes_the_editor_and_quits() {
    // 外部编辑器开着时主线程在等它、读按键的线程停着：这一步以前信号要等编辑器退出才办（2026-11-28 帮手四十九）。编辑器那头
    // 按的 `Ctrl+C`（发给整个进程组的 SIGINT）照旧不算。
    let (running, _server) = launch(
        vec![],
        // `exec`：编辑器就是这一个进程（同 vim 这些），`#` 把后面接的文件名注释掉。
        vec![
            ("VISUAL", "exec sleep 4711 #"),
            ("EDITOR", "exec sleep 4711 #"),
        ],
    );
    running.session.press(b"\x07");
    let editor = || {
        crate::support::process::descendants(running.pid)
            .into_iter()
            .filter(|(_, line)| line.contains("sleep 4711"))
            .collect::<Vec<_>>()
    };
    crate::cli::until("编辑器开起来了", || !editor().is_empty());
    let opened = editor();
    running.kill("INT");
    running.kill("INT");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        crate::support::process::still_running(&[(running.pid, "litemiyu".into())]).len(),
        1,
        "编辑器那头的 Ctrl+C 不算"
    );
    running.kill("TERM");
    assert_eq!(running.exit_code(), 143, "照收到 SIGTERM 退出");
    assert_eq!(
        running.echo_and_canonical(),
        (true, true),
        "回显、行缓冲开回来了"
    );
    assert_eq!(
        running.left_the_screen(),
        (true, true),
        "离开了备用屏、光标显示"
    );
    crate::cli::until("编辑器跟着结束了", || {
        crate::support::process::still_running(&opened).is_empty()
    });
}
