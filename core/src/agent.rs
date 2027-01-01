//! 给别的程序用的接口：[`Agent`]。只是 [`Core`] 和事件循环外面的一层，会话怎样走一处都不在这里。用法见 `docs/库.md`。
//!
//! 有自己的界面、要知道得更多的程序直接用 [`Core`]（见 `front.rs`），不打开特性 `agent`，这一层就不编。

use std::fmt;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use crate::base::ev::{self, Event, Loop, Outside};
use crate::base::opt::{Bad, Kind, Why, split};
use crate::base::split::lean;
use crate::base::wait::{Now, Wait};
use crate::base::{disk, fsx, sys};
use crate::core::acp::{Said, Update};
use crate::core::conf::{self, Conf, Extra};
use crate::core::tools::kit::{Call, Kit, Listed};
use crate::core::{Core, SessionId as Session, edit, jobs, prompt, route, shared};

/// 哪里不对，一句英文。回合里出的错不在这里，在 [`Update::TurnEnd`] 里。
#[derive(Debug)]
pub struct Error(String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

fn wrong<T>(parts: &[&str]) -> Result<T, Error> {
    Err(Error(parts.concat()))
}

/// 开着一个 [`Agent`]：配置项、写盘线程、叫醒循环的管道都是整个进程一份。
static OPEN: AtomicBool = AtomicBool::new(false);

/// 拿着它的那一个丢掉以后，才能再开。写盘线程办完了才算：再开的那一个可能马上要读刚写的。
struct Only;

impl Drop for Only {
    fn drop(&mut self) {
        disk::wait();
        jobs::KEPT.lock().unwrap_or_else(PoisonError::into_inner).clear();
        sys::bury();
        OPEN.store(false, Ordering::Release);
    }
}

/// 循环里 [`Agent::turn`] 自己定的时，别处不用这个编号。
const ENOUGH: u32 = 0x7F00_0000;
/// 一条命令没了，低位是进程号。循环的信号事件由它换出来，核心分不出是哪里来的。
const CHILD: u32 = 0x7E00_0000;
const CHLD: Event = Event { token: ev::SIGNAL | sys::SIGCHLD as u32 };
/// 说没了又还收不了的（被调试器跟着的）、一个描述符都开不出来的，隔多少毫秒看一眼。
const LOOK_MS: u64 = 20;

/// 怎样开一个 [`Agent`]：从 [`Agent::new`] 来，写好以后 [`Setup::open`]。
#[derive(Default)]
pub struct Setup {
    name: String,
    data: Option<PathBuf>,
    config: String,
    file: Option<PathBuf>,
    secrets: Vec<(String, String)>,
    /// 共用的配置在哪两个目录里：用户的、发行版的；怎样读。读法放在这里，没有写 [`Setup::shared`] 的程序里就没有那段代码。
    shared: Option<([Option<PathBuf>; 2], Gather)>,
    system: String,
    guide: String,
    shell: bool,
    view: bool,
    wakeup: bool,
    memory: Option<&'static str>,
    skills: Option<PathBuf>,
    tools: Vec<Listed>,
}

impl Setup {
    /// 程序的名字：给模型看，请求里也报它；给命令的环境变量以它的大写开头（`Notes` 的是 `NOTES_`）。只能有英文字母、数字、空格和 `-`、`_`、`.`。
    /// 不写的是 `Yujian`。
    pub fn name(mut self, name: &str) -> Setup {
        self.name = name.into();
        self
    }

    /// 会话保存在这个目录里，没有的会建。不写的，什么都不留在硬盘上。
    pub fn data(mut self, dir: impl Into<PathBuf>) -> Setup {
        self.data = Some(dir.into());
        self
    }

    /// 配置的全文，写法同 `config.toml`。
    pub fn config(mut self, text: &str) -> Setup {
        self.config = text.into();
        self
    }

    /// 同 [`Setup::config`]，从文件里读，只在 [`Setup::open`] 时读一次。两样都写的，用文件的。
    pub fn config_file(mut self, path: impl Into<PathBuf>) -> Setup {
        self.file = Some(path.into());
        self
    }

    /// 叫 `name` 的密钥，同 `secrets.toml` 里的一行。编号也是 `name` 的那一家供应商就用它，配置里不用再写 `key`；写了的照写的。
    pub fn secret(mut self, name: &str, value: impl Into<String>) -> Setup {
        self.secrets.push((name.into(), value.into()));
        self
    }

    /// 也用这台电脑上几个程序共用的配置：`/etc/yujian`，`~/.config/yujian`（写了 `XDG_CONFIG_HOME` 的在那里面），自己写的盖过它们。只收供应商、用哪个
    /// 模型和思考强度；没有收下的见 [`Agent::notes`]。只有写了它，库才看 `HOME` 和 `XDG_CONFIG_HOME`。
    pub fn shared(mut self) -> Setup {
        self.shared = Some((fsx::shared_dirs(), gather));
        self
    }

    /// 同 [`Setup::shared`]，两个目录由测试定。
    #[cfg(test)]
    fn shared_in(mut self, user: &Path, etc: &Path) -> Setup {
        self.shared = Some(([Some(user.into()), Some(etc.into())], gather));
        self
    }

    /// 系统提示。
    pub fn system(mut self, text: &str) -> Setup {
        self.system = text.into();
        self
    }

    /// 工具使用教学：有哪些工具、什么时候用、怎样用。不写进系统提示，写在会话头一句话的前面，只说一次，压缩以后再说一次。换了写法的，以前的会话在下一句话的前面补上
    /// 新的。
    pub fn guide(mut self, text: &str) -> Setup {
        self.guide = text.trim().into();
        self
    }

    /// 运行命令的工具，用 `/bin/bash`，没有的用 `/bin/sh`；配置项 `shell` 可以写另一个的绝对路径。命令以宿主的身份运行，没有别的限制。
    /// 宿主的环境变量它都看得到，名字像密钥的除外（`tool.hidden_env`）。
    pub fn shell(mut self) -> Setup {
        self.shell = true;
        self
    }

    /// 读文件、看图片、列出目录的工具。宿主读得到的，它在哪个目录里都读得到。
    pub fn view(mut self) -> Setup {
        self.view = true;
        self
    }

    /// 让 AI 能约一个时间：到点了在同一个会话里自己接着做。`Agent` 要一直开着，到点时要有人叫 [`Agent::turn`] 或者 [`Agent::run`]，见 [`Agent::wakeup`]。
    /// 一个会话至多约着一次，最短多少秒是配置项 `tool.wakeup_min_s`。
    pub fn wakeup(mut self) -> Setup {
        self.wakeup = true;
        self
    }

    /// AI 自己写的记忆，放在数据目录里，以后的会话开头都看得到它们的目录。要有 [`Setup::data`] 和 [`Setup::shell`]，缺一样就当没有写。`folder` 是一个
    /// 项目里属于宿主的文件夹叫什么（`.notes`）：没有用 git 的，有它的一层算项目的根。库不读环境变量，不知道家目录在哪：家目录里也有它的话，家目录里没有用 git 的都算
    /// 同一个项目。
    pub fn memory(mut self, folder: &'static str) -> Setup {
        self.memory = Some(folder);
        self
    }

    /// 技能：`dir` 里一个文件夹一个，里面的 `SKILL.md` 开头写着名字和说明，AI 用得上时自己用命令读正文。每次说话都重新看一遍，变了的告诉它。要有
    /// [`Setup::shell`]，没有就当没有写。
    pub fn skills(mut self, dir: impl Into<PathBuf>) -> Setup {
        self.skills = Some(dir.into());
        self
    }

    /// 加一件自己的工具，AI 要用时叫 `run`。`about` 讲它做什么、什么时候用；`schema` 是参数的 JSON Schema，最外面要写 `"type": "object"`，没有
    /// 参数的留空。名字至多 64 个字符，只能有英文字母、数字、`_`、`-`。登记的先后就是交给 AI 的先后：先后、说明变了，模型服务的缓存就从头来过。
    ///
    /// `run` 在开着 `Agent` 的线程里叫，它不回来，别的会话也停着：要花时间的，把 [`Call`] 交给别的线程，算好了再 [`Call::reply`]。
    pub fn tool(mut self, name: &str, about: &str, schema: &str, run: impl FnMut(Call) + 'static) -> Setup {
        self.tools.push((name.into(), about.into(), schema.into(), Box::new(run)));
        self
    }

    /// 开。配置里有一处写错、数据目录写不了、已经开着一个的，都在这里报；没有写模型、少了密钥的，说话的时候才报。
    pub fn open(self) -> Result<Agent, Error> {
        let mut config = match &self.file {
            None => self.config,
            Some(path) => std::fs::read_to_string(path).or_else(|e| wrong(&["cannot read ", &path.to_string_lossy(), ": ", &e.to_string()]))?,
        };
        // 写在配置前面：后面又写了的算数。
        let (mut texts, mut secrets, mut notes, mut blame) = (String::new(), String::new(), Vec::new(), None);
        if let Some((dirs, gather)) = &self.shared {
            let why;
            (texts, secrets, notes, why) = gather(dirs, &config, &self.secrets);
            blame = Some(why);
            // 编辑器加在开头的 BOM，接在后面就认不出了。
            if config.starts_with('\u{feff}') {
                config.remove(0);
            }
        }
        let above = texts.matches('\n').count() + self.secrets.len();
        for (name, value) in &self.secrets {
            let (Some(name), Some(value)) = (edit::word(name), edit::quote(value)) else {
                return wrong(&["a secret cannot have a line break or both kinds of quotes in it"]);
            };
            texts += &["providers.", &name, ".key.secret = ", &name, "\n"].concat();
            secrets += &[&name, " = ", &value, "\n"].concat();
        }
        texts = [&texts, &config, "\0", &secrets, "\0", &self.system].concat();
        if texts.matches('\0').count() != 2 {
            return wrong(&["the configuration has a NUL character in it"]);
        }
        if self.guide.contains('\0') || self.guide.contains(prompt::OWN_CLOSE.trim()) {
            return wrong(&["the guide cannot have a NUL character or ", prompt::OWN_CLOSE.trim(), " in it"]);
        }
        let [open, close] = if self.guide.is_empty() { [""; 2] } else { [prompt::OWN_OPEN, prompt::OWN_CLOSE] };
        let words = [&called(&self.name)?, open, &self.guide, close, "\0"].concat();
        let kit = Kit::new(self.tools).map_err(Error)?;
        if let Some(dir) = &self.data {
            fsx::mkdir_p(dir).and_then(|()| fsx::writable(dir)).or_else(|e| wrong(&["cannot write in ", &dir.to_string_lossy(), ": ", &e.to_string()]))?;
        }
        if OPEN.swap(true, Ordering::Acquire) {
            return wrong(&["only one Agent can be open in a process"]);
        }
        let only = Only;
        // 单元测试在一个进程里一起跑，别的几条用着那里的名字。
        if !cfg!(test) {
            prompt::rename(words);
        }
        let keeps = self.data.is_some();
        let memory = self.memory.filter(|_| keeps);
        // 相对的路径也要一直是同一个目录，宿主以后可能换当前目录。
        let whole = |dir: PathBuf| std::path::absolute(&dir).unwrap_or(dir);
        let data = self.data.map_or_else(|| fsx::NOWHERE.into(), whole);
        let mut given = Some((texts, data, self.skills.map(whole).unwrap_or_default()));
        let mut conf = conf::read(
            &mut || {
                let (texts, data, skills) = given.take().unwrap_or_default();
                // `rescue`：模型资料不去取，那要再起一份本程序；这里的「本程序」是别人的。
                (Conf { cache: data.join("cache"), data, texts, memory, skills, rescue: true, ..Conf::default() }, Extra::default())
            },
            String::new(),
            None,
            // 界面的几组：有界面的程序写的 `config.toml` 也能直接拿来用。
            &mut |_, key, _| match split(key, '.') {
                Some(("ui" | "tui" | "color" | "icon" | "keys" | "pulse", _)) => Ok(()),
                _ => Err(Why::Unknown),
            },
        );
        if let Some(bad) = conf.bad.first() {
            return Err(Error(mistake(bad, above as u32)));
        }
        // 有哪几件工具由宿主说了算，配置里写的预设不看。没有打开定时的不写它：会话记着这一串，变了就要重新记一行。
        let on = |on| if on { "true" } else { "false" };
        conf.preset = ["{\"name\":\"agent\",\"unlisted\":false,\"features\":{\"skills\":true,\"shell\":", on(self.shell), ",\"view\":", on(self.view), if self.wakeup { ",\"schedule_wakeup\":true}}" } else { "}}" }].concat();
        let mut core = Core::with(conf);
        core.kit = kit;
        if !keeps {
            core.choose(None, None, true);
        }
        let mut lp = Loop::new();
        // 一种信号都不接，只要那根叫醒循环的管道。
        if !lp.signals(&[]) {
            return wrong(&["cannot open a pipe: ", &fsx::strerror(fsx::errno())]);
        }
        Ok(Agent { core, lp, events: Vec::new(), loading: Vec::new(), last: None, remote: Remote::default(), outside: None, kids: Vec::new(), keeps, blame, notes, _here: PhantomData, _only: only })
    }
}

/// 带着程序名的几句，见 [`prompt::words`]。讲 `tool` 子命令的那几句去掉：宿主的程序没有它。
fn called(name: &str) -> Result<String, Error> {
    // 数字开头的，变量名在 shell 里写不出来。
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || " -_.".contains(c)) || name.trim() != name || name.starts_with(|c: char| c.is_ascii_digit()) {
        return wrong(&["the name can have only ASCII letters, digits, spaces and -_., and cannot start with a digit"]);
    }
    let all = prompt::words!("\x01", "\x02", "\x03", "\x04").replace("export \x01BIN=/proc/$PPID/exe; ", "");
    let (name, all) = if name.is_empty() { ("Yujian", all.replace('\x04', env!("CARGO_PKG_VERSION"))) } else { (name, all.replace(" \x04", "").replace("/\x04", "")) };
    let var: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).chain(['_']).collect();
    Ok(all.replace('\x01', &var).replace('\x02', name).replace('\x03', &name.to_ascii_lowercase().replace(' ', "-")))
}

/// 配置里写错的一处怎么说，`above` 是前面多写了几行。
fn mistake(bad: &Bad, above: u32) -> String {
    ["line ", &bad.line.saturating_sub(above).to_string(), " of the configuration: ", &reason(bad, &bad.key)].concat()
}

/// 照一个模型的配置，说话少了什么时是第几处造成的，见 [`shared::Shared::blame`]。和 `Gather` 一样不直接叫：没有写 [`Setup::shared`] 的程序里就没有它。
type Blame = Box<dyn Fn(&route::Route) -> Option<usize>>;
type Gather = fn(&[Option<PathBuf>; 2], &str, &[(String, String)]) -> (String, String, Vec<String>, Blame);

/// 读共用的几份，和程序自己的合起来；没有收下的几处写成字。
#[cold]
fn gather([user, etc]: &[Option<PathBuf>; 2], own: &str, secrets: &[(String, String)]) -> (String, String, Vec<String>, Blame) {
    let names: Vec<&str> = secrets.iter().map(|x| &*x.0).collect();
    let files = [user, user, etc].map(Option::as_ref);
    let path = |i: usize| files[i].map(|dir| dir.join(shared::file(i)));
    let read = |i| path(i).map_or(Ok(String::new()), |p| fsx::text(&p));
    // 密钥叫编号的名字，那一家就用它。
    let mut all = shared::merge(own, &names, &names, [read(0), read(1), read(2)]);
    let notes = all.notes.iter().map(|n| [&path(n.file).unwrap_or_default().to_string_lossy(), &*told(n)].concat()).collect();
    (std::mem::take(&mut all.config), std::mem::take(&mut all.secrets), notes, Box::new(move |r| all.blame(r)))
}

/// 共用的配置里没有收下的一处怎么说，接在文件的路径后面。
#[lean]
fn told(note: &shared::Note) -> String {
    let bad = &note.bad;
    let line = bad.line.to_string();
    let item = if bad.key.is_empty() && !matches!(bad.why, Why::Line) { "this" } else { &bad.key };
    let why = match bad.why {
        Why::File(0) => return ": not UTF-8 text".into(),
        Why::File(fsx::ODD) => return ": not a regular file".into(),
        Why::File(e) => return [": cannot read it: ", &fsx::strerror(e)].concat(),
        Why::Say(shared::MORE) => "there are more problems from this line on, which are not listed".into(),
        _ if note.file == 0 => "a secret must be name = \"key\", and the name can have only ASCII letters, digits and -_.".into(),
        Why::Say(shared::ENV) => [item, " cannot come from an environment variable here; put the key in secrets.toml"].concat(),
        Why::Unknown if !matches!(route::seg(&bad.key), ("providers", _)) => [item, " is not a setting that programs can share"].concat(),
        _ => reason(bad, item),
    };
    [": line ", &line, ": ", &why].concat()
}

/// 不说写的值：写错了位置的可能是密钥。
fn reason(bad: &Bad, item: &str) -> String {
    let (lo, hi);
    let why = match bad.why {
        Why::Unknown => [" is not a known setting", "", "", ""],
        Why::Line => ["wrong format, must be key = value or [group]", "", "", ""],
        Why::Quote | Why::Escape => [" is not quoted correctly", "", "", ""],
        Why::Value(Kind::Flag) => [" must be true or false", "", "", ""],
        Why::Value(Kind::Num(a, b)) => {
            (lo, hi) = (a.to_string(), b.to_string());
            [" must be an integer, ", &lo, " to ", &hi]
        }
        _ => [" has a value that is not allowed", "", "", ""],
    };
    [item, &*why.concat()].concat()
}

/// 一个开着的核心：几个会话，和它们的事件循环。
///
/// 在哪个线程里开，就在哪个线程里用；一个进程里同时只能开着一个。丢掉它的时候，在做的事有计划地停下，写盘的写完。
pub struct Agent {
    core: Core,
    lp: Loop,
    events: Vec<Event>,
    /// 打开以前的会话，日志还没有读完的。
    loading: Vec<Session>,
    /// 最后说过话的会话。
    last: Option<Session>,
    remote: Remote,
    outside: Option<Outside>,
    /// 起了的命令，一条一个。
    kids: Vec<Wait>,
    /// 给了数据目录。
    keeps: bool,
    /// 共用的配置里没有收下的几处，和它们写成的字，一样多。
    blame: Option<Blame>,
    notes: Vec<String>,
    _here: PhantomData<*const ()>,
    /// 在最后：前面的都丢掉了，写盘的才都交了出去。
    _only: Only,
}

/// 从别的线程、从收更新的那个函数里打断一轮，或者叫醒正在等的 [`Agent::turn`]。
#[derive(Clone, Default)]
pub struct Remote(Arc<Mutex<Vec<Session>>>);

impl Remote {
    /// 同 [`Agent::cancel`]。
    pub fn cancel(&self, chat: Session) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(chat);
        ev::poke();
    }

    /// 正在等的 [`Agent::turn`] 马上回来。
    pub fn wake(&self) {
        ev::poke();
    }
}

impl Agent {
    #[allow(clippy::new_ret_no_self)]
    pub fn new() -> Setup {
        Setup::default()
    }

    /// 开一个新的会话，在 `dir` 里办事。说了话才写到硬盘上。
    pub fn session(&mut self, dir: impl AsRef<Path>) -> Result<Session, Error> {
        let dir = dir.as_ref();
        let dir = std::path::absolute(dir).or_else(|e| wrong(&["cannot find ", &dir.to_string_lossy(), ": ", &e.to_string()]))?;
        self.core.new_session(&dir).map_err(|e| Error(e.into()))
    }

    /// 打开以前的会话，`id` 是 [`Agent::id`] 交回过的。有哪几件工具照现在的，不照那时的。
    pub fn resume(&mut self, id: &str) -> Result<Session, Error> {
        if !self.keeps {
            return wrong(&["there is no data directory to find the session in"]);
        }
        let chat = self.core.load_session(id, &mut self.lp).map_err(|e| Error(e.into()))?;
        self.loading.push(chat);
        self.settle();
        Ok(chat)
    }

    /// 会话的编号，记下来下次用 [`Agent::resume`] 打开。
    pub fn id(&self, chat: Session) -> &str {
        if self.has(chat) { self.core.id(chat) } else { "" }
    }

    /// 新的会话用哪个模型（`供应商/模型`，没有写的是空的），和现在不能用的原因；能用的是 `None`。
    pub fn model(&self) -> (&str, Option<Error>) {
        (&self.core.way(None).model, self.lack(None))
    }

    /// 共用的配置（见 [`Setup::shared`]）里没有收下的几处，一处一句：哪个文件、第几行、哪一项、为什么。不写出值；整行读不懂的、`secrets.toml` 里的，哪一项
    /// 也不写，那可能就是密钥。
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// 会话（没有给的是新的会话）的模型少了什么，发不了请求。是共用的配置里哪一处造成的，说那一处。
    fn lack(&self, chat: Option<Session>) -> Option<Error> {
        let lack = self.core.unready(chat);
        let why = self.blame.as_ref().and_then(|f| f(self.core.way(chat))).map(|i| &self.notes[i]);
        (!lack.is_empty()).then(|| Error(why.cloned().unwrap_or(lack)))
    }

    /// 说一句话，马上回来；回答从 [`Agent::run`]、[`Agent::turn`] 里来。正在忙的，跟着它的下一次请求交给模型。
    pub fn ask(&mut self, chat: Session, text: &str) -> Result<(), Error> {
        if !self.has(chat) {
            return wrong(&["there is no such session"]);
        }
        if text.trim().is_empty() {
            return wrong(&["the message is empty"]);
        }
        // 还没有读完的，它用哪个模型还不知道：少了什么在回合里报。
        if !self.core.loading(chat)
            && let Some(lack) = self.lack(Some(chat))
        {
            return Err(lack);
        }
        self.core.say(chat, Said { text: text.into(), ..Said::default() }, &mut self.lp);
        self.last = Some(chat);
        self.follow();
        Ok(())
    }

    /// 打断正在做的一轮，它很快以 [`StopReason::Cancelled`](crate::StopReason::Cancelled) 结束。没有在做的，什么都不发生。约好的时间照常到，
    /// 不要它的叫 [`Agent::cancel_wakeup`]。
    pub fn cancel(&mut self, chat: Session) {
        if self.has(chat) {
            self.core.cancel(chat, &mut self.lp);
            self.follow();
        }
    }

    /// AI 约好的下一次（见 [`Setup::wakeup`]）：几点，在等什么。没有约着的是 `None`。几点是给人看的：系统的时间调过，就和真正到点的时候对不上。
    pub fn wakeup(&self, chat: Session) -> Option<(SystemTime, String)> {
        let (at, why) = if self.has(chat) { self.core.waking(chat)? } else { return None };
        Some((SystemTime::UNIX_EPOCH + Duration::from_millis(at), why))
    }

    /// 不要约好的那一次了，正在做的一轮照做；AI 在下一次请求里得知。交回原来有没有。
    pub fn cancel_wakeup(&mut self, chat: Session) -> bool {
        let had = self.has(chat) && self.core.repeat(chat, "off", &mut self.lp).is_ok();
        self.follow();
        had
    }

    /// 被打断、出了错的那一轮里没有交给模型的话，取走；没有的是空的。
    pub fn unsent(&mut self, chat: Session) -> String {
        let mut all = Said::default();
        if self.has(chat) {
            for s in self.core.take_back(chat) {
                all.add(s);
            }
        }
        all.text
    }

    /// 能交给别的线程的一份，见 [`Remote`]。
    pub fn remote(&self) -> Remote {
        self.remote.clone()
    }

    /// 一直办到没有事了：回合都结束了，后台的命令也都完了。更新交给 `on`。AI 约好的时间不等，它可能每一次都再约；已经过了的这就办。
    pub fn run(&mut self, on: &mut dyn FnMut(Session, &Update)) {
        self.core.overdue(&mut self.lp);
        while self.busy() || self.lingers() {
            self.turn(None, on);
        }
    }

    /// 等一次，办到了的事；至多等 `most`，`None` 是一直等到有事，零是不等。交回还有没有没办完的，同 [`Agent::busy`]。
    pub fn turn(&mut self, most: Option<Duration>, on: &mut dyn FnMut(Session, &Update)) -> bool {
        self.heed();
        if let Some(most) = most {
            self.lp.timer(most.as_nanos().div_ceil(1_000_000).try_into().unwrap_or(u64::MAX), ENOUGH);
        }
        self.events.clear();
        self.lp.wait(&mut self.events);
        self.lp.timer_del(ENOUGH);
        for k in 0..self.events.len() {
            let e = self.events[k];
            match e.token & 0xFF00_0000 {
                ENOUGH => continue,
                CHILD => self.over(e.token, on),
                _ => self.core.on_event(e, &mut self.lp, on),
            }
            // 一件事办完马上看：刚起的命令很快就没了、又被别人收走的，晚了就问不到退出码。
            self.tend();
        }
        self.heed();
        self.settle();
        self.busy()
    }

    /// 还有没有没办完的：在做的回合，在跑的后台命令，还没有读完的会话。只是约好了时间的不算，见 [`Agent::wakeup`]。
    pub fn busy(&self) -> bool {
        let mut busy = !self.loading.is_empty();
        self.core.each(&mut |chat, _| busy = busy || self.core.pressing(chat));
        busy
    }

    /// 一个描述符，可读了就是有事，该叫 `turn(Some(Duration::ZERO), …)` 了：放进自己的 `poll`、`epoll` 里。定时也从它来，不用另外算等多久。
    /// 一直是同一个，丢掉 `Agent` 时关上。
    pub fn fd(&mut self) -> Result<std::ffi::c_int, Error> {
        if self.outside.is_none() {
            self.outside = Outside::new();
            self.follow();
        }
        self.outside.as_ref().map_or_else(|| wrong(&["cannot open a file descriptor: ", &fsx::strerror(fsx::errno())]), |o| Ok(o.fd()))
    }

    fn has(&self, chat: Session) -> bool {
        let mut has = false;
        self.core.each(&mut |s, _| has |= s == chat);
        has
    }

    /// [`Remote`] 交来的几样办了。
    fn heed(&mut self) {
        let all = std::mem::take(&mut *self.remote.0.lock().unwrap_or_else(PoisonError::into_inner));
        all.into_iter().for_each(|chat| self.cancel(chat));
    }

    /// 日志读完了的会话，换上现在的几件工具。会话记着的可能多，也可能少；读完的时候才照日志认出来。
    fn settle(&mut self) {
        let (core, lp) = (&mut self.core, &mut self.lp);
        self.loading.retain(|&chat| core.loading(chat) || {
            core.dress(chat, lp);
            false
        });
        self.follow();
    }

    /// 刚起的命令等起来，收了的不再等。
    fn tend(&mut self) {
        let mut all = Vec::new();
        self.core.alive(&mut |pid| all.push(pid));
        let lp = &mut self.lp;
        self.kids.retain(|kid| all.contains(&kid.pid) || {
            kid.fd().into_iter().for_each(|fd| lp.del(fd));
            lp.timer_del(CHILD | kid.pid);
            false
        });
        for pid in all {
            if self.kids.iter().all(|kid| kid.pid != pid) {
                let kid = Wait::new(pid);
                match kid.fd() {
                    Some(fd) => self.lp.set(fd, CHILD | pid, ev::READ),
                    None => self.lp.timer(LOOK_MS, CHILD | pid),
                }
                self.kids.push(kid);
            }
        }
    }

    /// 一条命令多半没了。没有收成的过一会儿再看：描述符一直读得到，接着等它就停不下来了。
    fn over(&mut self, token: u32, on: &mut dyn FnMut(Session, &Update)) {
        let Some(kid) = self.kids.iter().find(|kid| CHILD | kid.pid == token) else { return };
        kid.fd().into_iter().for_each(|fd| self.lp.del(fd));
        self.lp.timer(LOOK_MS, token);
        match kid.now() {
            Now::On => return,
            Now::Over => {}
            Now::Gone(how) => self.core.gone(kid.pid, how, &mut self.lp, on),
        }
        self.core.on_event(CHLD, &mut self.lp, on);
    }

    /// 要合成一个描述符的，跟上循环现在等的。
    fn follow(&mut self) {
        if let Some(o) = &mut self.outside {
            o.follow(&self.lp);
        }
    }

    /// 没有事了，最早几轮的摘要还在写的，也等它写完：不然每次都从头写，会话越来越长。
    fn lingers(&mut self) -> bool {
        let mut all = Vec::new();
        self.core.each(&mut |chat, _| all.push(chat));
        all.into_iter().any(|chat| self.core.linger(chat, &mut self.lp))
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        if let Some(last) = self.last {
            self.core.halt(last, &mut self.lp);
        }
    }
}

#[cfg(test)]
#[path = "agent_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "agent_random_tests.rs"]
mod random_tests;
