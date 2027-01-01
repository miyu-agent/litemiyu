//! 行式的头：`mi ask`。开（或接着）一个会话、说一句话，回答写到标准输出，步骤和错误写到标准错误，回合结束后退出。

use crate::base::split::lean;
use core::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::path::{Path, PathBuf};

use super::env::{self, var};
use super::tui::{keys, text, timeline, tx, words};
use super::wire;
use crate::base::ev::{self, Event, Loop};
use crate::base::fmt::Arg::{N, S};
use crate::base::opt::{self, Bad, Kind, Why};
use crate::base::split::{self, apart, boot};
use crate::base::{disk, door, fmt, fsx, json, rpc, sys};
use crate::core::acp::{NO_LOG, StopReason, ToolStatus, Update};
use crate::core::{Core, NO_LAST, NO_SUCH, SessionId, common, log};

/// 报错里的键名最多占几列。
const KEY_W: usize = 32;

/// 往标准错误写一行，开头是 `who`。几段里有核心交回的原话、命令行上给的字，先洗过（标准错误多半就是终端）。
#[lean]
pub fn note(who: &str, parts: &[&str]) {
    let mut msg = Vec::from(who);
    let mut buf = String::new();
    for p in parts {
        msg.extend_from_slice(text::one_line(p, &mut buf).as_bytes());
    }
    msg.push(b'\n');
    sys::write_all(sys::STDERR, &msg);
}

/// 话还没有说出去的 `mi ask` 用哪一种格式：这时要退出的，也得把收尾的那一份写到标准输出（见 [`early`]）。别的时候是 [`TEXT`]。
static WAITING: AtomicU8 = AtomicU8::new(TEXT as u8);

/// 话没有说出去就退出：`json`、`jsonl` 把收尾的那一份照样写出来（同旧版），读它的程序不用另外分「什么都没有」这一种。
///
/// 会话不存在的不写 `turns`，这是和旧版不同的一处：接着说话的程序看见有它就当会话还在，以后每一句都失败；没有它就新开一个。
#[lean]
fn early(code: i32, reason: &str) {
    let mut out = Vec::new();
    match WAITING.swap(TEXT as u8, Relaxed) as usize {
        JSON => {
            out.push(b'{');
            rpc::kn(&mut out, "exit", code as u64);
            rpc::kv(&mut out, "reason", reason);
            out.extend_from_slice(if reason == GONE { b"}\n" } else { b",\"turns\":[]}\n" });
        }
        JSONL => wire::write_json("", &Update::TurnEnd { stop: StopReason::EndTurn, error: Some(reason) }, &mut out),
        _ => return,
    }
    sys::write_all(sys::STDOUT, &out);
}

/// 要接着的会话不存在。
const GONE: &str = "not_found";

/// 退出以前说为什么。
#[cold]
fn part(code: i32, why: &[&str]) {
    early(code, match code { 2 => "usage", 5 => "no_model", _ => "failed" });
    note(concat!(own!(), ": "), why);
}

/// 退出。日志的末尾、`meta.json` 可能还没写完，先等它们。`why` 是要写到标准错误的一句，空的不写。
pub fn leave(code: i32, why: &[&str]) -> ! {
    if !why.is_empty() {
        part(code, why);
    }
    disk::wait();
    std::process::exit(code);
}

/// 用法不对。
pub fn die(why: &[&str]) -> ! {
    leave(2, why)
}

/// 还没有配置，以前放配置的地方却有：不当成头一次使用，说明在哪里、怎么搬，退出。`who` 是哪个程序。
#[boot]
pub fn left_behind(who: &str) {
    if let Some(old) = env::left_behind() {
        unmoved(who, &old);
    }
}

#[lean]
fn unmoved(who: &str, old: &Path) -> ! {
    let mut said = String::new();
    tx::LEFT_BEHIND.put(&[S(&old.to_string_lossy())], &mut said);
    early(1, "failed");
    note(who, &[&said]);
    // 先拷出来：写成 `&[tx::MOVE]` 的，编译器放成一张带地址的表，占 `GNU_RELRO` 的 16 字节。
    said.clear();
    said.push_str(tx::MOVE);
    note("", &[&said]);
    leave(1, &[])
}

/// 命令行上的 `arg` 写得不对。
pub fn bad(how: tx::T, arg: &str) -> ! {
    let mut said = String::new();
    how.put(&[S(arg)], &mut said);
    die(&[&said])
}

/// 用法里的一页：全部命令，或者只有 [`tx::USAGE`] 里第几行的那一个命令。
const ALL: usize = 0;
const RELOADS: usize = 3;
const ASKS: usize = 4;
pub const ACP: usize = 5;
const VERSIONS: usize = 10;

/// 用法：几段，中间空一行。打开界面的、`ask` 的各一页，选项照这时认不认（[`fits`]）挑，写的和认的不会不一样。
#[lean]
fn usage(page: usize) -> String {
    let mut out = String::new();
    for (n, part) in [tx::USAGE, tx::USAGE_INPUT, tx::USAGE_OPTIONS].into_iter().enumerate() {
        if n == 1 && page != ASKS || n == 2 && page != ALL && page != ASKS {
            continue;
        }
        out.push_str(if n == 0 { "" } else { "\n" });
        for i in 0..part.len() {
            let line = part.at(i).get();
            let name = line.split(' ').find(|w| w.starts_with("--")).filter(|_| n == 2);
            let other = match name {
                Some(name) => !opt::index(NAMES, b'\n', name).is_some_and(|k| fits(k, page == ASKS)),
                None => n == 0 && page != ALL && i != 0 && i != page,
            };
            if !other {
                fmt::put(&mut out, &[line, "\n"]);
            }
        }
    }
    out
}

#[cold]
fn help(page: usize) -> ! {
    sys::write_all(sys::STDOUT, usage(page).as_bytes());
    leave(0, &[])
}

/// 没有存成的说为什么。没有错误号的是内容不是 UTF-8；`EAGAIN` 是别的程序正拿着配置目录的锁（见 [`fsx::rewrite`]）。
#[lean]
pub fn cause(e: &std::io::Error) -> String {
    match e.raw_os_error() {
        None => tx::NOT_UTF8.get().into(),
        Some(sys::EAGAIN) => tx::IN_USE.get().into(),
        Some(e) => words::os(&fsx::strerror(e)).into(),
    }
}

/// 配置文件里写错的一处怎么说。只说键名，不说写的值；键名也可能是写错了位置的密钥，或者带着控制字符，所以洗过再截短。
#[lean]
pub fn bad_config(b: &Bad, out: &mut String) {
    if let Why::File(e) = b.why {
        let said = if b.key == "prompt.md" { tx::BAD_PROMPT } else { tx::BAD_FILE };
        return said.put(&[S(&unread(e))], out);
    }
    tx::BAD_LINE.num(b.line as u64, out);
    wrong(b, out);
}

/// 一个文件为什么读不出来。
#[cold]
fn unread(e: i32) -> String {
    match e {
        0 => tx::NOT_UTF8.get().into(),
        fsx::ODD => tx::NOT_A_FILE.get().into(),
        e => words::os(&fsx::strerror(e)).into(),
    }
}

/// 同 [`bad_config`]，是几个程序共用的几份（`file`）里的。
#[lean]
fn odd_config(file: &Path, b: &Bad) -> String {
    let (mut out, path) = (String::new(), file.to_string_lossy());
    if let Why::File(e) = b.why {
        tx::SHARED_FILE.put(&[S(&path), S(&unread(e))], &mut out);
        return out;
    }
    tx::SHARED_LINE.put(&[S(&path), N(b.line as u64)], &mut out);
    let after = match b.why {
        Why::Say(common::MORE) => tx::SHARED_MORE,
        // 是哪一个不说：密钥可能就写在名字的位置上。
        _ if file.ends_with("secrets.toml") => tx::SHARED_SECRET,
        Why::Say(common::ENV) => tx::SHARED_ENV,
        Why::Unknown if !b.key.starts_with("providers.") => tx::SHARED_ONLY,
        _ => {
            wrong(b, &mut out);
            return out;
        }
    };
    text::truncate(text::one_line(&b.key, &mut String::new()), KEY_W, &mut out);
    out + after.get()
}

/// 读配置时没有收下的几处，一处一句：自己的在前，共用的几份在后。
#[lean]
pub fn ignored(bad: &[Bad], odd: &[(PathBuf, Bad)]) -> Vec<String> {
    let own = bad.iter().map(#[cold] |b| {
        let mut said = String::new();
        bad_config(b, &mut said);
        said
    });
    own.chain(odd.iter().map(#[cold] |(file, b)| odd_config(file, b))).collect()
}

/// 哪一项、哪里不对。
#[lean]
fn wrong(b: &Bad, out: &mut String) {
    let after = match b.why {
        Why::File(_) => return,
        Why::Unknown => tx::BAD_UNKNOWN,
        Why::Value(Kind::Num(..)) => tx::BAD_NUM,
        Why::Value(Kind::Time(_)) => tx::BAD_SPAN,
        Why::Value(Kind::Flag) => tx::BAD_FLAG,
        Why::Value(Kind::Color) => tx::BAD_COLOR,
        Why::Value(Kind::Key(_)) => tx::BAD_KEY,
        Why::Value(Kind::Text(rule)) => words::said(rule),
        Why::Fixed => tx::BAD_FIXED,
        Why::Shift => tx::BAD_SHIFT,
        Why::Rare => tx::BAD_RARE,
        Why::Same(_) => tx::BAD_SAME,
        Why::Words => tx::BAD_WORDS,
        Why::Ascii => tx::BAD_ASCII,
        Why::Program => tx::BAD_PROGRAM,
        Why::Quote => tx::BAD_QUOTE,
        Why::Escape => tx::BAD_ESCAPE,
        Why::Say(i) => tx::BAD_SAY.at(i as usize),
        Why::Header(_) => tx::BAD_HEADER,
        Why::Mark(_) => tx::BAD_MARK,
        Why::Line => tx::BAD_FORM,
    };
    text::truncate(text::one_line(&b.key, &mut String::new()), KEY_W, out);
    let most;
    let args = match b.why {
        Why::Value(Kind::Num(lo, hi)) => [N(lo as u64), N(hi as u64)],
        Why::Value(Kind::Time(hi)) => {
            most = fmt::span_text(hi);
            [S(&most), S("")]
        }
        Why::Same(other) => [S(keys::id(other as usize)), S("")],
        Why::Header(n) | Why::Mark(n) => [N(n as u64), S("")],
        _ => [S(tx::CHOICES), S("")],
    };
    after.put(&args, out);
}

/// 配置文件里写错的几处，逐条写到标准错误。
#[lean]
pub fn tell_bad_config(core: &Core) {
    for said in ignored(core.bad_config(), core.odd_config()) {
        note(concat!(own!(), ": "), &[&said]);
    }
}

/// 界面的配置项。没有界面的时候只认语言（标准错误上的字照它写）、工具的开关和 `mi acp` 的几项，别的不认识，也不当成写错了。
#[lean]
pub fn item(line: u32, key: &str, val: &str) -> Result<(), Why> {
    match opt::split(key, '.') {
        Some(("ui" | "features" | "acp", _)) => keys::Lines::default().item(line, key, val),
        // 值是一整张表的（见 `conf::tables`）读不懂，照旧要说。
        Some(("tui" | "color" | "icon" | "keys" | "pulse", _)) if !key.ends_with('{') => Ok(()),
        Some(("mcp", _)) => Ok(()),
        _ => Err(Why::Unknown),
    }
}

/// 命令 `name` 只认 `--help`，它的用法是第 `page` 行；写了别的说写错了。
#[lean]
pub fn only_help(rest: &[String], page: usize, name: &str) {
    match rest {
        [] => {}
        [one] if matches!(&**one, "--help" | "-h") => help(page),
        [one, ..] => stray(tx::NO_OPTION, one, name),
    }
}

/// `mi reload`：叫正在运行的界面重新读配置和终端的配色，见 `App::signalled`。
#[cold]
pub fn reload(rest: &[String]) -> ! {
    only_help(rest, RELOADS, concat!(own!(), " reload"));
    sys::nudge(concat!(own!(), " ", was!()));
    leave(0, &[])
}

/// 代替配置里写的那份模型目录。
const CATALOG: &str = apart!("cold", own!("CATALOG"));

/// 隐藏的子命令 `--models <编号>`：取这一家的模型资料，存起来。
#[cold]
pub fn models(id: &str) -> ! {
    match Core::fetch(id, &mut env::host, var(CATALOG), &mut item) {
        Ok(()) => leave(0, &[]),
        Err((why, code)) => leave(code, &[tx::NO_MODELS.get(), words::os(&words::listed(&why))]),
    }
}

/// 隐藏的子命令 `--vendors <编号>`：给配置程序的「更多供应商…」看的，见 [`Core::vendors`]。
#[cold]
pub fn vendors(id: &str) -> ! {
    match Core::vendors(id, &mut env::host, var(CATALOG), &mut item) {
        Ok(all) => {
            sys::write_all(sys::STDOUT, all.as_bytes());
            leave(0, &[])
        }
        // 什么没有下载成，配置程序说；这里只说为什么。
        Err((why, code)) => leave(code, &[&why.strip_prefix(Core::AWAY).map_or_else(|| words::told(&why), |w| words::os(w).into())]),
    }
}

/// 命令行上认得的几样。前 [`VALS`] 个后面跟着值，先后同 [`Args::val`]；再后面到 [`HELP`] 以前是别名：头几个是第一个的，最后一个是
/// [`CD`] 的。哪几样只有 `ask` 认，见 [`fits`]。
const NAMES: &str = apart!("boot", "--resume\n--preset\n--format\n--timeout\n--system-prompt\n--max-steps\n--cd\n--file\n--model\n--base-url\n--api\n-r\n--session\n-s\n-C\n--help\n-h\n--rescue\n--bare\n--continue\n-c\n--\n-\n--ephemeral\n--yes\n--version\n-V\nask\nversion\nconfig\nreload\nshellhook\ntool\nhelp\n");
const VALS: usize = 11;
pub const PRESET: usize = 1;
const FORMAT: usize = 2;
const CD: usize = 6;
const FILE: usize = 7;
const MODEL: usize = 8;
const URL: usize = 9;
const API: usize = 10;
const HELP: usize = VALS + 4;
const RESCUE: usize = HELP + 2;
const BARE: usize = RESCUE + 1;
const LAST: usize = BARE + 1;
const REST: usize = LAST + 2;
const DASH: usize = REST + 1;
const EPHEMERAL: usize = REST + 2;
/// 只为旧版的脚本收下，什么都不改变。
const YES: usize = REST + 3;
/// 两个写法；第三个是命令 `version`，在 [`ASK`] 后面。
const VERSION: usize = REST + 4;
/// 几个命令，写在 `ask` 后面的是消息。除了 `ask`，都要写在最前面，见 `main.rs`。
const ASK: usize = VERSION + 2;

/// 命令行上写的。
#[derive(Default)]
pub struct Args<'a> {
    /// `mi ask`；没有写的是打开界面。
    pub ask: bool,
    pub val: [Option<&'a str>; VALS],
    /// shell 的提示符后面打开的（`/tui`）：编号是 `val[0]` 的那个会话，没有说过话的照这几样新开，见 [`Core::rejoin`]。
    pub picks: Option<&'a str>,
    /// 接着最近的会话。
    last: bool,
    /// 消息的几个词，中间隔一个空格。
    words: String,
    /// 路径接在消息后面的几个文件（`--file`）。
    files: Vec<&'a str>,
    /// 有一个词是 `-`：标准输入接在消息后面。
    dash: bool,
    /// 就是预设 `bare`，读完命令行以后和 `--preset` 写的一样。
    bare: bool,
    /// 见 [`Core::choose`]。
    ephemeral: bool,
    /// 应急模式，见 [`rescue`]。
    pub rescue: bool,
}

impl<'a> Args<'a> {
    /// 在 shell 的那个会话里打开界面，见 [`Args::picks`]。
    #[cold]
    pub fn shell(id: &'a str, picks: &'a str) -> Args<'a> {
        let mut a = Args { picks: Some(picks), ..Args::default() };
        a.val[0] = Some(id);
        a
    }

    /// 接着已有的会话，见 [`resume`]。
    pub fn old(&self) -> bool {
        self.last || self.val[0].is_some()
    }
}

/// 第 `k` 样这时认不认：打开界面的，后面只认会话编号、预设、用法、版本和应急模式的几样；`ask` 不认版本，不然话里漏写了引号的 `-V` 会把整句话丢掉。
#[cold]
fn fits(k: usize, ask: bool) -> bool {
    if ask { k < VERSION } else { k <= PRESET || (MODEL..REST).contains(&k) || k >= VERSION }
}

/// 不认识的 `arg`：`name` 是哪一页的用法，或者最接近的是哪一个。
#[cold]
fn stray(how: tx::T, arg: &str, name: &str) -> ! {
    let mut said = String::new();
    how.put(&[S(arg), S(name)], &mut said);
    die(&[&said])
}

/// `arg` 打错了一两个字、只写了前一半的，最接近的是哪一个（规矩同旧版）。只说长的写法；选项和命令不混着说。
#[lean]
fn near(arg: &str, ask: bool) -> Option<&'static str> {
    let typed = opt::split(arg, '=').map_or(arg, |x| x.0).trim_start_matches('-');
    let n = typed.chars().count();
    let (mut best, mut least) = (None, usize::MAX);
    for (k, name) in NAMES.lines().enumerate() {
        let to = name.trim_start_matches('-');
        let far = fmt::near(typed, to);
        if fits(k, ask) && to.len() > 1 && name.starts_with('-') == arg.starts_with('-') && far < least && (far <= if n > 2 { 2 } else { 1 } || n > 1 && to.starts_with(typed)) {
            (best, least) = (Some(name), far);
        }
    }
    // 名字没有写错、只是写在了不能写的地方的，不提它自己。
    best.filter(|&name| name != arg)
}

/// 读命令行。写得不对的、只要看用法的，不回来。
#[cold]
#[inline(never)]
pub fn args(all: &[String]) -> Args<'_> {
    let (mut a, mut only_words, mut asks_how, mut asks_version, mut list) = (Args::default(), false, false, false, all.iter().map(|s| &**s));
    while let Some(arg) = list.next() {
        let (name, val) = match arg.as_bytes() {
            // 短的选项，值可以连着写：`-C目录`。
            [b'-', c, _, ..] if *c != b'-' && c.is_ascii() => (&arg[..2], Some(arg[2..].strip_prefix('=').unwrap_or(&arg[2..]))),
            _ => opt::split(arg, '=').map_or((arg, None), |(name, val)| (name, Some(val))),
        };
        let k = opt::index(NAMES, b'\n', name).map(#[cold] |k| if !(VALS..HELP).contains(&k) { k } else if k == HELP - 1 { CD } else { 0 });
        match k.filter(|&k| fits(k, a.ask)) {
            _ if only_words || a.ask && !arg.starts_with('-') => {
                if !a.words.is_empty() {
                    a.words.push(' ');
                }
                a.words.push_str(arg);
            }
            Some(k) if k < VALS => match val.or_else(|| list.next()) {
                Some(val) if k == FILE => a.files.push(val),
                Some(val) => a.val[k] = Some(val),
                None => bad(tx::NO_VALUE, name),
            },
            Some(k) if val.is_none() && k <= ASK + 1 => match k {
                RESCUE => a.rescue = true,
                REST => only_words = true,
                DASH => a.dash = true,
                BARE => a.bare = true,
                LAST..REST => a.last = true,
                EPHEMERAL => a.ephemeral = true,
                YES => {}
                ASK => a.ask = true,
                VERSION.. => asks_version = true,
                _ => asks_how = true,
            },
            _ => {
                super::tool::meant(all);
                let (how, name) = near(arg, a.ask).map_or((tx::NO_OPTION, if a.ask { concat!(own!(), " ask") } else { own!() }), |name| (tx::MEANT, name));
                stray(how, arg, name)
            }
        }
    }
    if asks_how {
        help(if a.ask { ASKS } else if asks_version { VERSIONS } else { ALL });
    }
    if asks_version {
        sys::write_all(sys::STDOUT, apart!("cold", concat!(own!(), " ", env!("CARGO_PKG_VERSION"), "\n")).as_bytes());
        leave(0, &[]);
    }
    let Some(format) = opt::index(FORMATS, b'\n', a.val[FORMAT].unwrap_or("text")) else { die(&[tx::BAD_FORMAT.get()]) };
    WAITING.store(format as u8, Relaxed);
    // 供应商只在应急模式里另外给；`ask` 平常也能换模型。
    let first = if a.ask { MODEL + 1 } else { MODEL };
    if let Some(k) = (first..VALS).find(|&k| !a.rescue && a.val[k].is_some()) {
        bad(tx::RESCUE_ONLY, opt::nth(NAMES, '\n', k));
    }
    if a.bare && a.val[PRESET].replace("bare").is_some() {
        die(&[tx::ONE_PRESET.get()]);
    }
    if a.last && a.val[0].is_some() {
        die(&[tx::ONE_SESSION.get()]);
    }
    if a.old() && (a.val[PRESET].is_some() || a.val[CD].is_some() || a.ephemeral || a.rescue) {
        die(&[tx::NEW_ONLY.get()]);
    }
    if a.rescue {
        // 读配置以前就要：坏了的配置也可能让程序崩溃，那时密钥已经读进来了。
        sys::no_dump();
        sys::stand_in();
    }
    a
}

/// 新开一个会话，用命令行上写的预设 `name`；没有这一张的不回来。`told` 是配置里写错的几处说过了：这一张可能就是错在那里。
#[cold]
pub fn fresh(core: &mut Core, cwd: &Path, name: &str, told: bool) -> Result<SessionId, &'static str> {
    core.new_session_with(cwd, name).unwrap_or_else(|| {
        if !told {
            tell_bad_config(core);
        }
        let mut said = String::new();
        tx::NO_PRESET.put(&[S(name)], &mut said);
        tx::PRESETS_ARE.put(&[S(&core.preset_names(tx::OR.get()))], &mut said);
        die(&[&said])
    })
}

/// 会话开不了的，说为什么，退出。
#[boot]
pub fn opened(got: Result<SessionId, &'static str>) -> SessionId {
    got.unwrap_or_else(#[cold] |e| {
        if matches!(e, NO_SUCH | NO_LAST) {
            early(1, GONE);
        }
        leave(1, &[&words::told(e)])
    })
}

/// 接着 `id` 这个会话，只写末尾几位的也认（见 [`Core::which`]）；没有给的（`--continue`）是最近的一个。
#[cold]
pub fn resume(core: &mut Core, id: Option<&str>, lp: &mut Loop) -> Result<SessionId, &'static str> {
    match id {
        Some(id) => core.load_session(&core.which(id)?, lp),
        None => core.load_last(lp),
    }
}

/// 离开界面以后，告诉人怎么接着刚才的会话 `id`，`log` 是它的日志。命令单独占最后一行，再长也不折：终端自己折的，三击照样整条选中。
#[lean]
pub fn farewell(id: &str, log: &Path) {
    disk::wait();
    // 硬盘满了、没有写成的，照这个编号打不开。
    if !fsx::stat(log).is_ok_and(#[cold] |s| s.size > 0) {
        return;
    }
    let me = std::env::args_os().next().unwrap_or_default();
    let (mut buf, mut out) = (String::new(), String::new());
    fmt::put(&mut out, &[tx::RESUME.get(), "\n", text::one_line(&me.to_string_lossy(), &mut buf), " --resume ", id, "\n"]);
    sys::write_all(sys::STDOUT, out.as_bytes());
    #[cfg(target_os = "macos")]
    sys::heard(sys::STDOUT, true);
}

/// 应急模式（`--rescue`）：会话不留在硬盘上，供应商另外给：命令行上写的，再是环境变量（`miyu rescue` 照 Miyu 的配置填好了交来），都没有
/// 的照配置。发不了请求的，说为什么，退出。
#[lean]
pub fn rescue(a: &Args, core: &mut Core) {
    super::tui::term::NO_FILE.store(true, core::sync::atomic::Ordering::Relaxed);
    if !a.ask {
        core.choose(None, None, true);
    }
    let given = |k: usize, name: &str| a.val[k].map_or_else(|| var(name), str::to_owned);
    let api = given(API, apart!("cold", own!("RESCUE_API")));
    let mut said = String::new();
    let url = given(URL, apart!("cold", own!("RESCUE_BASE_URL")));
    let key = apart!("cold", own!("RESCUE_API_KEY"));
    let key = if var(key).is_empty() { "" } else { key };
    let Some(lack) = core.aim(url.trim(), given(MODEL, apart!("cold", own!("RESCUE_MODEL"))).trim(), api.trim(), key) else {
        bad(tx::BAD_API, api.trim())
    };
    let lack = match lack {
        (false, false) => "",
        (true, true) => tx::URL_AND_MODEL.get(),
        (true, _) => apart!("cold", "--base-url"),
        _ => apart!("cold", "--model"),
    };
    if !lack.is_empty() {
        tx::NO_RESCUE.put(&[S(lack)], &mut said);
    } else {
        said = words::told(&core.unready(None));
        if said.is_empty() {
            return;
        }
    }
    // 自己给了地址的用不着配置里的供应商，照实说缺什么、哪里不对。
    if url.trim().is_empty() && core.no_file() {
        left_behind(concat!(own!(), ": "));
    }
    tell_bad_config(core);
    leave(5, &[&said])
}

/// `--timeout` 的时长（写法见 [`fmt::secs`]）是多少秒；0（定成 `alarm(0)` 就是没有时限）、不是这样写的是 `None`。
fn duration(s: &str) -> Option<u32> {
    fmt::secs(s).filter(|&n| n > 0).map(|n| u32::try_from(n).unwrap_or(u32::MAX))
}

/// 不是一段一段来的一份回答，照 [`Show`] 那样写到标准输出：末尾补上换行，直接写到终端的洗掉控制字符。
#[lean]
pub fn whole(mut said: String) -> String {
    if !said.ends_with('\n') {
        said.push('\n');
    }
    let mut buf = String::new();
    if sys::tty(sys::STDOUT) { timeline::washed(&said, false, &mut buf).into() } else { said }
}

/// 标准输入先读这么多，看有没有内容。
const HEAD: usize = 1024;
/// 后面最多再读这么多字节，一共 8 MB（同旧版）：读到的都进日志，没有头的输入不能把硬盘写满。
const REST_MAX: usize = (8 << 20) - HEAD;

/// 从标准输入读一块；头一块以后已经读了 `all` 字节。读不下去的直接退出。
#[lean]
pub fn stdin(all: usize, buf: &mut [u8]) -> usize {
    if all > REST_MAX {
        die(&[tx::INPUT_TOO_BIG.get()]);
    }
    loop {
        match usize::try_from(sys::read(sys::STDIN, buf)) {
            Ok(n) => return n,
            // 起它的程序把标准输入设成了不等的。
            Err(_) if fsx::errno() == sys::EAGAIN => sys::ready(sys::STDIN, false, -1),
            Err(_) => leave(1, &[tx::NO_STDIN.get()]),
        };
    }
}

/// 没有读完的标准输入都先放进 `dir` 里一个没有名字的文件：太长、读不下去、读到一半被结束的，日志里一个字也没有，新的会话也还没有建。
#[lean]
fn spool(dir: &Path) -> std::fs::File {
    let (mut all, mut buf) = (0, [0; 4096]);
    let lost = #[cold] || leave(1, &[&words::told(NO_LOG)]);
    let Ok(mut f) = fsx::mkdir_p(dir).and_then(|_| fsx::nameless(dir)) else { lost() };
    loop {
        let n = stdin(all, &mut buf);
        if n == 0 {
            return f;
        }
        if std::io::Write::write_all(&mut f, &buf[..n]).is_err() {
            lost();
        }
        all += n;
    }
}

/// 输出的三种格式，先后同 `--format` 认的几个词。
const FORMATS: &str = "text\njson\njsonl\n";
const TEXT: usize = 0;
const JSON: usize = 1;
const JSONL: usize = 2;

/// 要停下的信号怎么说；`--timeout` 到了也是一种信号。
fn cut(sig: i32) -> &'static str {
    if sig == sys::SIGALRM { tx::TIMED_OUT.get() } else { tx::INTERRUPTED.get() }
}

/// 用量的几格，先后同 [`Show::used`]。
const USED: &str = apart!("cold", "input\noutput\ncache_read\ncache_write\n");

/// 往标准输出、标准错误写的一头。
struct Show {
    format: usize,
    /// 会话编号：更新里的都是它。
    id: String,
    /// 还没有写到标准输出的。
    out: Vec<u8>,
    /// 回答写到一行的中间。
    open: bool,
    /// 回答直接写到终端：控制字符要洗掉。写到别处的原样交。
    tty: bool,
    /// 用了多少 token：输入、输出、命中缓存的、写进缓存的。
    used: [u64; 4],
    /// 为什么停下：退出码，和写到标准错误的一句。
    stop: Option<(i32, &'static str)>,
    /// 标准输出写不进去了。
    dead: bool,
}

impl Show {
    /// 写不进去的，读它的一方走了就照被 `SIGPIPE` 结束的程序那样退出，什么都不说。
    #[cold]
    fn flush(&mut self) {
        let why = if self.dead { 0 } else { sys::write_all(sys::STDOUT, &self.out) };
        if why != 0 {
            self.dead = true;
            self.stop = Some(match why {
                sys::EPIPE => (141, ""),
                sys::EAGAIN => (3, cut(ev::stopping())),
                _ => (1, tx::NO_STDOUT.get()),
            });
        }
        self.out.clear();
    }

    /// 回答的一段，或者两段中间的换行。
    #[cold]
    #[inline(never)]
    fn say(&mut self, said: &str) {
        self.open = !said.ends_with('\n');
        let mut buf = String::new();
        let said = if self.tty { timeline::washed(said, false, &mut buf) } else { said };
        if self.format == JSON {
            json::esc_inner(said, &mut self.out);
        } else {
            self.out.extend_from_slice(said.as_bytes());
        }
    }

    /// 步骤、结束以前：回答还在一行中间的，换行。
    #[cold]
    fn close(&mut self) {
        if self.open {
            self.say("\n");
        }
        self.flush();
    }

    fn put(&mut self, u: &Update) {
        if self.format == JSONL {
            return wire::write_json(&self.id, u, &mut self.out);
        }
        let text = self.format == TEXT;
        match u {
            Update::AgentMessageChunk { text } => self.say(text),
            Update::ToolCallUpdate { title, status, text: said, .. } => {
                // 停下时正在跑的那一步也报失败，它是被打断的。
                let failed = *status == ToolStatus::Failed && said.is_some() && self.stop.is_none();
                if title.is_some() || failed {
                    self.close();
                }
                if let (true, Some(title)) = (text, title) {
                    note("$ ", &[title]);
                }
                if text && failed {
                    note(tx::STEP_FAILED.get(), &[]);
                }
            }
            // 说到一半断了的，重试时接着说：回答里不加换行，只在终端里另起一行。
            Update::Retry { attempt, limit, message, .. } if text => {
                if self.tty {
                    self.close();
                }
                self.flush();
                note(concat!(own!(), ": "), &[&words::retry(*attempt, *limit, message)]);
            }
            Update::Unseen { message } if text => {
                let mut said = String::new();
                words::unseen(message, &mut said);
                note(concat!(own!(), ": "), &[&said]);
            }
            Update::TurnMeta { usage: u, .. } => {
                for (all, n) in self.used.iter_mut().zip([u.input, u.output, u.cache_read, u.cache_write]) {
                    *all += n;
                }
            }
            _ => {}
        }
    }

    /// 回合结束了（`cut` 是被打断的）：把 `json` 的后半写完，[`Show::stop`] 从此是整件事的结局。
    fn end(&mut self, cut: bool, error: Option<&str>) {
        // `json` 的回答末尾不补换行：交出去的就是模型说的。
        self.open &= self.format != JSON;
        self.close();
        let last = self.stop.filter(|_| cut || self.dead).unwrap_or((error.is_some() as i32, ""));
        if self.format == JSON {
            let o = &mut self.out;
            let failed = #[cold] |o: &mut Vec<u8>| {
                if let Some(e) = error {
                    o.extend_from_slice(b",\"error\":{");
                    rpc::kv(o, "message", e);
                    o.push(b'}');
                }
            };
            o.push(b'"');
            failed(o);
            rpc::kv(o, "reason", match last.0 { 0 => "completed", 1 => "error", _ => "interrupted" });
            o.extend_from_slice(b",\"usage\":{");
            for (i, n) in self.used.into_iter().enumerate() {
                rpc::kn(o, opt::nth(USED, '\n', i), n);
            }
            o.extend_from_slice(b"}}]");
            // 整件事的结局：正常的不写原因（同旧版）。
            failed(o);
            if last.0 != 0 {
                rpc::kv(o, "reason", match last.1 {
                    _ if last.0 == 1 => "error",
                    why if why == tx::TIMED_OUT.get() => "timed_out",
                    why if why == tx::NO_MORE.get() => "max_steps",
                    _ => "interrupted",
                });
            }
            rpc::kn(o, "exit", last.0 as u64);
            o.extend_from_slice(b"}\n");
            self.flush();
        }
        if last.0 == 0 {
            self.count();
        }
        if let Some(e) = error {
            note(concat!(own!(), ": "), &[&words::told(e)]);
        }
        if !self.dead {
            self.stop = Some(last);
        }
    }

    /// `text` 收尾的一行用量（同旧版）；对方一次都没有报的不写。没有正常结束的也不写：叫它的程序常把标准错误的末几行当成出错的原因。
    #[cold]
    fn count(&self) {
        let [input, output, hit, _] = self.used;
        if self.format != TEXT || input + output == 0 {
            return;
        }
        let (mut said, rate) = (String::new(), (hit * 100 + input / 2).checked_div(input).unwrap_or(0));
        tx::COUNTED.put(&[S(&grouped(input)), S(&grouped(hit)), S(&(grouped(rate) + "%")), S(&grouped(output))], &mut said);
        note("", &[&said]);
    }
}

/// 三位一个逗号。
#[lean]
fn grouped(n: u64) -> String {
    let mut out = String::new();
    fmt::num(n, &mut out);
    let mut at = out.len();
    while at > 3 {
        at -= 3;
        out.insert(at, ',');
    }
    out
}

/// 会话选过的模型 `from` 不能用了，换成了默认的，或者没有默认的可以换：说给人看的那一句。
#[lean]
pub fn replaced(core: &Core, from: &str, s: crate::core::SessionId) -> String {
    let (mut said, n) = (String::new(), core.model(s).1);
    if core.chosen(s).0.is_empty() {
        tx::REPLACED_NONE.put(&[S(from)], &mut said);
        // 只有界面里有 `/model`；别处接着说的是没有设置模型、去哪里设置。
        return said + if words::SETTINGS.load(Relaxed) == 2 { tx::PICK_ONE.get() } else { "" };
    }
    tx::REPLACED.put(&[S(from), S(if n > 0 { words::tier(n) } else { core.chosen(s).0 })], &mut said);
    said
}

/// 模型少了什么、发不了请求的，说清楚再退出。没有给会话的看默认的模型。
#[cold]
fn ready(core: &Core, s: Option<crate::core::SessionId>) {
    let why = core.unready(s);
    if !why.is_empty() {
        leave(5, &[&words::told(&why)]);
    }
}

/// `--file` 的一个文件不在，或者不是文件。
#[cold]
fn bad_file(f: &Path) -> ! {
    let mut why = String::new();
    tx::NO_FILE.put(&[S(&f.to_string_lossy())], &mut why);
    leave(1, &[&why])
}

/// `mi ask`：开（或接着）一个会话、说一句话，回合结束后退出。退出码见 `docs/命令行.md`。
#[cold]
#[inline(never)]
pub fn ask(a: Args) -> ! {
    let [session, preset, _, timeout, system, steps, cd, _, model, ..] = a.val;
    let format = WAITING.load(Relaxed) as usize;
    let limit = match timeout.map(duration) {
        Some(None) => die(&[tx::BAD_TIME.get()]),
        limit => limit.flatten(),
    };
    let steps = match steps.map(fmt::parse_u64) {
        None => 0,
        Some(Some(n)) if n > 0 => u32::try_from(n).unwrap_or(u32::MAX),
        _ => die(&[tx::BAD_STEPS.get()]),
    };
    let here = #[cold] || std::env::current_dir().unwrap_or_else(|_| leave(1, &[tx::NO_CWD.get()]));
    // 相对的路径照敲命令时的目录，不跟着 `--cd` 换。
    let files: Vec<_> = a.files.iter().map(#[cold] |f| here().join(f)).collect();
    if cd.is_some_and(|dir| fsx::enter(Path::new(dir)).is_err()) {
        die(&[tx::BAD_DIR.get()]);
    }
    let (mut core, old) = (Core::open(&mut env::host, &mut item), a.old());
    if core.no_file() && !a.rescue {
        left_behind(concat!(own!(), ": "));
    }
    // 界面里改用无功能，说一声；这里没有人看着，回答不会是要的那一种。
    if core.no_default() && !old && preset.is_none() && !a.rescue {
        die(&[tx::NO_DEFAULT.get()]);
    }
    core.choose(model, system, a.ephemeral || a.rescue);
    words::SETTINGS.store(!a.rescue as u8, Relaxed);
    if a.rescue {
        rescue(&a, &mut core);
    }
    tell_bad_config(&core);
    // 接着的会话可能自己选过模型：读完了才知道，见下面。
    if !old {
        ready(&core, None);
    }
    // 先看文件在不在，再读标准输入：管道那头可能很久才写完。
    if let Some(f) = files.iter().find(#[cold] |f| !f.is_file()) {
        bad_file(f)
    }
    // 标准输入的头一块先读来：没有内容的不开会话。写了消息又没有写 `-` 的不读：起它的程序常留着一根不关的管道。
    let (mut io, mut n, mut said) = ([0; HEAD], 0, a.words);
    let mut more = a.dash || said.is_empty() && !sys::tty(sys::STDIN);
    while more && n < io.len() {
        let got = stdin(0, &mut io[n..]);
        (n, more) = (n + got, got > 0);
    }
    // 切在一个字中间的尾巴，和后面的一起读。
    let have = if more { fmt::torn(&io[..n]) } else { 0 };
    let piped = String::from_utf8_lossy(&io[..n - have]);
    let some = more || !piped.trim().is_empty();
    if !some && said.trim().is_empty() {
        die(&[tx::NO_MESSAGE.get()]);
    }
    for f in &files {
        let name = f.to_string_lossy();
        let gap = if said.is_empty() { "" } else { " " };
        fmt::put(&mut said, &[gap, &super::clip::quoted(&name)]);
    }
    if some {
        if !said.is_empty() {
            said.push_str("\n\n");
        }
        said.push_str(&piped);
    }
    io.copy_within(n - have..n, 0);
    let mut lp = Loop::new();
    #[cfg(any(target_os = "macos", target_os = "android"))]
    super::heap::mind(&mut lp);
    // 要停下的几种信号等说完再接：在那以前没有要收尾的，照系统的办法直接结束。
    if !lp.signals(&[sys::SIGCHLD]) {
        die(&[tx::NO_SIGNALS.get()]);
    }
    let sid = opened(match preset {
        _ if old => resume(&mut core, session, &mut lp),
        Some(name) => fresh(&mut core, &here(), name, true),
        _ => core.new_session(&here()),
    });
    core.single_turn(sid, steps);
    let mut show = Show { format, id: core.id(sid).to_owned(), out: Vec::new(), open: false, tty: format == TEXT && sys::tty(sys::STDOUT), used: [0; 4], stop: None, dead: false };
    if format == JSON {
        show.out.push(b'{');
        rpc::kv(&mut show.out, "session", &show.id);
        show.out.extend_from_slice(b",\"turns\":[{\"text\":\"");
    }
    let mut events: Vec<Event> = Vec::new();
    let (mut asked, mut over, mut cut_off) = (false, false, false);
    core.hosts = true;
    while !over {
        // 会话读完了才说。
        if !asked && !core.loading(sid) {
            asked = true;
            let from = if old { core.replaced(sid) } else { String::new() };
            if !from.is_empty() {
                note(concat!(own!(), ": "), &[&replaced(&core, &from, sid)]);
            }
            ready(&core, Some(sid));
            if core.still_thinks(sid) {
                note(concat!(own!(), ": "), &[tx::ALWAYS_THINKS.get()]);
            }
            // 不留在硬盘上的会话没有目录：直接读。
            let near = more && fsx::whole_input((REST_MAX + HEAD) as u64);
            let rest = if more && !near { core.log(sid).data().map(spool) } else { None };
            // 读得比硬盘写得快的，等它。
            let mut read = #[cold] |all: usize, buf: &mut [u8]| {
                if disk::full() {
                    disk::wait();
                }
                match &rest {
                    Some(f) => fsx::read_some(f, buf, all as u64, true, false).unwrap_or_else(|_| leave(1, &[tx::NO_STDIN.get()])),
                    None => stdin(all, buf),
                }
            };
            // 终端关了（SIGHUP）也照打断办：正在跑的命令要杀掉、回合要记下结束，不能留给系统直接把进程收走。
            let all = [sys::SIGINT, sys::SIGTERM, sys::SIGALRM, sys::SIGHUP];
            // 用 `nohup` 起的，终端关了接着跑。
            let all = &all[..all.len() - sys::ignored(sys::SIGHUP) as usize];
            // 不用再等标准输入的，写日志以前就接：写到一半被打断，会留下打不开的会话。还要读的等读完，不然停不下来。
            let still = more && !near && rest.is_none();
            if !still {
                lp.signals(all);
            }
            core.ask(sid, &said, more.then_some(&mut log::More { buf: &mut io, have, read: &mut read }), &mut lp);
            WAITING.store(TEXT as u8, Relaxed);
            if still {
                lp.signals(all);
            }
            if let Some(s) = limit {
                sys::alarm(s);
            }
            split::settled();
        }
        events.clear();
        lp.wait(&mut events);
        for &e in &events {
            let why = match e.token {
                INT | TERM | HUP | ALRM => cut((e.token & 0xFF) as i32),
                _ => {
                    core.on_event(e, &mut lp, &mut #[cold] |s, u| {
                        // 来了信才打开的，不是这一次问的。
                        if s != sid {
                            return;
                        }
                        show.put(u);
                        if let Update::TurnEnd { stop, error } = u {
                            if *stop == StopReason::MaxRequests {
                                show.stop.get_or_insert((3, tx::NO_MORE.get()));
                            }
                            show.end(*stop != StopReason::EndTurn, *error);
                            over = true;
                        }
                    });
                    continue;
                }
            };
            show.stop.get_or_insert((3, why));
            cut_off = true;
            core.cancel(sid, &mut lp);
        }
        // 这一轮事件攒下的一次写出去。写不进去的停下。
        let going = show.stop.is_none();
        if asked {
            show.flush();
        }
        if going && show.stop.is_some() && !over {
            core.cancel(sid, &mut lp);
        }
    }
    if let Some(said) = core.looked().filter(|s| !s.is_empty()) {
        note(concat!(own!(), ": "), &[&words::told(&said)]);
    }
    if show.stop.is_some_and(|s| s.0 == 0) {
        cut_off |= linger(&mut core, sid, &mut lp);
    }
    see_off(&mut core, &mut lp, cut_off);
    if std::env::var_os(own!("STATS")).is_some() {
        let mut s = String::from("wakes ");
        fmt::num(lp.wakes, &mut s);
        note(&s, &[" session ", &show.id]);
    }
    let (code, why) = show.stop.unwrap_or_default();
    // 取模型资料的进程还没完的，不留下它。
    drop(core);
    leave(code, if why.is_empty() { &[] } else { core::slice::from_ref(&why) })
}

/// 回答印完了，最早几轮的摘要还在写的，等它记进日志再退出；有人在看的说一声。要停下的几种信号、`--timeout` 到了都不再等，这一次照样算成功，
/// 交回是不是。
#[lean]
fn linger(core: &mut Core, sid: SessionId, lp: &mut Loop) -> bool {
    let (mut events, mut told) = (Vec::new(), false);
    // 下面让开以后，`Ctrl+C` 还要到得了。
    #[cfg(target_os = "macos")]
    let _held = door::own_tty();
    while core.linger(sid, lp) {
        if !told {
            told = true;
            if sys::tty(sys::STDERR) {
                note(concat!(own!(), ": "), &[tx::LINGERS.get()]);
            }
            // 没有要写的了：接在管道后面的这就读到头，不用陪着等。
            door::step_aside();
        }
        events.clear();
        lp.wait(&mut events);
        for &e in &events {
            if matches!(e.token, INT | TERM | HUP | ALRM) {
                return true;
            }
            super::acp::heed(core, e, lp, None);
        }
    }
    false
}

/// 它给关着的会话发过信，在这里打开了：等它们做完再退出，循环、定时不等。`stop`、要停下的几种信号、`--timeout` 到了的不等，有计划地停下，下次打开接着做。
/// 退出码照样只看自己的那一回合。
#[lean]
fn see_off(core: &mut Core, lp: &mut Loop, mut stop: bool) {
    let (mut events, mut told) = (Vec::new(), false);
    #[cfg(target_os = "macos")]
    let _held = door::own_tty();
    while !stop && (core.astir(false, lp) || !core.retire(lp)) {
        if !told {
            told = true;
            if sys::tty(sys::STDERR) {
                note(concat!(own!(), ": "), &[tx::OTHERS_WORK.get()]);
            }
            door::step_aside();
        }
        events.clear();
        lp.wait(&mut events);
        for &e in &events {
            if matches!(e.token, INT | TERM | HUP | ALRM) {
                stop = true;
            } else {
                super::acp::heed(core, e, lp, None);
            }
        }
    }
    core.set_down(lp);
}

const INT: u32 = ev::SIGNAL | sys::SIGINT as u32;
const TERM: u32 = ev::SIGNAL | sys::SIGTERM as u32;
const HUP: u32 = ev::SIGNAL | sys::SIGHUP as u32;
const ALRM: u32 = ev::SIGNAL | sys::SIGALRM as u32;

#[cfg(test)]
mod tests {
    use super::super::tui::words;
    use super::*;

    fn said(line: u32, key: &str, why: Why) -> String {
        let mut out = String::new();
        bad_config(&Bad { line, key: key.into(), why }, &mut out);
        out
    }

    /// 界面的几组一行写几格的读不懂，要说；MCP 服务的归别的程序读，不说。
    #[test]
    fn a_group_with_several_cells_on_one_line_is_not_taken_silently() {
        for group in ["tui", "color", "icon", "keys", "pulse"] {
            assert_eq!(item(1, &[group, ".{"].concat(), "{ a = 1, b = 2 }"), Err(Why::Unknown), "{group}");
            assert_eq!(item(1, &[group, ".a"].concat(), "1"), Ok(()), "{group}");
        }
        assert_eq!(item(1, "mcp.a.env.{", "{ A = \"1\", B = \"2\" }"), Ok(()));
    }

    #[test]
    fn a_wrong_item_is_said_with_its_line_and_how_to_write_it() {
        assert_eq!(said(12, "tui.max_rowz", Why::Unknown), "已忽略 config.toml 第 12 行：tui.max_rowz 不是有效的配置项");
        assert_eq!(said(3, "vision", Why::Value(Kind::Flag)), "已忽略 config.toml 第 3 行：vision 应为 true 或 false");
        assert_eq!(said(4, "context", Why::Value(Kind::Num(0, 100))), "已忽略 config.toml 第 4 行：context 应为 0 到 100 的整数");
        assert_eq!(said(4, "jobs.max_running", Why::Value(Kind::Time(5400))), "已忽略 config.toml 第 4 行：jobs.max_running 应为 \"30m\" 或 \"2h\" 形式的时长，最长 \"90m\"");
        assert_eq!(said(5, "color.accent", Why::Value(Kind::Color)), "已忽略 config.toml 第 5 行：color.accent 应为 \"#7aa2f7\" 或 \"none\"，引号不能省略");
        assert_eq!(said(8, "tool.hidden_env", Why::Words), "已忽略 config.toml 第 8 行：tool.hidden_env 应为以空格分隔的单词，只能包含英文字母、数字和下划线");
        assert_eq!(said(9, "request.user_agent", Why::Ascii), "已忽略 config.toml 第 9 行：request.user_agent 只能包含英文字母、数字和英文符号");
        assert_eq!(said(10, "tool.shell", Why::Program), "已忽略 config.toml 第 10 行：tool.shell 指定的程序不存在，请填写完整路径或 PATH 中的程序名");
        assert_eq!(said(11, "keys.stash", Why::Value(Kind::Key(0))), "已忽略 config.toml 第 11 行：keys.stash 应为 \"ctrl+l\" 形式的按键，最多三个，以空格分隔");
        assert_eq!(said(12, "keys.stash", Why::Fixed), "已忽略 config.toml 第 12 行：keys.stash 不能使用输入文字的按键或功能固定的按键");
        assert_eq!(said(12, "keys.background_stop", Why::Shift), "已忽略 config.toml 第 12 行：keys.background_stop 的符号应直接填写，例如 \"!\"；Shift 只能与字母组合");
        assert_eq!(said(13, "keys.quit", Why::Rare), "已忽略 config.toml 第 13 行：keys.quit 至少需要一个 Ctrl 与字母的组合，例如 \"ctrl+q\"");
        for (rule, key, how) in [
            (words::ICON, "icon.tool", " 应为一个单列宽度的字符，例如 \"$\""),
            (words::EACH, "icon.spinner", " 只能包含单列宽度的字符，例如 \"⠋⠙⠹⠸\""),
            (words::THREE, "icon.bullets", " 应为三个单列宽度的字符，例如 \"▪•◦\""),
            (words::LINE, "icon.separator", " 不能为空或包含控制字符"),
            (words::TIP, "tui.home_tip", " 不能为空或包含控制字符"),
            (words::BRACES, "tui.home_tip", " 的花括号中只能填写按键，例如 {keys.stash}"),
            (words::TIPS, "tui.tips", " 以 | 分隔的每一段都不能为空或包含控制字符"),
            (words::WORDS, "pulse.words", " 以 | 分隔的词至少需要两个不同的，且不能为空或包含控制字符"),
            (words::SET, "tui.icons", " 应为 \"nerd\" 或 \"plain\""),
        ] {
            assert_eq!(said(14, key, Why::Value(Kind::Text(rule))), format!("已忽略 config.toml 第 14 行：{key}{how}"));
        }
        assert_eq!(said(6, "url", Why::Quote), "已忽略 config.toml 第 6 行：url 的引号格式错误");
        assert_eq!(said(7, "profile.name", Why::Escape), "已忽略 config.toml 第 7 行：profile.name 包含不支持的转义，反斜杠应写为 \\\\");
        assert_eq!(said(7, "", Why::Line), "已忽略 config.toml 第 7 行：格式错误，应为「键 = 值」或「[分组]」");
        assert_eq!(said(0, "config.toml", Why::File(0)), "无法读取 config.toml（不是 UTF-8 编码），已使用默认值");
        assert_eq!(said(0, "prompt.md", Why::File(13)), "无法读取 prompt.md（权限不足），不发送系统提示");
    }

    #[test]
    fn a_length_of_time_is_a_whole_number_and_a_unit() {
        for (s, n) in [("30", 30), ("1s", 1), ("30s", 30), ("10m", 600), ("1h", 3600), ("4294967296", u32::MAX), ("18446744073709551615h", u32::MAX)] {
            assert_eq!(duration(s), Some(n), "{s}");
        }
        for s in ["", "0", "0s", "0m", "00h", "0.5", "0.5s", "500ms", "s", "-5", "+5", "1.5h", "5 m", "5d", "5M", "1h30m", "五分", "5分", "18446744073709551616"] {
            assert_eq!(duration(s), None, "{s}");
        }
    }

    #[test]
    fn the_command_line_is_read_as_the_docs_say() {
        let read = |line: &[&str]| {
            let list: Vec<String> = line.iter().map(|s| s.to_string()).collect();
            let a = args(&list);
            assert_eq!((a.bare, a.ephemeral, a.rescue), (line.contains(&"--bare"), line.contains(&"--ephemeral"), line.contains(&"--rescue")));
            let given: Vec<String> = a.val.iter().enumerate().filter_map(|(k, v)| v.map(|v| format!("{}={v}", opt::nth(NAMES, '\n', k)))).chain(a.files.iter().map(|f| format!("--file={f}"))).collect();
            (a.ask, given.join(" "), a.words, a.dash)
        };
        let (none, id) = (String::new(), "--resume=id".to_owned());
        assert_eq!(read(&[]), (false, none.clone(), "".into(), false));
        for line in [&["--preset", "我的😀"][..], &["--preset=我的😀"], &["ask", "--preset", "我的😀"]] {
            assert_eq!(read(line).1, "--preset=我的😀");
        }
        assert_eq!(read(&["--bare"]), (false, "--preset=bare".into(), "".into(), false));
        for name in ["--resume", "-r", "--session", "-s"] {
            assert_eq!(read(&[name, "id"]), (false, id.clone(), "".into(), false));
            assert_eq!(read(&["ask", &format!("{name}=id"), "审"]), (true, id.clone(), "审".into(), false));
        }
        for (line, old) in [(&["-c"][..], true), (&["--continue"], true), (&["ask", "审", "-c"], true), (&["-r", "id"], true), (&["ask", "审", "--", "-c"], false), (&["--bare"], false)] {
            let list: Vec<String> = line.iter().map(|s| s.to_string()).collect();
            assert_eq!(args(&list).old(), old, "{line:?}");
        }
        assert_eq!(read(&["ask", "审", "一下😀", "a=b"]), (true, none.clone(), "审 一下😀 a=b".into(), false));
        assert_eq!(read(&["ask", "-", "审"]), (true, none.clone(), "审".into(), true));
        assert_eq!(read(&["ask", "审", "-s", "id"]), (true, id.clone(), "审".into(), false));
        assert_eq!(read(&["ask", "--format=json", "--timeout", "5m", "--session", "-"]), (true, "--resume=- --format=json --timeout=5m".into(), "".into(), false));
        assert_eq!(read(&["ask", "--bare", "审", "--model=供应商/a=b", "--system-prompt", "--bare 是什么", "--ephemeral"]), (true, "--preset=bare --system-prompt=--bare 是什么 --model=供应商/a=b".into(), "审".into(), false));
        // 短的选项，值可以连着写。
        for line in [&["ask", "-C", "目录=😀", "审"][..], &["ask", "-C目录=😀", "审"], &["ask", "-C=目录=😀", "审"], &["ask", "审", "--cd", "目录=😀"], &["ask", "--cd=目录=😀", "审"]] {
            assert_eq!(read(line), (true, "--cd=目录=😀".into(), "审".into(), false), "{line:?}");
        }
        for line in [&["-rid"][..], &["-sid"], &["-r=id"]] {
            assert_eq!(read(line).1, id, "{line:?}");
        }
        assert_eq!(read(&["ask", "--file", "甲 😀", "审", "--file=乙=1", "--max-steps", "3"]), (true, "--max-steps=3 --file=甲 😀 --file=乙=1".into(), "审".into(), false));
        assert_eq!(read(&["ask", "--yes", "审", "help", "reload"]), (true, none.clone(), "审 help reload".into(), false));
        // `--` 以后的都是消息，不管长什么样。
        assert_eq!(read(&["ask", "--", "-5", "-", "--", "--format"]), (true, none.clone(), "-5 - -- --format".into(), false));
        assert_eq!(read(&["ask", "ask"]), (true, none.clone(), "ask".into(), false));
        assert_eq!(read(&["-s", "id", "ask", "审"]), (true, id.clone(), "审".into(), false));
        // 应急模式：界面和 `ask` 都认，写在哪里都一样。
        assert_eq!(read(&["--rescue"]), (false, none.clone(), "".into(), false));
        let given = "--model=模型😀 --base-url=http://a/v1=b --api=openai-chat".to_owned();
        assert_eq!(read(&["--api=openai-chat", "--model", "模型😀", "--rescue", "--base-url", "http://a/v1=b"]), (false, given.clone(), "".into(), false));
        assert_eq!(read(&["--rescue", "--model=模型😀", "ask", "--base-url=http://a/v1=b", "修", "--api", "openai-chat"]), (true, given, "修".into(), false));
    }

    #[test]
    fn a_mistyped_name_is_answered_with_the_nearest_one() {
        for (typed, ask, want) in [
            ("--formt", true, Some("--format")), ("--formt=json", true, Some("--format")), ("-format", true, Some("--format")), ("--timeo", true, Some("--timeout")), ("--system", true, Some("--system-prompt")),
            ("--sesion", false, Some("--session")), ("--resme", true, Some("--resume")), ("--bare=1", true, Some("--bare")), ("--dc", true, None), ("--c", true, Some("--cd")), ("--nope", true, None), ("--表情😀", true, None), ("--", true, None), ("-x", true, None),
            // 打开界面的不提只有 `ask` 认的；选项不说成命令。
            ("--versoin", false, Some("--version")), ("versoin", false, Some("version")), ("conf", false, Some("config")), ("--versoin", true, None), ("--version", true, Some("--session")), ("--format", false, None), ("--formt", false, None), ("--presets", false, Some("--preset")), ("akk", false, Some("ask")), ("as", false, Some("ask")), ("ak", false, Some("ask")), ("relod", false, Some("reload")), ("shellh", false, Some("shellhook")),
            ("说", false, None), ("帮我看看", false, None), ("a", false, None), ("reload", false, None),
        ] {
            assert_eq!(near(typed, ask), want, "{typed} {ask}");
        }
    }

    #[test]
    fn a_number_has_a_comma_every_three_digits() {
        assert_eq!([0, 999, 1830, 12_345, 1_000_000].map(grouped), ["0", "999", "1,830", "12,345", "1,000,000"]);
    }

    #[test]
    fn the_usage_and_the_docs_name_every_option() {
        let first = |k: usize| [tx::USAGE.at(0).get(), "\n", tx::USAGE.at(k).get(), "\n"].concat();
        assert!(usage(ALL).starts_with(&first(1)) && !usage(ALL).contains(tx::USAGE_INPUT.at(0).get()));
        assert!(usage(ASKS).starts_with(&[&*first(ASKS), "\n", tx::USAGE_INPUT.at(0).get()].concat()) && first(ASKS).contains("  mi ask "));
        assert!(usage(RELOADS) == first(RELOADS) && first(RELOADS).contains("  mi reload "));
        assert!(usage(ACP) == first(ACP) && first(ACP).contains("  mi acp "));
        assert!(usage(VERSIONS).starts_with(&first(VERSIONS)) && first(VERSIONS).contains("  mi version, -V, --version "));
        for name in NAMES.lines().filter(|n| n.starts_with("--") && n.len() > 2 && !matches!(*n, "--help" | "--version")) {
            // 每一页只写那时认的。
            let k = opt::index(NAMES, b'\n', name).unwrap();
            for page in [ALL, ASKS] {
                let page_has = usage(page).split("\n\n").last().unwrap().lines().any(|l| l.split(' ').find(|w| w.starts_with("--")) == Some(name) || l.contains(&format!("或 {name}")));
                assert_eq!(page_has, fits(k, page == ASKS), "{name} {page}");
            }
            assert!((0..tx::USAGE_OPTIONS.len()).any(|i| tx::USAGE_OPTIONS.at(i).get().split(' ').any(|w| w == name)), "{name}");
            assert!(include_str!("../../docs/命令行.md").contains(&format!("`{name}")), "{name}");
        }
    }

    #[test]
    fn a_key_name_is_washed_and_cut_before_it_is_shown() {
        assert_eq!(said(1, "a\u{1b}]0;标题\u{7}b\u{1b}[31m\u{9b}1mc\u{0}\u{7f}😀", Why::Unknown), "已忽略 config.toml 第 1 行：abc😀 不是有效的配置项");
        let long = said(1, &"键😀".repeat(100_000), Why::Unknown);
        let name = long.strip_prefix("已忽略 config.toml 第 1 行：").unwrap().strip_suffix(tx::BAD_UNKNOWN.get()).unwrap();
        assert!(name.ends_with('…') && text::width(name) <= KEY_W, "{name}");
    }
}
