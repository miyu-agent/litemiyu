//! 用系统的打开方式开东西（LM-3 把原来的 `launch.rs`、`launch/` 收进这一个文件）：网址、本机的文件和目录都一样交出去，Linux、
//! BSD 交 `xdg-open`，macOS 交 `open`，用哪个程序开由它们定（项目主人 2026-12-08：不再自己读 `xdg-mime`、桌面文件、挨个试浏览器，
//! 为了减小程序体积）。网址只开 `http`、`https`、`file` 和本机存在的文件、目录，别的协议不碰（蓝图 `tui.md`「她的回答：Markdown」
//! 第 10 条）。你发出去的附件块、图片块也走这里（「输入框」第 12 条）。
//!
//! 不等起的程序、不管它的输出；起的程序不带应急模式的 key（`crate::rescue::API_KEY`）。打开的程序没装（起不来、找不到）的，
//! 界面写「没有能打开它的程序」；起得来、它自己没开成的（比如没有能开这种文件的程序），照它自己的样子，我们不知道。
//!
//! 起的程序起在新的会话里（[`detached`]，2026-11-27 帮手六十）：原来留在我们的会话、我们的前台组里，关掉终端窗口时浏览器跟着收到
//! `SIGHUP`，在终端里按 `Ctrl+C` 也送得到它；它要是开 `/dev/tty`、调 `tcsetpgrp`，还抢得了我们的前台（`term/front.rs`）。标准输入、
//! 输出、错误都是 `/dev/null`，不往我们的屏幕上写字；收尸由 [`reap`] 起的小线程（新会话里的子进程还是我们的子进程）。

use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

/// 一条起在新的会话里的命令（同 `lm2-core` 里 MCP 服务、ACP 的对方那几处的做法，`tools/shell/alone.rs`：不常起，用标准库的
/// `setsid`）：没有控制终端，自成一组，终端关了收不到 `SIGHUP`，抢不了我们的前台。不带应急模式的 key。
#[optimize(size)]
fn detached(program: &str) -> Command {
    let mut command = Command::new(program);
    command.env_remove(crate::rescue::API_KEY).setsid(true);
    command
}

/// 开不了的原因（给人看的字在 `text/zh.json` 的 `open`）。
#[derive(Debug)]
pub enum OpenError {
    /// 不开这种协议（`javascript:`、`mailto:` 这些）。
    Scheme,
    /// 本机的文件不在了（挪走、删了）。
    Missing,
    /// 起不来打开它的程序（`xdg-open`、`open`）：没装的是 [`io::ErrorKind::NotFound`]。
    Spawn(io::Error),
}

/// 开 `url`。
///
/// # Errors
///
/// 协议不认、本机的文件不在了、起不来打开它的程序。
#[optimize(size)]
pub fn open(url: &str) -> Result<(), OpenError> {
    let target = target(url)?;
    let child = detached(OPENER)
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(OpenError::Spawn)?;
    // 另起一个线程等它退出，免得留下僵尸进程；等的结果没人要。起不了线程的不管（留一个僵尸，程序退出时收走）。
    let _ = reap(child);
    Ok(())
}

/// 另起一条小栈的线程等 `child` 退出（门禁第 5 条：不用默认 2 MB 的栈）。
#[optimize(size)]
fn reap(mut child: std::process::Child) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("open-wait".into())
        .stack_size(WAITER_STACK)
        .spawn(move || child.wait().is_ok())
        .map(drop)
}

/// 等子进程退出的线程的栈：只调一次 `wait`。
const WAITER_STACK: usize = 32 * 1024;

/// 原样交给打开程序的协议（shell 里标成可点的链接也只标这几种，`shellhook/osc8.rs`）。
pub(crate) const AS_IS: [&str; 3] = ["http://", "https://", "file://"];

/// 交给打开程序的是什么：认得的协议照原样；本机的路径（和图片同一套认法，`local.rs`）换成文件、目录的完整路径，
/// 得在；别的协议不开。
#[optimize(size)]
fn target(url: &str) -> Result<String, OpenError> {
    if AS_IS.iter().any(|s| url.starts_with(s)) {
        return Ok(url.to_string());
    }
    if has_scheme(url) {
        return Err(OpenError::Scheme);
    }
    let path = crate::local::resolve(url).ok_or(OpenError::Missing)?;
    if path.exists() {
        Ok(path.display().to_string())
    } else {
        Err(OpenError::Missing)
    }
}

/// 开头是「协议:」：字母打头、两个字以上（`C:` 这种盘符不算），只有字母、数字、`+`、`-`、`.`。
#[optimize(size)]
fn has_scheme(url: &str) -> bool {
    url.split_once(':').is_some_and(|(head, _)| {
        head.len() > 1
            && head.starts_with(|c: char| c.is_ascii_alphabetic())
            && head
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    })
}

/// 交给谁开：macOS 是 `open`，Linux、BSD 是 `xdg-open`（xdg-utils）。
const OPENER: &str = if cfg!(target_os = "macos") {
    "open"
} else {
    "xdg-open"
};

#[cfg(test)]
mod tests;
