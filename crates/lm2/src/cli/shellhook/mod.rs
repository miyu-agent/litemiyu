//! shell 集成（`litemiyu shellhook …`，施工线 shellhook，底子是 Miyu 终端的 `shellhook/`）：在 shell 的提示符后面
//! 直接说话。给人用的是 `install`、`uninstall`、`status`、`doctor`（帮助页列这四个）；`script`、`classify`、`say` 是装进 shell 的脚本
//! 调的，`worker` 是 `say` 起的后台进程，帮助页都不列，各自的 `-h` 照样有。
//!
//! 只在 `litemiyu shellhook` 这条路上执行：全屏界面启动时不读、不初始化这里的任何东西（项目主人的要求：不用的时候不增加
//! 占用）。印脚本、判断命令这两样每次 shell 起来、每次回车多行时都要跑，所以不读配置、不读给人看的字，要说话时才读。
//!
//! 搬进 litemiyu2（阶段 3）：命令行这一边（读参数、说错、装脚本）在这里；终端、进程、控制线和
//! 「在 shell 里跑一轮」在 `lm2_ui::shellhook`（要用全屏界面的那一份状态）。会话由新主干的会话线程拥有，同全屏。

mod ask;
mod classify;
mod install;
mod manage;
mod opening;
mod ready;
mod say;
mod script;
mod shells;
mod worker;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use install::Elsewhere;
use lm2_ui::shellhook::Pasted;
pub use opening::STEP as SHELL_STEP;
use shells::{ALL, Other, Shell};

use super::misuse;
use super::parse::{self, Misuse, Parsed};
use super::spec::{Cmd, Opt, nearest};
use super::why::Why;
use super::words::Words;

/// 哪种 shell。
const SHELL: Opt = Opt::value("shell", None, "v.shell", "o.shellhook.shell");
/// 脚本调哪个程序。
const PROGRAM: Opt = Opt::value("program", None, "v.file", "o.shellhook.program");
const REPLACE: Opt = Opt::flag("replace", None, "o.shellhook.replace");

/// 另一个写法：前面的照后面的办。
const ALIAS: (&str, &str) = ("remove", "uninstall");

/// 表里的这一条：帮助页照它列给人用的三个。
pub const CMD: Cmd = Cmd {
    name: "shellhook",
    usage: "u.shellhook",
    summary: "s.shellhook",
    about: "a.shellhook",
    extra: "",
    opts: &[],
    subs: &[
        Cmd {
            name: "install",
            usage: "u.options",
            summary: "s.shellhook.install",
            about: "a.shellhook.install",
            extra: "",
            opts: &[SHELL, PROGRAM, REPLACE],
            subs: &[],
        },
        Cmd {
            name: "uninstall",
            usage: "u.options",
            summary: "s.shellhook.uninstall",
            about: "",
            extra: "",
            opts: &[SHELL],
            subs: &[],
        },
        Cmd {
            name: "status",
            usage: "",
            summary: "s.shellhook.status",
            about: "",
            extra: "",
            opts: &[],
            subs: &[],
        },
        Cmd {
            name: "doctor",
            usage: "u.options",
            summary: "s.shellhook.doctor",
            about: "a.shellhook.doctor",
            extra: "",
            opts: &[SHELL],
            subs: &[],
        },
    ],
};

/// 哪个 shell 在调：它的进程号。
const SHELL_PID: Opt = Opt::value("shell-pid", None, "v.id", "o.shellhook.pid");
/// 这个终端的记号。
const TERMINAL: Opt = Opt::value("terminal", None, "v.id", "o.shellhook.terminal");
/// 提前敲的字写在哪。
const LEFTOVER: Opt = Opt::value("leftover", None, "v.file", "o.shellhook.leftover");
/// 这一句是 `/edit` 改过的。
const REDO: Opt = Opt::flag("redo", None, "o.shellhook.redo");
/// 这个 shell 接后台回报的信号。
const REPORTS: Opt = Opt::flag("reports", None, "o.shellhook.reports");
const ASKED: Opt = Opt::flag("asked", None, "o.shellhook.asked");

/// 脚本调的那几条：帮助页不列。
const INTERNAL: &[Cmd] = &[
    Cmd {
        name: "say",
        usage: "u.options",
        summary: "s.shellhook.say",
        about: "",
        extra: "",
        opts: &[SHELL, SHELL_PID, TERMINAL, LEFTOVER, REDO, REPORTS],
        subs: &[],
    },
    Cmd {
        name: "worker",
        usage: "u.options",
        summary: "s.shellhook.worker",
        about: "",
        extra: "",
        opts: &[SHELL_PID, TERMINAL, LEFTOVER, REDO, REPORTS, ASKED],
        subs: &[],
    },
    Cmd {
        name: "report",
        usage: "u.options",
        summary: "s.shellhook.report",
        about: "",
        extra: "",
        opts: &[
            SHELL,
            SHELL_PID,
            TERMINAL,
            LEFTOVER,
            Opt::flag("pending", None, "o.shellhook.pending"),
            Opt::value("above", None, "v.n", "o.shellhook.above"),
        ],
        subs: &[],
    },
    Cmd {
        name: "paste",
        usage: "u.options",
        summary: "s.shellhook.paste",
        about: "",
        extra: "",
        opts: &[SHELL, SHELL_PID, TERMINAL],
        subs: &[],
    },
    Cmd {
        name: "script",
        usage: "u.options",
        summary: "s.shellhook.script",
        about: "",
        extra: "",
        opts: &[SHELL, PROGRAM],
        subs: &[],
    },
    Cmd {
        name: "classify",
        usage: "u.options",
        summary: "s.shellhook.classify",
        about: "",
        extra: "",
        opts: &[SHELL],
        subs: &[],
    },
];

/// 这一层的全名。
const PATH: &str = "litemiyu shellhook";

/// 办 `litemiyu shellhook <args>`。
pub fn main(args: &[String]) -> ExitCode {
    let (hook, args) = hook(args);
    // 开着的 shell 里是升级以前印的脚本（`script.rs`）：旧脚本调的参数这一版不认时说一声重开终端（坑 A2）。
    let stale = hook.is_some_and(|hook| hook != script::STAMP);
    let code = run(args, stale);
    if stale && code == ExitCode::from(misuse::USAGE) {
        let words = Words::current();
        words.error(words.get("shellhook.stale"), None);
    }
    code
}

/// 脚本调的头上带的 `--hook <记号>` 拿出来，剩下的照原样。
fn hook(args: &[String]) -> (Option<&str>, &[String]) {
    match args {
        [flag, stamp, rest @ ..] if flag == "--hook" => (Some(stamp.as_str()), rest),
        _ => (None, args),
    }
}

fn run(args: &[String], stale: bool) -> ExitCode {
    let Some((name, rest)) = args.split_first() else {
        return super::print(&super::help::page(&Words::current(), PATH, &CMD));
    };
    if name == "-h" || name == "--help" {
        return super::print(&super::help::page(&Words::current(), PATH, &CMD));
    }
    // `remove` 是 `uninstall` 的另一个写法（项目主人 2026-12-02 定，Miyu 的 `miyu shellhook remove` 同一天加；安装脚本的
    // `uninstall`、`remove` 也是这样）：照 `uninstall` 办，帮助页写在它那一行。
    let known = CMD
        .sub(if name == ALIAS.0 { ALIAS.1 } else { name })
        .or_else(|| INTERNAL.iter().find(|cmd| cmd.name == name));
    let Some(cmd) = known else {
        let near = nearest(name, &CMD.sub_names(""));
        let bad = Misuse::UnknownSub(PATH.to_string(), name.clone(), near);
        return misuse::tell(&Words::current(), PATH, &bad);
    };
    let path = format!("{PATH} {name}");
    let parsed = match checked(cmd, rest) {
        Ok(parsed) => parsed,
        Err(bad) => return misuse::tell(&Words::current(), &path, &bad),
    };
    if parsed.has("help") {
        return super::print(&super::help::page(&Words::current(), &path, cmd));
    }
    match cmd.name {
        "install" => manage::install(&parsed, &Words::current()),
        "uninstall" => manage::uninstall(&parsed, &Words::current()),
        "status" => manage::status(&Words::current()),
        "doctor" => manage::doctor(&parsed, &Words::current()),
        "script" => print_script(&parsed, &path),
        "say" => say::run(&parsed, stale),
        "report" => say::report(&parsed),
        "paste" => paste(&parsed),
        "worker" => worker::run(&parsed),
        _ => classify_stdin(&parsed),
    }
}

/// 照 `cmd` 读参数；这一层的命令都不带词，`--shell` 写的得是认得的。
fn checked(cmd: &Cmd, args: &[String]) -> Result<Parsed, Misuse> {
    let parsed = parse::read(cmd, args)?;
    if let Some(word) = parsed.words.first() {
        return Err(Misuse::Unexpected(word.clone()));
    }
    if let Some(name) = parsed.value("shell")
        && Shell::named(name).is_none()
    {
        return Err(Misuse::BadValue("shell", name.to_string(), &shells::NAMES));
    }
    Ok(parsed)
}

/// `--shell` 写的那一种（[`checked`] 查过认得）。
fn written(parsed: &Parsed) -> Option<Shell> {
    parsed.value("shell").and_then(Shell::named)
}

/// 系统的原话说成人话（同旧程序的 `words.why`）。
fn why(words: &Words, raw: &str) -> String {
    Why::load(words.code()).say(raw)
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// 给了 `--shell` 的照它，没给的照上一层进程认；认不出的说一声，连同能写哪几种。
fn chosen(parsed: &Parsed, words: &Words) -> Result<Shell, ExitCode> {
    written(parsed).or_else(shells::detect).ok_or_else(|| {
        let names: Vec<&str> = ALL.iter().map(|shell| shell.name()).collect();
        let hint = words.say(
            "shellhook.unknown_shell.hint",
            &[("shells", &misuse::joined(words, &names))],
        );
        words.error(words.get("shellhook.unknown_shell"), Some(&hint));
        ExitCode::FAILURE
    })
}

/// 启动文件在哪；没有 `HOME` 的说一声。
fn target(shell: Shell, words: &Words) -> Result<PathBuf, ExitCode> {
    shell.target(&env).ok_or_else(|| {
        words.error(words.get("shellhook.no_home"), None);
        ExitCode::FAILURE
    })
}

/// 读不了、写不进：说一声，退出码 1。
fn failed(words: &Words, key: &str, path: &Path, error: &std::io::Error) -> ExitCode {
    let file = path.display().to_string();
    let reason = why(words, &error.to_string());
    words.error(
        &words.say(key, &[("file", &file), ("reason", &reason)]),
        None,
    );
    ExitCode::FAILURE
}

/// 别家的集成写成一句：哪个文件（第几行）是什么。
fn other_line(words: &Words, other: &Elsewhere) -> String {
    let key = match other.kind {
        Other::Miyu => "shellhook.other.miyu",
        Other::OldMiyu => "shellhook.other.old",
        Other::Maybe => "shellhook.other.maybe",
    };
    other_line_with(words, other, key)
}

/// 同 [`other_line`]，说法照 `key`（里面的 `{where}` 换成哪个文件、第几行）。
fn other_line_with(words: &Words, other: &Elsewhere, key: &str) -> String {
    let path = other.path.display().to_string();
    let place = match other.line {
        Some(line) => words.say(
            "shellhook.at_line",
            &[("path", &path), ("line", &line.to_string())],
        ),
        None => path,
    };
    words.say(key, &[("where", &place)])
}

/// `shellhook script --shell <名字> --program <路径>`：印这种 shell 的脚本。两个都得写。
fn print_script(parsed: &Parsed, path: &str) -> ExitCode {
    match (written(parsed), parsed.value("program")) {
        (Some(shell), Some(program)) => super::print(&script::render(shell, Path::new(program))),
        _ => misuse::tell(&Words::current(), path, &Misuse::Missing(path.to_string())),
    }
}

/// `shellhook classify`：标准输入是多行的一段，是命令退出码 0，是一句话 1；读不了的 2（脚本照命令办）。
fn classify_stdin(parsed: &Parsed) -> ExitCode {
    let mut text = String::new();
    if std::io::stdin().read_to_string(&mut text).is_err() {
        return ExitCode::from(misuse::USAGE);
    }
    match classify::is_shell_command(&text, written(parsed).unwrap_or(Shell::Fish)) {
        true => ExitCode::SUCCESS,
        false => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_ask;
#[cfg(test)]
mod tests_blank;

/// 办 `shellhook paste`（SP-1，`lm2_ui::shellhook::paste`）。退出码和标准输出：
/// - 0：收成了，标准输出是插进命令行的字（块上的字）。
/// - 1：读不到剪贴板（命令没装、失败了、是空的），什么都不印：fish 退回它自己的粘贴，zsh、bash 什么都不做（同 Miyu）。
/// - 2：剪贴板里有东西、收不成（不是文字、图片收不下、剪贴板说它有图），标准输出是说给人看的原因：脚本照各自 shell 的办法
///   显示它，不往命令行里插任何东西，也不退回。
fn paste(parsed: &Parsed) -> ExitCode {
    use std::io::Write;
    let shell = parsed
        .value("shell-pid")
        .and_then(|pid| pid.parse::<u32>().ok())
        .unwrap_or_else(std::process::id);
    let token = parsed.value("terminal").unwrap_or_default();
    let (code, out) = match lm2_ui::shellhook::paste(token, shell) {
        Ok(Pasted::Insert(text)) => (0, text),
        Ok(Pasted::Refused(note)) => (2, note),
        Ok(Pasted::Fallback(_)) | Err(_) => (1, String::new()),
    };
    let mut stdout = std::io::stdout();
    drop(stdout.write_all(out.as_bytes()));
    drop(stdout.flush());
    ExitCode::from(code)
}
