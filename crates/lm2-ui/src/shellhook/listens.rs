//! 给 shell 发后台回报的信号（`SIGUSR1`）以前，核对那个进程号上的程序还接着这个信号（2026-11-28 F4）。
//!
//! 脚本装了 `trap … USR1`（zsh 的 `TRAPUSR1`、fish 的 `--on-signal SIGUSR1`），这个信号才只是「有回报，来取」；没接的程序收到它
//! 照系统的默认直接被结束。人在同一个终端里 `exec bash --norc`、`exec ssh 主机`、`exec tmux` 以后，进程号还是原来那个 shell
//! 的，程序却换了：exec 把接了的信号都还原成默认（POSIX 写的），新程序没装钩子，任务一结束就被这个信号结束掉，终端窗口跟着关。
//!
//! 所以发以前核对两样，都对得上才发：
//!
//! 1. 这个进程还是留下来那一刻的那一次 exec（「同一个程序映像」）。进程号、起动的时刻在 exec 以后不变，`/proc/<号>/exe` 在
//!    `exec bash --norc` 以后也不变，单看它们判不出来（不许猜）。Linux 上看 `/proc/<号>/stat` 的 `arg_start`（命令行参数在
//!    这个进程内存里的起点：每次 exec 都重新摆，地址随机化开着时几乎不会落在同一处）加上 `/proc/<号>/exe` 和
//!    `/proc/<号>/cmdline`：哪一样变了就是 exec 过。macOS、BSD 没有 `/proc`，照 `ps -o args= -p <号>`（exec 以后是新程序的
//!    命令行）：命令行一字不差地 exec 同一条的（例如原样 `exec bash`），新程序照同一份启动文件又装上了钩子，发了也不结束它。
//! 2. 它现在给 `SIGUSR1` 装着处理函数（Linux 读 `/proc/<号>/status` 的 `SigCgt`，别处照 `ps -o caught= -p <号>`）。exec 以后
//!    接了的信号都还原成默认，所以这一条在 exec 以后一定不成立；但 bash 为了收尾，没有 `trap` 也接着 `SIGUSR1`（收到以后自己
//!    再按默认结束），所以只看这一条认不出 `exec bash --norc`，要和第 1 条一起看。
//!
//!    macOS 的 `ps` 没有 `caught` 这一栏（2026-11-30 帮手九十五在 Mac 上看到：报 `keyword not found`），原来这一条一直不成立，
//!    回报的信号一次都没发过。`ps` 问不出来的系统上（Linux 不走这一路）改看脚本留的记号（[`marked`]）：脚本装好 `trap … USR1`
//!    以后往状态目录里写 `<终端的记号>.listens`，内容是 shell 自己的进程号；卸下钩子时删掉（`script.rs` 的 `listens`）。记号
//!    的名字开头是 shell 的进程号，shell 退出以后同那个终端别的记录一起被清掉（`records.rs` 的 `sweep`）；进程号被别的进程重用
//!    时，留下的这一份照记号认的是原来那个终端，新进程拿不到它。认不出的：同第 1 条，命令行一字不差地 exec 同一条、新程序又
//!    没装钩子（记号还在）；人自己 `trap - USR1` 卸了一半钩子。
//!
//! Android 和 Linux 走同一路（2026-12-03 A1）：同一个内核，一样读 `/proc`。
//!
//! 读不出来的（`/proc` 挂成看不见别人、`ps` 跑不了、这一栏不认）一律当成对不上，不发：退路是回报不当场印，等这个终端的下一句话
//! 来的时候一起印。宁可晚印，不把人的程序结束掉。还剩一种认不出的：bash 里人自己 `trap - USR1` 卸了钩子的那一个信号（bash
//! 照旧接着它），收到时 bash 照默认结束；这是人自己拆了一半钩子，不在这里管。

use std::path::Path;

use rustix::process::{Pid, Signal};

/// 留下来那一刻那个进程的程序映像（见开头第 1 条）；读不出来的是 `None`。
pub(crate) struct Identity(Option<String>);

impl Identity {
    /// 记下 `shell` 现在的程序映像。
    #[optimize(size)]
    pub(crate) fn of(shell: Pid) -> Identity {
        Identity(image(shell))
    }
}

/// `shell` 还是记下 `before` 时的那一次 exec、现在还接着 `SIGUSR1`：发得。`marker` 是脚本留的记号（`ps` 问不出来时看它，
/// 见开头第 2 条）。
#[optimize(size)]
pub(crate) fn still(shell: Pid, before: &Identity, marker: Option<&Path>) -> bool {
    let same = before.0.is_some() && image(shell) == before.0;
    same && listening(shell, marker)
}

/// 现在接着 `SIGUSR1`：照 `SigCgt`。
#[cfg(any(target_os = "linux", target_os = "android"))]
#[optimize(size)]
fn listening(shell: Pid, _marker: Option<&Path>) -> bool {
    caught(shell).is_some_and(|mask| mask & usr1() != 0)
}

/// 现在接着 `SIGUSR1`：`ps` 问得出来的照它，问不出来的（macOS）照脚本留的记号。
#[cfg(not(any(target_os = "linux", target_os = "android")))]
#[optimize(size)]
fn listening(shell: Pid, marker: Option<&Path>) -> bool {
    match caught(shell) {
        Some(mask) => mask & usr1() != 0,
        None => marker.is_some_and(|marker| marked(shell, marker)),
    }
}

/// 脚本留的记号在、写的就是 `shell` 的进程号。
#[cfg(any(test, not(any(target_os = "linux", target_os = "android"))))]
#[optimize(size)]
fn marked(shell: Pid, marker: &Path) -> bool {
    std::fs::read_to_string(marker)
        .ok()
        .and_then(|text| text.trim().parse::<i32>().ok())
        == Some(shell.as_raw_nonzero().get())
}

/// 位图里 `SIGUSR1` 的那一位（第 n 号信号是第 n - 1 位：Linux 的 10、macOS 和 BSD 的 30）。
#[optimize(size)]
fn usr1() -> u64 {
    u32::try_from(Signal::USR1.as_raw() - 1)
        .ok()
        .and_then(|shift| 1u64.checked_shl(shift))
        .unwrap_or(0)
}

/// 程序映像：`exe`、`arg_start`、命令行拼在一起。
#[cfg(any(target_os = "linux", target_os = "android"))]
#[optimize(size)]
fn image(pid: Pid) -> Option<String> {
    let pid = pid.as_raw_nonzero();
    let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // 进程名在括号里、可能带空格：从最后一个 `)` 往后数，后面第一格是第 3 栏，`arg_start` 是第 48 栏。
    let arg_start = stat
        .rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(48 - 3)?
        .to_string();
    let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    Some(format!(
        "{}\0{arg_start}\0{}",
        exe.display(),
        String::from_utf8_lossy(&cmdline)
    ))
}

/// 程序映像：命令行（`ps -o args=`）。
#[cfg(not(any(target_os = "linux", target_os = "android")))]
#[optimize(size)]
fn image(pid: Pid) -> Option<String> {
    let args = ps(pid, "args=")?;
    (!args.trim().is_empty()).then(|| args.trim().to_string())
}

/// `ps -o <栏> -p <号>` 印的；跑不了、退出码不是 0 的是 `None`。
#[cfg(not(any(target_os = "linux", target_os = "android")))]
#[optimize(size)]
fn ps(pid: Pid, column: &str) -> Option<String> {
    let out = std::process::Command::new("ps")
        .args(["-ww", "-o", column, "-p", &pid.as_raw_nonzero().to_string()])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// 进程接着的信号的位图。
#[cfg(any(target_os = "linux", target_os = "android"))]
#[optimize(size)]
fn caught(pid: Pid) -> Option<u64> {
    let status = std::fs::read_to_string(format!("/proc/{}/status", pid.as_raw_nonzero())).ok()?;
    let line = status
        .lines()
        .find_map(|line| line.strip_prefix("SigCgt:"))?;
    hex(line)
}

/// 进程接着的信号的位图（`ps -o caught=`）。
#[cfg(not(any(target_os = "linux", target_os = "android")))]
#[optimize(size)]
fn caught(pid: Pid) -> Option<u64> {
    hex(&ps(pid, "caught=")?)
}

/// 十六进制的位图（前后的空白、前面的 `0x` 不算）。
#[optimize(size)]
fn hex(text: &str) -> Option<u64> {
    let text = text.trim();
    let text = text.strip_prefix("0x").unwrap_or(text);
    u64::from_str_radix(text, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mask_is_read_as_hex_and_usr1_is_its_own_bit() {
        assert_eq!(hex("0000000000004a02\n"), Some(0x4a02));
        assert_eq!(hex(" 0x200 "), Some(0x200));
        assert_eq!(hex("中文🙂"), None);
        assert_eq!(hex(""), None);
        assert_eq!(usr1().count_ones(), 1);
    }

    #[test]
    fn the_marker_counts_only_with_this_shells_pid() {
        let dir = std::env::temp_dir().join(format!("lm2-listens-{}-记号🙂", std::process::id()));
        std::fs::create_dir_all(&dir).expect("建得了");
        let marker = dir.join("1-2.listens");
        let me = rustix::process::getpid();
        assert!(!marked(me, &marker), "没有记号的不算");
        std::fs::write(&marker, format!("{}\n", me.as_raw_nonzero())).expect("写得进");
        assert!(marked(me, &marker), "写的是这个进程号的算");
        std::fs::write(&marker, "1\n").expect("写得进");
        assert!(!marked(me, &marker), "写的是别的进程号的不算");
        std::fs::write(&marker, "中文🙂").expect("写得进");
        assert!(!marked(me, &marker), "读不懂的不算");
        drop(std::fs::remove_dir_all(&dir));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_that_does_not_catch_usr1_is_not_signalled() {
        // 一个只睡觉的子进程：没装任何处理函数，`SIGUSR1` 会结束它。
        let mut sleeper = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("起得来");
        let pid = Pid::from_child(&sleeper);
        let before = Identity::of(pid);
        assert!(!still(pid, &before, None), "不接 SIGUSR1 的不发");
        drop(sleeper.kill());
        drop(sleeper.wait());
        // 不在了的也不发。
        assert!(!still(pid, &before, None));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_that_traps_usr1_is_signalled() {
        use std::io::BufRead;
        // 装了 `trap … USR1` 的 shell（脚本那样）：装好了才印一行，读到那一行再看。
        let mut shell = std::process::Command::new("/bin/sh")
            .args([
                "-c",
                "trap 'exit 0' USR1; echo 装好了🙂; while :; do sleep 1; done",
            ])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("起得来");
        let mut line = String::new();
        let stdout = shell.stdout.take().expect("接了管道");
        std::io::BufReader::new(stdout)
            .read_line(&mut line)
            .expect("读得到");
        assert_eq!(line.trim(), "装好了🙂");
        let pid = Pid::from_child(&shell);
        assert!(still(pid, &Identity::of(pid), None), "接着 SIGUSR1 的照发");
        drop(shell.kill());
        drop(shell.wait());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn after_exec_into_bash_without_the_hook_it_is_not_signalled() {
        use std::io::{BufRead, Write};
        if !std::path::Path::new("/bin/bash").exists() {
            eprintln!("机器上没有 bash：没测");
            return;
        }
        // 先是装了 `trap … USR1` 的 shell；记下以后它 `exec bash --norc`（进程号不变，bash 没有 trap 也接着 SIGUSR1）。
        let mut shell = std::process::Command::new("/bin/sh")
            .args([
                "-c",
                "trap 'exit 0' USR1; echo 装好了🙂; read go; \
                 exec /bin/bash --norc --noprofile -c 'echo 换了中文🙂; while :; do sleep 1; done'",
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("起得来");
        let mut out = std::io::BufReader::new(shell.stdout.take().expect("接了管道"));
        let mut line = String::new();
        out.read_line(&mut line).expect("读得到");
        let pid = Pid::from_child(&shell);
        let before = Identity::of(pid);
        assert!(still(pid, &before, None), "exec 以前照发");
        let mut input = shell.stdin.take().expect("接了管道");
        input.write_all(b"go\n").expect("写得进");
        line.clear();
        out.read_line(&mut line).expect("读得到");
        assert_eq!(line.trim(), "换了中文🙂");
        assert!(!still(pid, &before, None), "exec 换了程序以后不发");
        drop(shell.kill());
        drop(shell.wait());
    }
}
