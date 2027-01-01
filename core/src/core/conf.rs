//! 配置：`config.toml`、`secrets.toml`、`prompt.md` 和几个环境变量。主程序只读。
//!
//! `config.toml` 只认三种行：`键 = 值`、`[分组]`、`#` 起的注释。分组下面的键带上分组的名字，所以 `[tui]` 下面的 `max_rows`
//! 和顶层的 `tui.max_rows` 是同一项；`key = { secret = "x" }` 和 `key.secret = "x"` 也是。值可以是一个列表（见 [`list`]）。

use crate::base::split::lean;
use std::cell::OnceCell;
use std::ffi::CString;
use std::io::{Error, ErrorKind};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use super::edit;
use super::opt::TABLE;
use super::{models, peers, preset, prompt, tier};
use super::route::{self, Image, Route};
use super::tools::{join, shell::Prog};
use crate::base::{disk, fmt, fsx, json};
use crate::base::opt::{self, Bad, Why, index, nth, split};
use crate::base::split::{apart, boot, settled};
use crate::net::http::parse_url;

/// 正在写的一处配置：怎么改，写成了没有（还没有写完的是 `None`）。
pub struct Writing {
    pub change: Box<dyn Fn(&str) -> Option<String> + Send + Sync>,
    pub done: Mutex<Option<std::io::Result<()>>>,
}
pub type Saving = Arc<Writing>;

/// 用这个库的程序，每次读配置时由它填上几样：文件在哪里（`dir` 或者 `texts`、`cache`、`data`）、`url`、`told`、`env`、`second_ms`，别的空着；
/// 另外交回来的要等配置读好再用。库自己不看环境变量，都由用它的程序读好。
pub type Host<'a> = &'a mut dyn FnMut() -> (Conf, Extra);

/// 见 [`Host`]。
#[derive(Default)]
pub struct Extra {
    /// 模型目录取不取，写法同 `models.catalog.update`；空的照配置。
    pub update: String,
    /// 代替 `models.chat` 的；[`UNSURE`] 见那里。`pinned` 是它由起这个进程的那一个说好了，见 [`Conf::pin`]。
    pub model: String,
    pub pinned: bool,
    /// 临时的密钥放在哪个环境变量里；空的是没有给。
    pub key: &'static str,
}

/// 读配置要看的几个文件。
const FILES: &str = "config.toml\0secrets.toml\0prompt.md\0";

/// 共用的几份在哪两个目录里；怎样接到自己的那一份前面（[`Conf::join`]）。交来的是函数：不用它的程序就不编进去。
pub type Shelf = (fn() -> [Option<PathBuf>; 2], fn(&Conf, &str, &mut Vec<(PathBuf, Bad)>) -> String);

#[derive(Default)]
pub struct Conf {
    /// 默认的模型（`models.chat`），写成 `供应商/模型`，或者模型分级的一档（`@flagship`）。
    pub chat: String,
    /// 默认多模态模型（`models.vision`）：对话的模型看不了图时，由它把图写成文字（见 `session::sight`）；空的是没有。
    pub sight: String,
    /// 思考强度：一个档位，或者 `off`、`on`（不发）；空的是没有写。
    pub effort: String,
    /// 起来时说好的默认模型，环境变量和命令行上写的也算：下面两样只给它用。写的是一档的，头一次看到它填了模型时才定下来，就是那
    /// 个模型，见 [`tier::turn`]；`wait` 是哪一档，0 是写的不是一档。
    pub given: OnceCell<String>,
    pub wait: u8,
    /// 临时换了地址以后，人在 `/model` 里打的模型名，一行一个：也发到那里去。只有应急模式里有，那时不会重新读配置。
    pub lent: String,
    /// 临时换的地址；放着临时的密钥的那个环境变量。空的是没有。
    pub url: String,
    pub key: &'static str,
    /// 临时换的地址用哪种接口（[`route::DRIVERS`] 里的第几种）；没有写的是 chat。
    pub api: Option<u8>,
    /// 这一次运行点名用它（环境变量里写了地址、命令行上写了模型）：会话自己选过的模型不算数。
    pub once: bool,
    /// 默认的模型照上面几项和 `[providers.*]` 找出来的。
    pub route: Rc<Route>,
    /// 系统提示（配置目录里的 `prompt.md`，去掉末尾空白；没有就是空的，不发 system 消息）。
    pub system: Rc<str>,
    /// 它和工具说明里的几个数算成的一个数，见 [`super::session`] 的 `front`。
    pub front: u64,
    /// 用户身份的三项（`profile.*`，先后见 [`prompt::PROFILE`]），人写的原样，换行、引号都已经不带转义。
    pub user: [String; 3],
    /// 用哪个 shell（`tool.shell`）；空的是自己找。
    pub shell: String,
    /// 不交给命令的环境变量，用空格隔开：名字里带着哪些词的（`tool.hidden_env`），和前面带等号的、正好叫这个名字的（里面是密钥）。
    pub hidden_env: String,
    /// 外面的程序能用哪几件命令（`tool.outside`），一件一位；没有写的见 [`super::peers::OUTSIDE`]。
    pub outside: Option<u32>,
    /// 请求里报的程序名（`request.user_agent`）；空的是 [`word::AGENT`](super::prompt::word)。
    pub user_agent: String,
    pub data: PathBuf,
    /// 新会话用的预设（`sessions.default`，或者命令行上写的），写成会话里记的那一格（见 [`preset::find`]）；空的是全部功能。
    pub preset: String,
    /// 不留在硬盘上。不是配置项，头照命令行填。
    pub ephemeral: bool,
    /// 带不带记忆，见 [`super::memory`]：里面是项目里宿主自己的文件夹叫什么（`.xxx`，改过名的用空格隔开），有它的一层算项目的根；`None` 的不带。
    pub memory: Option<&'static str>,
    /// 用户自己放技能的文件夹，见 [`super::skills`]；空的是不带技能。
    pub skills: PathBuf,
    /// 宿主自带的一个技能的原文；空的是没有。里面的 `{skills}` 换成上面的文件夹。
    pub shipped: &'static str,
    /// 关掉的几个（`features.skill-<名字> = false`），一行一个。
    pub muted: String,
    /// 应急模式：模型资料也不去取，取来的要写进硬盘；记忆、技能也不带。
    pub rescue: bool,
    pub cache: PathBuf,
    /// 几个文件（[`FILES`]）在哪个目录里；没有目录的，用 `texts` 里的：照先后，两个文件的全文之间隔一个 NUL。
    pub dir: Option<PathBuf>,
    pub texts: String,
    /// 几个程序共用的几份（见 [`super::shared`]）放在哪两个目录里：用户的、发行版的；没有给的不看。改配置总是只改自己的那几份。
    pub shared: Option<Shelf>,
    /// 共用的几份里没有收下的几处：是哪个文件的、哪里不对。
    pub odd: Vec<(PathBuf, Bad)>,
    /// 临时的密钥是给哪个模型的，空的是没有说，见 [`Conf::vouch`]。
    pub told: String,
    /// 配置里写着密钥放在哪个环境变量里，`~`、`PATH`，都从这里取。没有给的，当作一个都没有设。
    pub env: Option<fsx::Var>,
    /// 宿主要在一批调用的前后各看一眼的，见 [`Watch`]。
    pub watch: Option<Watch>,
    /// 用这个参数再起一份本程序，它就去看门（程序的 `main` 要先叫 [`crate::base::guard::attend`]）：本程序突然没了，后台命令、运行了一会儿的前台命令跟着停。没有给的不起。
    pub guard: Option<&'static core::ffi::CStr>,
    /// 帮手的程序在哪，见 [`super::session`] 的 `aide`；没有给的，命令要不到帮手。
    pub aide: Option<fn() -> PathBuf>,
    /// 宿主以前放数据的几个目录在哪：AI 的命令要整个删除它们的，和现在的两个一样拦，见 [`super::tools`] 的 `danger`。看到那样的命令才问。
    pub former: Option<fn() -> Vec<PathBuf>>,
    /// 见 [`super::session::Core`] 的同名的一格；0 是平常的 1000。
    pub second_ms: u64,
    /// 交给写盘线程的几处，照先后。都写完、都交回去了（见 [`super::session::Core::kept`]）才去掉。
    pub writing: Vec<Saving>,
    /// 没有 `config.toml`。
    pub no_file: bool,
    /// 还没有配置：没有 `config.toml`，环境变量也没有给模型。
    pub fresh: bool,
    /// `config.toml` 里写错的几处，照文件里的先后。
    pub bad: Vec<Bad>,
}

/// 宿主看一批调用改了什么。每一次调用以前交给它会话的工作目录和参数（JSON），它想看的交回现在的样子；这一批都有了结果，再连同那时的样子（`was`）交给
/// 它一次（参数是空的），它交回要告诉人的几件，一行一件，写成日志里 `said` 的那一格。会话把它们记成 [`super::log::NOTE`]，不交给模型。
pub type Watch = fn(cwd: &std::path::Path, args: &str, was: Option<&str>) -> Option<String>;

/// 收下一项（在第几行、带分组的键、值）。核心不认识的交给头，头有自己的配置项；它也不认识就交回 [`Why::Unknown`]。
pub type Other<'a> = &'a mut dyn FnMut(u32, &str, &str) -> Result<(), Why>;

/// 后面什么都没有了，或者只有注释。
#[boot]
fn blank(s: &str) -> bool {
    let s = s.trim();
    s.is_empty() || s.starts_with('#')
}

/// 从 `[` 起的一个列表，里面的几段字（都带引号）一段一段交给 `f`；交回它有多长，和里面的转义是不是都认得（不认得的那一段不交）。可以写成几行，
/// 夹着注释。写得不对的是 `None`。
#[boot]
pub fn list(s: &str, f: &mut dyn FnMut(&str)) -> Option<(usize, bool)> {
    let b = s.as_bytes();
    let (mut i, mut good) = ((b.first() == Some(&b'[')) as usize, true);
    loop {
        match *b.get(i)? {
            _ if i == 0 => return None,
            b']' => return Some((i + 1, good)),
            b',' | b' ' | b'\t' | b'\r' | b'\n' => i += 1,
            b'#' => i += b[i..].iter().position(|&c| c == b'\n')?,
            q @ (b'"' | b'\'') => {
                let (v, _, esc) = quoted(&s[i + 1..], q).filter(|x| !x.0.contains('\n'))?;
                let mut own = String::new();
                if esc && !unescaped(v, &mut own) {
                    good = false;
                } else {
                    f(if own.is_empty() { v } else { &own });
                }
                i += v.len() + 2;
            }
            _ => return None,
        }
    }
}

/// 从 `s` 开头起的一个值有多长：引号里的不看，括号要配对，别的到逗号、括号、换行、注释为止。没有收尾的是 `None`。
#[lean]
fn reach(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let (mut i, mut deep) = (0, 0);
    loop {
        match b.get(i) {
            Some(&q @ (b'"' | b'\'')) => {
                i += quoted(&s[i + 1..], q)?.0.len() + 2;
                if deep == 0 {
                    return Some(i);
                }
                continue;
            }
            Some(b'{' | b'[') => deep += 1,
            Some(b'}' | b']') if deep > 1 => deep -= 1,
            Some(b'}' | b']') if deep == 1 => return Some(i + 1),
            Some(b'}' | b']' | b',' | b'\n' | b'#') | None if deep == 0 => return Some(i),
            Some(b'\n') | None => return None,
            _ => {}
        }
        i += 1;
    }
}

/// 写在一行里的一张表（`{ 键 = 值, … }`），一格一格交给 `f`，写法同 [`each`] 交出来的：里面还是表的，键后面带着 [`TABLE_MARK`]，值是它的原文。
/// 写得不对的交回假。
#[lean]
pub fn table(s: &str, f: &mut dyn FnMut(&str, &str)) -> bool {
    let Some(mut rest) = s.trim().strip_prefix('{').and_then(#[cold] |s| s.strip_suffix('}')).map(str::trim_ascii) else { return false };
    while !rest.is_empty() {
        let Some((k, v)) = split(rest, '=') else { return false };
        let (mut key, v) = (String::new(), v.trim_ascii_start());
        add(k, false, &mut key);
        let Some(n) = reach(v).filter(#[cold] |&n| n > 0 && !key.is_empty()) else { return false };
        let (val, after) = v.split_at(n);
        let (val, mut own) = (val.trim_ascii_end(), String::new());
        match val.as_bytes()[0] {
            q @ (b'"' | b'\'') => {
                let (v, _, esc) = quoted(&val[1..], q).unwrap_or_default();
                if esc && !unescaped(v, &mut own) {
                    return false;
                }
                f(&key, if own.is_empty() { v } else { &own });
            }
            b'{' => f(&(key + TABLE_MARK), val),
            b'[' => f(&key, val),
            _ if val.contains(char::is_whitespace) => return false,
            _ => f(&key, val),
        }
        rest = after.trim_ascii_start();
        rest = match rest.strip_prefix(',') {
            Some(more) => more.trim_ascii_start(),
            None if rest.is_empty() => rest,
            None => return false,
        };
    }
    true
}

/// 值是一整张表的，键后面多带的几个字，见 [`table`]：没有哪一项叫这个名字，不要表的照平常不认识它。
pub const TABLE_MARK: &str = ".{";

/// [`walk`] 的两种读法，见 [`raw`]、[`tables`]；平常的是 0。
const RAW: u8 = 1;
const TABLES: u8 = 2;

/// 第 `at` 行的值 `v` 是一整张表的，交给 `take`；`base` 是 `key` 里它自己的键有多长。不是的、`take` 不要的，说的和写的键都同平常读不懂的一样。
#[lean]
fn spread(at: u32, v: &str, base: usize, key: &mut String, take: Other) -> Result<(), Why> {
    let n = if v.starts_with('{') { wide(v) } else { None };
    let mark = [&key[..base], TABLE_MARK].concat();
    n.and_then(#[cold] |n| take(at, &mark, &v[..n]).ok()).ok_or(Why::Quote)
}

/// `v` 开头的一张表装着不止一格、或者一格里又是表：多长。只有一格的照 `键.里面的键 = 值` 读，不归这里；后面还有别的字的也不归。
#[lean]
fn wide(v: &str) -> Option<usize> {
    let n = reach(v)?;
    let (mut cells, mut deep) = (0, false);
    (table(&v[..n], &mut #[cold] |k, _| (cells, deep) = (cells + 1, deep || k.ends_with(TABLE_MARK))) && (cells > 1 || deep) && blank(&v[n..])).then_some(n)
}

/// 引号 `q` 里的字，收尾的引号后面的，里面有没有转义。双引号里 `\` 后面的那个字不收尾；单引号里没有转义。
#[boot]
fn quoted(v: &str, q: u8) -> Option<(&str, &str, bool)> {
    let (mut esc, mut any) = (false, false);
    let n = v.bytes().position(|b| {
        let end = b == q && !esc;
        esc = b == b'\\' && q == b'"' && !esc;
        any |= esc;
        end
    })?;
    Some((&v[..n], &v[n + 1..], any))
}

/// `v` 解了转义放进 `out`。里面有不认的（TOML 的 `\U0001F600`、写错的 `\q`）是 `false`：[`json::unescape`] 会丢掉反斜杠，剩下的当成平常的字。
/// `\ud800`–`\udfff` 是 JSON 才有的半个字，也不认。
#[lean]
fn unescaped(v: &str, out: &mut String) -> bool {
    let mut rest = v;
    while let Some((_, after)) = split(rest, '\\') {
        match after.as_bytes() {
            [b'"' | b'\\' | b'b' | b'f' | b'n' | b'r' | b't', ..] => {}
            [b'u', hex @ ..] if hex.len() >= 4 && hex[..4].iter().all(u8::is_ascii_hexdigit) && (hex[0] | 32, hex[1] > b'7') != (b'd', true) => {}
            _ => return false,
        }
        rest = &after[1..];
    }
    json::unescape(v, out);
    true
}

/// 键名或者分组名 `part` 接在 `key` 后面，一截一截地去掉引号和点两边的空格：改文件的那一边（`edit`）用 [`route::seg`] 认，这里认得少，
/// 改了就不生效。里面有点、引号、空格的那一截照原样；`raw` 的全照原样，见 [`raw`]。
#[inline(never)]
#[boot]
fn add(part: &str, raw: bool, key: &mut String) {
    let mut part = part.trim();
    while !raw && !part.is_empty() {
        let (name, rest) = route::seg(part);
        // 连上后面的点。
        let whole = &part[..part.len() - rest.len()];
        let odd = name.bytes().any(|b| matches!(b, b'.' | b'"' | b'\'' | b' '));
        key.push_str(if odd { whole } else { name });
        if !odd && whole.ends_with('.') {
            key.push('.');
        }
        part = rest;
    }
    key.push_str(part);
}

/// 读第 `at` 行，它从 `all` 的开头起；读完 `all` 从后面没读的起。`group` 是现在在哪个分组里；认出来的键名（带分组）放进 `key`，报错要用。
/// `how` 是 [`RAW`] 的，值照原文交，见 [`raw`]；是 [`TABLES`] 的，见 [`tables`]。不内联：内联以后每一种错各抄一遍「记下这一处」，最小构建多约 400 字节。
#[inline(never)]
#[boot]
fn line<'a>(at: u32, all: &mut &'a str, group: &mut &'a str, key: &mut String, how: u8, take: Other) -> Result<(), Why> {
    let raw = how == RAW;
    let (text, after) = split(all, '\n').unwrap_or((all, ""));
    let here = core::mem::replace(all, after);
    let text = text.trim();
    if blank(text) {
        return Ok(());
    }
    if let Some(name) = text.strip_prefix('[') {
        // `]` 写漏了也算换了分组：下面的几项不能算到上一个分组头上。
        let (name, rest) = split(name, ']').unwrap_or((name, "]"));
        *group = name.trim();
        return if blank(rest) { Ok(()) } else { Err(Why::Line) };
    }
    let (k, v) = split(text, '=').filter(|x| !x.0.is_empty()).ok_or(Why::Line)?;
    if !group.is_empty() {
        add(group, raw, key);
        key.push('.');
    }
    add(k, raw, key);
    // `close` 是值后面还要有的，`rest` 是值后面有的；`esc` 是值里有转义，`good` 是列表里的都认得。
    let (mut v, mut close, mut rest, mut esc, mut good) = (v.trim(), "", "", false, true);
    let (whole, base) = (v, key.len());
    if let Some((k, inner)) = v.strip_prefix('{').and_then(|v| split(v, '=')) {
        key.push('.');
        add(k, raw, key);
        (v, close) = (inner.trim(), "}");
    }
    // 列表可以有几行：从 `v` 的开头起往下看，不停在这一行的末尾。
    let from = &here[v.as_ptr() as usize - here.as_ptr() as usize..];
    if let q @ (b'"' | b'\'') = v.as_bytes().first().copied().unwrap_or(0) {
        (v, rest, esc) = quoted(&v[1..], q).ok_or(Why::Quote)?;
    } else if let Some((n, known)) = list(from, &mut |_| {}) {
        good = known;
        (v, rest) = from.split_at(n);
        (rest, *all) = split(rest, '\n').unwrap_or((rest, ""));
    } else if let Some((before, _)) = split(v, '#') {
        v = before.trim();
    }
    if !rest.trim().strip_prefix(close).is_some_and(blank) {
        return if how == TABLES { spread(at, whole, base, key, take) } else { Err(Why::Quote) };
    }
    // 不在闭包里叫 `take`：那样每个调用的地方各多一份没人用的 `call_once`，一共约 300 字节，都在平常走的一段里。
    let mut own = String::new();
    if !raw && !(good && (!esc || unescaped(v, &mut own))) {
        return Err(Why::Escape);
    }
    let got = take(at, key, if own.is_empty() { v } else { &own });
    // 不认识，又只有几个等号：多半是单独成行的一段密钥，等号是它末尾的。键名不留。
    if let Err(Why::Unknown) = got
        && v.bytes().all(|b| b == b'=')
    {
        key.clear();
        return Err(Why::Line);
    }
    got
}

/// 读一份原文，每一项交给 `take`，双引号里的转义已经解了；列表交原文，用 [`list`] 读。没有收下的记进 `bad`，别的照用；同一项写了几遍，后面的
/// 算数。
#[boot]
pub fn each(text: &str, bad: &mut Vec<Bad>, take: Other) {
    walk(text, bad, 0, take);
}

/// 同 [`each`]，另外一行里写着几格、一格里又是表的整张交出去，键后面带着 [`TABLE_MARK`]，用 [`table`] 读。不要它的一定要说不认识：悄悄收下，写了的就
/// 当作没有写。
#[boot]
pub fn tables(text: &str, bad: &mut Vec<Bad>, take: Other) {
    walk(text, bad, TABLES, take);
}

/// 同 [`each`]，交出来的键名、值是 `text` 里写着的样子，引号和转义没有解：改文件的照它在哪改。
#[cold]
pub fn raw(text: &str, bad: &mut Vec<Bad>, take: Other) {
    walk(text, bad, RAW, take);
}

/// 记下来的键名里不能有密钥。列表、花括号写坏了，里面的一段（`"X-Token: …=",`）会被当成下面的一行，等号前面的、`[` 后面的就成了键名。不像
/// 键名的不留，说这一行格式不对；密钥、请求头写成了别的花括号的，只说到这一项。`presets` 里没有密钥，名字少一个引号的要说是哪一张。
#[cold]
#[inline(never)]
fn hush(key: &mut String, why: &mut Why) {
    let (mut rest, mut n, mut mine) = (&**key, 0, false);
    while !rest.is_empty() {
        let (name, after) = route::seg(rest);
        let odd = name.bytes().any(|b| matches!(b, b' ' | b'\t' | b'"' | b'\'' | b',' | b':' | b'#' | b'[' | b']' | b'{' | b'}'));
        // 带着引号的，切下来的名字和原来的开头不一样。
        let quoted = route::unpad(rest).as_bytes().first() != name.as_bytes().first();
        match n {
            0 if name == "presets" => return,
            0 => mine = name == "providers",
            2 if mine && !after.is_empty() && matches!(name, "key" | "headers") && !matches!(after, "secret" | "env") => {
                if let Why::Unknown = why {
                    *why = Why::Say(if name == "key" { route::SAY_KEY } else { route::SAY_LIST });
                }
                let whole = key.len() - after.len() - 1;
                return key.truncate(whole);
            }
            _ => {}
        }
        // 用得着引号的只有第二截、第四截，后面还有别的：几家的编号、模型名这些。
        if if quoted { n % 2 == 0 || after.is_empty() } else { odd } {
            key.clear();
            return *why = Why::Line;
        }
        (rest, n) = (after, n + 1);
    }
}

#[boot]
fn walk(text: &str, bad: &mut Vec<Bad>, how: u8, take: Other) {
    // Windows 上的编辑器会在开头加一个 BOM。
    let mut rest = text.strip_prefix('\u{feff}').unwrap_or(text);
    let (mut group, mut at) = ("", 1);
    while !rest.is_empty() {
        let (mut key, from) = (String::new(), rest);
        if let Err(mut why) = line(at, &mut rest, &mut group, &mut key, how, take) {
            hush(&mut key, &mut why);
            bad.push(Bad { line: at, key, why });
        }
        at += from[..from.len() - rest.len()].bytes().filter(|&b| b == b'\n').count() as u32;
    }
}

/// `models/` 后面的斜杠换成冒号。
#[cold]
#[inline(never)]
fn flat(name: &mut String) {
    while let Some(i) = name.rfind('/').filter(|&i| i > "models".len()) {
        name.replace_range(i..=i, ":");
    }
}

pub const DEFAULT: &str = "sessions.default";

/// `sessions.default`。
#[cold]
fn default(name: &str, text: &str, out: &mut String) -> Result<(), Why> {
    *out = if matches!(name, "" | preset::FULL) { String::new() } else { preset::find(name, text).ok_or(Why::Say(route::SAY_PRESET))? };
    Ok(())
}

/// 默认的一张不存在、那一行读不懂：新会话用无功能，不能反而给了全部。
#[lean]
fn deny(c: &mut Conf) {
    if c.no_default() {
        c.preset = preset::find(preset::BARE, "").unwrap_or_default();
    }
}

/// 用户身份的一项。
#[lean]
fn user(key: &str, v: &str, out: &mut [String; 3]) -> Result<(), Why> {
    out[index(prompt::PROFILE, b'\n', key).ok_or(Why::Unknown)?] = v.into();
    Ok(())
}

/// 只读用户身份的三项。
#[cold]
#[allow(dead_code)] // 只有配置程序用
pub fn who(text: &str) -> [String; 3] {
    let mut out = Default::default();
    each(text, &mut Vec::new(), &mut |_, k, v| match route::seg(k) {
        ("profile", k) => user(k, v, &mut out),
        _ => Ok(()),
    });
    out
}

#[boot]
pub(super) fn parse(text: &str, c: &mut Conf, other: Other) {
    let mut bad = core::mem::take(&mut c.bad);
    // 用哪一家读完才知道：这一遍只看几家写得对不对。
    let mut all = Route::default();
    tables(text, &mut bad, &mut |at, key, v| {
        let slot = match key {
            "effort" => &mut c.effort,
            "models.chat" => &mut c.chat,
            "models.vision" => &mut c.sight,
            "url" => return Err(Why::Say(route::SAY_URL)),
            "key" | "key.secret" | "key.env" => return Err(Why::Say(route::SAY_KEY_MOVED)),
            "model" => return Err(Why::Say(route::SAY_MODEL)),
            "tool.shell" if v.is_empty() || Prog::named(v, c.env).is_some() => &mut c.shell,
            "tool.shell" => return Err(Why::Program),
            // 不是一个个词的（比如写成了 `["A"]`）要说：悄悄收下的话，该藏的就没有藏。
            "tool.hidden_env" if v.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b' ')) => &mut c.hidden_env,
            "tool.hidden_env" => return Err(Why::Words),
            "tool.outside" => return peers::outside(v, &mut c.outside),
            // 它写进请求头；花括号在那里是占位。
            "request.user_agent" if v.bytes().all(|b| matches!(b, b' '..=b'z' | b'|' | b'~')) => &mut c.user_agent,
            "request.user_agent" => return Err(Why::Ascii),
            DEFAULT => return default(v, text, &mut c.preset),
            // 取目录的那个进程自己读，这里只看写得对不对。
            models::URL if parse_url(v).is_err() => return Err(Why::Say(route::SAY_CATALOG)),
            models::URL | models::URL_ENV => return Ok(()),
            k => {
                match route::seg(k) {
                    ("providers", k) => return all.set(true, k, v),
                    ("profile", k) => return user(k, v, &mut c.user),
                    // 别的几样归头。
                    ("features", k) if let Some(name) = route::seg(k).0.strip_prefix("skill-") => {
                        return match v {
                            "false" => Ok(fmt::put(&mut c.muted, &[name, "\n"])),
                            "true" => Ok(()),
                            _ => Err(Why::Value(opt::Kind::Flag)),
                        };
                    }
                    // 用到了才读，见 [`preset::find`]；一行里写着几格的它不认，那一张就没有了。
                    ("presets", k) => return if k.ends_with('{') || preset::torn(k) { Err(Why::Quote) } else { Ok(()) },
                    _ => {}
                }
                return match opt::set(&TABLE, k, v) {
                    // 三档也是用到了才读。先问头：它的几项平常就写着，三档少有人写。
                    Err(Why::Unknown) => match other(at, k, v) {
                        Err(Why::Unknown) if tier::takes(k) => Ok(()),
                        got => got,
                    },
                    got => got.map(drop),
                };
            }
        };
        *slot = v.into();
        Ok(())
    });
    c.bad = bad;
    if !c.bad.is_empty() {
        deny(c);
    }
    c.hidden_env.push_str(&all.hidden);
}

/// [`Conf::given`] 是它的，说不清临时的密钥是给哪一家的。没有写地址的模型名里总有斜杠，不会和它一样。
pub const UNSURE: &str = apart!("boot", "?");

/// 从默认值起，读几个配置文件。没有写的项是默认值，不是上一次读到的。`given` 是上一次读到的 [`Conf::given`]，头一次是空的：默认的可能换成了别家，
/// 临时的地址、密钥还是只给起来时的那一个；起来时一个都没有的，就给现在这一个。主程序和配置程序都从这里读，给谁由 [`Route::open`]
/// 一处认，起的进程由 [`Conf::pin`] 告诉。`writing` 是上一次的 [`Conf::writing`]，拿过来接着用：还没有写完的几处也算，见 [`Conf::text`]。
#[boot]
#[inline(never)]
pub fn read(host: Host, given: String, writing: Option<&mut Vec<Saving>>, other: Other) -> Conf {
    let (mut c, Extra { mut update, model, pinned, key }) = host();
    if let Some(was) = writing {
        core::mem::swap(&mut c.writing, was);
    }
    opt::reset(&TABLE);
    let text = c.need("config.toml");
    c.no_file = text.is_none() && c.dir.is_some();
    let mut text = text.unwrap_or_default();
    // 找供应商用的那一份，共用的在前面。起来时读一遍就够，不在下面再读。
    let whole = match c.shared {
        Some((_, join)) if c.common() => Some(c.learn(join, &text, other)),
        _ => None,
    };
    parse(&text, &mut c, other);
    // 没有设的是空的，不是一种开关，不会收下。
    update.make_ascii_lowercase();
    let _ = opt::set(&TABLE, "models.catalog.update", update.trim());
    // 起它的那一个说不清密钥是给谁的，已经说过了：这里当作没有给，各家用自己的。
    let lost = model == UNSURE;
    // 模型是共用的配置选的，人没有另外给：起它的那一个写死的（`pinned`）是会话正用着的，不算人给的。
    let picked = c.no_file && !c.chat.is_empty() && (model.is_empty() || lost || pinned);
    if !model.is_empty() && !lost {
        c.chat = model;
    }
    c.system = c.need("prompt.md").unwrap_or_default().trim_end().into();
    // 另外给了模型的，不用配置也能说话。
    c.fresh = c.no_file && c.chat.is_empty();
    let first = given.is_empty() && !pinned;
    c.agree(if given.is_empty() { c.chat.clone() } else { given });
    c.once = !c.url.is_empty();
    // 配置里的几家都不用，替它看图的也是。
    if c.once {
        c.sight.clear();
    }
    if !lost && !key.is_empty() {
        c.key = key;
        if first {
            c.vouch("");
        }
    }
    if let Some(whole) = whole {
        // 临时的密钥给了哪一家，读完才知道：那一家的共用的地址不能收，要重新合。
        text = if c.key.is_empty() { whole } else { c.whole() };
    }
    c.route = Route::open(&c, &text, &c.chat, "").into();
    // 选是选了，却还说不了话（多半是没有人填过密钥）：同没有配置过。
    if picked {
        c.fresh = !c.route.unready().is_empty() || c.route.keyless(&c);
    }
    if c.route.tier > 0 {
        c.spell();
    }
    c
}

impl Conf {
    /// 照样再来一份：命令行上另外给了几样的那个会话自己用，见 [`super::session::Core::choose`]。写错的几处只在原来的那一份里说。
    #[cold]
    pub(crate) fn again_for_one(&self) -> Conf {
        Conf {
            chat: self.chat.clone(), sight: self.sight.clone(), effort: self.effort.clone(), given: self.given.clone(), wait: self.wait,
            lent: self.lent.clone(), url: self.url.clone(), key: self.key, api: self.api, once: self.once, route: self.route.clone(),
            system: self.system.clone(), front: self.front, user: self.user.clone(), shell: self.shell.clone(), hidden_env: self.hidden_env.clone(),
            outside: self.outside, user_agent: self.user_agent.clone(), data: self.data.clone(), preset: self.preset.clone(),
            ephemeral: self.ephemeral, memory: self.memory, skills: self.skills.clone(), shipped: self.shipped, muted: self.muted.clone(),
            rescue: self.rescue, cache: self.cache.clone(), dir: self.dir.clone(), texts: self.texts.clone(), shared: self.shared, odd: Vec::new(),
            told: self.told.clone(), env: self.env, watch: self.watch, guard: self.guard, aide: self.aide, former: self.former, second_ms: self.second_ms,
            writing: self.writing.clone(), no_file: self.no_file, fresh: self.fresh, bad: Vec::new(),
        }
    }

    /// 环境变量 `name`；没有的、不是 UTF-8 的是空的。
    #[boot]
    pub fn var(&self, name: &str) -> String {
        crate::base::fmt::utf8(self.env.and_then(|env| env(name)))
    }

    /// `sessions.default` 写错了，新会话用的是无功能（见 [`deny`]）。
    #[cold]
    pub fn no_default(&self) -> bool {
        self.bad.iter().any(|b| b.key == DEFAULT)
    }

    /// 配置目录里的一个文件。
    #[boot]
    pub fn file(&self, name: &str) -> Option<String> {
        self.text(name).ok()
    }

    /// 找供应商、选模型看的配置：共用的几份里收得下的在前，自己的 `config.toml` 在后，盖过前面的。密钥也在里面，见 [`super::common`]。
    ///
    /// 每次都重新合，不把合好的留着：自己那份刚写了一家的地址的，共用的密钥从这时起就不能发过去。改配置不用它，用 [`Conf::file`]。
    #[inline(never)]
    #[boot]
    pub fn whole(&self) -> String {
        self.over(self.file("config.toml").unwrap_or_default())
    }

    /// 同上，自己的那一份换成 `own`：改完以后会是什么样子。
    #[inline(never)]
    #[boot]
    pub fn over(&self, own: String) -> String {
        match self.shared {
            Some((_, join)) if self.common() => join(self, &own, &mut Vec::new()),
            _ => own,
        }
    }

    /// 读配置要看的几个文件现在的样子，混成一个数：和上次的不一样，就是有人改过、换过。
    #[boot]
    pub fn stamp(&self) -> u64 {
        let mut sum = 0u64;
        let mut add = |path: Option<PathBuf>| {
            let one = path.and_then(|p| fsx::stat(&p).ok()).map_or(0, |s| s.mix());
            sum = (sum ^ one).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29);
        };
        for i in 0..3 {
            add(self.dir.as_ref().map(|d| d.join(nth(FILES, '\0', i))));
            add(self.shelf(i));
        }
        sum
    }

    /// 同上。`config.toml` 里正在写的几处当成已经写好：人按下去就是改了，不等硬盘，也不能因为正好又读了一遍就退回旧的。
    #[boot]
    fn text(&self, name: &str) -> std::io::Result<String> {
        let Some(dir) = &self.dir else {
            return Ok(nth(&self.texts, '\0', index(FILES, b'\0', name).unwrap_or(3)).into());
        };
        let path = dir.join(name);
        if name == "config.toml" && !self.writing.is_empty() { self.ahead(&path) } else { std::fs::read_to_string(path) }
    }

    #[lean]
    fn ahead(&self, path: &std::path::Path) -> std::io::Result<String> {
        // 先看从哪一处起没有写好，再读：读的时候正好写好了的，再改一遍还是一样。写不成的也算，它前面写好了的不算：别的程序可能又改过那一项。
        let late = self.writing.iter().position(#[cold] |w| !matches!(*w.done.lock().unwrap_or_else(PoisonError::into_inner), Some(Ok(()))));
        let mut text = match std::fs::read_to_string(path) {
            Err(e) if e.kind() == ErrorKind::NotFound && late.is_some() => String::new(),
            got => got?,
        };
        for w in &self.writing[late.unwrap_or(self.writing.len())..] {
            text = (w.change)(&text).unwrap_or(text);
        }
        Ok(text)
    }

    /// 文件里写的默认的预设，同 [`Conf::preset`]。不存在的是无功能，见 [`deny`]。
    #[lean]
    pub fn usual(&self) -> String {
        let (text, mut raw) = (self.file("config.toml").unwrap_or_default(), String::new());
        match default(&edit::get(&text, DEFAULT).unwrap_or_default(), &text, &mut raw) {
            Ok(()) => raw,
            Err(_) => preset::find(preset::BARE, "").unwrap_or_default(),
        }
    }

    /// 同 [`Conf::file`]，读不出来的是空的，记进 [`Conf::bad`]；没有这个文件的是 `None`。
    #[boot]
    fn need(&mut self, name: &str) -> Option<String> {
        match self.text(name) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => {
                self.bad.push(Bad { line: 0, key: name.into(), why: Why::File(e.raw_os_error().unwrap_or(0)) });
                Some(String::new())
            }
        }
    }

    /// 放模型资料的目录里的一个文件：一家一份，名字是编号加上 `.tsv`。人手写的编号里可以有斜杠，换掉，不然会写到、删到这个目录外面。
    #[boot]
    pub fn models(&self, id: &str, ext: &str) -> PathBuf {
        let mut name = join(&["models/", id, ext]);
        if id.as_bytes().contains(&b'/') {
            flat(&mut name);
        }
        self.cache.join(name)
    }

    /// 给测试：改默认的那一个。
    #[cfg(test)]
    pub(crate) fn route_mut(&mut self) -> &mut Route {
        Rc::make_mut(&mut self.route)
    }

    /// 给测试：配置、缓存都在 `dir` 里。
    #[cfg(any(test, feature = "testing"))]
    pub fn at(dir: &std::path::Path) -> Conf {
        read(&mut || Conf::place(dir), String::new(), None, &mut |_, _, _| Err(Why::Unknown))
    }

    /// 给测试：几个文件、缓存都在 `dir` 里。
    #[cfg(any(test, feature = "testing"))]
    pub fn place(dir: &std::path::Path) -> (Conf, Extra) {
        (Conf { dir: Some(dir.into()), cache: dir.join("cache"), env: crate::testkit::ENV, ..Conf::default() }, Extra::default())
    }

    /// 照现在的配置、模型资料找 `model`（见 [`Route::open`]）。起来时走的代码又走了一遍，接着放掉。
    ///
    /// `effort` 是人选的那一档，空的是没有选过，照配置。`=` 后面的不是人选的：会话原来就用着它，默认的后来改了也接着用；没有字的，原来没有指定。
    /// `=` 前面还有字的，人选的是前面那一档，这个模型没有它，才用后面的。
    #[lean]
    pub fn open(&self, model: &str, effort: &str) -> Rc<Route> {
        let r = Route::open(self, &self.whole(), model, effort);
        settled();
        r.into()
    }

    /// 对话的模型看不了图时，有没有别的模型替它看：默认多模态模型发不了请求的（少了密钥），和没有配一样。
    #[cold]
    pub(crate) fn helper(&self) -> bool {
        !self.sight.is_empty() && self.open(&self.sight, "").unready().is_empty()
    }

    /// `was` 照现在的配置、强度 `effort` 再找一遍；还是那个模型的，对方报过的窗口、最大输出照旧算数。
    #[cold]
    pub fn again(&self, was: &Route, effort: &str) -> Rc<Route> {
        self.find(was.reference(), was, effort)
    }

    /// `was` 是模型分级的一档找出来的：从此就是它填着的那个模型，那一档以后换了填的也不变。强度用 `effort`。
    #[cold]
    pub fn settle(&self, was: &Route, effort: &str) -> Rc<Route> {
        self.find(&was.model, was, effort)
    }

    #[cold]
    fn find(&self, model: &str, was: &Route, effort: &str) -> Rc<Route> {
        let r = self.open(model, effort);
        if r.model == was.model {
            r.limit.set(was.limit.get());
            r.most.set(was.most.get());
            // 试过不收图的也是；写进文件的那一份可能还没有落盘。
            if r.image.get() == Image::Unsure && was.image.get() == Image::Refused && r.url == was.url {
                r.image.set(Image::Refused);
            }
        }
        r
    }

    /// 默认的是一档：中文的写法换成英文的，和会话选着的一样写，好比较。
    #[cold]
    fn spell(&mut self) {
        self.chat = self.route.reference().into();
    }

    /// 说好的是 `name`，见 [`Conf::given`]。
    #[boot]
    pub(crate) fn agree(&mut self, name: String) {
        // 临时换了地址的，说好的名字原样发，不当成一档。
        self.wait = if name.starts_with('@') && (self.url.is_empty() || name != self.told) { tier::of(&name) } else { 0 };
        self.given = if self.wait > 0 { OnceCell::new() } else { name.into() };
    }

    /// 见同名的那一格；还没有定下来的是空的。
    #[boot]
    pub fn given(&self) -> &str {
        self.given.get().map_or("", |s| s)
    }

    /// 说好了用哪个模型以后：临时的密钥（[`Host::key`]）只给 [`Host::told`] 说的那一家，没有说的是默认的 `was`。说好的是另一家的模型时，看不出人要把
    /// 密钥给谁：可能是长期设着给默认那一家的，也可能是专门给这一次的；AI 的命令里说的又可能是外面那个会话的模型。那就谁也不给，发请求以前说出来，
    /// 见 [`Route::lack`]。写了地址的只发到那个地址，不用看。
    #[boot]
    pub(crate) fn vouch(&mut self, was: &str) {
        if self.key.is_empty() || !self.url.is_empty() {
            return;
        }
        let told = if self.told.is_empty() { was } else { &self.told };
        // 起来时多半在头两样上就停了：后面的读一次文件，还要载入少用的代码。
        if !(told.is_empty() || told == self.chat || self.chat.is_empty() || tier::same(told, &self.chat, &self.whole())) {
            self.agree(UNSURE.into());
        }
    }

    /// 说好的那一个怎么写，好告诉别人：还没有定下来的是那一档。
    #[lean]
    pub fn agreed(&self) -> String {
        if self.wait > 0 && self.given().is_empty() { tier::name(self.wait, tier::OWN) } else { self.given() }.into()
    }

    /// 起自己的程序（`--models`、配置程序）读同一份配置时，环境里多带的一条：默认的可能已经换成了别家，告诉它临时的密钥是给哪个模型的。
    #[lean]
    pub fn pin(&self) -> CString {
        CString::new(join(&[prompt::word(prompt::word::PIN), &self.agreed()])).unwrap_or_default()
    }

    /// 默认的模型重新找一遍。
    #[lean]
    pub(crate) fn reroute(&mut self) {
        self.route = if self.route.reference() == self.chat { self.again(&self.route, "") } else { self.open(&self.chat, "") };
        if self.route.tier > 0 {
            self.spell();
        }
    }

    /// 应急模式：默认的模型换成 `model`，发到 `url` 去；空的是没有给。给了地址的，配置里的几家和它们的密钥都不管；密钥另外给了的（放在
    /// 环境变量 `key` 里），换上。
    #[lean]
    pub fn aim(&mut self, url: &str, model: &str, key: &'static str) {
        // 只问一句的先照命令行换过了模型：那时就说不清的，默认的那一家已经看不出来了，还是说不清。
        let was = String::from(if self.given() == UNSURE { UNSURE } else { &self.chat });
        if !url.is_empty() || !model.is_empty() {
            self.chat = model.into();
        }
        if !url.is_empty() {
            (self.url, self.key) = (url.into(), "");
            self.sight.clear();
        }
        (self.rescue, self.memory, self.skills) = (true, None, PathBuf::new());
        self.agree(self.chat.clone());
        if key.is_empty() {
            self.vouch(&was);
        } else {
            self.key = key;
        }
        self.reroute();
    }

    /// `config.toml` 里的一项改成 `val`（已经写成 TOML 的样子，空的是删掉），别的照原样。盘忙的时候读和改名都要等，所以交给写盘线程；
    /// 写完了、写不成为什么，看交回的那一格。
    #[cold]
    pub fn save(&mut self, key: String, val: String) -> Saving {
        self.change(Box::new(#[cold] move |was| Some(edit::set(was, &key, &val))))
    }

    /// 同 [`Conf::save`]，`change` 交回改完的全文；没有变的、交回 `None` 的不写。
    #[lean]
    pub fn change(&mut self, change: Box<dyn Fn(&str) -> Option<String> + Send + Sync>) -> Saving {
        let (dir, saving) = (self.dir.clone(), Arc::new(Writing { change, done: Mutex::default() }));
        self.writing.push(saving.clone());
        let mine = saving.clone();
        disk::task(Box::new(#[cold] move || {
            // 2 是「没有这个文件」：家目录不知道在哪，没有配置目录。
            let wrote = dir.ok_or_else(|| Error::from_raw_os_error(2)).and_then(|dir| {
                fsx::rewrite(&dir.join("config.toml"), &mut #[cold] |was| (mine.change)(was).filter(|new| new != was))
            });
            *mine.done.lock().unwrap_or_else(PoisonError::into_inner) = Some(wrote);
        }));
        saving
    }
}

/// 写的不是 `config.toml` 的（会话的名字）：`change` 交回改以前的 `was`，写不成的好换回去。
#[cold]
pub fn elsewhere(was: String) -> Saving {
    Arc::new(Writing { change: Box::new(#[cold] move |_| Some(was.clone())), done: Mutex::default() })
}

#[cfg(test)]
mod tests {
    use super::super::opt::{CONTEXT, VISION};
    use super::*;
    use crate::base::opt::Kind;
    use fsx::test_dir;

    /// 一行里写着几格、一格里又是表的，整个交出去，再一格一格读；不要它的那几项，说的和从前一样，不把它当成值收下。
    #[test]
    fn a_table_of_several_cells_is_handed_over_whole() {
        fn all(lead: &str, v: &str, out: &mut Vec<String>) -> bool {
            let mut good = true;
            good &= table(v, &mut |k, v| match k.strip_suffix(TABLE_MARK) {
                Some(k) => good &= all(&format!("{lead}{k}."), v, out),
                None => out.push(format!("{lead}{k}={v}")),
            });
            good
        }
        let mut got = Vec::new();
        let text = "[a]\nenv = { A = \"x, }😀\", \"B.b\" = { secret = 'y' }, C = [\"1\", \"}\"], D = 7 } # 注释\none = { env = \"X\" }\ndeep = { B = { env = \"X\" } }\n";
        let mut bad = Vec::new();
        tables(text, &mut bad, &mut |at, k, v| {
            got.push(format!("{at} {k}"));
            match k.strip_suffix(TABLE_MARK) {
                Some(_) => assert!(all("", v, &mut got), "{v}"),
                None => got.push(v.into()),
            }
            Ok(())
        });
        assert_eq!(got, ["2 a.env.{", "A=x, }😀", "\"B.b\".secret=y", "C=[\"1\", \"}\"]", "D=7", "3 a.one.env", "X", "4 a.deep.{", "B.env=X"]);
        assert!(bad.is_empty(), "{bad:?}");
        for v in ["{ A = 1, }", "{A=1,B=2}", "{}"] {
            assert!(table(v, &mut |_, _| {}), "{v}");
        }
        for v in ["", "{", "{ A }", "{ A = }", "{ = 1 }", "{ A = 1 B = 2 }", "{ A = \"x }", "{ A = [1 }", "{ A = \"\\q\" }"] {
            assert!(!table(v, &mut |_, _| {}), "{v}");
        }
        for text in ["[providers.x]\nkey = { env = \"A\", secret = \"B\" }", "effort = { a = 1, b = 2 }", "[providers.x]\nkey = { env = { a = 1 } }"] {
            let (c, _) = conf(text);
            assert_eq!(c.bad.iter().map(|b| &b.why).collect::<Vec<_>>(), [&Why::Quote], "{text}");
            assert!(!c.bad[0].key.contains('{'), "{}", c.bad[0].key);
        }
    }

    /// 没有目录的，几个文件的字由交来的那一样给；别的程序的环境变量一个都不看，配置里写着密钥放在哪个里的也取不到。
    #[test]
    fn a_program_may_bring_its_own_texts_and_nothing_else_is_looked_at() {
        let own = concat!(
            "models.chat = \"p/甲😀\"\nproviders.p.base_url = \"http://192.0.2.1/v1\"\nproviders.p.key.secret = \"p\"\n[providers.q]\nbase_url = \"http://192.0.2.2/v1\"\nkey.env = \"PATH\"\0",
            "p = \"密\\\\钥\"\nq = \"不是它\"\0"
        );
        let bring = |env| Conf { texts: own.into(), cache: "/没有这个目录".into(), env, ..Conf::default() };
        let c = read(&mut || (bring(None), Extra::default()), String::new(), None, &mut |_, _, _| Err(Why::Unknown));
        assert_eq!((c.chat.as_str(), &*c.system, c.no_file, c.fresh, &c.bad), ("p/甲😀", "", false, false, &vec![]));
        // 密钥只许 ASCII：这一家的不合写法，发不了。
        assert!(c.route.lack().contains("no valid key"), "{}", c.route.lack());
        assert!(c.open("q/m", "").lack().contains("no valid key") && c.stamp() == c.stamp());
        let c = read(&mut || (bring(crate::testkit::ENV), Extra::default()), String::new(), None, &mut |_, _, _| Err(Why::Unknown));
        assert_eq!(c.open("q/m", "").lack(), "");
        // 另外说好的几样。
        let mut host = || (Conf { url: "http://192.0.2.3/v1".into(), ..bring(crate::testkit::ENV) }, Extra { model: "乙".into(), key: "PATH", ..Extra::default() });
        let c = read(&mut host, String::new(), None, &mut |_, _, _| Err(Why::Unknown));
        assert_eq!((c.chat.as_str(), c.route.url.as_str(), c.route.lack().as_str(), c.once), ("乙", "http://192.0.2.3/v1", "", true));
    }

    /// 键名加不加引号是一样的；名字里有点的，引号留给分截的那一步认。
    #[test]
    fn a_quoted_key_is_the_same_key() {
        let (c, others) = conf("\"effort\" = \"high\"\n[a]\n\"b.c\" = 1\n\"b\".\"c\" = 2\n\"半边 = 3\n\"混着' = 4\n\" = 5\n\"甲:😀\" = { 'd' = '6' }\n b . \"c.d\" . 'e' = 7\n\"b c\".d = 8\nb..\"c\" = 9\nb. = 10\n\"b\"c = 11\n'b'' = 12\n");
        assert_eq!((c.effort.as_str(), c.bad), ("high", vec![]));
        assert_eq!(others, ["a.\"b.c\"=1", "a.b.c=2", "a.\"半边=3", "a.\"混着'=4", "a.\"=5", "a.甲:😀.d=6", "a.b. \"c.d\" .e=7", "a.\"b c\".d=8", "a.b..c=9", "a.b.=10", "a.\"b\"c=11", "a.'b''=12"]);
        // 引号写在哪一截上、点两边有没有空格，都读得到；在配置程序里换掉它，读到的就是新的。
        for text in ["[models]\n'chat' = \"m😀\"", "[\"models\"]\nchat = \"m😀\"", "[ 'models' ]\n\"chat\" = \"m😀\"", "models.\"chat\" = \"m😀\"", "\"models\" . chat = \"m😀\"", "\"models\" = { 'chat' = \"m😀\" }"] {
            assert_eq!((conf(text).0.chat.as_str(), conf(&edit::set(text, "models.chat", "\"新的\"")).0.chat.as_str()), ("m😀", "新的"), "{text}");
        }
    }

    /// 读一段原文：读到的配置，和核心不认识、交了出去的几项。头只认 `a.` 开头的。
    fn conf(text: &str) -> (Conf, Vec<String>) {
        opt::reset(&TABLE);
        let (mut c, mut others) = (Conf::default(), Vec::new());
        parse(text, &mut c, &mut |_, k, v| {
            others.push([k, v].join("="));
            if k.starts_with("a.") { Ok(()) } else { Err(Why::Unknown) }
        });
        (c, others)
    }

    fn bad(text: &str) -> Vec<(u32, String, Why)> {
        conf(text).0.bad.into_iter().map(|b| (b.line, b.key, b.why)).collect()
    }

    #[test]
    fn what_could_be_written_before_groups_still_reads_the_same() {
        let (c, _) = conf("# 注释\nmodels.chat = \"中转/模型😀\"  # 尾注\n\n  vision = true\neffort=high # 不带引号\ncontext = 128000 # 窗口");
        assert_eq!((c.chat.as_str(), c.effort.as_str()), ("中转/模型😀", "high"));
        assert_eq!((VISION.get(), CONTEXT.get(), c.bad), (1, 128000, vec![]));
        // 数和开关带引号的写法：`docs/配置.md` 的例子就是这样写的。
        let (c, _) = conf("vision = \"true\"\ncontext = \"128000\"\neffort =\nmodels.chat = \"带 # 的 = 值\"");
        assert_eq!((VISION.get(), CONTEXT.get(), c.effort.as_str(), c.chat.as_str(), c.bad), (1, 128000, "", "带 # 的 = 值", vec![]));
        assert_eq!((conf("vision = \"false\"").0.bad, VISION.get()), (vec![], 0));
        // 单引号和双引号一样；一种引号里面可以有另一种。
        let (c, _) = conf("effort = \"it's\" # 尾注\nmodels.chat = '带 \"双引号\" 和 # 的😀' # 尾注\ntool.shell = ''\ncontext = '128000'\nvision = 'true'");
        assert_eq!((c.chat.as_str(), c.effort.as_str(), c.shell.as_str()), ("带 \"双引号\" 和 # 的😀", "it's", ""));
        assert_eq!((VISION.get(), CONTEXT.get(), c.bad), (1, 128000, vec![]));
    }

    /// 双引号里的转义，哪一项都解；写成旧版存的样子，读出来是它存以前的字。
    #[test]
    fn escapes_in_double_quotes_are_read_in_every_item() {
        let who = |text: &str| conf(text).0.user;
        let s = |a: &str, b: &str, c: &str| [a.to_string(), b.to_string(), c.to_string()];
        assert_eq!(who("effort = \"high\""), s("", "", ""));
        assert_eq!(who("[profile]\nname = \"小林 \\\"Lin\\\"😀\"\nabout = \"写 Rust 的\\n反斜杠 \\\\n 引号 '\\\" \\u4e2d\\t尾🐚\" # 尾注\npreferred_reply_language = \"简体中文\"\n"), s("小林 \"Lin\"😀", "写 Rust 的\n反斜杠 \\n 引号 '\" 中\t尾🐚", "简体中文"));
        // 单引号里没有转义。写了几遍的照最后一遍，写成空的就是没有。
        assert_eq!(who("profile.name = 'C:\\new\\U0001F600\\'\nprofile.about = \"a\"\nprofile.about = \"\""), s("C:\\new\\U0001F600\\", "", ""));
        assert_eq!(who("profile = { name = \"一\\\"行\" }"), s("一\"行", "", ""));
        assert_eq!(who("profile.name = \"\\\\U \\uD7FF\\ue000\\b\\f😀\""), s("\\U \u{d7ff}\u{e000}\u{8}\u{c}😀", "", ""));
        let (c, others) = conf("models.chat = \"a/b\\\"c\\\\😀\"\nrequest.user_agent = \"x \\\"y\\\" \\\\\"\na.k = { secret = \"s\\\\k\" }\na.list = [\n  \"一\\\"]😀\", 'C:\\q', # 尾注\n  \"\\\\\", \"二\",\n]\ncontext = \"\\u0039\"");
        assert_eq!((c.chat.as_str(), c.user_agent.as_str(), CONTEXT.get(), c.bad), ("a/b\"c\\😀", "x \"y\" \\", 9, vec![]));
        assert_eq!((others[0].as_str(), words(others[1].strip_prefix("a.list=").unwrap()).unwrap()), ("a.k.secret=s\\k", vec!["一\"]😀".into(), "C:\\q".into(), "\\".into(), "二".into()]));
        // 解出来的再过这一项自己的检查：换行进不了请求头。
        for v in ["\"a\\nX-Key: b\"", "\"a\\rb\"", "\"a\\u000ab\""] {
            assert_eq!(bad(&["request.user_agent = ", v].concat()), [(1, "request.user_agent".into(), Why::Ascii)], "{v}");
        }
        assert_eq!(bad("profile.name = \"没有收尾\\\"\nprofile.about = \"好\\\\\"\nprofile.age = 3"), [(1, "profile.name".into(), Why::Quote), (3, "profile.age".into(), Why::Unknown)]);
    }

    /// 不认的转义不猜：那一项不要，前面写的还算数，后面的行照样读。
    #[test]
    fn an_unknown_escape_is_said_and_its_item_is_not_used() {
        for v in ["\\U0001F600", "中\\q", "\\x41", "\\e", "\\u4e2", "\\u4e2g", "\\\\\\U", "\\😀", "好\\u中文😀", "\\/", "\\ud83d", "\\uD83D\\uDE00", "\\udfff"] {
            for (key, open, shut) in [("profile.name", "\"", "\""), ("models.chat", "\"", "\""), ("a.k.secret", "\"", "\""), ("a.list", "[\"一\", \"", "\", \"二\"]"), ("a.list", "[\n  \"", "\",\n  \"二\",\n]")] {
                let (c, others) = conf(&["profile.name = \"小林😀\"\nmodels.chat = \"前\"\n", key, " = ", open, v, shut, " # 尾\neffort = \"low\"\n"].concat());
                assert_eq!((c.user[0].as_str(), c.chat.as_str(), c.effort.as_str(), others.len()), ("小林😀", "前", "low", 0), "{key} {v}");
                assert_eq!(c.bad, [Bad { line: 3, key: key.into(), why: Why::Escape }], "{key} {v}");
            }
        }
    }

    #[test]
    fn a_group_and_a_dotted_key_name_the_same_item_and_the_last_one_counts() {
        let (c, others) = conf("a.b = 1\neffort = \"顶层的\"\n[a] # 一组\nb = \"二😀\"\nc.d = 3\neffort = \"组里的\"\ncontext = 5\n[ c ]\ncontext = 6\n[]\ncontext = 7\ncontext = \"8\"\n");
        assert_eq!(others, ["a.b=1", "a.b=二😀", "a.c.d=3", "a.effort=组里的", "a.context=5", "c.context=6"]);
        assert_eq!((c.effort.as_str(), CONTEXT.get()), ("顶层的", 8));
        assert_eq!(c.bad, [Bad { line: 9, key: "c.context".into(), why: Why::Unknown }]);
        // 后写的那一遍写错了：那一行不算，前面写对的还在。
        assert_eq!(bad("context = 9\ncontext = \"9k\""), [(2, "context".into(), Why::Value(Kind::Num(0, 100_000_000)))]);
        assert_eq!(CONTEXT.get(), 9);
    }

    #[test]
    fn each_wrong_line_is_noted_and_the_rest_still_counts() {
        let number = || Why::Value(Kind::Num(0, 100_000_000));
        for (line, key, why) in [
            // 没有这一项。
            ("modle = \"x\"", "modle", Why::Unknown),
            ("Vision = true", "Vision", Why::Unknown),
            ("模型😀 = \"x\"", "模型😀", Why::Unknown),
            // 写法不对。
            ("vision = True", "vision", Why::Value(Kind::Flag)),
            ("vision =", "vision", Why::Value(Kind::Flag)),
            ("context = \"128k\"", "context", number()),
            ("context = \"\"", "context", number()),
            ("context = \"128000", "context", Why::Quote),
            ("context = \"128\"000", "context", Why::Quote),
            ("effort = \"结尾是表情😀", "effort", Why::Quote),
            ("effort = '结尾是表情😀", "effort", Why::Quote),
            ("effort = '收尾用了另一种😀\"", "effort", Why::Quote),
            ("effort = 'a' b", "effort", Why::Quote),
            // 预设的名字少一个引号：不知道是哪一张，不能一声不响。
            ("presets.\"我的😀.features.shell = false", "presets.\"我的😀.features.shell", Why::Quote),
            ("features.skill-pdf = \"off\"", "features.skill-pdf", Why::Value(opt::Kind::Flag)),
            ("只有一句话", "", Why::Line),
            ("= \"没有键😀\"", "", Why::Line),
            // 超出范围。
            ("context = 100000001", "context", number()),
            ("context = 99999999999999999999999", "context", number()),
        ] {
            let text = ["effort = \"前\"", line, "models.chat = \"后\""].join("\n");
            let (c, _) = conf(&text);
            assert_eq!(c.bad, [Bad { line: 2, key: key.into(), why }], "{line}");
            assert_eq!((c.effort.as_str(), c.chat.as_str(), VISION.get(), CONTEXT.get()), ("前", "后", 0, 0), "{line}");
        }
        // 分组的括号没有收尾、后面还有字：报这一行，下面的几项也不会算到上一个分组头上。
        for head in ["[b", "[b] context = 3", "[b]]"] {
            let (c, others) = conf(&["[a]\nx = 1\n", head, "\neffort = \"组里的\""].concat());
            assert_eq!((c.bad.len(), others[1].ends_with("effort=组里的") && !others[1].starts_with("a."), c.effort.as_str()), (2, true, ""), "{head}");
            assert_eq!(c.bad[0], Bad { line: 3, key: String::new(), why: Why::Line }, "{head}");
        }
    }

    #[test]
    fn the_shell_the_hidden_variables_and_the_agent_name_are_checked() {
        let (c, _) = conf("[tool]\nshell = \"/bin/sh\" # 路径\nhidden_env = \"DATABASE_URL  my_id 2\"\n[request]\nuser_agent = 'curl/8.0 (x; y) \"z\"~'");
        assert_eq!((c.shell.as_str(), c.hidden_env.as_str(), c.user_agent.as_str(), c.bad), ("/bin/sh", "DATABASE_URL  my_id 2", "curl/8.0 (x; y) \"z\"~", vec![]));
        let (c, _) = conf("tool.shell = \"\"\ntool.hidden_env =\nrequest.user_agent = \"\"");
        assert!(c.shell.is_empty() && c.hidden_env.is_empty() && c.user_agent.is_empty() && c.bad.is_empty(), "空的就是没有写");
        for (key, why, wrong) in [
            ("tool.shell", Why::Program, &["\"没有这个程序😀\"", "/", "/没有/sh", "~/bin/sh", "bash -l"][..]),
            ("tool.hidden_env", Why::Words, &["[\"A\", \"B\"]", "\"A,B\"", "密钥😀", "\"A-B\"", "\"A\tB\""]),
            ("request.user_agent", Why::Ascii, &["\"宿主😀\"", "\"a\tb\"", "\"a\rX-Key: b\"", "\"a\u{1b}b\"", "\"{session}\""]),
        ] {
            for v in wrong {
                let (c, _) = conf(&format!("effort = \"前\"\n{key} = {v}\nmodels.chat = \"后\""));
                let [Bad { line: 2, key: k, why: w }] = &c.bad[..] else { panic!("{key} = {v}：{:?}", c.bad) };
                assert_eq!((k.as_str(), w), (key, &why), "{v}");
                assert!(c.shell.is_empty() && c.hidden_env.is_empty() && c.user_agent.is_empty() && c.chat == "后", "{key} = {v}");
            }
        }
    }

    /// 几段列表里的字。
    fn words(v: &str) -> Option<Vec<String>> {
        let mut all = Vec::new();
        list(v, &mut |w| all.push(w.into())).map(|_| all)
    }

    #[test]
    fn a_list_may_span_lines_and_the_lines_after_it_keep_their_numbers() {
        let (c, others) = conf("a.x = [\"一😀\", '二 # ]',  # 注释里有 \"引号\" ]\n  # 整行注释\n\t\"三\",\n] # 尾注\na.y = 1\n不对😀\na.z = []\na.w = [ \"a\" ]\r\n");
        assert_eq!(others.iter().filter_map(|o| words(o.split_once('=')?.1)).collect::<Vec<_>>(), [vec!["一😀", "二 # ]", "三"], vec![], vec!["a"]]);
        assert_eq!(others[1], "a.y=1");
        assert_eq!(c.bad, [Bad { line: 6, key: String::new(), why: Why::Line }]);
        // 写得不对的列表只算它自己那一行，后面的行照样读。
        for wrong in ["[\"没有收尾😀\"", "[\"引号没有收尾😀]", "[没有引号]", "[1, 2]", "[\"a\"", "[", "[😀"] {
            let (c, others) = conf(&["a.x = ", wrong, "\neffort = low"].concat());
            assert_eq!((c.effort.as_str(), &others[0][..], words(wrong)), ("low", &["a.x=", wrong].concat()[..], None), "{wrong}");
        }
        assert_eq!(bad("a.x = [\"a\"] b"), [(1, "a.x".into(), Why::Quote)]);
        // 一段字里不能换行：引号写漏了的，不会一直吃到后面某一行的引号。
        assert_eq!(conf("a.x = [\"a, b]\neffort = \"low\"").0.effort, "low");
    }

    #[test]
    fn a_table_on_one_line_is_the_same_as_a_dotted_key() {
        for one in ["a.k = { secret = \"x-1\" } # 尾注", "a.k={secret='x-1'}", "a.k.secret = \"x-1\"", "[a.k]\nsecret = \"x-1\""] {
            assert_eq!(conf(one).1, ["a.k.secret=x-1"], "{one}");
        }
        assert_eq!(bad("a.k = { secret = \"x\""), [(1, "a.k.secret".into(), Why::Quote)]);
        assert_eq!(bad("a.k = { secret = \"x\" } b"), [(1, "a.k.secret".into(), Why::Quote)]);
    }

    /// 预设里不能一行写几格：找预设的时候那一张整个不算，所以读配置时要说，不能悄悄没有了。
    #[test]
    fn a_preset_with_several_cells_on_one_line_is_told() {
        for text in ["[presets.mine]\nfeatures = { web = false, memory = false }", "\npresets.mine = { label = \"x 😀\", unlisted = false }", "\npresets = { a = { unlisted = false } }"] {
            let got = bad(text);
            assert!(matches!(&got[..], [(2, key, Why::Quote)] if key.starts_with("presets.")), "{text} {got:?}");
        }
        assert_eq!(bad("[presets.mine]\nfeatures = { web = \"false\" }\nunlisted = false"), []);
    }

    /// 去掉了的三项，哪种写法都说清楚改写成什么，不照旧用；值不留在报错里。
    #[test]
    fn the_three_settings_that_moved_say_where_to() {
        for (line, key, why) in [
            ("url = \"http://h/v1\"", "url", route::SAY_URL),
            ("models.catalog.url = \"models.dev/api.json\"", models::URL, route::SAY_CATALOG),
            ("key = \"sk-真的密钥\"", "key", route::SAY_KEY_MOVED),
            ("key = { secret = \"x\" }", "key.secret", route::SAY_KEY_MOVED),
            ("key = { env = \"X\" }", "key.env", route::SAY_KEY_MOVED),
            ("model = \"a/b\"", "model", route::SAY_MODEL),
        ] {
            assert_eq!(bad(line), [(1, key.into(), Why::Say(why))], "{line}");
        }
    }

    #[test]
    fn a_secret_on_a_line_of_its_own_is_not_kept() {
        for line in ["sk-0123456789abcdef", "sk-0123456789abcdef=", "sk-0123456789abcdef== ", "\"sk-0123456789abcdef\"", "sk-中文😀"] {
            assert_eq!(bad(line), [(1, String::new(), Why::Line)], "{line}");
        }
    }

    /// 列表、花括号写坏了：里面的密钥不能当成键名记下来，后面的行照样读。
    #[test]
    fn a_secret_in_a_broken_value_is_not_kept() {
        const KEY: &str = "sk-Ab/9+中😀";
        for text in [
            // 列表：少了逗号、引号、收尾，几条写在一行，后面有注释，写成 JSON、花括号，另起一行。
            "headers = [\n  \"X-A: b\" x\n  \"X-Token: KEY=\",\n  'X-Token: KEY==',\n]",
            "headers = [\n  X-Token: KEY=,\n  X-Token:KEY=c,\n]",
            "headers = [\n  \"X-A: b,\n  \"X-Token: KEY\", # note = 1\n  \"X-Token: KEY\" = 1\n]",
            "headers = [\"X-Token: KEY=\", \"X-B: KEY=c]",
            "headers = \"X-Token: KEY=\", \"X-B: KEY=c\"",
            "headers =\n[\"X-Token: KEY\", \"X-B: c\"]\nname = 1",
            "headers =\n[\"X-Token: KEY\"]\nname = 1\n['X-Token:KEY']\nname = 1",
            "headers = { \"X-Token: KEY\" = 1 }",
            "headers = { X-Token = \"KEY\", \"X: KEY\" = 2 }",
            "headers = {\n  \"X-Token\": \"KEY=c\",\n}",
            // 密钥：引号没有关，花括号写坏，里面有 `#`、`=`、引号。
            "key = \"KEY",
            "key = \"KEY\"a=b\"",
            "key = KEY=a # b=c",
            "key = { secret = \"KEY",
            "key = { secret = \"KEY\"",
            "key = { secret \"KEY=\" }",
            "key = { \"KEY=\" }",
            "key = { KEY= }",
            "key = { KEY = \"a }",
            "key = { \"KEY#a\" = 1 }",
            "key: \"KEY=\"",
            "key \"KEY\" = 1",
            "\"key\": \"KEY=\",",
            "key = \"\"\"\n\"KEY=\"\n\"\"\"",
        ] {
            let whole = ["[providers.\"中 转\"]\n", &text.replace("KEY", KEY), "\n[models]\nchat = \"后\"\n"].concat();
            let c = conf(&whole).0;
            assert!(!c.bad.is_empty() && c.bad.iter().all(|b| !b.key.contains("Ab/9")), "{text}\n{:?}", c.bad);
            assert_eq!(c.chat, "后", "{text}");
        }
        // 上面没有写是哪一家、写在别的组里的。
        for text in [
            "[providers]\n\"X-Token: KEY\" = 1",
            "[providers]\na.headers = [\n  \"X-Token: KEY\" = 1,\n]",
            "[providers]\na.headers = [\n  X-Token: KEY=,\n]",
            "[models]\n\"X-Token: KEY\" = \"a\"",
            "[models]\n'X-Token: KEY' = \"a\"",
            "providers.\"X-Token: KEY\" = 1",
        ] {
            let c = conf(&text.replace("KEY", KEY)).0;
            assert!(!c.bad.is_empty() && c.bad.iter().all(|b| !b.key.contains("Ab/9")), "{text}\n{:?}", c.bad);
        }
        // 是哪一项还说得出来。
        let key = |text: &str| bad(&["[providers.\"中 转\"]\n", text].concat()).remove(0);
        assert_eq!(key("key = { KEY = \"x\" }"), (2, "providers.\"中 转\".key".into(), Why::Say(route::SAY_KEY)));
        assert_eq!(key("headers = { X-Token = \"x\" }"), (2, "providers.\"中 转\".headers".into(), Why::Say(route::SAY_LIST)));
        assert_eq!(key("key = { secret = \"x }"), (2, "providers.\"中 转\".key.secret".into(), Why::Quote));
        assert_eq!(key("models.\"a: b\".windw = 1"), (2, "providers.\"中 转\".models.\"a: b\".windw".into(), Why::Unknown));
    }

    /// 编号里有斜杠的，它的模型资料也在那一个目录里。
    #[test]
    fn the_facts_of_a_provider_stay_in_their_folder() {
        let c = Conf::at(std::path::Path::new("/甲"));
        let dir = c.models("", "");
        for id in ["../../x", "/usr/x", "a/../b", "..", ".", "a/", "中/😀"] {
            let file = c.models(id, ".tsv");
            assert!(file.parent() == Some(&*dir) && file.components().all(|x| x.as_os_str() != ".."), "{id} {file:?}");
        }
        assert_eq!(c.models("中/😀", ".tsv"), dir.join("中:😀.tsv"));
        assert_eq!(c.models("a-b_1", ".tsv"), dir.join("a-b_1.tsv"));
    }

    #[test]
    fn windows_line_ends_a_bom_and_a_missing_last_newline_do_not_matter() {
        let (c, others) = conf("\u{feff}effort = \"中文😀\"\r\n\r\n# 注释😀\r\nmodels.chat = 不带引号😀\r\n[a]\r\nb = \"c\"\r\n");
        assert_eq!((c.effort.as_str(), c.chat.as_str(), c.bad), ("中文😀", "不带引号😀", vec![]));
        assert_eq!(others, ["a.b=c"]);
        assert_eq!(bad("\u{feff}[a]\r\nx = 1\r\n[b\r\ncontext = 3\r\n不对😀"), [(3, String::new(), Why::Line), (4, "b.context".into(), Why::Unknown), (5, String::new(), Why::Line)]);
        for nothing in ["", "\u{feff}", "\n", "\r\n", "  \n\t\n# 只有注释😀"] {
            let (c, others) = conf(nothing);
            assert!(c.bad.is_empty() && others.is_empty() && c.chat.is_empty(), "{nothing:?}");
        }
    }

    /// 三个文件里哪一个改了、换了、没有了都看得出来，大小和文件都一样、只有时间不同的也是；没有动过的总是一样。
    #[test]
    fn the_stamp_tells_when_any_of_the_three_files_changed() {
        let dir = test_dir("conf-stamp");
        let c = Conf { dir: Some(dir.clone()), ..Conf::default() };
        let mut was = c.stamp();
        for name in ["config.toml", "secrets.toml", "prompt.md"] {
            let file = dir.join(name);
            let steps: [&dyn Fn(); 4] = [
                &|| std::fs::write(&file, "甲").unwrap(),
                &|| std::fs::File::options().write(true).open(&file).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap(),
                &|| std::fs::write(&file, "甲乙").unwrap(),
                &|| std::fs::remove_file(&file).unwrap(),
            ];
            for (k, step) in steps.iter().enumerate() {
                step();
                let now = c.stamp();
                assert_ne!(now, was, "{name} 第 {k} 步");
                assert_eq!(now, c.stamp());
                was = now;
            }
        }
    }

    #[test]
    fn reading_again_starts_from_the_defaults_and_an_unreadable_file_is_noted() {
        let dir = test_dir("conf-read");
        let file = dir.join("config.toml");
        let again = || {
            let c = read(&mut || Conf::place(&dir), String::new(), None, &mut |_, _, _| Err(Why::Unknown));
            assert_eq!(c.fresh, !file.exists(), "读不出来的不是没有配置过");
            (c.chat, c.effort, VISION.get(), CONTEXT.get(), c.bad)
        };
        let fresh = |bad| (String::new(), String::new(), 0, 0, bad);
        let lost = |name: &str, e| Bad { line: 0, key: name.into(), why: Why::File(e) };
        let unreadable = |e| fresh(vec![lost("config.toml", e)]);
        assert_eq!(again(), fresh(vec![]), "没有这个文件是正常的");
        let full = "models.chat = \"m\"\neffort = \"low\"\nvision = true\ncontext = 5";
        std::fs::write(&file, full).unwrap();
        assert_eq!(again(), ("m".into(), "low".into(), 1, 5, vec![]));
        std::fs::write(&file, "").unwrap();
        assert_eq!(again(), fresh(vec![]), "没有写的项回到默认值");
        std::fs::write(&file, full).unwrap();
        again();
        std::fs::write(&file, b"models.chat = \"m\"\n# \xc4\xe3\xba\xc3\n").unwrap(); // GBK 的「你好」
        assert_eq!(again(), unreadable(0));
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(matches!(again().4[..], [Bad { line: 0, why: Why::File(1..), .. }]), "读不出来的要说");
        // 系统提示也一样：读不出来的不发，要说；没有的、空的是正常的。
        std::fs::remove_dir(&file).unwrap();
        let prompt = dir.join("prompt.md");
        std::fs::write(&prompt, "").unwrap();
        assert_eq!(again(), fresh(vec![]));
        std::fs::write(&prompt, b"\xc4\xe3\xba\xc3").unwrap();
        assert_eq!(again(), fresh(vec![lost("prompt.md", 0)]));
        std::fs::remove_file(&prompt).unwrap();
        std::fs::create_dir(&prompt).unwrap();
        assert!(matches!(&again().4[..], [Bad { line: 0, why: Why::File(1..), key }] if key == "prompt.md"));
        assert_eq!(read(&mut || (Conf { dir: None, ..Conf::place(&dir).0 }, Extra::default()), String::new(), None, &mut |_, _, _| Err(Why::Unknown)).bad, []);
    }
}
