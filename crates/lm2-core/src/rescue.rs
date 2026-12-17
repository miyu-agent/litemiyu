//! 应急模式 `litemiyu --rescue`、`litemiyu ask --rescue`（阶段 3 的 P14，照旧程序 `rescue.rs`、`lm-engine/src/configured/rescue.rs`；
//! 用户文档 `docs/zh/guide/rescue.md`）：只要程序起得来、网络通就能用。什么都不写盘，不依赖配置文件。
//!
//! 这里是进程里的一个开关（[`enter`] 以后 [`on`] 是真）和这一次运行的配置：配置、密钥读得到就用，读不到、读坏了照全空办，记下
//! 为什么；环境变量、命令行给的供应商盖在上面（一家编号 [`PROVIDER`]，`models.chat` 指到它的模型）。之后读配置的一律照这一份
//! （[`crate::setup::config`]），`/model` 选的记成新会话默认的只改这一份（[`set_chat`]），不写进文件。
//!
//! 不写盘落在各自那一处，读的、拼请求的走的还是平常那一套：会话的日志放在内存里（`store/log.rs` 的 `Backing::Memory`，拼请求、
//! 压缩、撤回照旧从日志读），`meta.json`、锁、`busy` 都没有（`store.rs`）；后台命令的输出放在内存里（`jobs/sink.rs`）；附的图、
//! 模型目录的名字索引放进这里的一张表（[`hold`]、[`held`]）。没有的：技能、MCP、记忆（`prompt/facts.rs`、`turn/conn.rs`），派子代理、
//! 跨会话消息（会话那一头不起），联网取模型目录；没人看着的一次运行（`ask --rescue`）连缓存里的模型目录也不读。
//!
//! | 环境变量 | 命令行 | 是什么 | 缺省 |
//! |---|---|---|---|
//! | `LITEMIYU_RESCUE_BASE_URL` | `--base-url <地址>` | 供应商的地址，驱动在后面接路径 | 没有；给了模型就得给它 |
//! | `LITEMIYU_RESCUE_MODEL` | `--model <名字>` | 模型名 | 没有；给了地址就得给它 |
//! | `LITEMIYU_RESCUE_API` | `--api <种类>` | 接口种类：`openai-chat`、`anthropic`、`openai-responses` | `openai-chat` |
//! | `LITEMIYU_RESCUE_API_KEY` | （只认环境变量） | key | 不带认证头 |
//!
//! 命令行盖过环境变量，两样都盖过配置。key 只从环境变量给：命令行参数谁都看得到（进程列表）。读了以后不从本进程的环境里摘（摘
//! 环境变量要 `unsafe`）：`shell` 起的命令拿不到名字以 `LITEMIYU_` 开头的（`tools/shell/env.rs`）；界面自己起的编辑器、剪贴板、
//! 打开链接的子进程另外摘掉它。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use crate::setup::Paths;
use crate::toml::{self, Doc, Value};

/// 地址。
pub const BASE_URL: &str = "LITEMIYU_RESCUE_BASE_URL";
/// 模型名。
pub const MODEL: &str = "LITEMIYU_RESCUE_MODEL";
/// 接口种类。
pub const API: &str = "LITEMIYU_RESCUE_API";
/// key。
pub const API_KEY: &str = "LITEMIYU_RESCUE_API_KEY";

/// 给的供应商在配置里的编号：模型写成 `rescue/<模型>`。
pub const PROVIDER: &str = "rescue";

/// 接口种类没给时用的。
const DEFAULT_API: &str = "openai-chat";

/// key 最长多少字节（同旧程序的密钥）。
const KEY_BYTES: usize = 16 * 1024;

/// 找不到家目录（`HOME` 没设、也没设 `LITEMIYU_HOME`）时当数据那几处的地方：不存在、也不会建（应急模式什么都不写），读配置、
/// `prompt.md` 读不到照没有办。
pub const NOWHERE: &str = "/nonexistent/litemiyu";

/// 带的工具（文件和命令那几件）：跑命令、看图和文件、改文件、看后台命令。原生的只有 `shell`、`view`，别的经命令用（CT-3）；
/// 读、写文件用 shell 里的命令（CT-3b 删了 `read`、`write`、`edit`，`edit` 换成 `apply_patch`）。
pub const TOOLS: [&str; 4] = ["shell", "view", "apply_patch", "jobs"];

/// 有人看着的全屏界面另带的：定时触发（`/loop` 要的）。原来还有提问（`ask_user`，CT-3b 删了）。
pub const ATTENDED_TOOL: &str = "schedule_wakeup";

/// 命令行里和应急模式有关的几样（读命令行在 `lm2` 的 `cli/`）。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Args {
    /// `--base-url` 的值。
    pub base_url: Option<String>,
    /// `--model` 的值。
    pub model: Option<String>,
    /// `--api` 的值。
    pub api: Option<String>,
}

/// 备好的：配置读不了的为什么（读得了、没有文件的没有）、给了供应商没给 key、用哪个模型。
#[derive(Debug, Clone, Default)]
pub struct Prepared {
    pub unreadable: Option<String>,
    pub keyless: bool,
    /// `models.chat`：还没开会话时底栏照它写。
    pub chat: Option<String>,
}

/// 进不了的为什么。
#[derive(Debug, PartialEq, Eq)]
pub enum NotReady {
    /// 没有能用的模型：缺这几个环境变量（命令行也能给的那几个），连同配置读不了的为什么（读得了、没有配置的没有）。
    Missing(Vec<&'static str>, Option<String>),
    /// 给的哪一样写得不对：环境变量的名字。
    Bad(&'static str),
}

/// 进了应急模式以后的：这一次运行的配置（[`set_chat`] 改它），是不是有人看着。
struct State {
    doc: Mutex<Doc>,
    attended: bool,
}

static STATE: OnceLock<State> = OnceLock::new();

/// 进应急模式：之后读配置的照 `doc`；`attended` 是有人看着（全屏界面、写了 `--yes` 的 `ask --rescue`；同旧程序没发 `Unattended` 的）。一个进程只进一次，再进的不算。
#[optimize(size)]
pub fn enter(doc: Doc, attended: bool) {
    let _ = STATE.set(State {
        doc: Mutex::new(doc),
        attended,
    });
}

/// 这个进程是应急模式。
#[optimize(size)]
pub fn on() -> bool {
    STATE.get().is_some()
}

/// 应急模式、有人看着（全屏界面）。
#[optimize(size)]
pub fn attended() -> bool {
    STATE.get().is_some_and(|s| s.attended)
}

#[optimize(size)]
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 应急模式下这一次运行的配置（拷一份）；不是应急模式的没有。
#[optimize(size)]
pub fn doc() -> Option<Doc> {
    let state = STATE.get()?;
    Some(Doc {
        entries: lock(&state.doc).entries.clone(),
    })
}

/// `/model` 选的记成新会话默认的（应急模式下只在这一次运行里有效，`/new` 照它开）：只改内存里的这一份。
#[optimize(size)]
pub fn set_chat(reference: &str) {
    if let Some(state) = STATE.get() {
        put(
            &mut lock(&state.doc),
            &["models", "chat"],
            Value::Str(reference.to_owned()),
        );
    }
}

/// 这件工具应急模式下带不带（自带的工具说明照它筛，[`crate::turn::Conn`]）。
#[optimize(size)]
pub fn keeps(tool: &str) -> bool {
    TOOLS.contains(&tool) || (attended() && tool == ATTENDED_TOOL)
}

/// 自带的工具说明（OpenAI Chat 的写法的数组，照名字排）里应急模式带的那几件（[`keeps`]），先后不变。
#[optimize(size)]
pub(crate) fn tools(all: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    let read = lm2_json::raw::elements(all.as_bytes(), &mut |raw| {
        let text = std::str::from_utf8(raw).unwrap_or_default();
        let name = text
            .split_once("\"name\":\"")
            .and_then(|(_, rest)| rest.split_once('"'))
            .map(|(name, _)| name);
        if name.is_some_and(keeps) {
            kept.push(text);
        }
        Ok(())
    });
    match read {
        Ok(()) => format!("[{}]", kept.join(",")),
        Err(_) => all.to_owned(),
    }
}

/// 照命令行 `args`、环境 `env` 备好：交回这一次运行的配置（还没进，调的一方照它 [`enter`]）和备好的那几样。数据那几处照 `paths`
/// （找不到家目录的是 [`NOWHERE`]，那里什么都读不到）。
///
/// # Errors
///
/// 见 [`NotReady`]。
#[optimize(size)]
pub fn prepare(
    args: &Args,
    env: impl Fn(&str) -> Option<String>,
    paths: &Paths,
) -> Result<(Doc, Prepared), NotReady> {
    let get = |given: &Option<String>, name: &str| {
        given
            .clone()
            .or_else(|| env(name))
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    let base_url = get(&args.base_url, BASE_URL);
    let model = get(&args.model, MODEL);
    let api = get(&args.api, API);
    let key = match env(API_KEY).filter(|value| !value.trim().is_empty()) {
        Some(value) => {
            let value = value.trim();
            if value.chars().any(char::is_control) || value.len() > KEY_BYTES {
                return Err(NotReady::Bad(API_KEY));
            }
            Some(value.to_owned())
        }
        None => None,
    };
    let any = base_url.is_some() || model.is_some() || api.is_some() || key.is_some();
    let given = match (base_url, model) {
        (Some(base_url), Some(model)) => Some((base_url, model, api)),
        (base_url, model) if any => {
            let missing = [(base_url.is_none(), BASE_URL), (model.is_none(), MODEL)];
            let missing = missing.iter().filter(|(gone, _)| *gone).map(|(_, n)| *n);
            return Err(NotReady::Missing(missing.collect(), None));
        }
        _ => None,
    };
    let (mut doc, unreadable) = load(paths);
    let keyless = given.is_some() && key.is_none();
    if let Some((base_url, model, api)) = given {
        let api = api.unwrap_or_else(|| DEFAULT_API.to_owned());
        if lm2_net::Url::parse(&base_url).is_err() {
            return Err(NotReady::Bad(BASE_URL));
        }
        if crate::drivers::Driver::parse(&api).is_none() {
            return Err(NotReady::Bad(API));
        }
        if model.chars().any(char::is_control) {
            return Err(NotReady::Bad(MODEL));
        }
        let ours = |p: &Vec<String>| p.len() > 1 && p[0] == "providers" && p[1] == PROVIDER;
        doc.entries.retain(|(p, _)| !ours(p));
        let at = |k: &str| vec!["providers".to_owned(), PROVIDER.to_owned(), k.to_owned()];
        doc.entries.push((at("driver"), Value::Str(api)));
        doc.entries.push((at("base_url"), Value::Str(base_url)));
        if let Some(key) = key {
            doc.entries.push((at("key"), Value::Str(key)));
        }
        let chat = format!("{PROVIDER}/{model}");
        put(&mut doc, &["models", "chat"], Value::Str(chat));
    }
    let chat = doc
        .str(&["models", "chat"])
        .filter(|chat| !chat.starts_with('@'))
        .map(str::to_owned);
    if chat.is_none() {
        return Err(NotReady::Missing(vec![BASE_URL, MODEL], unreadable));
    }
    Ok((
        doc,
        Prepared {
            unreadable,
            keyless,
            chat,
        },
    ))
}

/// 读 `paths` 那一处的配置（读不了、读坏了的照全空办），连同配置、密钥读不了的为什么（照旧程序 `LoadError` 的说法，界面照
/// `why` 的那张表换成人话）。
#[optimize(size)]
fn load(paths: &Paths) -> (Doc, Option<String>) {
    let mut unreadable = None;
    let text = match crate::conf::read(&paths.config_file()) {
        Ok(Some(read)) => read.text,
        Ok(None) => String::new(),
        Err(error) => {
            unreadable = Some(format!("config.toml: {error}"));
            String::new()
        }
    };
    let doc = toml::parse(&text).unwrap_or_else(|e| {
        unreadable = Some(format!(
            "config.toml: not valid TOML at line {}, column {}",
            e.line, e.column
        ));
        Doc::default()
    });
    if unreadable.is_none() {
        match crate::conf::read(&paths.secrets_file()) {
            Ok(Some(read)) => {
                if let Err(e) = toml::parse(&read.text) {
                    unreadable = Some(format!(
                        "secrets.toml: not valid TOML at line {}, column {}",
                        e.line, e.column
                    ));
                }
            }
            Ok(None) => {}
            Err(error) => unreadable = Some(format!("secrets.toml: {error}")),
        }
    }
    (doc, unreadable)
}

/// 把 `path` 这一格换成 `value`（没有的加在最后）。
#[optimize(size)]
fn put(doc: &mut Doc, path: &[&str], value: Value) {
    let same = |p: &Vec<String>| p.len() == path.len() && p.iter().zip(path).all(|(a, b)| a == b);
    doc.entries.retain(|(p, _)| !same(p));
    doc.entries
        .push((path.iter().map(|s| (*s).to_owned()).collect(), value));
}

/// 应急模式下要「存」的几样（附的图的 blob、模型目录的名字索引）：路径 → 内容，进程退出就没了。
static HELD: Mutex<Option<HashMap<PathBuf, Arc<[u8]>>>> = Mutex::new(None);

/// 存一份：`path` 是平常写盘的那一处（读的一方照同一个路径找）。
#[optimize(size)]
pub(crate) fn hold(path: &Path, bytes: Vec<u8>) {
    lock(&HELD)
        .get_or_insert_with(HashMap::new)
        .insert(path.to_path_buf(), Arc::from(bytes));
}

/// 存过的那一份；没存过的没有（平常也没有：不是应急模式的什么都不存）。
#[optimize(size)]
pub(crate) fn held(path: &Path) -> Option<Arc<[u8]>> {
    lock(&HELD).as_ref()?.get(path).cloned()
}

#[cfg(test)]
mod tests;
