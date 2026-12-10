//! 服务不读它的标准输入时，一次大过管道缓冲（Linux 64 KiB）的请求不能把调的线程永远卡在写上（2026-11-28 审计第 10 条）：到了
//! 调用的时限、调的一方停了，都要当场回来，这个服务照「断了」办；收尾（[`super::stdio::Pipe::finish`]）也不能被正卡着的写挡住；
//! 别的服务照常。改之前第一条在写上一直睡下去。
//!
//! 假服务是 `/bin/sh`：「聋的」只读一行就去睡（同步、单线程的服务卡在一个长命令上），「答的」每读一行回一个空结果。

use crate::mpsc;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::failed::Failed;
use super::json::J;
use super::stdio::{Launch, Pipe};

/// 只读一行，之后再也不读（睡 60 秒：改之前测试红了留下的进程也会自己没）。
const DEAF: &str = "read -r line; sleep 60";
/// 每读一行回一个空结果。
const ANSWERS: &str = r#"while IFS= read -r line; do
  id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  [ -n "$id" ] && printf '{"jsonrpc":"2.0","id":%s,"result":{"ok":true}}\n' "$id"
done"#;

#[optimize(size)]
fn dir(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test"
    ))
    .join(format!("mcp-stuck-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[optimize(size)]
fn spawn(dir: &std::path::Path, script: &str) -> Arc<Pipe> {
    let launch = Launch {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        env: Vec::new(),
    };
    let log = dir.join("stderr");
    Arc::new(Pipe::spawn(&launch, &dir.join("work"), &log).expect("起得了"))
}

/// 一次工具调用的参数：两百多 kB 的中文（三倍于管道的缓冲），头尾也是多字节的字。
#[optimize(size)]
fn big() -> J {
    let text = format!("😀{}尾", "很长的参数：经 MCP 写一份文件。".repeat(9000));
    J::obj()
        .with("name", J::str_of("write"))
        .with("arguments", J::obj().with("text", J::str_of(&text)))
}

/// 「聋的」服务读走头一行：先发一个小请求让它读掉（它读完这一行就不再读），之后的才写不进去。
#[optimize(size)]
fn deafen(pipe: &Pipe) {
    let never = || false;
    let got = pipe.ask(
        "ping",
        J::obj(),
        Some(Duration::from_millis(100)),
        &never,
        false,
    );
    assert_eq!(got.err(), Some(Failed::TimedOut));
}

/// 在另一条线程上调一次，交回接结果的一头。
#[optimize(size)]
fn ask_aside(
    pipe: &Arc<Pipe>,
    wait: Option<Duration>,
    stop: Arc<AtomicBool>,
) -> mpsc::Receiver<Result<J, Failed>> {
    let (tx, rx) = mpsc::channel();
    let pipe = Arc::clone(pipe);
    std::thread::Builder::new()
        .name("mcp-stuck-call".into())
        .spawn(move || {
            let stop = move || stop.load(Ordering::SeqCst);
            let _ = tx.send(pipe.ask("tools/call", big(), wait, &stop, true));
        })
        .expect("起得了线程");
    rx
}

#[test]
#[optimize(size)]
fn a_big_call_to_a_server_that_stopped_reading_times_out_and_counts_as_closed() {
    let dir = dir("timeout");
    let pipe = spawn(&dir, DEAF);
    let never = || false;
    let first = pipe.ask(
        "tools/call",
        J::obj().with("name", J::str_of("slow")),
        Some(Duration::from_millis(200)),
        &never,
        true,
    );
    assert_eq!(first.err(), Some(Failed::TimedOut), "头一次照时限回来");
    let started = Instant::now();
    let got = ask_aside(
        &pipe,
        Some(Duration::from_millis(300)),
        Arc::new(AtomicBool::new(false)),
    )
    .recv_timeout(Duration::from_secs(5));
    let took = started.elapsed();
    match got {
        Ok(Err(Failed::TimedOut)) => {}
        Ok(other) => panic!("该照时限回来：{other:?}"),
        Err(_) => panic!("写不进去的请求五秒都没回来（卡在写上）"),
    }
    assert!(took < Duration::from_secs(3), "照时限回来，用了 {took:?}");
    assert!(!pipe.is_open(), "没写完的一行留在管子里：这条连接算断了");
    let quick = Instant::now();
    pipe.finish(Duration::ZERO);
    assert!(quick.elapsed() < Duration::from_secs(2), "收尾不等");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
#[optimize(size)]
fn stopping_a_call_stuck_on_writing_comes_back_at_once_and_other_servers_keep_working() {
    let dir = dir("stop");
    let deaf = spawn(&dir.join("deaf"), DEAF);
    let other = spawn(&dir.join("other"), ANSWERS);
    deafen(&deaf);
    let stop = Arc::new(AtomicBool::new(false));
    let got = ask_aside(&deaf, None, Arc::clone(&stop));
    assert!(
        got.recv_timeout(Duration::from_millis(300)).is_err(),
        "没时限、没停：一直等"
    );
    // 卡着的时候别的服务照常答。
    let never = || false;
    let answered = other.ask(
        "tools/call",
        big(),
        Some(Duration::from_secs(10)),
        &never,
        true,
    );
    assert!(answered.is_ok(), "别的服务照常：{answered:?}");
    let pressed = Instant::now();
    stop.store(true, Ordering::SeqCst);
    match got.recv_timeout(Duration::from_secs(5)) {
        Ok(Err(Failed::Stopped)) => {}
        Ok(other) => panic!("该照停下回来：{other:?}"),
        Err(_) => panic!("按了停五秒都没回来（卡在写上）"),
    }
    assert!(
        pressed.elapsed() < Duration::from_secs(1),
        "停下当场回来，用了 {:?}",
        pressed.elapsed()
    );
    assert!(!deaf.is_open(), "停下时没写完：算断了，下次再起");
    assert!(other.is_open());
    deaf.finish(Duration::ZERO);
    other.finish(Duration::ZERO);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
#[optimize(size)]
fn finishing_a_server_while_a_call_is_stuck_on_writing_does_not_wait_for_it() {
    let dir = dir("finish");
    let pipe = spawn(&dir, DEAF);
    deafen(&pipe);
    let got = ask_aside(&pipe, None, Arc::new(AtomicBool::new(false)));
    assert!(got.recv_timeout(Duration::from_millis(300)).is_err());
    let (done, finished) = mpsc::channel();
    let closing = Arc::clone(&pipe);
    std::thread::Builder::new()
        .name("mcp-stuck-finish".into())
        .spawn(move || {
            closing.finish(Duration::ZERO);
            let _ = done.send(());
        })
        .expect("起得了线程");
    assert!(
        finished.recv_timeout(Duration::from_secs(5)).is_ok(),
        "收尾被卡着的写挡住了"
    );
    assert!(
        matches!(
            got.recv_timeout(Duration::from_secs(5)),
            Ok(Err(Failed::Closed))
        ),
        "卡着的调用照断了回来"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// 这个进程里开着 `path` 的描述符有几个（照 `/proc/self/fd`）。
#[cfg(target_os = "linux")]
#[optimize(size)]
fn opened(path: &std::path::Path) -> usize {
    let Ok(want) = path.canonicalize() else {
        return 0;
    };
    std::fs::read_dir("/proc/self/fd")
        .map(|fds| {
            fds.flatten()
                .filter(|fd| std::fs::read_link(fd.path()).is_ok_and(|p| p == want))
                .count()
        })
        .unwrap_or(0)
}

/// 服务起了一个脱离了它那一组、拿着它的标准错误的后代（守护进程那一类）：收掉服务以后，读标准错误的那条线程不留着，日志文件
/// 不再开着（2026-11-30 帮手一百零四，复核第四节第 2 条：原来这条线程和日志、管子的描述符要等那个后代退出才放）。
#[cfg(target_os = "linux")]
#[test]
#[optimize(size)]
fn a_detached_descendant_holding_stderr_does_not_keep_the_log_reader() {
    let dir = dir("daemon");
    std::fs::create_dir_all(&dir).expect("建得了");
    let pidfile = dir.join("守护🙂.pid");
    let script = format!(
        "setsid sh -c 'echo $$ > \"$0\"; exec sleep 60' '{}' & echo 服务起来了🙂 >&2; exec cat >/dev/null",
        pidfile.display()
    );
    let pipe = spawn(&dir, &script);
    let log = dir.join("stderr");
    let deadline = Instant::now() + Duration::from_secs(20);
    let daemon = loop {
        let text = std::fs::read_to_string(&pidfile).unwrap_or_default();
        let logged = std::fs::read_to_string(&log).is_ok_and(|t| t.contains("服务起来了🙂"));
        if let (Ok(pid), true) = (text.trim().parse::<i32>(), logged) {
            break pid;
        }
        assert!(Instant::now() < deadline, "后代和日志没等到");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(opened(&log) > 0, "跑着时读标准错误的线程开着日志");
    pipe.finish(Duration::from_millis(500));
    // 收掉以后等它放下（最多 10 秒）；那个后代还活着。
    let deadline = Instant::now() + Duration::from_secs(10);
    while opened(&log) > 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let left = opened(&log);
    let gone = rustix::process::Pid::from_raw(daemon)
        .map(|pid| rustix::process::kill_process(pid, rustix::process::Signal::KILL));
    assert!(gone.is_some_and(|r| r.is_ok()), "后代收掉以前还活着");
    assert_eq!(left, 0, "服务收掉以后，日志不再开着");
    let _ = std::fs::remove_dir_all(dir);
}
