//! `litemiyu ask`：不进全屏，说一句就回（照 litemiyu `cli/ask/` 和用户文档 `docs/zh/guide/cli.md` 的「litemiyu ask」）。
//! 读参数、凑话（`input.rs`）、看有没有能用的模型、找会话，交给 `run.rs` 跑一个回合；三种输出在 `text.rs`、`out.rs`。
//!
//! 高危命令 2026-11-28 起直接拒、不再问人，2026-12-07 起整个不拦（HZ-3）；「要人确认」（交给对方 agent 的回合里对方要的确认）随这个功能 2026-12-05 去掉了
//! （RM-1），不再有以 4 退出的情形。`--yes` 照旧收下（不让已有的脚本出错）：让模型问人的题照「没答」交（`run.rs` 的
//! `Unattended`），应急模式里算有人看着。
//!
//! 应急模式（`--rescue`，阶段 3 的 P14）：照命令行、环境变量备好（同 `litemiyu --rescue`，[`lm2_core::rescue`]），会话只在内存里，
//! 工具只有文件和命令那五件；没有能用的模型的以 5 退出。
//!
//! 阶段 1 没有的（归阶段 3）：`--preset`、`--bare` 说一句还没有接上、以 2 退出；
//! 对开在别的窗口里的会话说话（LM-59）照「已在其他窗口打开」报、以 1 退出；后台命令不等回报，收尾时整组停掉。

mod close;
pub(crate) mod input;
mod out;
mod remote;
mod reports;
mod run;
pub(crate) mod steps;
mod text;
mod wash;

use std::path::PathBuf;
use std::process::ExitCode;

use out::Ending;

use super::misuse;
use super::parse::{self, Misuse, Parsed};
use super::spec::{Cmd, Opt};
use super::why::Why;
use super::words::Words;
use lm2_core::setup::{self, Paths, Unready};
use lm2_core::store::{self, OpenError, Session};

/// 表里的这一条（选项照 litemiyu）。
pub const CMD: Cmd = Cmd {
    name: "ask",
    usage: "u.ask",
    summary: "s.ask",
    about: "a.ask",
    extra: "x.ask",
    opts: &[
        Opt::flag("continue", Some('c'), "o.ask.continue"),
        Opt::value("session", Some('s'), "v.id", "o.ask.session"),
        Opt::value("cd", Some('C'), "v.dir", "o.ask.cd"),
        Opt::value("format", None, "v.format3", "o.ask.format"),
        Opt::value("preset", None, "v.preset", "o.ask.preset"),
        Opt::flag("bare", None, "o.ask.bare"),
        Opt::flag("yes", None, "o.ask.yes"),
        Opt::value("timeout", None, "v.time", "o.ask.timeout"),
        Opt::value("max-steps", None, "v.n", "o.ask.max_steps"),
        Opt::flag("rescue", None, "o.ask.rescue"),
        Opt::value("base-url", None, "v.url", "o.root.base_url"),
        Opt::value("model", None, "v.name", "o.ask.model"),
        Opt::value("file", None, "v.file", "o.ask.file"),
        Opt::value("api", None, "v.api", "o.root.api"),
    ],
    subs: &[],
};

/// 三种输出。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Text,
    Json,
    Jsonl,
}

/// 开好会话以前就办不下去的。
enum Early {
    /// 参数不对（还没说）。
    Misuse(Misuse),
    /// 别的：话已经说过了。
    Ended(Ending),
}

/// 说一句错，交回收尾。
fn early(words: &Words, exit: u8, reason: &'static str, message: &str) -> Early {
    words.error(message, None);
    Early::Ended(Ending::early(exit, reason))
}

/// 办 `litemiyu ask`。
pub fn ask(parsed: Parsed, words: &Words) -> ExitCode {
    // 要连网：macOS 上先在后台读钥匙串（KC-1，`lm2-core/src/setup/tls/keychain.rs`）。
    lm2_core::setup::keychain_prefetch();
    let (format, bad) = match parsed.value("format") {
        None | Some("text") => (Format::Text, None),
        Some("json") => (Format::Json, None),
        Some("jsonl") => (Format::Jsonl, None),
        Some(other) => (
            Format::Text,
            Some(Misuse::BadValue(
                "format",
                other.to_owned(),
                &["text", "json", "jsonl"],
            )),
        ),
    };
    let mut output: Box<dyn out::Output + '_> = Box::new(out::Watched(out::new(format, words)));
    let planned = match bad {
        Some(bad) => Err(Early::Misuse(bad)),
        None => plan(&parsed, words),
    };
    let ending = match planned {
        Ok(plan) => {
            let code = run::drive(plan, words, output.as_mut());
            // 标准输出那头关了：同被 `SIGPIPE` 结束的程序（`lm2_ui::stdout_gone`）。
            return ExitCode::from(match lm2_ui::stdout_gone::closed() {
                true => lm2_ui::stdout_gone::EXIT,
                false => code,
            });
        }
        Err(Early::Misuse(bad)) => {
            // 参数不对：照 litemiyu 说话；`json`、`jsonl` 另在标准输出上印收尾的那一行。
            // 退出码由下面的 `Ending` 带（同是 `misuse::USAGE`），`tell` 交回的那一个不用。
            let _ = misuse::tell(words, "litemiyu ask", &bad);
            Ending::early(misuse::USAGE, "usage")
        }
        Err(Early::Ended(ending)) => ending,
    };
    output.finish(&ending, &[], None);
    ExitCode::from(ending.exit)
}

/// 读好、查过的：照它跑一个回合。
pub struct Plan {
    pub paths: Paths,
    pub model: setup::Model,
    /// 接着说的会话（打开了的）；新开的是 `None`。
    pub session: Option<Session>,
    pub message: String,
    pub cwd: PathBuf,
    pub timeout: Option<std::time::Duration>,
    pub max_steps: Option<u32>,
    /// `--yes`：模型问人的题照「没答」交（不写的照「没人能答」跳过）。
    pub yes: bool,
    /// 要接着说的会话正开在别的窗口里（阶段 3 P4）：它的编号，和写了却不起作用的几个选项。
    pub remote: Option<String>,
    pub ignored: Vec<&'static str>,
    /// 新开的会话用的预设（阶段 3 P7：`--preset`、`--bare`、默认预设）。
    pub preset: lm2_core::presets::Chosen,
}

/// 读参数、凑话、看模型、找会话，排成 [`Plan`]。先后同 litemiyu：参数、文件、`-C`、话、模型、会话。
fn plan(parsed: &Parsed, words: &Words) -> Result<Plan, Early> {
    parse::exclusive(parsed, &[&["session", "continue"]]).map_err(Early::Misuse)?;
    parse::only_new(parsed, &["cd", "bare", "preset", "rescue"]).map_err(Early::Misuse)?;
    // 预设（阶段 3 P7）：名字照这一刻的配置查（应急模式只认自带的两个），写错了的当场说（退出码 2）。
    let named = super::preset::checked(parsed, words, "litemiyu ask")
        .map_err(|_| Early::Ended(Ending::early(misuse::USAGE, "usage")))?;
    for rescue_only in ["base-url", "api"] {
        if parsed.has(rescue_only) && !parsed.has("rescue") {
            return Err(Early::Misuse(Misuse::Needs(rescue_only, "rescue")));
        }
    }
    let invalid = |long, text: &str, hint| Early::Misuse(Misuse::Invalid(long, text.into(), hint));
    let timeout = match parsed.value("timeout") {
        Some(t) => Some(parse::duration(t).ok_or_else(|| invalid("timeout", t, "hint.duration"))?),
        None => None,
    };
    let max_steps = match parsed.value("max-steps") {
        Some(t) => {
            let n = parse::positive(t).ok_or_else(|| invalid("max-steps", t, "hint.positive"))?;
            Some(u32::try_from(n).unwrap_or(u32::MAX))
        }
        None => None,
    };
    // `--file`：相对的照敲命令时的目录接成绝对的（不跟着 `-C` 换），不在的说清；路径照全屏选文件的写法接在话后面。
    let here = std::env::current_dir().unwrap_or_default();
    let mut files = Vec::new();
    for written in parsed.values("file") {
        let path = here.join(written);
        if !path.is_file() {
            let message = words.say("no_file", &[("path", written)]);
            return Err(early(words, 1, "failed", &message));
        }
        files.push(path);
    }
    if let Some(dir) = parsed.value("cd") {
        let path = std::path::Path::new(dir);
        if !path.is_dir() || std::env::set_current_dir(path).is_err() {
            return Err(invalid("cd", dir, "hint.dir"));
        }
    }
    let mut message = input::message(&parsed.words).map_err(|why| match why {
        input::NoMessage::Missing => Early::Misuse(Misuse::Missing("litemiyu ask".to_owned())),
        input::NoMessage::NotUtf8 => early(words, 2, "usage", words.get("stdin_not_utf8")),
        input::NoMessage::TooLong => early(words, 2, "usage", words.get("too_long")),
        input::NoMessage::Unreadable(e) => {
            let reason = Why::load(words.code()).say(&e);
            let message = words.say("stdin_unreadable", &[("reason", &reason)]);
            early(words, 1, "failed", &message)
        }
    })?;
    for file in &files {
        message.push(' ');
        message.push_str(&quoted(file));
    }
    let cwd = std::env::current_dir().map_err(|e| early(words, 1, "failed", &e.to_string()))?;
    // `--model`：应急模式的是应急的模型名（[`rescued`]）；平常的照配置查。
    let rescue = parsed.has("rescue");
    if rescue {
        rescued(parsed, words)?;
    }
    let paths = Paths::from_env()
        .map_err(|e| early(words, 1, "failed", &Why::load(words.code()).say(&e)))?;
    let preset = {
        let doc = match rescue {
            true => lm2_core::toml::Doc::default(),
            false => setup::config(&paths).ok().flatten().unwrap_or_default(),
        };
        match named.as_deref() {
            Some(name) => lm2_core::presets::choose(&doc, name).unwrap_or_default(),
            None => lm2_core::presets::default_of(&doc).0,
        }
    };
    let wanted = parsed.value("model").filter(|_| !rescue);
    let mut model = setup::model(&paths, wanted).map_err(|u| unready(words, &u, wanted))?;
    let mut remote = None;
    let session = match (parsed.value("session"), parsed.has("continue")) {
        (None, false) => None,
        (id, _) => match pick(words, id) {
            // 开在别的窗口里的主会话（阶段 3 P4）：不打开它，把话交给那个窗口。
            Err(NotFound {
                remote: Some(open), ..
            }) => {
                remote = Some(open);
                None
            }
            picked => {
                let session = picked.map_err(|not| early(words, 1, not.reason, &not.message))?;
                // 接着说的会话沿用它记着的模型（`--model` 写了的照写的）；配置里已经没有了的照配置的。
                if wanted.is_none()
                    && let Ok(kept) = setup::model(&paths, Some(&session.meta.model))
                {
                    model = kept;
                }
                Some(session)
            }
        },
    };
    let ignored = ["yes", "model", "max-steps"]
        .into_iter()
        .filter(|o| remote.is_some() && parsed.has(o))
        .map(|o| match o {
            "yes" => "--yes",
            "model" => "--model",
            _ => "--max-steps",
        })
        .collect();
    Ok(Plan {
        paths,
        model,
        session,
        message,
        cwd,
        timeout,
        max_steps,
        yes: parsed.has("yes"),
        remote,
        ignored,
        preset,
    })
}

/// 应急模式：照命令行、环境变量备好、进应急模式（同 `litemiyu --rescue`）；没有能用的模型的退出码 5，写得不对的 2。
fn rescued(parsed: &Parsed, words: &Words) -> Result<(), Early> {
    use lm2_core::rescue::{self, NotReady};
    let value = |long| parsed.value(long).map(str::to_owned);
    let args = rescue::Args {
        base_url: value("base-url"),
        model: value("model"),
        api: value("api"),
    };
    let paths =
        Paths::from_env().unwrap_or_else(|_| Paths::under(std::path::Path::new(rescue::NOWHERE)));
    match rescue::prepare(&args, |name| std::env::var(name).ok(), &paths) {
        Ok((doc, _)) => {
            // 写了 `--yes` 的算有人看着（同旧程序：不写的才发 `Unattended`），工具面上多问人、定时那两件，模型目录只读缓存里现成的。
            rescue::enter(doc, parsed.has("yes"));
            Ok(())
        }
        Err(NotReady::Missing(names, _)) => {
            let missing = names.join(", ");
            let message = words.say("rescue_missing", &[("missing", &missing)]);
            Err(early(words, 5, "no_model", &message))
        }
        Err(NotReady::Bad(name)) => {
            let message = words.say("rescue_bad", &[("name", name)]);
            Err(early(words, misuse::USAGE, "usage", &message))
        }
    }
}

/// 没有能用的模型：没配的以 5 退出（同 litemiyu），配置读不了的、点名的模型没有的以 1 退出。
fn unready(words: &Words, unready: &Unready, wanted: Option<&str>) -> Early {
    match unready {
        Unready::NoModel => {
            words.error(words.get("no_model"), Some(words.get("no_model.hint")));
            Early::Ended(Ending::early(5, "no_model"))
        }
        Unready::Config(reason) => {
            // 原因照界面的说法换（同旧程序 `words.why`）。
            let reason = Why::load(words.code()).say(reason);
            let message = words.say("config_unreadable", &[("reason", &reason)]);
            early(words, 1, "failed", &message)
        }
        Unready::Unknown(reason) => {
            let model = wanted.unwrap_or_default();
            let message = words.say("unknown_model", &[("model", model), ("reason", reason)]);
            early(words, 1, "unknown_model", &message)
        }
    }
}

/// 路径接在话后面的写法（同 litemiyu `input/label.rs` 的 `quoted`）：带空白、引号的用单引号括起来。
fn quoted(path: &std::path::Path) -> String {
    let text = path.display().to_string();
    if text.contains(|c: char| c.is_whitespace() || c == '\'' || c == '"') {
        format!("'{}'", text.replace('\'', r"'\''"))
    } else {
        text
    }
}

/// 找不到要的会话：为什么（`not_found`、`taken`、`failed`）、那一句。
pub struct NotFound {
    pub reason: &'static str,
    pub message: String,
    /// 是别的窗口开着的主会话（阶段 3 P4）：它的编号。
    pub remote: Option<String>,
}

/// `-s <编号>` 的那一个、`-c` 的最近那一个，打开它（拿着锁）。
pub fn pick(words: &Words, id: Option<&str>) -> Result<Session, NotFound> {
    let (paths, id) = pick_id(words, id)?;
    store::open(&paths.data, &id).map_err(|e| not_opened(words, &id, e))
}

/// 全屏的 `-s`、`-c`：查那一个在、没被别的窗口开着（不拿锁、不读日志；日志中间坏了一行的全屏只读打开），交回编号。
pub fn check(words: &Words, id: Option<&str>) -> Result<String, NotFound> {
    let (paths, id) = pick_id(words, id)?;
    store::check(&paths.data, &id).map_err(|e| not_opened(words, &id, e))?;
    Ok(id)
}

/// `-s <编号>` 写的编号，`-c` 的照会话列表的最近那一个。
fn pick_id(words: &Words, id: Option<&str>) -> Result<(Paths, String), NotFound> {
    let failed = |key: &str, why: String| NotFound {
        reason: "failed",
        message: words.say(key, &[("reason", &Why::load(words.code()).say(&why))]),
        remote: None,
    };
    let paths = Paths::from_env().map_err(|e| failed("list_failed", e))?;
    let id = match id {
        Some(id) => id.to_owned(),
        None => match store::list(&paths.data) {
            Ok(listed) => match listed.into_iter().next() {
                Some(meta) => meta.id,
                None => {
                    return Err(NotFound {
                        reason: "not_found",
                        message: words.get("no_sessions").to_owned(),
                        remote: None,
                    });
                }
            },
            Err(e) => return Err(failed("list_failed", e.to_string())),
        },
    };
    Ok((paths, id))
}

/// 开不成的照命令行的说法报。
fn not_opened(words: &Words, id: &str, e: OpenError) -> NotFound {
    let failed = |key: &str, why: String| NotFound {
        reason: "failed",
        message: words.say(key, &[("reason", &Why::load(words.code()).say(&why))]),
        remote: None,
    };
    match e {
        OpenError::Missing => NotFound {
            reason: "not_found",
            message: words.say("no_such_session", &[("id", id)]),
            remote: None,
        },
        OpenError::Taken => NotFound {
            reason: "taken",
            message: words.say("taken", &[("id", id)]),
            remote: Some(id.to_owned()),
        },
        // 子代理的会话，派出它的会话开在别的窗口里（阶段 3 P1）。
        OpenError::ParentTaken(parent) => NotFound {
            reason: "taken",
            message: words.say("taken_above", &[("id", id), ("parent", &parent)]),
            remote: None,
        },
        OpenError::Broken { line, .. } => {
            failed("open_failed", format!("session log broken at line {line}"))
        }
        OpenError::Io(e) => failed("open_failed", format!("session log not opened: {e}")),
    }
}
