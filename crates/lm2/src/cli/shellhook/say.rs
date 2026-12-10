//! `shellhook say`、`shellhook report` 的命令行这一边（旧程序 `cli/shellhook/say.rs` 的头上那一截）：读那句话、说错；终端、
//! 起后台的进程、控制线在 `lm2_ui::shellhook::front`（终端、进程这几样的规矩写在那边的开头）。

use std::process::ExitCode;

use lm2_ui::shellhook::{self, Front};

use super::why;
use crate::cli::ask::input::{NoMessage, message};
use crate::cli::misuse;
use crate::cli::parse::Parsed;
use crate::cli::words::Words;

/// 脚本给的选项读成前台要的那几样。
pub fn front(parsed: &Parsed) -> Front {
    let value = |long: &str| parsed.value(long).map(str::to_string);
    Front {
        shell_pid: value("shell-pid"),
        terminal: value("terminal"),
        leftover: value("leftover"),
        redo: parsed.has("redo"),
        reports: parsed.has("reports"),
        pending: parsed.has("pending"),
        above: value("above"),
    }
}

/// 办 `shellhook say`。`stale` 是这个 shell 里的脚本是不是升级以前印的（答完说一声重开终端，坑 A2）。
pub fn run(parsed: &Parsed, stale: bool) -> ExitCode {
    let text = match message(&[]) {
        Ok(text) => text,
        // 什么都没说：不算错。
        Err(NoMessage::Missing) => return ExitCode::SUCCESS,
        Err(NoMessage::NotUtf8) => return told(misuse::USAGE, "stdin_not_utf8"),
        Err(NoMessage::TooLong) => return told(misuse::USAGE, "too_long"),
        Err(NoMessage::Unreadable(raw)) => {
            let words = Words::current();
            let reason = why(&words, &raw);
            words.error(&words.say("stdin_unreadable", &[("reason", &reason)]), None);
            return ExitCode::FAILURE;
        }
    };
    let code = match shellhook::hand_over(&front(parsed), &text) {
        Ok(code) => code,
        Err(error) => {
            let words = Words::current();
            let reason = why(&words, &error.to_string());
            words.error(
                &words.say("shellhook.say_failed", &[("reason", &reason)]),
                None,
            );
            1
        }
    };
    if stale {
        let words = Words::current();
        words.warn(words.get("shellhook.stale"), None);
    }
    ExitCode::from(code)
}

/// 说一句错，交回退出码。
fn told(code: u8, key: &str) -> ExitCode {
    let words = Words::current();
    words.error(words.get(key), None);
    ExitCode::from(code)
}

/// 办 `shellhook report`（脚本收到留着的进程发的信号以后调的，`lm2_ui::shellhook::report`）。
pub fn report(parsed: &Parsed) -> ExitCode {
    ExitCode::from(shellhook::report(&front(parsed)))
}
