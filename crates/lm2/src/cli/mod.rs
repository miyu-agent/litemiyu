//! 命令行：读启动参数（照 litemiyu `cli/mod.rs`）。不带子命令的进全屏，`ask` 当场办完、交回退出码，`help`（和
//! `--help`、`--version`）印了就退出。命令一张表（[`ROOT`]）：解析、帮助页都照它。
//!
//! 阶段 1 的临时开发状态：`--preset`、`--bare` 解析照认、帮助照印，真用到时说一句「这项功能还没有
//! 接上（阶段 3）」、以 2 退出。`--rescue`（连同只给应急模式用的 `--base-url`、`--api`、全屏的 `--model`）阶段 3 接上（P14）。
//! `config` 阶段 2 块五接上：直接进配置界面（同 litemiyu）。`acp` 阶段 3 接上（`acp/`）。`shellhook` 阶段 3 接上
//! （`shellhook/`，自己读后面的参数：脚本调的头上带 `--hook`，子命令各有各的选项）。

mod acp;
mod ask;
mod help;
mod misuse;
mod parse;
mod preset;
mod shellhook;
mod spec;
mod why;
mod words;

use std::io::Write;
use std::process::ExitCode;

use parse::Misuse;
use spec::{Cmd, Opt, nearest};
use words::Words;

/// 首次引导里「shell 集成」那一步要的两件（`shellhook/opening.rs`）：起全屏时交给界面。
pub use shellhook::SHELL_STEP;

/// 不带子命令时的选项（进全屏的那几样）。
const ROOT_OPTS: &[Opt] = &[
    Opt::value("session", Some('s'), "v.id", "o.root.session"),
    Opt::flag("continue", Some('c'), "o.root.continue"),
    Opt::value("preset", None, "v.preset", "o.root.preset"),
    Opt::flag("bare", None, "o.root.bare"),
    Opt::flag("rescue", None, "o.root.rescue"),
    Opt::value("base-url", None, "v.url", "o.root.base_url"),
    Opt::value("model", None, "v.name", "o.root.model"),
    Opt::value("api", None, "v.api", "o.root.api"),
    Opt::flag("version", Some('V'), "o.version"),
];

const fn leaf(name: &'static str, usage: &'static str, summary: &'static str) -> Cmd {
    Cmd {
        name,
        usage,
        summary,
        about: "",
        extra: "",
        opts: &[],
        subs: &[],
    }
}

/// 整张表。
static ROOT: Cmd = Cmd {
    name: "litemiyu",
    usage: "u.root",
    summary: "s.root",
    about: "a.root",
    extra: "x.root",
    opts: ROOT_OPTS,
    subs: &[
        Cmd {
            about: "a.acp",
            ..leaf("acp", "", "s.acp")
        },
        ask::CMD,
        Cmd {
            about: "a.config",
            ..leaf("config", "", "s.config")
        },
        shellhook::CMD,
        leaf("help", "u.help", "s.help"),
    ],
};

/// 读完启动参数以后怎么办。
pub enum Start {
    /// 办完了：这个退出码退出。
    Done(ExitCode),
    /// 进全屏；`-s`、`-c` 的带着要直接打开的旧会话的编号，`--preset`、`--bare` 的带着第一个新会话的预设（阶段 3 P7）。
    Fullscreen(Option<String>, Option<String>),
    /// `litemiyu config`：直接进配置界面，主菜单按 `Esc` 程序就退出。
    Config,
    /// `litemiyu shellhook setup`：只走配置引导（shell 集成在还没配供应商、人按了 `Enter` 时起的），走完了、中途退出了都退出
    /// 程序（回到 shell）。不是给人敲的，帮助页不列。
    Setup,
    /// `litemiyu --rescue`（阶段 3 的 P14）：进应急模式的全屏界面，带着命令行给的那几样（`--bare` 的另带第一个新会话的预设）。
    Rescue(lm2_core::rescue::Args, Option<String>),
}

/// 读启动参数，`ask`、`help` 当场办完。不带参数的一句字都不读，直接进全屏。
pub fn start() -> Start {
    let mut args = Vec::new();
    for arg in std::env::args_os().skip(1) {
        match arg.into_string() {
            Ok(arg) => args.push(arg),
            Err(_) => {
                let words = Words::current();
                return Start::Done(misuse::tell(&words, "litemiyu", &Misuse::NotUtf8));
            }
        }
    }
    if args.is_empty() {
        return Start::Fullscreen(None, None);
    }
    command(&args)
}

/// 带了参数的（[`start`] 的后一半）：单独成一个函数，不带参数直接进全屏的那一条路不碰它的页（2026-11-27 帮手五十四：这个包照
/// `opt-level = "z"` 编以后 `start` 不再内联进 `main`，整个分派连同各个子命令留在 `start` 里，空闲时多碰两页）。
#[inline(never)]
fn command(args: &[String]) -> Start {
    let first = args[0].as_str();
    if first.starts_with('-') {
        return fullscreen(args);
    }
    let words = Words::current();
    if first == "config" {
        return config(&words, &args[1..]);
    }
    // shell 集成请来的配置引导（`shellhook/`）：要进全屏，不在 `shellhook::main` 里办。
    if first == "shellhook" && args[1..] == ["setup"] {
        return Start::Setup;
    }
    Start::Done(match first {
        "help" => help_command(&words, &args[1..]),
        "acp" => acp_command(&words, &args[1..]),
        "shellhook" => shellhook::main(&args[1..]),
        "ask" => {
            let path = "litemiyu ask";
            match parse::read(&ask::CMD, &args[1..]) {
                Err(bad) => misuse::tell(&words, path, &bad),
                Ok(parsed) if parsed.has("help") => print(&help::page(&words, path, &ask::CMD)),
                Ok(parsed) => ask::ask(parsed, &words),
            }
        }
        _ => {
            // `acp` 是给编辑器起的，不是给人敲的：敲错的词不往它上面猜（同 litemiyu）。
            let near = nearest(first, &ROOT.sub_names("acp"));
            misuse::unknown_command(&words, first, near)
        }
    })
}

/// `litemiyu config`（同 litemiyu `cli/mod.rs` 的 `config`）：`-h`、`--help` 印帮助；后面多写了词的照参数不对说；别的（连同只写了
/// `--` 的）直接进配置界面。
fn config(words: &Words, args: &[String]) -> Start {
    let Some(cmd) = ROOT.sub("config") else {
        return Start::Done(not_yet(words, "3"));
    };
    if args.is_empty() {
        return Start::Config;
    }
    let path = "litemiyu config";
    match parse::read(cmd, args) {
        Err(bad) => Start::Done(misuse::tell(words, path, &bad)),
        Ok(parsed) if parsed.has("help") => Start::Done(print(&help::page(words, path, cmd))),
        Ok(parsed) => match parsed.words.first() {
            Some(word) => Start::Done(misuse::tell(words, path, &Misuse::Unexpected(word.clone()))),
            None => Start::Config,
        },
    }
}

/// `litemiyu acp`：`-h`、`--help` 印帮助；后面多写了词的照参数不对说；别的照 ACP 和编辑器对话（`acp/`）。
fn acp_command(words: &Words, args: &[String]) -> ExitCode {
    let Some(cmd) = ROOT.sub("acp") else {
        return not_yet(words, "3");
    };
    let path = "litemiyu acp";
    match parse::read(cmd, args) {
        Err(bad) => misuse::tell(words, path, &bad),
        Ok(parsed) if parsed.has("help") => print(&help::page(words, path, cmd)),
        // 后面多写的词不管、照常起（同旧程序：编辑器起它，多写的不是人敲错的）。
        Ok(_) => acp::acp(words),
    }
}

/// 说一句「这项功能还没有接上（阶段 `stage`）」，交回退出码 2。
fn not_yet(words: &Words, stage: &str) -> ExitCode {
    words.error(&words.say("not_yet", &[("stage", stage)]), None);
    ExitCode::from(misuse::USAGE)
}

/// `litemiyu help [<命令> [<子命令>…]]`：印那一页。
fn help_command(words: &Words, names: &[String]) -> ExitCode {
    let mut cmd = &ROOT;
    let mut path = "litemiyu".to_owned();
    for name in names {
        let Some(sub) = cmd.sub(name) else {
            let near = nearest(name, &cmd.sub_names(""));
            return match cmd.name {
                "litemiyu" => misuse::unknown_command(words, name, near),
                _ => {
                    let bad = Misuse::UnknownSub(path.clone(), name.clone(), near);
                    misuse::tell(words, &path, &bad)
                }
            };
        };
        path = format!("{path} {name}");
        cmd = sub;
    }
    print(&help::page(words, &path, cmd))
}

/// 不带子命令、带着选项：`--help`、`--version` 印了就退出；`-s`、`-c` 先查会话。
fn fullscreen(args: &[String]) -> Start {
    let words = Words::current();
    let parsed = match parse::read(&ROOT, args) {
        Ok(parsed) => parsed,
        Err(bad) => return Start::Done(misuse::tell(&words, "litemiyu", &bad)),
    };
    // `--version` 在读配置以前：整行读得了才算。
    if parsed.has("version") && parsed.words.is_empty() {
        let version = format!("litemiyu {}\n", lm2_core::prompt::VERSION);
        return Start::Done(print(&version));
    }
    if let Some(word) = parsed.words.first() {
        // 应急模式不写盘，没有配置界面（`config` 只认排头的那一个，写在 `--rescue` 后面的走到这里）：照实说，不说成「未知命令
        // 'config'，是不是 'config'」。退出码照参数不对的。
        if word == "config" && parsed.has("rescue") {
            let hint = words.say("see_help", &[("command", "litemiyu")]);
            words.error(words.get("rescue_no_config"), Some(&hint));
            return Start::Done(ExitCode::from(misuse::USAGE));
        }
        // 子命令写在了选项后面（`litemiyu --rescue ask "hi"`，SM-3）：子命令只认排头的那一个（同帮助页的写法），照实说要写在
        // 最前面，不说成「未知命令 'ask'」又接一句「是不是想输入 'ask'」。
        if ROOT.sub(word).is_some() {
            let hint = words.say("see_help", &[("command", &format!("litemiyu {word}"))]);
            words.error(&words.say("command_first", &[("name", word)]), Some(&hint));
            return Start::Done(ExitCode::from(misuse::USAGE));
        }
        let near = nearest(word, &ROOT.sub_names("acp"));
        return Start::Done(misuse::unknown_command(&words, word, near));
    }
    if parsed.has("help") {
        return Start::Done(print(&help::page(&words, "litemiyu", &ROOT)));
    }
    let groups: &[&[&str]] = &[
        &["session", "continue"],
        &["rescue", "session"],
        &["rescue", "continue"],
    ];
    if let Err(bad) = parse::exclusive(&parsed, groups) {
        return Start::Done(misuse::tell(&words, "litemiyu", &bad));
    }
    // `--preset`、`--bare`（阶段 3 P7）：只管新会话，名字照这一刻的配置查（应急模式只认自带的两个）。
    let preset = match preset::checked(&parsed, &words, "litemiyu") {
        Ok(preset) => preset,
        Err(code) => return Start::Done(code),
    };
    // 应急模式（阶段 3 的 P14）：命令行给的地址、模型、接口种类交给全屏界面备（`lm2_ui` 的 `rescue.rs`）。不写 `--rescue` 的，
    // 这三个照旧程序不管。
    if parsed.has("rescue") {
        let value = |long| parsed.value(long).map(str::to_owned);
        return Start::Rescue(
            lm2_core::rescue::Args {
                base_url: value("base-url"),
                model: value("model"),
                api: value("api"),
            },
            preset,
        );
    }
    if !parsed.has("session") && !parsed.has("continue") {
        return Start::Fullscreen(None, preset);
    }
    // 打开旧会话：在不在、有没有别的窗口开着照实说（退出码 1）；在的话进全屏直接打开它（同会话列表里点它）。
    match ask::check(&words, parsed.value("session")) {
        Ok(id) => Start::Fullscreen(Some(id), None),
        Err(not) => {
            words.error(&not.message, None);
            Start::Done(ExitCode::FAILURE)
        }
    }
}

/// 印到标准输出，交回 0；标准输出那头关了的（`| head`）照样 0，不崩。
fn print(text: &str) -> ExitCode {
    let mut out = std::io::stdout().lock();
    // 写不进的（那头关了）没处可报。
    let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
    ExitCode::SUCCESS
}

/// 全屏起不来的原因，照命令行的说法报（`litemiyu: ` 打头）。
pub fn fullscreen_failed(message: &str) {
    Words::current().error(message, None);
}
