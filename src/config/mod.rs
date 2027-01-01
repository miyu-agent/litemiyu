//! 配置程序的界面：主菜单、一项一行的几页、改一项的小窗；供应商和模型那一页在 `providers.rs`，预设那一页在 `presets.rs`，技能那一页在 `skills.rs`。改一项当场写进 `config.toml`，显示的一律是写完以后重新读到的。
//! 屏幕、按键、颜色都用主程序的那一份。属于 config 层，在最上面，下面几层都可以用。
use crate::base::split::lean;
mod guide;
mod mouse;
mod presets;
mod providers;
#[allow(dead_code)] // 手机的程序用一半，配置程序用另一半，见 [`rpc::serve`]
pub mod rpc;
mod say;
mod servers;
pub mod shell;
mod skills;

use crate::base::ev::{self, Event, Loop};
use crate::base::fmt::Arg::{N, S};
use crate::base::opt::{self as table, Kind, Table};
use crate::base::{fmt, fsx, split, sys};
use crate::core::conf::{self, Conf};
use crate::core::{edit, opt as own, preset, prompt, tier};
use crate::head::env;
use crate::head::line::{self, cause};
use crate::head::tui::input::{Input, TAB_CHAR};
use crate::head::tui::screen::Screen;
use crate::head::tui::style::{BOLD, Bg, Line, Role, Sty, UNDER};
use crate::head::tui::term::{self, Act, CTRL, Decoder, Input as Got, Key, Term};
use crate::head::tui::{geo, keys, menu, meter, opt, text, theme, tx, words};
use say::T;
use std::ffi::{CStr, CString};
use std::io::{Error, ErrorKind::NotFound, Result};
use std::path::{Path, PathBuf};

const T_KEYS: u32 = 1;
const T_ESC: u32 = 2;
/// 旁边跑着的那个程序的管道，和它跑着的时候画下一帧。
const T_JOB: u32 = 3;
const T_SPIN: u32 = 4;
/// 小窗、写一大段字的窗最多多宽。
const OVER_W: usize = 66;
const TEXT_W: usize = 110;
/// 底部的按键在 `say` 里就隔着这么多。
const GAP: &str = "   ";

/// 一项怎么改。
enum How {
    /// 从几种写法里挑：第几种在配置里怎么写、给人看的字。
    Pick(fn(usize) -> Option<(&'static str, &'static str)>),
    /// 写一个数：怎么写给人看，0 怎么写给人看。
    Num(T, T),
    /// 写一段时长（见 [`spelt`]），0 是不限。
    Span,
    /// 一整个文件的字：键就是它在配置目录里的名字。
    Text,
    /// 用户身份的第几项（见 [`prompt::PROFILE`]）：语言先从几种里挑，描述是一大段字，称呼是一行。
    Who(usize),
    /// 填一个模型：到供应商的三栏里挑。
    Model,
    /// 挑一张预设。
    Preset,
}

struct Item {
    /// 从这一项起是哪一组；和上一项同一组的不写。
    group: Option<T>,
    key: &'static str,
    name: T,
    about: T,
    how: How,
}

const fn item(group: Option<T>, key: &'static str, name: T, about: T, how: How) -> Item {
    Item { group, key, name, about, how }
}

/// 每一页：名字、有哪几项。主菜单里写它有哪几组；不分组的，写着有什么。
/// 供应商和模型那一页的几项在后两个子页里，见 [`App::turn`]；预设、MCP、技能三页没有，见 [`App::open_presets`]、[`App::open_servers`]、[`App::open_skills`]。
static PAGES: [(T, Option<T>, &[Item]); 8] = [
    (
        say::GENERAL,
        None,
        &[
            item(Some(say::INTERFACE), "ui.language", say::LANGUAGE, say::LANGUAGE_IS, How::Pick(say::language)),
            item(None, "tui.keys", say::MODE, say::MODE_IS, How::Pick(say::modes)),
            item(None, "tui.history_shared", say::HISTORY, say::HISTORY_IS, How::Pick(say::switch)),
            item(None, "tui.animation_interval_ms", say::ANIMATION, say::ANIMATION_IS, How::Num(say::MS, say::MS)),
            item(None, "tui.home_sessions", say::RECENT, say::RECENT_IS, How::Pick(say::switch)),
            item(None, "tui.home_session_rows", say::RECENT_ROWS, say::RECENT_ROWS_IS, How::Num(say::NUMBER, say::NUMBER)),
            item(Some(say::NEW_ONES), conf::DEFAULT, say::DEFAULT_ONE, say::DEFAULT_ONE_IS, How::Preset),
            item(Some(say::COMPACT), "compaction.line", say::LINE, say::LINE_IS, How::Num(say::PERCENT, say::OFF)),
            item(Some(say::JOBS), "jobs.max_running", say::RUNNING, say::RUNNING_IS, How::Span),
            item(Some(say::LETTERS), "message.wake", say::WAKES, say::WAKES_IS, How::Pick(say::switch)),
        ],
    ),
    (
        say::LOOK,
        None,
        &[
            item(Some(say::DISPLAY), "tui.theme_mode", say::THEME, say::THEME_IS, How::Pick(say::looks)),
            item(None, "tui.theme_background", say::FILL, say::FILL_IS, How::Pick(say::grounds)),
            item(None, "tui.icons", say::ICONS, say::ICONS_IS, How::Pick(say::icons)),
            item(Some(say::TIMELINE), "tui.timeline_fold", say::FOLD, say::FOLD_IS, How::Pick(say::switch)),
            item(None, "tui.timeline_expand_thought", say::EXPAND, say::EXPAND_IS, How::Pick(say::switch)),
            item(None, "tui.timeline_thought_rows", say::THOUGHT, say::THOUGHT_IS, How::Num(say::NUMBER, say::OFF)),
            item(None, "tui.timeline_preview_rows", say::COMMAND, say::COMMAND_IS, How::Num(say::NUMBER, say::OFF)),
            item(None, "tui.timeline_output_rows", say::OUTPUT, say::OUTPUT_IS, How::Num(say::NUMBER, say::OFF)),
        ],
    ),
    (say::PROVIDERS, Some(say::PROVIDERS_HAS), &MODELS),
    (
        say::PROMPT,
        None,
        &[
            item(Some(say::AI_PROMPT), "prompt.md", say::PROMPT, say::PROMPT_IS, How::Text),
            item(Some(say::USER_PROMPT), "profile.name", say::USER, say::USER_IS, How::Who(0)),
            item(None, "profile.preferred_reply_language", say::REPLY, say::REPLY_IS, How::Who(REPLY)),
            item(None, "profile.about", say::ABOUT, say::ABOUT_IS, How::Who(prompt::ABOUT)),
        ],
    ),
    (say::PRESETS, Some(say::PRESETS_HAS), &[]),
    (say::EXTRAS, Some(say::EXTRAS_HAS), &[item(None, "features.web", say::WEB, say::WEB_IS, How::Pick(say::switch)), item(None, "tool.block_dangerous", say::BLOCK, say::BLOCK_IS, How::Pick(say::switch))]),
    (say::MCP, Some(say::MCP_HAS), &[]),
    (say::SKILLS, Some(say::SKILLS_HAS), &[]),
];
/// 预设、MCP、技能是第几页。
const PRESETS: usize = 4;
const SERVERS: usize = 6;
const SKILLS: usize = 7;
/// 填着模型的几项，也是删掉一家、一个模型时要看的几项：头两项是默认模型，后面是模型分级的三档。
static MODELS: [Item; 5] = [
    item(None, "models.chat", say::CHAT, say::CHAT_IS, How::Model),
    item(None, "models.vision", say::SIGHT, say::SIGHT_IS, How::Model),
    item(None, "models.flagship", say::FLAGSHIP, say::FLAGSHIP_IS, How::Model),
    item(None, "models.normal", say::NORMAL, say::NORMAL_IS, How::Model),
    item(None, "models.lite", say::LITE, say::LITE_IS, How::Model),
];
/// 技能那一页最上面的一行，别的几行是读到的技能。
static AGENTS: Item = item(None, "skills.agents_dir", say::SHARED_SKILLS, say::SHARED_SKILLS_IS, How::Pick(say::switch));
/// 供应商和模型那一页的第几个子页，从 1 起：供应商、默认模型、模型分级。
const VENDOR_SUB: usize = 1;
const TIER_SUB: usize = 3;
/// 回复语言是用户身份的第几项。
const REPLY: usize = 2;

impl Item {
    /// 在哪张表里、是第几项。
    fn at(&self) -> (&'static Table, usize) {
        let own = table::index(opt::TABLE.names, b'\n', self.key);
        own.map(|i| (&opt::TABLE, i)).or_else(|| table::index(own::TABLE.names, b'\n', self.key).map(|i| (&own::TABLE, i))).unwrap_or((&opt::TABLE, 0))
    }

    fn kind(&self) -> Kind {
        let (t, i) = self.at();
        t.spec[i].0
    }

    /// 现在的值，或者默认的。
    fn value(&self, default: bool) -> u32 {
        let (t, i) = self.at();
        if default { t.spec[i].1 } else { table::load(&t.now[i]) }
    }

    /// 存的是 `v` 时选的是第几种写法。
    fn picked(&self, v: u32) -> usize {
        let How::Pick(nth) = &self.how else { return 0 };
        (0..).map_while(nth).position(|(code, _)| self.takes(code) == Some(v)).unwrap_or(0)
    }

    /// 写成 `code` 时存的是多少。
    fn takes(&self, code: &str) -> Option<u32> {
        match self.kind() {
            Kind::Text(rule) => words::read(rule, code, &mut String::new()).ok(),
            kind => table::value(kind, code).ok(),
        }
    }

    /// 有哪几种可以挑，现在的是第几种；不是挑的没有。自己写的语言是最后一种。
    fn choices(&self, c: &Conf) -> Option<(fn(usize) -> Option<(&'static str, &'static str)>, usize)> {
        match self.how {
            How::Pick(nth) => Some((nth, self.picked(self.value(false)))),
            How::Who(REPLY) => Some((say::reply, (0..).map_while(say::reply).position(|x| x.0 == c.user[REPLY].trim()).unwrap_or(say::reply_last()))),
            _ => None,
        }
    }

    /// 它的那一大段字：整个文件，或者 `text` 里的那一项。
    #[lean]
    fn held(&self, text: String) -> String {
        if let How::Who(n) = self.how { core::mem::take(&mut conf::who(&text)[n]) } else { text }
    }

    /// 配置 `text` 里写着它，写错了的也算。
    #[cold]
    #[inline(never)]
    fn stands(&self, text: &str) -> bool {
        edit::set(text, self.key, "") != text
    }

    /// 填着的模型，照 `text`（见 [`App::text`]）里写的。
    #[lean]
    fn model(&self, text: &str) -> String {
        edit::get(text, self.key).unwrap_or_default()
    }

    /// 从哪里看填着的模型：自己的配置 `own`，那里没有写的是共用的那几个 `kept`（见 [`kept`]）。
    #[lean]
    fn from<'a>(&self, own: &'a str, kept: &'a str) -> &'a str {
        if edit::get(own, self.key).is_some() { own } else { kept }
    }

    /// 用着的模型是共用的配置里选好的；参数同上。
    #[cold]
    fn lent(&self, own: &str, kept: &str) -> bool {
        edit::get(own, self.key).is_none() && !self.model(kept).is_empty()
    }

    /// 现在的值、默认的值写给人看的样子；`text` 只有填模型的几项要。
    fn shown(&self, default: bool, c: &Conf, text: &str) -> String {
        let (mut out, v) = (String::new(), self.value(default));
        match self.how {
            How::Model => {
                // 写成一档的照界面的语言写；三档自己又填成一档的，不算填了。
                let (val, own) = (self.model(text), tier::takes(self.key));
                out.push_str(match tier::of(&val) {
                    n if default || val.is_empty() || n > 0 && own => say::UNSET.get(),
                    0 => &val,
                    n => words::tier(n),
                })
            }
            How::Preset => {
                let name = if default { preset::FULL.into() } else { presets::usual(c) };
                out.push_str(words::preset(&name));
            }
            How::Text => out.push_str(c.system.lines().next().filter(|_| !default).unwrap_or(say::EMPTY.get())),
            How::Who(n) => {
                let val = c.user[n].trim();
                out.push_str(if !default && !val.is_empty() { val } else if n == REPLY { say::NO_REPLY.get() } else { say::EMPTY.get() });
            }
            How::Pick(nth) => out.push_str(nth(self.picked(v)).map_or("", |x| x.1)),
            How::Num(_, zero) if v == 0 => zero.num(0, &mut out),
            How::Num(form, _) => form.put(&[N(v as u64), S("%")], &mut out),
            How::Span if v == 0 => out.push_str(say::NO_LIMIT.get()),
            How::Span => length(v, &mut out),
        }
        out
    }

    /// 小窗里填着的 `s` 是多少；收不下的不交回为什么，窗里本来就写着该怎么填。
    #[lean]
    fn read(&self, s: &str) -> Option<u32> {
        table::value(self.kind(), &if let How::Span = self.how { spelt(s) } else { s.into() }).ok()
    }

    /// `v` 写进配置里的样子。
    #[cold]
    fn form(&self, v: u32) -> String {
        if let (How::Span, 1..) = (&self.how, v) { quoted(&fmt::span_text(v)) } else { decimal(v as usize) }
    }
}

/// 盖在页上的小窗，改的是停着的那一项。
enum Over {
    /// 挑一种写法，停在第几种。
    Pick(usize),
    /// 挑一张预设：有哪几张，停在第几张。
    Preset(Vec<String>, usize),
    /// 填一个数、一行字；刚才填的收不下。
    Num(Input, bool),
    /// 问要不要恢复默认，停在「恢复」上。
    Reset(bool),
    /// 写一大段字；打开的时候是什么样。
    Text(Input, String),
}

/// `s` 秒写给人看：`2 小时`。
#[cold]
fn length(s: u32, out: &mut String) {
    let (n, unit) = fmt::whole(s);
    [say::SECONDS, say::MINUTES, say::HOURS][unit].num(n, out);
}

/// 时长的单位可以怎么写：秒、分、时轮着来，不分大小写。哪种语言的界面里都收。
const UNITS: &str = "s m h 秒 分 时 秒钟 分钟 小时 sec min hr secs mins hrs second minute hour seconds minutes hours ";

/// 照人写的样子填的时长（`2 小时`、`30 minutes`）换成 [`fmt::secs`] 认的写法；不带单位的、认不出单位的原样交回。
#[lean]
fn spelt(s: &str) -> String {
    let (n, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len()));
    match table::index(UNITS, b' ', unit.trim()) {
        Some(i) => [n, ["s", "m", "h"][i % 3]].concat(),
        None => s.into(),
    }
}

fn decimal(n: usize) -> String {
    let mut out = String::new();
    fmt::num(n as u64, &mut out);
    out
}

/// 照主程序的读法把配置读一遍，`given` 见 [`conf::read`]；`draft` 是另外一个配置目录。
#[cfg_attr(any(target_os = "android", phone), cold)] // 手机上几处都叫它，不标就落在平常的那一段
fn read(draft: Option<&Path>, given: String) -> Conf {
    table::reset(&opt::TABLE);
    let mut at = keys::Lines::default();
    let mut item = |line: u32, key: &str, val: &str| at.item(line, key, val);
    let mut host = || {
        let (mut c, extra) = env::host();
        if let Some(dir) = draft {
            c.dir = Some(dir.into());
        }
        (c, extra)
    };
    let mut c = conf::read(&mut host, given, None, &mut item);
    at.settle(&mut c.bad);
    c
}

/// 同 [`read`]，读成画面上要的样子；引导里读的是草稿。
fn load(draft: Option<&guide::Guide>, given: String) -> Conf {
    let mut c = read(draft.map(|g| &*g.dir), given);
    // 提示词读不出来的，页面上就写读不出来：主程序当它没有，写成空的，人会以为没有写过。
    if c.system.is_empty()
        && let Some(Err(e)) = c.dir.as_ref().map(|d| std::fs::read_to_string(d.join("prompt.md")))
        && e.kind() != NotFound
    {
        c.system = why(say::NOT_READ, &e).into();
    }
    // 改的是文件里写着的，不是环境变量临时换的。
    c.chat = edit::get(&c.file("config.toml").unwrap_or_default(), "models.chat").unwrap_or_default();
    grounds();
    // 粘贴进来的提示词要看得见，多长都不收成一块。
    for fold in [opt::FOLD_LINES, opt::FOLD_CHARS] {
        table::store(&opt::TABLE.now[fold as usize], u32::MAX);
    }
    c
}

/// 测试的配置都在 `dir` 里；`shared` 是共用的几份在哪。
#[cfg(test)]
fn reread(dir: &Path, shared: Option<conf::Shelf>) -> Conf {
    conf::read(&mut || (Conf { shared, ..Conf::place(dir).0 }, Default::default()), String::new(), None, &mut |_, _, _| Err(crate::base::opt::Why::Unknown))
}

/// 停着的那一行的底色、底上的字的颜色，读完配置算一次，放在这里用不着的两种颜色里。
fn grounds() {
    // 停着的那一行（[`HERE`]）：从小窗的底色往更淡的字走三分之一。有一种是终端自己的颜色，算不出来：小窗的底色也
    // 用 256 色画的，照旧版的 `row_bg` 用 60 号，底和字都是浅色终端的那一种时用 153 号；别的不铺，左边的竖线还在。
    let (ground, faint) = (opt::SHADE.color(), opt::FAINT.color());
    let mix = |part: u32| ((ground & part) * 44 + (faint & part) * 20) / 64 & part;
    let here = match ground {
        _ if (ground | faint) < theme::FULL => mix(0xff00ff) | mix(0xff00),
        _ if ground & theme::NTH != 0 && ground as u8 > 15 => theme::NTH | if theme::pale() || matches!(ground as u8, 16..=123 | 232..=243) { 60 } else { 153 },
        _ => table::NO_COLOR,
    };
    table::store(&opt::TABLE.now[opt::CHIP_GROUND as usize], here);
    // 底上的字（见 [`App::frame`]）用平常的字色，终端自己的也是。只有不知道它是不是浅的、底又是深的，才换成浅的：深的字压在上面看不见。
    let text = opt::TEXT.color();
    let text = if text == table::NO_COLOR && ground < theme::FULL && ground & 0x808080 == 0 && !theme::pale() { 0xc0caf5 } else { text };
    table::store(&opt::TABLE.now[opt::CHIP as usize], text);
}

/// 配置目录里的一个文件；连家目录都没有的，当它不存在。
fn file(c: &Conf, name: &str) -> Result<PathBuf> {
    c.dir.as_ref().map(|d| d.join(name)).ok_or(Error::from_raw_os_error(2))
}

/// `i` 写在哪个文件里。
fn place(c: &Conf, i: &Item) -> Result<PathBuf> {
    file(c, if let How::Text = i.how { i.key } else { "config.toml" })
}

/// `i` 写成 `val`（已经是配置里的样子），空的是恢复默认：一整个文件的，删掉它。
fn put(c: &Conf, i: &Item, val: &str) -> Result<()> {
    place(c, i).and_then(|f| match i.how {
        How::Text => std::fs::remove_file(f),
        _ => swap(&f, &[(i.key, val)]).map(|_| ()),
    })
}

/// `file` 里的几项一次写好，值已经是配置里的样子；交回写好的全文。
#[lean]
fn swap(file: &Path, new: &[(&str, &str)]) -> Result<String> {
    let mut all = String::new();
    fsx::rewrite(file, &mut |was| {
        all = new.iter().fold(was.into(), |t: String, (key, val)| edit::set(&t, key, val));
        (all != was).then(|| all.clone())
    })?;
    Ok(all)
}

/// 没有做成的说清楚为什么，`form` 是怎么说。
fn why(form: T, e: &Error) -> String {
    let mut out = String::new();
    form.put(&[S(&cause(e))], &mut out);
    out
}

/// 写一大段字的窗里，一行字最多多宽。
fn text_w(w: usize) -> usize {
    (w * 8 / 10).min(TEXT_W).saturating_sub(6)
}

/// 填着的东西按下一个键。暂存那个键不给：字会整个不见。
#[inline(never)]
fn typed(f: &mut Input, k: Key, m: u8, w: usize) {
    if !matches!(keys::act(k, m, 0), Some(opt::STASH)) {
        f.key(k, m, w as u16);
    }
}

struct App {
    term: Term,
    lp: Loop,
    scr: Screen,
    w: usize,
    h: usize,
    conf: Conf,
    /// 和 `conf` 一起读的 `config.toml` 的原文：几项填着什么模型每画一帧都要看，不能每一帧读一次文件。
    text: String,
    /// 几个程序共用的配置里选好的几个模型，写法同 `text`：自己没有选的，用着的是它。也是读一次就留着。
    kept: String,
    /// 在哪一页；`None` 是主菜单。
    page: Option<&'static [Item]>,
    /// 主菜单停在第几页，页里停在第几项。
    tab: usize,
    at: usize,
    /// 供应商和模型那一页的第几个子页，见 [`VENDOR_SUB`]；别的页是 0。
    sub: usize,
    /// 后两个子页的几项里，填着的模型找不到了的各写哪一句：和 `conf` 一起查好，画的时候不读文件。
    lost: Vec<Option<T>>,
    /// 换到别的子页以前的三栏：换回来还停在那里，选着的组织也还选着。
    seen: Option<providers::Page>,
    over: Option<Over>,
    /// 底部说的那句话，和它是不是好消息。
    said: (String, bool),
    /// 外部编辑器：开着的时候终端是它的。
    child: Option<sys::Child>,
    /// 它说最后一句的管道。
    told: Option<sys::Pipe>,
    /// 开着供应商的三栏，或者在挑一个模型。
    prov: Option<providers::Page>,
    job: Option<providers::Job>,
    /// 开着预设那一页，或者只开着它的一个窗。
    presets: Option<presets::Page>,
    skills: Option<skills::Page>,
    servers: Option<servers::Page>,
    guide: Option<guide::Guide>,
    /// 现在画着的明暗、铺不铺底色，见 [`App::try_on`]。
    worn: (u32, u32),
    quit: bool,
}

impl App {
    /// 见 [`file`]。
    fn file(&self, name: &str) -> Result<PathBuf> {
        file(&self.conf, name)
    }

    /// 重新读一遍。
    fn reload(&mut self) {
        #[cfg(not(test))]
        let conf = load(self.guide.as_ref(), self.conf.agreed());
        // 测试读自己的目录：读了跑测试的人的配置，下一次就存到那里去了。
        #[cfg(test)]
        let conf = if self.guide.is_some() {
            load(self.guide.as_ref(), self.conf.agreed())
        } else {
            table::reset(&opt::TABLE);
            let (skills, shipped) = (self.conf.skills.clone(), self.conf.shipped);
            Conf { skills, shipped, ..reread(self.conf.dir.as_ref().unwrap(), self.conf.shared) }
        };
        self.conf = conf;
        self.text = self.conf.file("config.toml").unwrap_or_default();
        self.kept = kept(&self.conf);
        self.check();
    }

    /// 从哪里看 `i` 填着的模型，见 [`Item::from`]。引导里只看自己的：那里要人自己选一个。
    #[lean]
    fn from(&self, i: &Item) -> &str {
        if self.guide.is_some() { &self.text } else { i.from(&self.text, &self.kept) }
    }

    /// `i` 用着的模型，是共用的配置里选好的。
    #[cold]
    fn kept(&self, i: &Item) -> bool {
        self.guide.is_none() && i.lent(&self.text, &self.kept)
    }

    /// 看后两个子页的几项填着的模型还在不在。
    #[lean]
    fn check(&mut self) {
        let items = self.page.filter(|_| self.sub > VENDOR_SUB).unwrap_or(&[]);
        let whole = self.conf.whole();
        self.lost = items.iter().map(|i| providers::lost(&self.conf, &whole, &i.model(self.from(i)))).collect();
    }

    /// 写完了：重新读一遍，说存下没有。
    fn wrote(&mut self, wrote: Result<()>) -> bool {
        self.reload();
        self.said = (say::SAVED.get().into(), true);
        wrote.inspect_err(|e| self.said = (why(say::NOT_SAVED, e), false)).is_ok()
    }

    /// `i` 改成 `val`，空的是恢复默认。
    fn save(&mut self, i: &Item, val: &str) {
        self.wrote(put(&self.conf, i, val));
    }

    /// `i` 写在文件里没有。
    fn written(&self, i: &Item) -> bool {
        match i.how {
            How::Text => self.file(i.key).is_ok_and(|f| f.exists()),
            _ => self.conf.file("config.toml").is_some_and(|text| i.stands(&text)),
        }
    }

    /// 文件里的 `i` 写错了，用着的是默认值：照用着的值存一遍也要写，把错的换掉。
    fn wrong(&self, i: &Item) -> bool {
        self.conf.bad.iter().any(|b| b.key == i.key)
    }

    /// 打开写一大段字的窗；读不出来的不打开。
    fn open(&mut self, i: &Item) {
        match place(&self.conf, i).and_then(std::fs::read_to_string) {
            Err(e) if e.kind() != NotFound => self.said = (why(say::NOT_READ, &e), false),
            text => {
                let mut f = Input::default();
                f.replace(&i.held(text.unwrap_or_default()));
                let was = f.text().into();
                self.over = Some(Over::Text(f, was));
            }
        }
    }

    /// 窗里的字存进文件，没有改过的不写；存下了没有。打开以后别的程序也改了这个文件的先不写，说一声，再按一次才换掉它。
    fn keep(&mut self, i: &Item, f: &Input, was: &mut String) -> bool {
        if f.text() == was {
            return true;
        }
        let mut text = f.text().replace(TAB_CHAR, "\t");
        if let How::Who(n) = i.how {
            if long(n, &text) {
                self.said = (too_long(n), false);
                return false;
            }
        } else {
            ended(&mut text);
        }
        let mut same = true;
        let wrote = place(&self.conf, i).and_then(|p| {
            fsx::rewrite(&p, &mut |now| {
                let mut f = Input::default();
                f.replace(&i.held(now.into()));
                same = f.text() == was;
                *was = f.text().into();
                same.then(|| if let How::Text = i.how { text.clone() } else { edit::set(now, i.key, &quoted(&text)) })
            })
        });
        let saved = self.wrote(wrote);
        if !same {
            self.said = (say::CHANGED.get().into(), false);
        }
        saved && same
    }

    /// 终端交给外部编辑器，它直接改那个文件；退出以后（`SIGCHLD`）再拿回来。配置里的一项先写成一个文件给它，见 [`App::edited`]。
    fn edit_outside(&mut self, i: &Item) {
        let Ok(file) = self.file(i.key) else { return };
        // 目录还没有的，编辑器存不下。
        let _ = match i.how {
            How::Who(n) => fsx::rewrite(&file, &mut |_| Some(self.conf.user[n].clone())).err(),
            _ => file.parent().and_then(|dir| fsx::mkdir_p(dir).err()),
        };
        term::watch(&mut self.lp, T_KEYS, false);
        self.term.leave();
        let [prog, file] = [term::editor(), file.into_os_string()].map(|s| CString::new(s.into_encoded_bytes()).unwrap_or_default());
        self.child = sys::spawn(sys::SH, &[c"-c", c"exec $0 \"$1\"", &prog, &file], &|_| true, &[], None).ok();
        if self.child.is_none() {
            self.edited(i, true);
        }
    }

    /// 编辑器退出了（`failed`：没有起来）：拿回终端，把文件重新读进窗里。
    fn edited(&mut self, i: &Item, failed: bool) {
        self.child = None;
        term::watch(&mut self.lp, T_KEYS, true);
        self.quit |= !self.term.back();
        self.resize();
        self.reload();
        self.open(i);
        if let How::Who(_) = i.how
            && let Ok(file) = self.file(i.key)
        {
            let text = std::fs::read_to_string(&file);
            let _ = std::fs::remove_file(file);
            match text {
                Err(e) if e.kind() != NotFound => self.said = (why(say::NOT_READ, &e), false),
                Ok(text) if let Some(Over::Text(mut f, mut was)) = self.over.take() => {
                    f.replace(text.trim());
                    if self.keep(i, &f, &mut was) {
                        was = f.text().into();
                    }
                    self.over = Some(Over::Text(f, was));
                }
                _ => {}
            }
        }
        if failed {
            self.said = (String::new(), false);
            say::NO_EDITOR.put(&[S(&term::editor().to_string_lossy())], &mut self.said.0);
        }
    }

    fn step(at: usize, down: bool, all: usize) -> usize {
        if down { (at + 1).min(all - 1) } else { at.saturating_sub(1) }
    }

    fn key(&mut self, k: Key, m: u8) {
        match (k, m) {
            // 写了没有存的先说一声，接着再按一次才放弃。
            (Key::Char('c'), CTRL) => {
                self.quit = !matches!(&self.over, Some(Over::Text(f, was)) if f.text() != was) || self.said.0 == say::UNSAVED.get();
                return self.said = (say::UNSAVED.get().into(), false);
            }
            (Key::Char('z'), CTRL) => {
                self.quit |= !self.term.suspend();
                return self.resize();
            }
            _ if self.small() => return,
            _ if self.presets.is_some() => return self.preset_key(k, m),
            _ if self.guide.is_some() && self.over.is_none() => return self.guide_key(k, m),
            _ if self.prov.is_some() => {
                self.provider_key(k, m);
                if self.prov.is_none() {
                    // 这一页的代码不再占着。
                    split::rest();
                    // 挑模型的、换了子页的，回到那一个子页。
                    self.page = self.page.filter(|p| !p.is_empty());
                    self.sub *= self.page.is_some() as usize;
                }
                return;
            }
            // 别的组合键只在填东西的时候有用。
            (Key::Char(_), 1..) if !matches!(self.over, Some(Over::Num(..) | Over::Text(..))) => return,
            _ if self.skills.is_some() => return self.skills_key(k),
            _ if self.servers.is_some() => return self.servers_key(k),
            _ => {}
        }
        let Some(items) = self.page else { return self.menu_key(k) };
        let Some(i) = items.get(self.at) else { return };
        let Some(over) = self.over.take() else { return self.page_key(items, i, k) };
        let (down, up) = (matches!(k, Key::Char('j') | Key::Down), matches!(k, Key::Char('k') | Key::Up));
        // 小窗开着的时候别的窗口也可能改过：变没变，和文件里现在的比。写大段字的，回车是换行。
        if k == Key::Enter && !matches!(over, Over::Text(..)) {
            self.reload();
        }
        self.over = match (over, &i.how) {
            (Over::Num(mut f, _), how) => match k {
                Key::Esc => None,
                Key::Enter if let How::Who(n) = *how => {
                    let val = f.text().trim();
                    if val == self.conf.user[n].trim() {
                        None
                    } else if long(n, val) {
                        Some(Over::Num(f, true))
                    } else {
                        return self.save(i, &quoted(val));
                    }
                }
                // 没有变的不写：默认值也不写进文件里。
                Key::Enter => match i.read(f.text().trim()) {
                    Some(n) if n == i.value(false) && !self.wrong(i) => None,
                    Some(n) => return self.save(i, &i.form(n)),
                    None if f.is_empty() && self.written(i) => return self.save(i, ""),
                    None if f.is_empty() => None,
                    None => Some(Over::Num(f, true)),
                },
                _ => {
                    typed(&mut f, k, m, OVER_W);
                    Some(Over::Num(f, false))
                }
            },
            (Over::Text(mut f, mut was), _) => {
                self.said.0.clear();
                let outside = (k, m) == (Key::Char('g'), CTRL);
                match k {
                    // 存不下的留着，字不丢。
                    _ if outside || k == Key::Esc => {
                        if self.keep(i, &f, &mut was) {
                            return if outside { self.edit_outside(i) };
                        }
                    }
                    Key::Enter => f.insert("\n"),
                    Key::Tab if m == 0 => f.insert(TAB_CHAR.encode_utf8(&mut [0; 4])),
                    _ => typed(&mut f, k, m, text_w(self.w)),
                }
                Some(Over::Text(f, was))
            }
            (_, _) if matches!(k, Key::Esc | Key::Char('q')) => None,
            (Over::Pick(at), how) if let Some((nth, now)) = i.choices(&self.conf) => match k {
                // 别的语言自己写。
                Key::Enter if matches!(how, How::Who(_)) && at == say::reply_last() => Some(line_of(if at == now { &self.conf.user[REPLY] } else { "" })),
                Key::Enter if at == now && !self.wrong(i) => None,
                Key::Enter => {
                    let val = nth(at).map_or("", |x| x.0);
                    return self.save(i, &if let How::Pick(_) = how { coded(val) } else { quoted(val) });
                }
                _ if down || up => Some(Over::Pick(Self::step(at, down, (0..).map_while(nth).count()))),
                _ => Some(Over::Pick(at)),
            },
            (Over::Preset(names, at), _) => match k {
                Key::Enter if names[at] == presets::usual(&self.conf) && !self.wrong(i) => None,
                Key::Enter => return self.save(i, &edit::quote(&names[at]).unwrap_or_default()),
                _ if down || up => {
                    let at = Self::step(at, down, names.len());
                    Some(Over::Preset(names, at))
                }
                _ => Some(Over::Preset(names, at)),
            },
            (Over::Reset(true), _) if k == Key::Enter => return self.save(i, ""),
            (Over::Reset(_), _) if k == Key::Enter => None,
            (Over::Reset(yes), _) => Some(Over::Reset(choice(yes, k))),
            _ => None,
        };
    }

    /// 主菜单列出的几页：配置里没有 MCP 服务的，没有那一页。
    #[cold]
    fn listed(&self) -> Vec<usize> {
        let served = !servers::servers(&self.text).is_empty();
        (0..PAGES.len()).filter(|&k| k != SERVERS || served).collect()
    }

    fn menu_key(&mut self, k: Key) {
        let all = self.listed();
        // 停着的那一页刚没有了的，算在它后面的一页上。
        let at = all.iter().position(|&k| k >= self.tab).unwrap_or(0);
        self.tab = all[at];
        match k {
            Key::Esc | Key::Char('q') => self.quit = true,
            Key::Char('j') | Key::Down => self.tab = all[Self::step(at, true, all.len())],
            Key::Char('k') | Key::Up => self.tab = all[Self::step(at, false, all.len())],
            Key::Enter | Key::Char('l') | Key::Right => {
                (self.page, self.at, self.sub) = (Some(PAGES[self.tab].2), 0, 0);
                if let [Item { how: How::Model, .. }, ..] = PAGES[self.tab].2 {
                    return self.turn(VENDOR_SUB, 0);
                }
                // 别的窗口可能改过：照文件里现在的来，下面打开一项也是。
                self.reload();
                if self.tab == PRESETS {
                    self.open_presets();
                } else if self.tab == SERVERS {
                    self.open_servers("");
                } else if self.tab == SKILLS {
                    self.open_skills();
                }
            }
            _ => {}
        }
    }

    /// 换到供应商和模型的第 `sub` 个子页；头一个停在第 `col` 栏。正在测试的接着测。
    #[lean]
    fn turn(&mut self, sub: usize, col: usize) {
        self.reload();
        self.show(sub, col);
    }

    /// 同 [`App::turn`]，照已经读好的配置。
    #[lean]
    fn show(&mut self, sub: usize, col: usize) {
        self.prov = None;
        (self.sub, self.at) = (sub, 0);
        self.page = Some([&MODELS[..0], &MODELS[..2], &MODELS[2..]][sub - VENDOR_SUB]);
        if sub == VENDOR_SUB {
            self.open_providers(None, col);
        }
        self.check();
    }

    fn page_key(&mut self, items: &'static [Item], i: &'static Item, k: Key) {
        self.said.0.clear();
        match k {
            Key::Esc | Key::Char('q') if self.job.is_some() => self.stop(),
            // 往左回到前一个子页，落在它最右边的一栏；`,` 落在头一栏。
            _ if self.sub > VENDOR_SUB && back(k) => self.turn(self.sub - 1, if matches!(k, Key::Char('h') | Key::Left) { 2 } else { 0 }),
            _ if self.sub == VENDOR_SUB + 1 && forth(k) => self.turn(TIER_SUB, 0),
            Key::Esc | Key::Char('q' | 'h') | Key::Left => (self.page, self.sub) = (None, 0),
            Key::Char('j') | Key::Down => self.at = Self::step(self.at, true, items.len()),
            Key::Char('k') | Key::Up => self.at = Self::step(self.at, false, items.len()),
            Key::Enter => {
                self.reload();
                self.over = Some(match i.how {
                    _ if let Some((_, now)) = i.choices(&self.conf) => Over::Pick(now),
                    How::Span if i.value(false) > 0 => line_of(&i.shown(false, &self.conf, "")),
                    How::Num(..) | How::Span => line_of(&decimal(i.value(false) as usize)),
                    How::Who(n) if n != prompt::ABOUT => line_of(&self.conf.user[n]),
                    How::Model => return self.open_providers(Some(i), 2),
                    How::Preset => {
                        let (names, now) = (presets::usable(&self.text), presets::usual(&self.conf));
                        let at = names.iter().position(|n| *n == now).unwrap_or(0);
                        Over::Preset(names, at)
                    }
                    _ => return self.open(i),
                });
            }
            // 一档只清掉它填着的，当场清，不问。
            Key::Char('d') if self.sub == TIER_SUB => {
                if self.written(i) {
                    self.save(i, "");
                }
            }
            Key::Char('d') if self.written(i) => self.over = Some(Over::Reset(false)),
            Key::Char('d') => self.said = (say::ALREADY.get().into(), true),
            _ => {}
        }
    }

    /// 画不下，只写一句请放大；别的键都不管。
    fn small(&self) -> bool {
        self.w < geo::MIN_W as usize || self.h < geo::MIN_H as usize
    }

    fn resize(&mut self) {
        let (w, h) = Term::size();
        self.scr.reset(w, h);
        (self.w, self.h) = (w as usize, h as usize);
    }

    /// 排好一整帧的每一行，小窗盖在上面；交回光标在哪。
    fn frame(&mut self) -> (Vec<Line>, Option<(u16, u16)>) {
        let (w, h) = (self.w, self.h);
        let mut rows = vec![Line::new(); h];
        let mut cursor = None;
        mouse::frame();
        if self.small() {
            let said = tx::TOO_SMALL.get();
            geo::pad(&mut rows[h / 2], w.saturating_sub(text::width(said)) / 2, theme::TEXT);
            rows[h / 2].cut(said, w, theme::DIM);
        } else {
            cursor = if self.guide.is_some() { self.draw_guide(&mut rows) } else { self.draw_page(&mut rows) };
            if let (Some(over), Some(i)) = (&mut self.over, self.page.and_then(|p| p.get(self.at))) {
                cursor = draw_over(over, i, w, &self.said, (&self.conf, &self.kept), &mut rows);
            }
            // 引导里盖着的只有「更多供应商…」。
            if let Some(p) = self.prov.as_mut().filter(|p| self.guide.is_none() || matches!(p.over, Some(providers::Over::More(_)))) {
                cursor = p.draw_over(w, &mut rows).or(cursor);
            }
            if let Some(p) = &mut self.presets {
                cursor = p.draw_over(w, &self.said, &mut rows).or(cursor);
            }
            if let Some(p) = &self.servers {
                p.draw_over(w, &mut rows);
            }
        }
        // 这里没有收成一块的粘贴，它的两种颜色用来画停着的那一行和底上的字，见 [`load`]。
        for (_, sty) in rows.iter_mut().flat_map(|l| &mut l.spans) {
            let ground = match sty.bg {
                Bg::Shade => opt::SHADE,
                HERE => opt::CHIP_GROUND,
                _ => continue,
            };
            if sty.role == Role::Text && ground.color() != table::NO_COLOR {
                sty.role = Role::Chip;
            }
        }
        (rows, cursor)
    }

    fn draw(&mut self) {
        self.try_on();
        let (rows, cursor) = self.frame();
        for (y, line) in rows.iter().enumerate() {
            self.scr.line(y as u16, line);
        }
        self.scr.flush(cursor.map(|(x, y)| (x, y, true)));
    }

    /// 挑明暗、背景填充的时候，当场换成停着的那一种，照旧版；没有选就收起来的换回去。
    fn try_on(&mut self) {
        let mut now = (opt::THEME.get(), opt::FILL.get());
        if let (Some(Over::Pick(at)), Some(i)) = (&self.over, self.page.and_then(|p| p.get(self.at)))
            && let How::Pick(nth) = i.how
            && let Some(v) = nth(*at).and_then(|x| i.takes(x.0))
        {
            match i.key {
                "tui.theme_mode" => now.0 = v,
                "tui.theme_background" => now.1 = v,
                _ => {}
            }
        }
        if now != self.worn {
            self.worn = now;
            theme::wear(now.0, now.1);
            grounds();
            // 画的那一帧看得出哪几行的字变了，看不出颜色变了。
            self.scr.reset(self.w as u16, self.h as u16);
        }
    }

    /// 正在测试的那一行，按键前面是 `sep`。
    #[lean]
    fn spinner(&self, w: usize, sep: &str) -> Line {
        let (frame, mut line) = (fmt::mono_ms() / opt::TICK_MS.get() as u64, Line::new());
        line.mark(words::nth_char(opt::ICON_SPINNER.text(tx::SPINNER), frame as usize), Sty::of(Role::Accent));
        line.cut(&say::TESTING.get().replace(GAP, sep), w - 2, theme::DIM);
        line
    }

    /// 交回光标在哪（在搜的时候）。
    fn draw_page(&mut self, rows: &mut [Line]) -> Option<(u16, u16)> {
        // 宽的窗口四周留白。
        let (w, h) = if self.w < 100 { (self.w - 2, self.h - 2) } else { (self.w * 8 / 10, self.h * 86 / 100) };
        let (x, y) = ((self.w - w) / 2, (self.h - h) / 2);
        let (accent, faint) = (Sty::of(Role::Accent), Sty::of(Role::Faint));
        let (keys, at, all) = match self.page {
            _ if let Some(p) = &self.prov => (p.keys(), p.count().0, p.count().1),
            _ if let Some(p) = &self.presets => (say::LIST_KEYS, p.at + 1, p.names.len()),
            _ if let Some(p) = &self.skills => (say::SKILL_KEYS, p.at + 1, p.list.len()),
            _ if let Some(p) = &self.servers => (p.keys(), (p.list.at + 1).min(p.list.list.len()), p.list.list.len()),
            Some(items) => ([say::PAGE_KEYS, say::PAGE_KEYS, say::CHAT_KEYS, say::TIER_KEYS][self.sub], self.at + 1, items.len()),
            // 主菜单不写第几项，照旧版：全都看得见。
            None => (say::MENU_KEYS, 0, 0),
        };
        // 底部：说的话、一条横线、按键（右边是第几项）。
        let mut foot = Block { w, mark: "", rows: Vec::new() };
        // 写一大段字的窗自己说。
        if self.testing() {
            foot.rows.push(self.spinner(w, GAP));
        } else if let Some(why) = self.prov.as_ref().and_then(|p| p.why()).filter(|_| self.said.0.is_empty()) {
            foot.para(0, why.get(), theme::DIM);
        } else if !matches!(self.over, Some(Over::Text(..))) {
            foot.para(0, &self.said.0, tone(self.said.1));
        }
        // 没有话说的也空一行；对方回的一大段只要头几行。
        foot.rows.resize(foot.rows.len().clamp(1, 4), Line::new());
        let mut rule = Line::new();
        geo::rep(&mut rule, "─", w, faint);
        foot.rows.push(rule);
        foot.keys(0, GAP, keys.get());
        // 窄的窗口里放不下时另起一行，第几项总看得见。
        let count = if self.page.is_some() { [&decimal(at), "/", &decimal(all)].concat() } else { String::new() };
        let mut last = foot.rows.pop().unwrap_or_default();
        if text::width(&last.text) + count.len() >= w {
            foot.rows.push(core::mem::take(&mut last));
        }
        let gap = w.saturating_sub(text::width(&last.text) + count.len());
        geo::pad(&mut last, gap, theme::TEXT);
        last.push(&count, faint);
        foot.rows.push(last);
        // 有子页的，路径下面多一行子页的名字；矮的窗口里和路径挨着。
        let tabs = self.sub == VENDOR_SUB || self.sub > 0 && self.prov.is_none();
        let top = if !tabs { 2 } else if h > 16 { 4 } else { 3 };
        // 很小的窗口里底部可能比整页还高：标题、空行和三行正文总要有地方。
        foot.rows.truncate(h - 3 - top);
        let room = h - top - foot.rows.len();
        // 正文，和停着的在第几行。
        let (mut b, mut mid, mut cursor) = (Block { w, mark: "┃ ", rows: Vec::new() }, 0, None);
        let mut path = Line::new();
        path.push("● ", accent);
        // 只有现在这一页是亮的。
        path.push(say::TITLE.get(), if self.page.is_some() { theme::DIM } else { accent.with(BOLD) });
        if let Some(items) = self.page {
            path.push(" — ", faint);
            path.push("◉ ", accent);
            path.push(if self.prov.is_some() { items.get(self.at).map_or(PAGES[self.tab].0, |i| i.name) } else { PAGES[self.tab].0 }.get(), accent.with(BOLD));
        }
        let now = self.prov.as_ref().map(|p| p.picking.unwrap_or(&MODELS[0])).map(|i| i.model(self.from(i))).unwrap_or_default();
        if let Some(p) = &mut self.prov {
            cursor = p.columns(w, room, (x, y + top), &now, &mut b.rows).map(|(cx, cy)| (x as u16 + cx, (y + top) as u16 + cy));
        } else if let Some(p) = &self.presets {
            mid = p.at;
            p.rows(&presets::usual(&self.conf), &mut b);
        } else if let Some(p) = self.skills.as_ref().or(self.servers.as_ref().map(|p| &p.list)) {
            mid = p.rows(room, &mut b);
        } else if let Some(items) = self.page {
            let col = items.iter().map(|i| text::width(i.name.get())).max().unwrap_or(0) + 2;
            for (k, i) in items.iter().enumerate() {
                if let Some(g) = i.group {
                    if k > 0 {
                        b.rows.push(Line::new());
                    }
                    b.para(2, g.get(), accent.with(BOLD));
                }
                if k == self.at {
                    mid = b.rows.len();
                }
                b.row(k == self.at, (i.name.get(), theme::TEXT), 0, "");
                let (mut val, mut sty) = (i.shown(false, &self.conf, self.from(i)), theme::TEXT);
                if let Some(Some(lost)) = self.lost.get(k) {
                    val.push_str(lost.get());
                    sty = tone(false);
                }
                b.put(2 + col, &val, sty.with(BOLD));
                if self.kept(i) {
                    b.put(2 + col + text::width(&val), say::IS_SHARED.get(), theme::DIM);
                }
            }
            b.rows.push(Line::new());
            b.about(&items[self.at]);
        } else {
            // 一项两行，中间不空；底色铺到最宽的那一行后面两列，至少 46 列。都照旧版。
            let all = self.listed();
            let here = all.iter().position(|&k| k >= self.tab).unwrap_or(0);
            let lines: Vec<String> = all
                .iter()
                .map(|&k| &PAGES[k])
                .flat_map(|p| {
                    let groups: Vec<&str> = p.2.iter().filter_map(|i| i.group).map(T::get).collect();
                    [p.0.get().into(), p.1.map_or_else(|| groups.join(say::AND.get()), |t| t.get().into())]
                })
                .collect();
            b.w = lines.iter().map(|l| text::width(l) + 4).fold(46, usize::max).min(w);
            for (k, l) in lines.iter().enumerate() {
                b.row(k / 2 == here, (l, if k % 2 == 0 { theme::TEXT } else { theme::DIM }), 0, "");
            }
            (b.w, mid) = (w, here * 2);
            let ignored = line::ignored(&self.conf.bad, &self.conf.odd);
            let n = ignored.len();
            if n > 0 {
                b.rows.push(Line::new());
            }
            // 写错的几处：放不下的只说还有几处。
            for (k, mut said) in ignored.into_iter().enumerate() {
                let was = b.rows.len();
                b.para(2, &said, Sty::of(Role::Warn));
                let left = n - k;
                if b.rows.len() + (left > 1) as usize > room {
                    b.rows.truncate(was);
                    said.clear();
                    tx::MORE_BAD.num(left as u64, &mut said);
                    b.para(2, said.trim_start(), Sty::of(Role::Warn));
                    break;
                }
            }
        }
        lay(&mut rows[y], x, &path);
        let first = mouse::first(mid, room, b.rows.len());
        mouse::placed((x, y + top), first, room, None);
        if tabs {
            let line = subs(self.sub, w);
            // 每个名字两边各空一列，中间一条竖线。
            let mut at = 0;
            for one in line.text.split('│') {
                let wide = text::width(one);
                if let Some(i) = (VENDOR_SUB..=TIER_SUB).find(|&i| i != self.sub && table::nth(say::SUBS.get(), '\n', i - VENDOR_SUB) == one.trim()) {
                    mouse::button(0, at..at + wide, Key::Char(if i < self.sub { ',' } else { '.' }), i.abs_diff(self.sub));
                }
                at += wide + 1;
            }
            mouse::placed((x, y + top - 2), 0, 1, None);
            lay(&mut rows[y + top - 2], x, &line);
        }
        for (k, l) in b.rows.iter().skip(first).take(room).enumerate() {
            lay(&mut rows[y + top + k], x, l);
        }
        for (row, l) in rows[y + h - foot.rows.len()..].iter_mut().zip(&foot.rows) {
            lay(row, x, l);
        }
        cursor
    }
}

/// 停着的那一行的底色，页面、小窗、引导都是它：比小窗的底再深一档，照旧版。这里没有粘贴块，借它的位置，颜色在 [`load`] 里算：
/// 另加一种的话，`mi` 也要带着。
const HERE: Bg = Bg::Chip;

/// 一块 `w` 列宽的字，一行一行往下排；停着的那一行铺着底色，前面是 `mark`。
struct Block {
    w: usize,
    mark: &'static str,
    rows: Vec<Line>,
}

impl Block {
    /// 一行的开头：名字，至多 `most` 列；停着的前面有记号。名字、值都可能是配置文件里写的，先洗过（见 [`text::one_line`]）。
    #[inline(never)]
    fn name(&mut self, here: bool, name: &str, most: usize, sty: Sty) {
        let mut line = Line::new();
        line.push(if here { self.mark } else { "  " }, Sty::of(Role::Accent));
        line.cut(text::one_line(name, &mut String::new()), most.min(self.w.saturating_sub(2)), sty);
        mouse::row(self.rows.len(), self.w, here);
        self.rows.push(line);
    }

    /// 一行：名字，和从第 `col` 列起的值。
    #[inline(never)]
    fn row(&mut self, here: bool, (name, sty): (&str, Sty), col: usize, val: &str) {
        self.name(here, name, col.wrapping_sub(1), sty);
        if here {
            self.ground(HERE);
        }
        self.put(2 + col, val, theme::TEXT);
    }

    /// 刚排的那一行整个铺上底色。
    #[inline(never)]
    fn ground(&mut self, bg: Bg) {
        if let Some(line) = self.rows.last_mut() {
            geo::pad(line, self.w.saturating_sub(text::width(&line.text)), theme::TEXT);
            line.spans.iter_mut().for_each(|s| s.1.bg = bg);
        }
    }

    /// 盖在刚排的那一行的第 `x` 列起，底色照那一行右边的。
    #[inline(never)]
    fn put(&mut self, x: usize, s: &str, sty: Sty) {
        if let Some(last) = self.rows.last_mut() {
            let mut line = Line::new();
            line.cut(text::one_line(s, &mut String::new()), self.w.saturating_sub(x), Sty { bg: last.spans.last().map_or(Bg::None, |s| s.1.bg), ..sty });
            if !line.text.is_empty() {
                lay(last, x, &line);
            }
        }
    }

    /// 引导里填写的一行：名字，和从第 `col` 列起、铺着底色的一格。停着的亮一档，和别处一样；`cue` 是停着的右端写什么，放不下就不写。
    #[lean]
    fn field(&mut self, here: bool, name: &str, col: usize, (val, sty): (&str, Sty), cue: &str) {
        let col = self.half(col);
        self.label(here, name, col);
        let w = self.w.saturating_sub(2 + col);
        let end = if here && !cue.is_empty() { text::width(cue) + 1 } else { 0 };
        let end = if w > 2 * end { end } else { 0 };
        let mut cell = Block { w: w.saturating_sub(if end > 0 { end + 2 } else { 0 }), mark: "", rows: vec![Line::new()] };
        cell.put(0, val, sty);
        cell.w = w;
        cell.ground(if here { HERE } else { Bg::Shade });
        cell.put(w - end, cue, theme::DIM);
        if let Some(last) = self.rows.last_mut() {
            lay(last, 2 + col, &cell.rows[0]);
        }
    }

    /// 值从第几列起：名字太长的让出一半多一点，窄的窗口里也看得见填的是什么。
    #[cold]
    fn half(&self, col: usize) -> usize {
        col.min(self.w * 3 / 5)
    }

    /// 填写的一行的名字，在第 `col` 列以前：停着的亮，别的让给填的字。
    #[lean]
    fn label(&mut self, here: bool, name: &str, col: usize) {
        self.name(here, name, col.saturating_sub(1), if here { Sty::of(Role::Accent).with(BOLD) } else { theme::DIM });
    }

    /// 按下去就做的一行（「测试连接 →」「下一步 →」）。
    #[cold]
    fn action(&mut self, here: bool, name: T) {
        self.name(here, name.get(), self.w, if here { Sty::of(Role::Accent) } else { theme::TEXT }.with(BOLD));
    }

    /// 刚排的那一行末尾的一个小字，右边空一列；会盖住前面的就不写。
    #[inline(never)]
    fn tail(&mut self, s: &str, sty: Sty) {
        let x = self.w.saturating_sub(text::width(s) + 1);
        if self.rows.last().is_some_and(|l| text::width(l.text.trim_end()) < x) {
            self.put(x, s, sty);
        }
    }

    /// 两个按钮：做、取消；停在「做」上的是 `yes`。
    fn buttons(&mut self, yes: bool, act: T) {
        let mut line = Line::new();
        geo::pad(&mut line, 2, theme::TEXT);
        for (on, name, key) in [(yes, act, Key::Left), (!yes, say::CANCEL, Key::Right)] {
            let x = text::width(&line.text);
            mouse::button(self.rows.len(), x..x + text::width(name.get()), key, 1);
            line.push(name.get(), menu::tint(on, theme::TEXT.with(BOLD)));
            line.push("  ", theme::TEXT);
        }
        self.rows.push(line);
    }

    /// 一段字，左边空 `left` 列，照宽折行。
    #[inline(never)]
    fn para(&mut self, left: usize, s: &str, sty: Sty) {
        let mut cuts = Vec::new();
        text::wrap(s, self.w.saturating_sub(left), &mut cuts);
        for &(a, b) in &cuts {
            let mut line = Line::new();
            geo::pad(&mut line, left, theme::TEXT);
            line.push(s[a as usize..b as usize].trim_end(), sty);
            self.rows.push(line);
        }
    }

    /// 一项的说明，一行是一段。
    #[cold]
    fn about(&mut self, item: &Item) {
        for l in (0..).map(|i| table::nth(item.about.get(), '\n', i)).take_while(|l| !l.is_empty()) {
            self.para(2, l, theme::DIM);
        }
    }

    /// 能按哪几个键，中间是 `sep`，和 [`GAP`] 一样占三列：放不下时在两个键之间折行；小窗里（`left` 不是 0）的先挨紧一点，照旧版。
    /// `j/k`、`h/l` 和方向键哪种操作方式都能按，写的是选了的那一种。
    #[inline(never)]
    fn keys(&mut self, left: usize, sep: &str, keys: &str) {
        let mut line = Line::new();
        let (many, wide) = keys.split(GAP).fold((0, left), |(n, w), one| (n + 1, w + text::width(one)));
        let near = (1..3).rev().find(|gap| left > 0 && wide + 3 * (many - 1) > self.w && wide + gap * (many - 1) <= self.w);
        let sep = near.map_or(sep, |n| &GAP[..n]);
        for one in keys.split(GAP) {
            let used = text::width(&line.text);
            if used > 0 && used + near.unwrap_or(GAP.len()) + text::width(one) > self.w {
                self.rows.push(core::mem::take(&mut line));
            }
            if line.text.is_empty() {
                geo::pad(&mut line, left, theme::TEXT);
            } else {
                line.push(sep, Sty::of(Role::Faint));
            }
            let (key, what) = table::split(one, ' ').unwrap_or_default();
            let key = match key {
                "j/k" | "Ctrl+J/K" if opt::MODE.get() == 0 => "↑/↓",
                "h/l" if opt::MODE.get() == 0 => "←/→",
                _ => key,
            };
            line.push(key, theme::DIM);
            line.push(" ", theme::TEXT);
            line.push(what, Sty::of(Role::Faint));
        }
        self.rows.push(line);
    }
}

/// 往前、往后换一个子页的键；开着中文输入法时收到的是全角的。
#[cold]
fn back(k: Key) -> bool {
    matches!(k, Key::Char('h' | ',' | '，' | '<') | Key::Left)
}

#[cold]
fn forth(k: Key) -> bool {
    matches!(k, Key::Char('l' | '.' | '。' | '>') | Key::Right)
}

/// 供应商和模型那一页几个子页的名字，正在看的第 `sub` 个亮着，铺着停着的那一行的底色；放不下时去掉左边的几个，正在看的总看得见。
#[lean]
fn subs(sub: usize, w: usize) -> Line {
    let name = |i: usize| [" ", table::nth(say::SUBS.get(), '\n', i - VENDOR_SUB), " "].concat();
    let mut from = VENDOR_SUB;
    while from < sub && (from..=sub).map(|i| text::width(&name(i)) + 1).sum::<usize>() > w {
        from += 1;
    }
    let mut line = Line::new();
    for i in from..=TIER_SUB {
        let (one, room) = (name(i), w.saturating_sub(text::width(&line.text)));
        line.cut(&one, room, if i == sub { Sty { bg: HERE, ..Sty::of(Role::Accent).with(BOLD) } } else { theme::DIM });
        if i == TIER_SUB || room < text::width(&one) + 3 {
            break;
        }
        line.push("│", Sty::of(Role::Faint));
    }
    line
}

/// 两个按钮之间换。
fn choice(yes: bool, k: Key) -> bool {
    match k {
        Key::Tab => !yes,
        Key::Char('h') | Key::Left => true,
        Key::Char('l') | Key::Right => false,
        _ => yes,
    }
}

/// 说的那句话什么颜色：是不是好消息。
#[inline(never)]
fn tone(good: bool) -> Sty {
    Sty::of(if good { Role::Good } else { Role::Error })
}

/// 把小窗画在正中，改的是 `i`；`said` 是写一大段字的窗自己说的话。交回光标在哪。
fn draw_over(over: &mut Over, i: &Item, w: usize, said: &(String, bool), (c, kept): (&Conf, &str), rows: &mut [Line]) -> Option<(u16, u16)> {
    let wide = if let Over::Text(..) = over { text_w(w) + 6 } else { (w - 2).min(OVER_W) };
    let mut b = Block { w: wide - 4, mark: "┃ ", rows: Vec::new() };
    let mut title = String::from(i.name.get());
    let mut at = None;
    let keys = match over {
        Over::Pick(at) => {
            let (nth, now) = i.choices(c)?;
            let (all, room) = ((0..).map_while(nth).count(), rows.len().saturating_sub(7));
            for (k, (_, name)) in (0..).map_while(nth).enumerate().skip(mouse::first(*at, room, all)).take(room) {
                b.row(k == *at, (if k == now { "●" } else { "" }, Sty::of(Role::Accent)), 2, name);
            }
            say::PICK_KEYS
        }
        Over::Preset(names, at) => {
            let (now, room) = (presets::usual(c), rows.len().saturating_sub(7));
            for (k, name) in names.iter().enumerate().skip(mouse::first(*at, room, names.len())).take(room) {
                b.row(k == *at, (if *name == now { "●" } else { "" }, Sty::of(Role::Accent)), 2, words::preset(name));
            }
            say::PICK_KEYS
        }
        Over::Num(f, wrong) => {
            at = Some(f.show(wide as u16 - 6, 1, &mut |s| b.row(true, (s, theme::TEXT), 0, "")));
            b.rows.push(Line::new());
            if let How::Who(n) = i.how {
                b.para(2, &if *wrong { too_long(n) } else { String::new() }, theme::ERROR);
            } else {
                let mut said = String::new();
                match i.kind() {
                    Kind::Num(lo, hi) => tx::BAD_NUM.put(&[N(lo as u64), N(hi as u64)], &mut said),
                    Kind::Time(hi) => {
                        let mut most = String::new();
                        length(hi, &mut most);
                        say::SPAN_LIKE.put(&[S(&most)], &mut said);
                    }
                    _ => {}
                }
                b.para(2, said.trim_start(), if *wrong { theme::ERROR } else { theme::DIM });
            }
            say::EDIT_KEYS
        }
        Over::Reset(yes) => {
            title.clear();
            say::ASK_RESET.put(&[S(i.name.get())], &mut title);
            let mut said = String::new();
            // 自己选的模型去掉以后，用的是共用的配置里选好的。
            let shared = !i.model(kept).is_empty();
            say::RESET_TO.put(&[S(&i.shown(!shared, c, kept))], &mut said);
            said.push_str(if shared { say::IS_SHARED.get() } else { "" });
            b.para(2, &said, theme::DIM);
            b.rows.push(Line::new());
            b.buttons(*yes, say::RESET);
            say::ASK_KEYS
        }
        Over::Text(f, _) => {
            // 上面三行，下面是空行、按键（窄的要两行）、空行；说的话从字的地方挤出来，窗不变高。
            let room = (rows.len() * 3 / 4).saturating_sub(if said.0.is_empty() { 7 } else { 9 }).max(1);
            at = Some(f.show(wide as u16 - 6, room, &mut |s| b.row(false, (s.trim_end(), theme::TEXT), 0, "")));
            b.rows.resize(room, Line::new());
            if !said.0.is_empty() {
                b.rows.push(Line::new());
                b.para(2, &said.0, tone(said.1));
            }
            say::TEXT_KEYS
        }
    };
    window(b, &title, "", keys.get(), w, at, rows)
}

/// 一个小窗：标题（右边是 `side`）、`b` 里的几行、能按哪几个键，画在正中，后面的字都暗一档。`at` 是光标在 `b` 的哪里，不算行首的两列；
/// 交回它在屏幕上的哪里。
fn window(mut b: Block, title: &str, side: &str, keys: &str, w: usize, at: Option<(u16, u16)>, rows: &mut [Line]) -> Option<(u16, u16)> {
    let wide = b.w + 4;
    for (_, sty) in rows.iter_mut().flat_map(|l| &mut l.spans) {
        sty.role = if matches!(sty.role, Role::Dim | Role::Faint) { Role::Faint } else { Role::Dim };
    }
    let mut head = Line::new();
    head.push("  ", theme::TEXT);
    head.cut(title, wide - 6, Sty::of(Role::Accent).with(BOLD));
    let mut end = Line::new();
    end.cut(side, wide / 3, theme::DIM);
    lay(&mut head, b.w.saturating_sub(text::width(&end.text)), &end);
    b.rows.splice(0..0, [Line::new(), head, Line::new()]);
    b.rows.push(Line::new());
    b.keys(2, GAP, keys);
    b.rows.push(Line::new());
    let (x, y) = ((w - wide) / 2, rows.len().saturating_sub(b.rows.len()) / 2);
    // 比窗口高的露出末尾那一段，按钮在那里；停着的、正在填的那一行更靠上的，从它起。
    let here = at.map(|c| 3 + c.1 as usize).or_else(|| b.rows.iter().position(|l| l.text.contains('┃')));
    let skip = b.rows.len().saturating_sub(rows.len()).min(here.unwrap_or(usize::MAX));
    // 后面的点不到了。
    mouse::clear();
    mouse::placed((x + 2, y + 3 - skip.min(3)), skip.saturating_sub(3), usize::MAX, None);
    for (row, line) in rows[y..].iter_mut().zip(&b.rows[skip..]) {
        // 整个铺上底色，和后面的字分开。
        let mut ground = Line::new();
        geo::pad(&mut ground, wide, theme::TEXT);
        lay(&mut ground, 2, line);
        ground.spans.iter_mut().filter(|s| s.1.bg == Bg::None).for_each(|s| s.1.bg = Bg::Shade);
        lay(row, x, &ground);
    }
    at.map(|(col, row)| ((x + 4) as u16 + col, (y + 3 - skip.min(3)) as u16 + row - skip.saturating_sub(3) as u16))
}

/// 把 `over` 盖在 `row` 的第 `x` 列起，两边的字留着。
#[inline(never)]
fn lay(row: &mut Line, x: usize, over: &Line) {
    let was = core::mem::take(row);
    let end = x + text::width(&over.text);
    let mut col = 0;
    let mut at = 0;
    let put = |row: &mut Line, over: &Line| {
        geo::pad(row, x.saturating_sub(text::width(&row.text)), theme::TEXT);
        let mut from = 0;
        for &(to, sty) in &over.spans {
            row.push(&over.text[from..to as usize], sty);
            from = to as usize;
        }
    };
    let mut done = false;
    for &(to, sty) in &was.spans {
        for (s, w) in text::clusters(&was.text[at..to as usize]) {
            if col + w > x && !done {
                put(row, over);
                done = true;
            }
            if col + w <= x || col >= end {
                row.push(s, sty);
            } else if col + w > end {
                // 盖住了半个的宽字换成空格。
                geo::pad(row, col + w - end, sty);
            }
            col += w;
        }
        at = to as usize;
    }
    if !done {
        put(row, over);
    }
}

/// 整个写进文件的一大段字，末尾要有换行；空的照旧。
#[cold]
fn ended(text: &mut String) {
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
}

/// 用户身份的第 `n` 项写不写得下。
#[lean]
fn long(n: usize, val: &str) -> bool {
    val.trim().chars().nth(prompt::most(n)).is_some()
}

#[cold]
fn too_long(n: usize) -> String {
    let mut said = String::new();
    say::TOO_LONG.num(prompt::most(n) as u64, &mut said);
    said
}

/// 一段字写成配置里的样子，用转义，什么字都写得出来；空的不写。
#[cold]
fn quoted(val: &str) -> String {
    let val = val.trim();
    if val.is_empty() { String::new() } else { fmt::fill("\"@\"", &[S(val)]) }
}

/// 从几种里挑的一种写进配置里的样子：开关不加引号。
#[cold]
fn coded(val: &str) -> String {
    if matches!(val, "true" | "false") { val.into() } else { quoted(val) }
}

/// 填一行字的窗，先填着 `val`。
#[lean]
fn line_of(val: &str) -> Over {
    let mut f = Input::default();
    f.replace(val.trim());
    Over::Num(f, false)
}

/// 见 [`App::kept`]。
#[lean]
fn kept(c: &Conf) -> String {
    let (all, mut out) = (c.over(String::new()), String::new());
    for i in &MODELS {
        let val = i.model(&all);
        // 一档又填成一档的，不算填了。
        if !(val.is_empty() || tier::takes(i.key) && tier::of(&val) > 0)
            && let Some(val) = edit::quote(&val)
        {
            fmt::put(&mut out, &[i.key, " = ", &val, "\n"]);
        }
    }
    out
}

/// 刚起来的样子，还不知道窗口多大。
fn start(term: Term, lp: Loop, conf: Conf, guide: Option<guide::Guide>) -> App {
    App {
        term,
        lp,
        scr: Screen::default(),
        w: 0,
        h: 0,
        text: conf.file("config.toml").unwrap_or_default(),
        kept: kept(&conf),
        conf,
        page: None,
        tab: 0,
        at: 0,
        sub: 0,
        lost: Vec::new(),
        seen: None,
        over: None,
        said: (String::new(), true),
        child: None,
        told: None,
        prov: None,
        job: None,
        presets: None,
        skills: None,
        servers: None,
        guide,
        worn: (opt::THEME.get(), opt::FILL.get()),
        quit: false,
    }
}

/// 跑到退出；交回进程的退出码。`list` 是命令行上写的：可以只开预设的一个窗，别的都说怎么用，不打开界面。
pub fn run(list: &[String]) -> i32 {
    let list: Vec<&str> = list.iter().map(String::as_str).collect();
    if let ["--version" | "-V", ..] = *list {
        sys::write_all(sys::STDOUT, concat!(own!(), "-config ", env!("CARGO_PKG_VERSION"), "\n").as_bytes());
        return 0;
    }
    let only = match *list {
        [] => None,
        ["preset", "new"] => Some(("new", "")),
        ["preset", what @ ("edit" | "view"), name] => Some((what, name)),
        _ => Some(("", "")),
    };
    if let Some(("", _)) = only {
        let help = matches!(*list, ["--help" | "-h", ..]);
        sys::write_all(if help { sys::STDOUT } else { sys::STDERR }, [say::USE.get(), "\n", say::USE_PRESET.get(), "\n"].concat().as_bytes());
        return if help { 0 } else { 2 };
    }
    let mut lp = Loop::new();
    sys::hang_up_with_parent(Some(&mut lp));
    let mut conf = load(None, String::new());
    if conf.no_file {
        line::left_behind(concat!(own!(), "-config: "));
    }
    // 只开一个窗的不走引导。
    let guide = if only.is_none() { guide::begin(&conf) } else { None };
    if guide.is_some() {
        conf = load(guide.as_ref(), String::new());
    }
    let Some(term) = Term::open().filter(|_| term::is_tty() && term::signals(&mut lp)) else {
        line::note(concat!(own!(), "-config: "), &[say::NOT_TTY.get()]);
        return 2;
    };
    let mut app = start(term, lp, conf, guide);
    if let Some((what, name)) = only {
        (app.page, app.tab) = (Some(PAGES[PRESETS].2), PRESETS);
        if !app.open_preset(what, name) {
            let mut said = String::from(tx::NO_EDIT_PRESET.get());
            if !matches!(name, preset::FULL | preset::BARE) {
                said.clear();
                tx::NO_PRESET.put(&[S(name)], &mut said);
            }
            line::note(concat!(own!(), "-config: "), &[&said]);
            return 2;
        }
    }
    app.lp.set(sys::STDIN, T_KEYS, ev::READ);
    if app.guide.is_some() {
        app.resume();
    }
    app.term.enter();
    app.resize();
    let (mut events, mut keys, mut dec, mut got) = (Vec::<Event>::new(), [0u8; 4096], Decoder::default(), Vec::new());
    while !app.quit {
        if app.child.is_none() {
            app.draw();
            // 起来时、重新读配置时才走到的代码不再占着。
            split::settled();
        }
        events.clear();
        app.lp.wait(&mut events);
        let wait = dec.batch(&events, (T_KEYS, T_ESC), &mut keys, &mut term::read, &mut |i| got.push(i));
        // 只开一个窗的是 `mi` 起的，颜色由它记；应急模式什么都不留下，也是这样看一张预设的。
        if theme::answered() && theme::change(only.is_none()).1 {
            grounds();
            app.worn = (opt::THEME.get(), opt::FILL.get());
            app.resize();
        }
        match wait {
            Some(Some(ms)) => app.lp.timer(ms, T_ESC),
            Some(None) => app.lp.timer_del(T_ESC),
            None => {}
        }
        for i in got.drain(..) {
            match (i, &mut app.over) {
                (Got::Key(k, m), _) => {
                    mouse::forget();
                    app.key(k, m);
                }
                (Got::Mouse(act @ (Act::Press | Act::Move), x, y), _) => app.point(x as usize, y as usize, act == Act::Press),
                (Got::Wheel(n), _) => {
                    mouse::forget();
                    app.wheel(n);
                }
                (Got::Focus(true), _) => {
                    term::ask_again();
                }
                (Got::Paste(s), _) if let Some(p) = &mut app.presets => p.paste(&s),
                (Got::Paste(s), _) if let Some(p) = &mut app.prov => p.paste(&s),
                (Got::Paste(s), Some(Over::Num(f, wrong))) => (*wrong, _) = (false, f.paste(s.trim().replace(['\r', '\n'], " "))),
                (Got::Paste(s), Some(Over::Text(f, _))) => (app.said.0, _) = (String::new(), f.paste(s)),
                _ => {}
            }
        }
        // 编辑器被 Ctrl+C 停下时，两个信号可能一起到，先后不一定：照这一批开始时算。
        let lent = app.child.is_some();
        for e in &events {
            match e.token {
                term::WINCH | term::CONT => {
                    app.quit |= e.token == term::CONT && !app.term.woken();
                    app.resize();
                }
                // 编辑器开着时按的 Ctrl+C、Ctrl+\ 是给它的。
                term::INT | term::QUIT if lent => ev::forget_stop(),
                t if term::is_quit(t) => {
                    app.quit = true;
                    // 比 `mi` 等这个程序的时间短：先收掉编辑器，自己才不会被强行结束。
                    if app.child.is_some() {
                        app.term.take_back(app.child.take(), 20);
                    }
                }
                T_JOB => app.job_step(),
                T_SPIN => app.spin(),
                term::CHLD => {
                    sys::reap();
                    app.job_step();
                    let ended = app.child.as_mut().and_then(|c| c.try_wait());
                    if app.servers.is_some() && let Some(st) = ended {
                        app.handed_back(st.success());
                    } else if let (Some(st), Some(i)) = (ended, app.page.and_then(|p| p.get(app.at))) {
                        // shell 找不到它、不能运行它。
                        app.edited(i, matches!(st.code(), Some(126 | 127)));
                    }
                }
                _ => {}
            }
        }
    }
    app.term.leave();
    app.set_aside();
    0
}

#[cfg(test)]
mod draw_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// 每一项都在配置里，写法对得上；键名写错了，画出来的会是别的一项。
    #[test]
    fn every_item_is_a_setting_that_is_read_that_way() {
        for i in PAGES.iter().flat_map(|p| p.2).filter(|i| !matches!(i.how, How::Text | How::Model)) {
            if let How::Preset = i.how {
                assert_eq!(i.key, conf::DEFAULT);
                continue;
            }
            if let How::Who(n) = i.how {
                assert_eq!(i.key, ["profile.", table::nth(prompt::PROFILE, '\n', n)].concat());
                continue;
            }
            let known = [&opt::TABLE, &own::TABLE].iter().any(|t| table::index(t.names, b'\n', i.key).is_some());
            assert!(known, "{}", i.key);
            match (&i.how, i.kind()) {
                (How::Num(..), Kind::Num(..)) | (How::Span, Kind::Time(_)) => {}
                (How::Pick(nth), Kind::Text(_) | Kind::Flag) => {
                    let all: Vec<_> = (0..).map_while(nth).map(|(code, _)| i.takes(code).unwrap()).collect();
                    assert_eq!(all.iter().map(|&v| i.picked(v)).collect::<Vec<_>>(), (0..all.len()).collect::<Vec<_>>(), "{}", i.key);
                }
                _ => panic!("{}", i.key),
            }
        }
    }

    /// 时长：显示和先填着的都带单位；照样填回去还是那么多，写进配置的主程序也读得出来。
    #[test]
    fn a_length_of_time_is_shown_and_filled_with_its_unit() {
        let _back = opt::Back;
        let i = PAGES.iter().flat_map(|p| p.2).find(|i| i.key == "jobs.max_running").unwrap();
        for (v, zh, en, held) in [
            (0, "不限制", "No limit", "0"),
            (1, "1 秒", "1 second", r#""1s""#),
            (90, "90 秒", "90 seconds", r#""90s""#),
            (60, "1 分钟", "1 minute", r#""1m""#),
            (1800, "30 分钟", "30 minutes", r#""30m""#),
            (5400, "90 分钟", "90 minutes", r#""90m""#),
            (3600, "1 小时", "1 hour", r#""1h""#),
            (7200, "2 小时", "2 hours", r#""2h""#),
            (31_536_000, "8760 小时", "8760 hours", r#""8760h""#),
        ] {
            own::MAX_RUNNING.set(v);
            for (lang, want) in [("zh", zh), ("en", en)] {
                opt::LANGUAGE.set(tx::language(lang).unwrap());
                let said = i.shown(false, &Conf::default(), "");
                assert_eq!(said, want);
                assert!(v == 0 || i.read(&said) == Some(v), "{said}");
            }
            assert_eq!(i.form(v), held);
            assert_eq!(table::value(i.kind(), held.trim_matches('"')), Ok(v));
        }
        for (s, v) in [("7200", 7200), ("2h", 7200), ("2H", 7200), ("2小时", 7200), ("2 时", 7200), ("30 min", 1800), ("30分", 1800), ("45  秒钟", 45), ("0 分钟", 0)] {
            assert_eq!(i.read(s), Some(v), "{s}");
        }
        for s in ["", "小时", "两小时", "2 天", "1.5 小时", "1 小时 30 分钟", "-1h", "10 ms", "2 月😀", "8761 小时", "31536001", "99999999999999999999 h"] {
            assert_eq!(i.read(s), None, "{s}");
        }
    }

    /// 底部的按键照操作方式写，别的字、在哪里折行都不变；每种语言、每一处都是。
    #[test]
    fn the_keys_at_the_bottom_are_the_ones_of_the_chosen_controls() {
        let _back = opt::Back;
        let all = [
            say::MENU_KEYS, say::PAGE_KEYS, say::PICK_KEYS, say::EDIT_KEYS, say::ASK_KEYS, say::TEXT_KEYS, say::PROVIDER_KEYS, say::SHARED_KEYS, say::CHAT_KEYS, say::TIER_KEYS, say::CHOOSE_KEYS, say::FIND_KEYS, say::MORE_KEYS, say::SIFT_KEYS, say::FORM_KEYS,
            say::FIELD_KEYS, say::FIRST_KEYS, say::VENDOR_KEYS, say::FILL_KEYS, say::TURN_KEYS, say::ACT_KEYS, say::MODEL_KEYS, say::PROMPT_KEYS, say::DONE_KEYS, say::LIST_KEYS, say::SHEET_KEYS, say::VIEW_KEYS,
        ];
        let rows = |keys: T, w, mode, sep| {
            opt::MODE.set(mode);
            let mut b = Block { w, mark: "", rows: Vec::new() };
            b.keys(0, sep, keys.get());
            b.rows.iter().map(|l| l.text.clone()).collect::<Vec<_>>()
        };
        for (code, _) in (1..).map_while(say::language) {
            opt::LANGUAGE.set(tx::language(code).unwrap());
            for keys in all {
                // 搜的时候那一个，方向键的写法短一些，折行的地方不一样。
                for w in if keys.get().starts_with("Ctrl+") { &[200][..] } else { &[20, 40, 200] } {
                    let w = *w;
                    let (vim, arrows, dots) = (rows(keys, w, 1, GAP), rows(keys, w, 0, GAP), rows(keys, w, 1, " · "));
                    assert_eq!(arrows, vim.iter().map(|l| l.replace("Ctrl+J/K", "↑/↓").replace("j/k", "↑/↓").replace("h/l", "←/→")).collect::<Vec<_>>());
                    assert!((w < 200 || vim.len() == 1) && vim.join(GAP) == keys.get(), "{vim:?}");
                    assert_eq!(dots, vim.iter().map(|l| l.replace(GAP, " · ")).collect::<Vec<_>>());
                }
            }
        }
    }

    /// 名字和值里的转义序列、换行不进终端。
    #[test]
    fn a_row_shows_no_control_characters() {
        let mut b = Block { w: 40, mark: "┃ ", rows: Vec::new() };
        b.row(false, ("名\x1b]0;标题\x07字😀", theme::TEXT), 10, "值\n第二行\x1b[2J中文");
        assert_eq!(b.rows[0].text, "  名字😀    值 第二行中文");
    }

    /// 盖上去的那一段以外，字都在原来的列上；盖住半个的宽字换成空格。
    #[test]
    fn what_is_laid_over_a_row_leaves_both_sides_in_place() {
        let line = |s: &str| {
            let mut l = Line::new();
            l.push(s, theme::TEXT);
            l
        };
        for (under, x, over, want) in [
            ("中文在这里😀", 4, "ab", "中文ab这里😀"),
            ("中文在这里😀", 3, "ab", "中 ab 这里😀"),
            ("中文在这里😀", 3, "a中b", "中 a中b 里😀"),
            ("中文在这里😀", 10, "abcd", "中文在这里abcd"),
            ("中文", 6, "ab", "中文  ab"),
            ("", 2, "", "  "),
        ] {
            let mut row = line(under);
            lay(&mut row, x, &line(over));
            assert_eq!(row.text, want, "{under} {x} {over}");
        }
    }
}
