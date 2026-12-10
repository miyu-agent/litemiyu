//! 替模型、替配置起的子进程起在新的会话里（2026-11-27 帮手五十九，「工具起的命令抢了终端的前台」的
//! 第二层）：命令没有控制终端，抢不了我们的前台，开 `/dev/tty` 当场失败；交互式的 shell（`bash -lic`、`zsh -i`）知道自己没有
//! 终端，不做作业控制、照常跑完。命令在新的会话里自成一组（组号、会话号都是它自己的进程号）。
//!
//! 两种起法，三个系统上命令看到的一样：
//!
//! - 跳板（[`command`]，这个程序有跳板的入口、程序文件找得到时）：照旧 `posix_spawn` 起这个程序自己，头一个参数是 [`BOUNCE`]，
//!   程序一起来（`crates/lm2/src/main.rs` 的头一件事，[`bounce`]）就 `setsid`，再 `exec` 真正的命令。标准库的
//!   `CommandExt::setsid` 只在 glibc 上走 `posix_spawn`，我们发的 musl 和 macOS 上退回 `fork`，每条命令的开销随我们占的内存涨；
//!   跳板一直是 `vfork` 加两次 `exec`。起跳板时不设 `process_group`：跳板成了组长，`setsid` 会报 `EPERM`。
//! - 标准库的 `setsid`（没有跳板的入口：单元测试的程序；MCP 服务、ACP 的对方这些不常起的）。
//!
//! 跳板 `exec` 不了真正的命令时（程序不在了），照标准库的做法把错误码交回来：跳板的标准输入是一根管道的写端（命令的标准输入
//! 本来就是 `/dev/null`，跳板换回去），跳板把它挪到一个带 `CLOEXEC` 的号上；`exec` 成了这一头跟着关掉，起的一方读到结尾；没成的
//! 写进 4 个字节的错误码。起的一方（[`spawn`]）照它交回起不来的错误，和标准库自己起不来时一样。
//!
//! 整组结束（[`ended`]）：命令那一组的组号就是命令的进程号。命令退出以后、收尸以前组号一直占着（僵尸也占着），所以先看「退出了
//! 没有」而不收尸（`waitid` 带 `WNOWAIT`），整组杀掉、看门的收掉以后再收尸：组号不会在杀以前被别的进程用上。

use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// 跳板认的第一个参数：人不会这样敲，`--help` 里也没有。
pub(crate) const BOUNCE: &str = "__litemiyu_new_session";

/// 这个程序有跳板的入口（`main.rs` 调过 [`bounce`]）。单元测试的程序没有，退回标准库的 `setsid`。
static ENTRY: AtomicBool = AtomicBool::new(false);

/// 跳板（`crates/lm2/src/main.rs` 头一件事调）：命令行是 `<程序> __litemiyu_new_session <命令> <参数>…` 的，`setsid` 再 `exec`
/// 命令，`exec` 不了的把错误码写回给起它的一方、以 127 退出；别的命令行交回 `None`，照常往下走（顺带记下这个程序有跳板的入口）。
pub fn bounce() -> Option<ExitCode> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(OsStr::new(BOUNCE)) {
        ENTRY.store(true, Ordering::Relaxed);
        return None;
    }
    // 标准输入是交回错误码的那一头：挪到带 `CLOEXEC` 的号上，标准输入换回 `/dev/null`（只读，同标准库的 `Stdio::null`）。
    let report = rustix::io::fcntl_dupfd_cloexec(rustix::stdio::stdin(), 3).ok();
    let null = rustix::fs::open(
        "/dev/null",
        rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::CLOEXEC,
        rustix::fs::Mode::empty(),
    );
    let error = match null.and_then(rustix::stdio::dup2_stdin) {
        Err(e) => io::Error::from(e),
        Ok(()) => {
            // 起它时没有设进程组，这里不会是组长，`setsid` 不会失败。
            let _ = rustix::process::setsid();
            match args.next() {
                Some(program) => Command::new(program).args(args).exec(),
                None => io::Error::from(io::ErrorKind::InvalidInput),
            }
        }
    };
    if let Some(report) = report {
        let code = error.raw_os_error().unwrap_or(0);
        let _ = std::fs::File::from(report).write_all(&code.to_ne_bytes());
    }
    Some(ExitCode::from(127))
}

/// 测试的口子 `LITEMIYU_TEST_SAME_SESSION`（`crates/lm2/tests/pty/foreground_more.rs`）：工具起的命令照第二层以前那样起在我们的会话
/// 里、自成一组（组号同样是它的进程号），抢得了前台，用来管第一层（`lm2-ui/src/term/front.rs`）留下当保险的那一路。头一回看时读。
fn same_session() -> bool {
    static SET: OnceLock<bool> = OnceLock::new();
    *SET.get_or_init(|| std::env::var_os("LITEMIYU_TEST_SAME_SESSION").is_some())
}

/// 跳板换成的程序：这一个程序文件本身（Linux 上 `/proc/self/exe`：程序文件被换掉、删掉了也还是正在跑的这一份；
/// Android 上不用 `/proc/self/exe`：Termux 里带有 `LD_PRELOAD=.../libtermux-exec.so`，经 `/proc/self/exe` 执行会落进
/// 受限的 `com_android_runtime` linker namespace 导致加载失败，改用 `current_exe()` 取真实路径）。没有跳板的入口、
/// 找不到程序文件的是 `None`。
fn trampoline() -> Option<&'static PathBuf> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    if !ENTRY.load(Ordering::Relaxed) {
        return None;
    }
    FOUND
        .get_or_init(|| {
            if cfg!(target_os = "linux") {
                let own = PathBuf::from("/proc/self/exe");
                return own.exists().then_some(own);
            }
            std::env::current_exe().ok()
        })
        .as_ref()
}

/// 把造好的 `logical`（程序、参数、环境的增删、工作目录）换成在新的会话里起的：有跳板的换成跳板，没有的设上标准库的 `setsid`。
/// 标准输入输出由调的一方接着设，起的时候用 [`spawn`]。
pub(crate) fn command(mut logical: Command) -> Command {
    if same_session() {
        use std::os::unix::process::CommandExt as _;
        logical.process_group(0);
        return logical;
    }
    // 程序文件被挪走、删掉了（升级时）：Linux 上 `/proc/self/exe` 照旧是正在跑的这一份，一直走跳板；别的系统上跳板的路径
    // 已经没有了，这一条改用标准库的 `setsid`，命令照常跑（2026-11-28 帮手六十四）。拿回前台的帮手（`lm2-ui/src/term/front.rs`
    // 的 `program()`，帮手八十二）同一个判法：Linux 上用正在跑的这一份，别的系统上路径上没有文件就不起它；那边用
    // `/proc/<进程号>/exe`，因为帮手经 `/bin/sh` 起，`/proc/self` 到那时已经是 `sh` 了。
    let Some(own) = trampoline().filter(|own| cfg!(target_os = "linux") || own.exists()) else {
        logical.setsid(true);
        return logical;
    };
    let mut c = Command::new(own);
    c.arg(BOUNCE)
        .arg(logical.get_program())
        .args(logical.get_args());
    for (name, value) in logical.get_envs() {
        match value {
            Some(value) => c.env(name, value),
            None => c.env_remove(name),
        };
    }
    if let Some(dir) = logical.get_current_dir() {
        c.current_dir(dir);
    }
    c
}

/// 起 [`command`] 造的命令。跳板的：标准输入换成交回错误码的那根管道，起完换回 `/dev/null`；跳板 `exec` 不了真正的命令的，
/// 收掉跳板，交回那个错误。
pub(crate) fn spawn(c: &mut Command) -> io::Result<Child> {
    if c.get_args().next() != Some(OsStr::new(BOUNCE)) {
        return c.spawn();
    }
    let (mut reader, writer) = io::pipe()?;
    c.stdin(Stdio::from(writer));
    let spawned = c.spawn();
    // 放掉我们手里的写端：不然读不到结尾。
    c.stdin(Stdio::null());
    let mut child = match spawned {
        Ok(child) => child,
        // 起不来的是跳板，也就是这个程序自己的文件（[`command`] 看过还在，起以前的那一下被挪走了）：照实交回，不说成是命令。
        // 工作目录没了也是这个错误码，所以再看一眼文件在不在。
        Err(e)
            if e.kind() == io::ErrorKind::NotFound
                && !std::path::Path::new(c.get_program()).exists() =>
        {
            return Err(io::Error::new(e.kind(), Gone(shown(c.get_program()))));
        }
        Err(e) => return Err(e),
    };
    let mut code = [0u8; 4];
    let mut got = 0;
    while got < code.len() {
        match reader.read(&mut code[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    if got == code.len() {
        let _ = child.wait();
        return Err(io::Error::from_raw_os_error(i32::from_ne_bytes(code)));
    }
    Ok(child)
}

/// 起不来的是跳板（这个程序自己的文件，[`spawn`] 交回的错误里带着它）：程序文件原来的路径。
#[derive(Debug)]
pub(crate) struct Gone(pub(crate) PathBuf);

impl std::fmt::Display for Gone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "program file {} not found", self.0.display())
    }
}

impl std::error::Error for Gone {}

/// 跳板的路径给人、给模型看的样子：Linux 的 `/proc/self/exe` 换成它指着的路径（去掉末尾的 ` (deleted)`），别的原样。
fn shown(program: &OsStr) -> PathBuf {
    let path = PathBuf::from(program);
    if path != std::path::Path::new("/proc/self/exe") {
        return path;
    }
    let Ok(target) = std::fs::read_link(&path) else {
        return path;
    };
    use std::os::unix::ffi::OsStrExt;
    match target.as_os_str().as_bytes().strip_suffix(b" (deleted)") {
        Some(kept) => PathBuf::from(OsStr::from_bytes(kept)),
        None => target,
    }
}

/// `child` 退出了没有（不收尸：组号接着占着，见模块的说明）。看不了的（已经收过尸）照退出了算。
pub(crate) fn ended(child: &Child) -> io::Result<bool> {
    use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
    let Some(pid) = i32::try_from(child.id()).ok().and_then(Pid::from_raw) else {
        return Ok(true);
    };
    let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    match waitid(WaitId::Pid(pid), options) {
        Ok(status) => Ok(status.is_some()),
        Err(rustix::io::Errno::CHILD) => Ok(true),
        Err(rustix::io::Errno::INTR) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// 杀掉 `child` 那一组（组号是它的进程号）。已经收过尸的不杀：那个组号可能已经放掉、被别的进程用上了。组里已经没有进程的不碍事。
pub(crate) fn kill_group(child: &Child) {
    use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};
    let Some(pid) = i32::try_from(child.id()).ok().and_then(Pid::from_raw) else {
        return;
    };
    let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    if !matches!(
        waitid(WaitId::Pid(pid), options),
        Err(rustix::io::Errno::CHILD)
    ) {
        let _ = kill_process_group(pid, Signal::KILL);
    }
}

#[cfg(test)]
mod tests {
    use std::process::Stdio;

    /// 单元测试的程序没有跳板的入口：走标准库的 `setsid`。命令是新会话的头、自成一组、没有控制终端（Linux 上看 `/proc`）。
    #[test]
    #[cfg(target_os = "linux")]
    fn a_command_leads_its_own_session_without_a_terminal() {
        use std::io::Read;
        let dir = std::env::temp_dir();
        let mut c = super::super::command("cat /proc/$$/stat", &dir, &[]);
        let (mut reader, writer) = std::io::pipe().expect("开得了管道");
        c.stdout(writer).stderr(Stdio::null());
        let mut child = super::spawn(&mut c).expect("起得来");
        drop(c);
        let mut out = String::new();
        reader.read_to_string(&mut out).expect("读得到");
        assert!(child.wait().expect("收得了").success());
        let pid = child.id().to_string();
        let after: Vec<&str> = out
            .rsplit_once(") ")
            .expect("stat 的样子")
            .1
            .split(' ')
            .collect();
        // 第 5、6、7 格：进程组、会话、控制终端（0 是没有）。
        assert_eq!(
            (after[2], after[3], after[4]),
            (pid.as_str(), pid.as_str(), "0"),
            "{out}"
        );
    }

    /// 看「退出了没有」不收尸：退出以后还能照常收到退出码。
    #[test]
    fn ended_leaves_the_child_to_be_reaped() {
        let dir = std::env::temp_dir();
        let mut c = super::super::command("exit 3", &dir, &[]);
        c.stdout(Stdio::null()).stderr(Stdio::null());
        let mut child = super::spawn(&mut c).expect("起得来");
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !super::ended(&child).expect("看得了") {
            assert!(std::time::Instant::now() < until, "10 秒没退出");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            super::ended(&child).expect("看得了"),
            "看过一次还是退出了的"
        );
        assert_eq!(child.wait().expect("收得了").code(), Some(3));
    }

    /// 跳板（这个程序自己的文件）不在了：交回的错误带着它原来的路径，给模型的那一句说清找不到的是 LiteMiyu 自己、重开窗口就好，
    /// 不说成是 shell（2026-11-28 帮手六十四）。路径里有中文、表情。
    #[test]
    fn a_missing_trampoline_is_reported_as_the_program_file_not_the_shell() {
        let gone = std::env::temp_dir().join("不在了-😀").join("litemiyu");
        let mut c = std::process::Command::new(&gone);
        c.arg(super::BOUNCE).arg("/bin/sh").arg("-c").arg("true");
        c.stdout(Stdio::null()).stderr(Stdio::null());
        let e = super::spawn(&mut c).expect_err("起不来");
        let found = e
            .get_ref()
            .and_then(|e| e.downcast_ref::<super::Gone>())
            .expect("认得出是程序自己的文件");
        assert_eq!(found.0, gone);
        let done = super::super::spawn_failed(&e);
        assert!(!done.ok);
        let path = gone.display().to_string();
        assert_eq!(
            done.output,
            format!(
                "LiteMiyu's own program file {path} no longer exists (it was moved or removed after this window was \
                 opened), and commands are started through it, so no command can run here. A newly opened LiteMiyu \
                 window can run commands.\n"
            )
        );
        let said = done.said.expect("有给人看的那一句");
        assert_eq!(said.key, "shell/no-program");
        assert_eq!(said.fields, vec![("path", path)]);
    }

    /// 工作目录没了（也是「找不到」）的不算成程序自己的文件不在：照旧是起不来的那一句。
    #[test]
    fn a_missing_working_directory_is_not_taken_for_a_missing_program() {
        let own = std::env::current_exe().expect("找得到自己");
        let mut c = std::process::Command::new(&own);
        c.arg(super::BOUNCE).arg("/bin/sh").arg("-c").arg("true");
        c.current_dir(std::env::temp_dir().join("没有这个目录-🙂"));
        c.stdout(Stdio::null()).stderr(Stdio::null());
        let e = super::spawn(&mut c).expect_err("起不来");
        assert!(
            e.get_ref()
                .and_then(|e| e.downcast_ref::<super::Gone>())
                .is_none(),
            "{e}"
        );
        assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
    }
}
