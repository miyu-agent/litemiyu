//! macOS 上读钥匙串的子进程不留下来（KL-1，2026-12-10 帮手一百八十二，`lm2-core/src/setup/tls/keychain.rs`）。
//!
//! 借来的 Mac 上跑整套测试，收尾时看到过这种子进程停在那里（`ps` 的状态是 `T`，栈停在 `dyld` 里）：它原来和 litemiyu 同组，
//! 刚起来时那一组被整组停下（`Ctrl+Z`；外面有带作业控制的 shell、工具起的命令拿走终端前台时整组收到的 `SIGTTIN`），litemiyu 随后被
//! 杀掉，没有人再给那一组发 `SIGCONT`，它就一直停着。现在它自成一组，起来满十秒还没退的自己退。

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::foreground::{Outer, Run, has, litemiyu_pid, shell_up, state};
use crate::support::process::descendants;

/// 假的读钥匙串的程序：一直不交回（起的一方等五秒到点杀掉它）。路径固定（`Options::env` 只收 `'static` 的字），只有这一条测试用。
const SLOW: &str = concat!(env!("CARGO_TARGET_TMPDIR"), "/keychain-slow");

/// 外面一层带作业控制的 bash 里起全屏界面，读钥匙串的子进程（假的，一直不交回）还在时按 `Ctrl+Z`：litemiyu 停了，子进程不跟着停。
/// 原来同组，整组停下；这时 litemiyu 被杀掉的话它一直停着。
#[test]
fn ctrl_z_stops_litemiyu_but_not_the_keychain_child() {
    if !has("bash") {
        return;
    }
    let script = Path::new(SLOW);
    if !script.is_file() {
        use std::os::unix::fs::PermissionsExt;
        let part = script.with_extension(format!("{}", std::process::id()));
        std::fs::write(&part, "#!/bin/sh\nwhile :; do sleep 1; done\n").expect("写得进");
        std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755))
            .expect("改得了权限");
        std::fs::rename(&part, script).expect("改得了名");
    }
    let (session, server) = shell_up(
        Outer::Bash,
        Vec::new(),
        vec![("LITEMIYU_TEST_KEYCHAIN_PROGRAM", SLOW)],
    );
    session.type_text("\"$LM\"");
    session.press_enter();
    session.wait_for("❯", "输入框");
    let pid = litemiyu_pid(&session);
    let run = Run {
        session,
        pid,
        server,
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    let child = loop {
        if let Some((child, _)) = descendants(pid)
            .into_iter()
            .find(|(_, line)| line.contains(SLOW))
        {
            break child;
        }
        assert!(Instant::now() < deadline, "没看到读钥匙串的子进程");
        std::thread::sleep(Duration::from_millis(20));
    };
    let _gone = Gone(child);
    run.session.type_text("\x1a");
    let deadline = Instant::now() + Duration::from_secs(10);
    while state(pid) != Some('T') {
        assert!(Instant::now() < deadline, "litemiyu 没停：{:?}", state(pid));
        std::thread::sleep(Duration::from_millis(20));
    }
    // 整组的停止信号是一起送到的；多等一会儿再看。
    std::thread::sleep(Duration::from_millis(300));
    assert_ne!(state(child), Some('T'), "读钥匙串的子进程跟着停住了");
}

/// 收尾时杀掉假的子进程（litemiyu 停着，到不了它五秒的期限）。
struct Gone(u32);

impl Drop for Gone {
    fn drop(&mut self) {
        if let Some(pid) = i32::try_from(self.0)
            .ok()
            .and_then(rustix::process::Pid::from_raw)
        {
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        }
    }
}

/// 真的读钥匙串的子进程，起的一方一直不读它的输出（也不关读的那一头，同 litemiyu 被杀掉、那一头却被别的进程拿着）：交回的
/// 证书比管道装得下的多（系统的根证书一百多张，十几万字节），它停在写上；满十秒自己退，不一直留着。
#[test]
fn a_keychain_child_nobody_reads_ends_itself() {
    let home = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("keychain-unread-{}", std::process::id()));
    std::fs::create_dir_all(&home).expect("建得了目录");
    let mut child = Command::new(env!("CARGO_BIN_EXE_litemiyu"))
        .arg("__litemiyu_keychain")
        .env_clear()
        .env("HOME", &home)
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("起得来");
    let held = child.stdout.take();
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("看得了") {
            break status;
        }
        if started.elapsed() > Duration::from_secs(30) {
            drop(child.kill());
            drop(child.wait());
            panic!("三十秒了还在");
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    drop(held);
    drop(std::fs::remove_dir_all(&home));
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(
        status.signal(),
        Some(rustix::process::Signal::KILL.as_raw()),
        "写不出去时到点自己退：{status:?}"
    );
    assert!(
        started.elapsed() >= Duration::from_secs(9),
        "到点以前不退：{:?}",
        started.elapsed()
    );
}
