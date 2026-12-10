//! shell 集成（`litemiyu shellhook`）在界面这一边的几样，照旧程序
//! `crates/litemiyu/src/cli/shellhook/` 搬来：命令行（`crates/lm2/src/cli/shellhook/`）读参数、说错，这里管终端、进程、
//! 控制线和「在 shell 里跑一轮」。
//!
//! - [`front`]：`say`、`report` 的前台：终端进出原始模式，起后台的进程（`shellhook worker`）或者接上留着的那一个，等它办完；
//! - [`run`]：后台的进程里跑全屏界面的那一份状态，不画整屏（`run.rs`、`paint.rs`），会话由新主干的会话线程拥有，同全屏；
//! - [`records`]：每个终端各一个会话的记录、留下来的进程的套接字（`spot.rs`）；
//! - [`wire`]：前台和后台之间的那条控制线。
//!
//! 只在 `litemiyu shellhook` 这条路上用：全屏界面起来时不碰这里的任何东西（项目主人的要求：不用的时候不增加占用）。

mod front;
mod listens;
mod osc8;
mod paint;
mod paste;
mod records;
mod run;
mod spot;
mod wire;

use std::io::Write;
use std::os::unix::net::UnixStream;

pub use front::{Front, hand_over, report};
pub use paste::{Pasted, paste};
pub use records::{Terminal, socket, socket_or_why, sweep};
pub use run::{Ask, Linger, Session, fullscreen, run};
pub use spot::Missed;
pub use wire::{ToFront, ToWorker};

/// 照编号取一句、填上几格（编号、要填的几格 → 那一句）。
pub type Say<'a> = dyn Fn(&str, &[(&str, &str)]) -> String + 'a;

/// 给人看的字（命令行那一边的字表 `resources/tui/cli/`，经它交进来）。
pub struct Texts<'a> {
    /// 照编号取一句、填上几格。
    pub say: &'a Say<'a>,
}

impl Texts<'_> {
    /// 那一句（不填）。
    #[optimize(size)]
    fn get(&self, key: &str) -> String {
        (self.say)(key, &[])
    }

    /// 那一句，填上 `fields`。
    #[optimize(size)]
    fn say(&self, key: &str, fields: &[(&str, &str)]) -> String {
        (self.say)(key, fields)
    }
}

/// 全屏界面记下过终端的颜色没有（`shellhook doctor`：没有的 shell 里照 16 色画）。
#[optimize(size)]
pub fn colors_recorded() -> bool {
    crate::theme::record::path()
        .as_deref()
        .and_then(crate::theme::record::read)
        .is_some()
}

/// 后台的进程（`shellhook worker`）起来时：控制线在标准错误的位置上（前台这样接的），另存一份，再把标准错误接到标准输出
/// （终端）上，之后报错的字照常印得出来。不是这样起的（有人手敲了这条命令）、接不上的是 `None`。
///
/// 另存的那一份带 `CLOEXEC`（同跳板 `tools/shell/alone.rs`）：不带的话这个进程起的每一个子孙都拿着控制线，脱离了进程组的
/// （`setsid … &`）比这个进程活得久，这个进程崩了、被杀了以后前台还等着控制线关上，终端停在原始模式（2026-11-28 实测
/// F5：`kill -9` 以后前台停了 12 秒以上，`Ctrl+C` 不管用）。
#[optimize(size)]
pub fn control_from_stderr() -> Option<UnixStream> {
    let control = rustix::io::fcntl_dupfd_cloexec(rustix::stdio::stderr(), 3)
        .map(UnixStream::from)
        .ok()?;
    rustix::stdio::dup2_stderr(rustix::stdio::stdout()).ok()?;
    Some(control)
}

/// 还没配供应商时问的那一句（项目主人 2026-11-23 定，旧程序 `worker.rs` 的 `unconfigured`）：把 `lines` 一行行印在终端上，
/// 等人按一个键，交回按的是不是 `Enter`，和问以前就敲好了的字。前台把终端切成了原始模式：回车是 `\r`；带着别的字节的（方向键
/// 这类一串的）不算回车。标准输入不是终端的是 `None`（没有人可问）。
///
/// 问以前敲的字不算回答（不然提前按下的回车会当场进引导）：先把已经到了的读出来（[`typed_ahead`]），最前面一个回车吞掉，别的
/// 交回去，由调的一方写进放提前敲的字的文件、放回下一个提示符的命令行（2026-11-28 帮手八十二）；原来整个缓冲清掉，打错一个
/// 命令以后接着敲的下一条命令被扔掉。
#[optimize(size)]
pub fn ask_setup(lines: &[&str]) -> Option<(bool, String)> {
    use rustix::termios::isatty;
    let stdin = rustix::stdio::stdin();
    if !isatty(stdin) {
        return None;
    }
    let ahead = typed_ahead(&pending(stdin));
    {
        let mut out = std::io::stdout().lock();
        for line in lines {
            drop(writeln!(out, "{line}"));
        }
        drop(out.flush());
    }
    let mut pressed = [0u8; 64];
    let read = loop {
        match rustix::io::read(stdin, &mut pressed) {
            Err(rustix::io::Errno::INTR) => {}
            read => break read,
        }
    };
    Some((
        matches!(read, Ok(1)) && matches!(pressed[0], b'\r' | b'\n'),
        ahead,
    ))
}

/// 终端里已经到了、还没人读的字节（`FIONREAD` 说有几个就读几个，不等）。
#[optimize(size)]
fn pending(stdin: rustix::fd::BorrowedFd<'_>) -> Vec<u8> {
    let mut left = rustix::io::ioctl_fionread(stdin)
        .ok()
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0);
    let mut got = Vec::with_capacity(left);
    let mut chunk = [0u8; 256];
    while left > 0 {
        let want = left.min(chunk.len());
        match rustix::io::read(stdin, &mut chunk[..want]) {
            Ok(0) => break,
            Ok(n) => {
                got.extend_from_slice(&chunk[..n]);
                left -= n;
            }
            Err(rustix::io::Errno::INTR) => {}
            Err(_) => break,
        }
    }
    got
}

/// 问以前敲好的那几个字节（原始模式下读到的）换成要放回命令行的字：最前面一个回车吞掉（提前按下的那一下）；方向键这类转义整串
/// 去掉；退格删掉前一个字；别的控制字符不要；回车当换行，末尾的换行去掉。
#[optimize(size)]
fn typed_ahead(bytes: &[u8]) -> String {
    let bytes = match bytes.first() {
        Some(b'\r' | b'\n') => &bytes[1..],
        _ => bytes,
    };
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                // CSI：到 `@`～`~` 那一个为止。
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                // SS3（`ESC O A` 这类）：后面再一个。
                Some('O') => {
                    chars.next();
                }
                _ => {}
            },
            '\x7f' | '\x08' => {
                out.pop();
            }
            '\r' | '\n' => out.push('\n'),
            '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.truncate(out.trim_end_matches('\n').len());
    out
}

#[cfg(test)]
mod tests {
    use super::typed_ahead;

    #[test]
    fn the_early_enter_is_swallowed_and_the_rest_is_kept_for_the_command_line() {
        // 打错一个命令、提前按了一下回车，接着敲好了下一条：回车吞掉，那一条留着（中文、表情在开头、中间、结尾）。
        assert_eq!(typed_ahead("\r中文 ls 🙂 好\r".as_bytes()), "中文 ls 🙂 好");
        assert_eq!(typed_ahead("\r".as_bytes()), "");
        // 只吞一个回车：第二个照换行算（放回命令行是两行）。
        assert_eq!(typed_ahead("\r\rls\rpwd😀\r".as_bytes()), "\nls\npwd😀");
        // 方向键、退格：转义整串去掉，退格删掉前一个字（多字节的字整个删）。
        assert_eq!(
            typed_ahead("gi\x1b[Dt 状态态\x7f\x1bOA".as_bytes()),
            "git 状态"
        );
        // 别的控制字符不要；制表符留着。
        assert_eq!(typed_ahead("a\x01\tb".as_bytes()), "a\tb");
    }
}
