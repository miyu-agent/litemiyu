//! Android 上执行 tools 目录里的一件（AD-103）：应用进程（targetSdk 29 起）不许执行自己数据目录里的文件，tools 目录在数据目录
//! 里，所以不直接执行这个文件，照它开头的 `#!` 那一行交给解释器去读（同内核认 `#!` 的做法：解释器后面那一段当一个参数，放在
//! 文件路径前面，调用的参数接在后面；`$0` 是文件路径）。
//!
//! - 解释器是 `sh` 的（`/bin/sh`、`/system/bin/sh`、`/usr/bin/env sh`，照名字认）用系统的 `sh`（`tools/shell/program.rs` 的 `SYSTEM_SH`）。
//! - 别的解释器照名字在 `PATH` 里找（`#!` 行里写的位置不看：Android 上没有 `/usr/bin`）；`/usr/bin/env` 的照它后面的名字找，
//!   `env` 的选项（`-S` 等）跳过，名字后面的几个词当参数。找不到的起不来，报错写明是哪一个解释器（[`failed`]）。
//! - 没有 `#!` 的文本文件当 `sh` 脚本（同 shell 执行这种文件的做法）。二进制（ELF 开头，或者开头一段里有 NUL）照旧直接执行，
//!   被系统拒绝时那一句写明原因（[`failed`]）。读不了开头的也照旧直接执行。
//! - 工作目录、环境、标准输入输出、退出码都照调它的那一方，同直接执行。
//!
//! 只在 Android 上用（`tooldir::command`）；电脑上直接执行这个文件，不经这里。单元测试在电脑上跑，系统的 `sh` 交 `/bin/sh`。

use std::io::{Error, ErrorKind, Read};
use std::path::Path;
use std::process::Command;

/// 读文件开头多少字节找 `#!` 那一行（同 Linux 内核的上限）。
const HEAD: usize = 256;

/// 执行 `tool` 的命令：照上面说的交给 `sh`（`sh` 是系统的 `sh` 在哪）、别的解释器，或者直接执行。
pub fn command(tool: &Path, sh: &Path) -> Command {
    let mut head = Vec::with_capacity(HEAD);
    let read = std::fs::File::open(tool).and_then(|f| f.take(HEAD as u64).read_to_end(&mut head));
    if read.is_err() || head.starts_with(b"\x7fELF") {
        return Command::new(tool);
    }
    let Some(line) = head.strip_prefix(b"#!") else {
        if head.contains(&0) {
            return Command::new(tool);
        }
        let mut c = Command::new(sh);
        c.arg(tool);
        return c;
    };
    let line = line.split(|&b| b == b'\n').next().unwrap_or_default();
    let line = String::from_utf8_lossy(line);
    let line = line.trim_matches(|c: char| c.is_ascii_whitespace());
    let (interp, arg) = match line.split_once(|c: char| c.is_ascii_whitespace()) {
        Some((interp, arg)) => (
            interp,
            Some(arg.trim_matches(|c: char| c.is_ascii_whitespace())),
        ),
        None => (line, None),
    };
    let arg = arg.filter(|a| !a.is_empty());
    let name = interp.rsplit('/').next().unwrap_or(interp);
    // `/usr/bin/env 名字 参数…`：照名字找，`env` 自己的选项跳过。
    let (name, args): (&str, Vec<&str>) = match (name, arg) {
        ("env", Some(rest)) => {
            let mut words = rest
                .split_ascii_whitespace()
                .skip_while(|w| w.starts_with('-'));
            let found = words.next().unwrap_or_default();
            (found, words.collect())
        }
        (name, arg) => (name, arg.into_iter().collect()),
    };
    let mut c = match name {
        "sh" => Command::new(sh),
        // 照名字执行：`PATH` 里找（调的一方另设了 `PATH` 的照那一份）。
        _ => Command::new(name),
    };
    c.args(args).arg(tool);
    c
}

/// tools 目录里的普通文件 `path`（`meta` 是它指的文件的）算不算一件工具（Android，AD-110）：有执行位的算；没有执行位的，开头是
/// `#!` 的也算。共享存储（`/storage/emulated/0` 下面，FUSE）上文件的权限固定、`chmod +x` 设不上，会话的工作目录在那里时项目级
/// 目录里的脚本没有执行位；执行照 [`command`] 交给解释器读，用不着执行位。没有执行位也没有 `#!` 的（文本、二进制）不算，同电脑上。
pub fn counts(path: &Path, meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    if meta.permissions().mode() & 0o111 != 0 {
        return true;
    }
    let mut head = [0; 2];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok_and(|()| head == *b"#!")
}

/// 执行 `tool`（照 [`command`] 起的 `command`）起不来时那一句。
pub fn failed(tool: &Path, command: &Command, err: &Error) -> String {
    let tool_shown = tool.display();
    if command.get_program() != tool.as_os_str() {
        let interp = Path::new(command.get_program()).display();
        return format!(
            "litemiyu tool: cannot run {tool_shown}: its interpreter {interp} could not be started: {err}\n"
        );
    }
    match err.kind() {
        ErrorKind::PermissionDenied => format!(
            "litemiyu tool: cannot run {tool_shown}: {err}; Android does not let an app execute program files stored in its own data directory\n"
        ),
        _ => format!("litemiyu tool: cannot run {tool_shown}: {err}\n"),
    }
}

#[cfg(test)]
#[path = "launch_tests.rs"]
mod tests;
