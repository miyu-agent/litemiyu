//! 技能：一个文件夹一个，里面的 `SKILL.md` 开头写着名字和一句说明，后面是正文。程序只告诉 AI 有哪几个、各在哪里，AI 用得上时自己用命令读正文。属于 core 层。
//!
//! 用户自己的在配置目录的 `skills/`；打开了 `skills.agents_dir` 的，再读 `~/.agents/skills`；最后是宿主自带的一个（[`Conf::shipped`](super::conf::Conf)），写在缓存
//! 目录里。同名的，前面的算数。给模型看的字、名字的规则照旧版；和旧版不同的几处见 DESIGN.md。什么时候带、带过没有，见 [`super::session`] 的 `memo`。
//!
//! 每个回合走一次，多半在临时的线程里（`ask` 就地读）：标着 [`boot`]，用完由会话放掉。

use std::path::{Path, PathBuf};

use super::conf::Conf;
use super::memory::plain;
use super::tools::{Arg::S, fill};
use super::{opt, preset};
use crate::base::split::{boot, lean};
use crate::base::{disk, fmt, fsx};

/// 每个文件只读开头这么多，正文不读；说明至多几个字，名字至多几个字节。
const MOST: u64 = 16 << 10;
const ABOUT: usize = 1024;
const NAME: usize = 64;
const FILE: &str = "SKILL.md";
/// 自带的原文里，用户放技能的文件夹写成这样。
const PLACE: &str = "{skills}";

/// 交给模型的完整列表，照头一行认；一个都没有了的；中途变了的，包在一对标签里。
pub const OPEN: &str = "Skills you can use, each with its instructions in the file:\n";
pub const NONE: &str = "No skills are available now.\n";
pub const CHANGED: &str = "<skills-changed>\n";
pub const CLOSE: &str = "</skills-changed>\n";

/// 为什么不能用。
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Bad {
    /// 没有 `---` 包着的开头。
    Head,
    /// 名字和文件夹的名字都不合规则。
    Name,
    /// 没有说明。
    About,
    /// 读不了；开头不是 UTF-8 的也是。
    Read,
    /// 前面已经有一个叫这个名字的。
    Twice,
}

/// 找到的一个。
pub struct Skill {
    pub name: String,
    /// 给模型看的一句说明。
    pub about: String,
    pub path: PathBuf,
    /// 只许人点名用的，不列。
    pub hidden: bool,
    pub bad: Option<Bad>,
}

/// 到哪里找、哪些不要。会话照配置和自己的预设填好，交给读的线程。
#[derive(Default)]
pub struct Search {
    /// 用户自己的几处，照先后。
    pub places: Vec<PathBuf>,
    /// 自带的那一个的原文和缓存目录；没有的是空的。
    pub shipped: &'static str,
    pub cache: PathBuf,
    /// 会话还没有带过列表：自带的那一份核对一遍，换了版本的写成现在的。
    pub fresh: bool,
    /// 硬盘上什么都不留的：自带的不写，原来就有的才列。
    pub ephemeral: bool,
    /// 全局关掉的，一行一个；会话记着的预设，见 [`preset::skill`]。
    pub muted: String,
    pub preset: String,
}

/// 到哪几处找用户的：他自己的文件夹 `own`；打开了 [`opt::AGENTS_DIR`] 的，再加家目录里几个程序共用的那一个。
#[boot("turn")]
#[inline]
pub fn places(own: &Path, home: Option<&Path>) -> Vec<PathBuf> {
    let mut places = vec![own.to_path_buf()];
    if let Some(home) = home
        && opt::AGENTS_DIR.get() > 0
    {
        places.push(home.join(".agents/skills"));
    }
    places
}

/// 能用的几个写成给模型看的列表；一个都没有的是 [`NONE`]。没有关掉、却写坏了的，名字交进 `odd`，每个后面一个 `/`；重名的有另一个可用，不算。
#[boot("turn")]
#[inline(never)]
pub fn list(s: &Search, odd: &mut String) -> String {
    // 用户自己的那一处在不在，写自带的时候也要知道：只看一次。
    let (mut all, mut mine) = (Vec::new(), false);
    for (i, place) in s.places.iter().enumerate() {
        mine |= look(place, &mut all) && i == 0;
    }
    all.retain(|k| {
        k.bad.is_none() || {
            (#[cold] || {
                if k.bad != Some(Bad::Twice) && on(s, &k.name) {
                    fmt::put(odd, &[&k.name, "/"]);
                }
            })();
            false
        }
    });
    #[cfg(any(target_os = "android", test, feature = "testing", phone))]
    bundled(&s.cache, s.shipped, &mut all);
    // 自己写了一个同名的，不用自带的；关掉的也不用写进去。
    if let Ok(mut own) = head(s.shipped, "")
        && on(s, &own.name)
        && all.iter().all(|k| k.name != own.name)
    {
        let dir = s.cache.join("skills").join(&own.name);
        own.path = dir.join(FILE);
        let there = fsx::kind(&dir, FILE, true) != 0;
        if !s.ephemeral && (s.fresh || !there) {
            ship(&own.path, s, mine);
        }
        if there || !s.ephemeral {
            put(&mut all, own);
        }
    }
    let mut out = String::new();
    for k in all.iter() {
        if k.hidden || !on(s, &k.name) {
            continue;
        }
        if out.is_empty() {
            out.push_str(OPEN);
        }
        out.push_str(&fill("- %: % (%)\n", &[S(&k.name), S(&plain(Path::new(&k.about))), S(&plain(&k.path))]));
    }
    if out.is_empty() { NONE.into() } else { out }
}

/// 叫 `name` 的开着：配置和会话的预设都没有关掉它。
#[boot("turn")]
#[inline(never)]
fn on(s: &Search, name: &str) -> bool {
    let mut muted = &*s.muted;
    while let Some((one, more)) = muted.split_once('\n') {
        if one == name {
            return false;
        }
        muted = more;
    }
    preset::skill(&s.preset, name)
}

/// 手机应用随应用带的几个，它放在缓存目录里，自带的那一个旁边；读得懂的加进 `all`，用户有同名的用用户的。
#[cfg(any(target_os = "android", test, feature = "testing", phone))]
#[cold]
#[inline(never)]
fn bundled(cache: &Path, shipped: &str, all: &mut Vec<Skill>) {
    let (dir, mut more) = (cache.join("skills"), Vec::new());
    look(&dir, &mut more);
    let own = head(shipped, "").map_or(PathBuf::new(), #[cold] |own| dir.join(own.name).join(FILE));
    for one in more {
        if one.bad.is_none() && one.path != own && !all.iter().any(#[cold] |k| k.bad.is_none() && k.name == one.name) {
            put(all, one);
        }
    }
}

/// 照名字排好的 `all` 里加一个；同名的排在后面。
#[boot("turn")]
#[inline(never)]
fn put(all: &mut Vec<Skill>, one: Skill) {
    let mut at = all.len();
    // 先留好地方：`push` 要不够的时候叫的那一个，编译器和排着的话的并成一份，在少用的一段里。
    all.reserve(1);
    all.push(one);
    while at > 0 && all[at - 1].name > all[at].name {
        all.swap(at - 1, at);
        at -= 1;
    }
}

/// `places` 里的每一个技能，照名字排，读不成的也在里面。
#[boot("turn")]
#[inline(never)]
pub fn find(places: &[PathBuf]) -> Vec<Skill> {
    let mut all = Vec::new();
    places.iter().for_each(|place| _ = look(place, &mut all));
    all
}

/// `place` 里的几个放进 `all`；交回有没有这个文件夹。
#[boot("turn")]
#[inline(never)]
fn look(place: &Path, all: &mut Vec<Skill>) -> bool {
    // 多半没有：标准库列目录的那一套不用载入。
    let there = fsx::kind(place, "", true) == fsx::DIR;
    if there {
        each(place, all);
    }
    there
}

#[cold]
#[inline(never)]
fn each(place: &Path, all: &mut Vec<Skill>) {
    let mut names: Vec<String> = std::fs::read_dir(place).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| !n.starts_with('.')).collect();
    names.sort_unstable();
    for name in names {
        let mut dir = place.join(&name);
        // 断了的链接（文件夹的、文件的）留着，下面读不成，说出来：放的时候是有的。
        let (is, own) = (fsx::kind(place, &name, true), fsx::kind(place, &name, false));
        if if is == 0 { own == 0 } else { is != fsx::DIR || fsx::kind(&dir, FILE, false) == 0 } {
            continue;
        }
        // 是链接的，写它指着的：AI 照这条路径找得到旁边的文件。
        if own != fsx::DIR {
            dir = fsx::real(dir);
        }
        let path = dir.join(FILE);
        let raw = fsx::start(&path, MOST);
        // 截在一个字中间的不算坏。
        let (text, odd) = match core::str::from_utf8(&raw) {
            Ok(text) => (text, false),
            Err(e) => (core::str::from_utf8(&raw[..e.valid_up_to()]).unwrap_or(""), e.error_len().is_some()),
        };
        let mut one = match head(text, &name) {
            Ok(one) => one,
            Err(why) => Skill { name, about: String::new(), path: PathBuf::new(), hidden: false, bad: Some(if text.is_empty() || odd && why == Bad::Head { Bad::Read } else { why }) },
        };
        one.path = path;
        if one.bad.is_none() && all.iter().any(|k| k.bad.is_none() && k.name == one.name) {
            one.bad = Some(Bad::Twice);
        }
        put(all, one);
    }
}

/// 自带的那一份不是现在的样子，就交给写盘线程写：原文里的 [`PLACE`] 换成用户放技能的文件夹，它已经有了的（`mine`）解开链接。不等它写完：硬盘再忙，这一句
/// 话也照样发得出去；AI 要读它，是模型回答以后的事。没写成的，下一个回合再写。
#[boot("turn")]
#[inline(never)]
fn ship(path: &Path, s: &Search, mine: bool) {
    let mut own = s.places.first().cloned().unwrap_or_default();
    if mine {
        own = fsx::real(own);
    }
    // 标准库的替换在少用的那一段里。
    let (own, mut text, mut rest) = (own.to_string_lossy(), String::new(), s.shipped);
    while let Some(at) = fmt::find(rest.as_bytes(), PLACE.as_bytes()) {
        fmt::put(&mut text, &[&rest[..at], &own]);
        rest = &rest[at + PLACE.len()..];
    }
    text.push_str(rest);
    if fsx::start(path, 2 * MOST) != text.as_bytes() {
        disk::replace(path.into(), text.into(), true);
    }
}

/// 一份 `SKILL.md` 里 `---` 包着的开头。
#[boot("turn")]
#[inline]
fn front(text: &str) -> Result<&str, Bad> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let (mut at, mut from) = (0, None);
    loop {
        let line = text[at..].split_inclusive('\n').next().ok_or(Bad::Head)?;
        let mark = line.trim_end() == "---";
        match from {
            Some(from) if mark => return Ok(&text[from..at]),
            None if !mark => return Err(Bad::Head),
            None => from = Some(line.len()),
            _ => {}
        }
        at += line.len();
    }
}

/// 一份 `SKILL.md` 的开头，`dir` 是文件夹的名字：没有写名字、写错了的用它。
#[boot("turn")]
#[inline(never)]
fn head(text: &str, dir: &str) -> Result<Skill, Bad> {
    let head = front(text)?;
    let name = field(head, "name", false).filter(|n| good(n)).or_else(|| Some(dir.to_owned()).filter(|n| good(n))).ok_or(Bad::Name)?;
    let mut about = field(head, "description", false).filter(|a| !a.is_empty()).ok_or(Bad::About)?;
    about.truncate(fmt::first(&about, ABOUT).len());
    let hidden = field(head, "disable-model-invocation", false).is_some_and(|v| v.eq_ignore_ascii_case("true"));
    Ok(Skill { name, about, path: PathBuf::new(), hidden, bad: None })
}

/// 小写字母、数字，中间可以用单个的 `-` 隔开。
#[boot("turn")]
fn good(name: &str) -> bool {
    name.len() <= NAME && name.split('-').all(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()))
}

/// 开头里 `key` 写着的一句字，并成一行；`deep` 的在 `metadata:` 下面。没有写、写的不是一句字的是 `None`。只认用得到的这一点 YAML：接着写的几行、`|`、`>`、两种
/// 引号、注释。别的行写坏了没有关系；说明里带着冒号、没有加引号的也认。
#[boot("turn")]
#[inline(never)]
pub fn field(head: &str, key: &str, deep: bool) -> Option<String> {
    let ind = |l: &str| l.len() - l.trim_start_matches(' ').len();
    let (mut lines, mut on) = (head.lines(), !deep);
    while let Some(line) = lines.next() {
        let (n, l) = (ind(line), line.trim());
        if l.is_empty() {
            continue;
        }
        if deep && n == 0 {
            on = l == "metadata:";
        }
        let Some(v) = l.strip_prefix(key).and_then(|v| v.strip_prefix(':')) else { continue };
        if !on || (n > 0) != deep || !matches!(v.bytes().next(), None | Some(b' ' | b'\t')) {
            continue;
        }
        let mut v = v.trim_start();
        // 从下一行才写起的（`prettier` 把长的排成这样），引号、`|` 也从那里看。
        while v.is_empty() || v.starts_with('#') {
            match lines.next() {
                Some(m) if m.trim().is_empty() || ind(m) > n => v = m.trim_start(),
                _ => return Some(String::new()),
            }
        }
        let how = v.bytes().next().unwrap_or(0);
        if matches!(how, b'[' | b'{' | b'&' | b'*' | b'!') {
            return None;
        }
        let (block, quote) = (matches!(how, b'|' | b'>'), matches!(how, b'"' | b'\''));
        let (mut all, mut part) = (String::new(), if block { "" } else { v });
        loop {
            // 平常的一句里，`#` 前面有空白的是注释。
            let b = part.as_bytes();
            let mut end = 0;
            while end < b.len() && (block || quote || b[end] != b'#' || end > 0 && !b[end - 1].is_ascii_whitespace()) {
                end += 1;
            }
            fmt::put(&mut all, &[&part[..end], " "]);
            // 缩进比它深的几行接着它。
            match lines.next() {
                Some(m) if m.trim().is_empty() || ind(m) > n => part = m,
                _ => break,
            }
        }
        if quote {
            all = quoted(&all)?;
        }
        let mut out = String::with_capacity(all.len());
        for c in all.chars() {
            if !c.is_whitespace() {
                out.push(c);
            } else if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
        }
        out.truncate(out.trim_end().len());
        return Some(out);
    }
    None
}

/// `n` 位十六进制的数。
#[boot("turn")]
#[inline(never)]
fn hex(cs: &mut impl Iterator<Item = char>, n: usize) -> Option<u32> {
    let mut all = 0;
    for _ in 0..n {
        all = all << 4 | cs.next()?.to_digit(16)?;
    }
    Some(all)
}

/// 加了引号的一句字，后面的不看；没有收尾的是 `None`。双引号里的换行、制表符当空格，`\\u4e2d` 这样写的字也认（有的程序写中文就是这样），分成两半写的
/// 表情合起来（`\\ud83d\\ude80`）。
#[boot("turn")]
#[inline(never)]
fn quoted(s: &str) -> Option<String> {
    let mut cs = s.chars().peekable();
    let (q, mut out) = (cs.next()?, String::new());
    loop {
        let c = match cs.next()? {
            '\\' if q == '"' => match cs.next()? {
                'n' | 't' => ' ',
                c @ ('x' | 'u' | 'U') => {
                    let mut n = hex(&mut cs, if c == 'x' { 2 } else if c == 'u' { 4 } else { 8 })?;
                    if n >> 10 == 0x36 && cs.next()? == '\\' && cs.next()? == 'u' {
                        let low = hex(&mut cs, 4)?;
                        n = if low >> 10 == 0x37 { 0x10000 + ((n & 0x3ff) << 10 | low & 0x3ff) } else { n };
                    }
                    char::from_u32(n)?
                }
                c => c,
            },
            c if c != q => c,
            c if q == '\'' && cs.next_if_eq(&q).is_some() => c,
            _ => return Some(out),
        };
        out.push(c);
    }
}

/// 列给人看的一个：`about` 是给人看的说明，自带的没有路径。
pub struct Shown {
    pub skill: Skill,
    /// 给人看的名字。
    pub title: String,
    /// 配置里没有关掉。
    pub on: bool,
}

/// 配置 `c` 里的每一个技能，照名字排，给人看：读不成的、和前面的同名的也在里面。自带的不看写没写进缓存目录，用户有同名的就不列。名字、说明照界面的语言 `lang` 在
/// 开头的 `metadata` 里挑（`display_name_zh`、`summary_zh`），没有这种语言的用不带语言的那一句，再没有用给模型看的。只有配置程序用。
#[lean]
pub fn shown(c: &Conf, lang: &str) -> Vec<Shown> {
    let home = c.env.and_then(|get| get("HOME")).filter(|h| !h.is_empty()).map(PathBuf::from);
    let mut all = find(&places(&c.skills, home.as_deref()));
    #[cfg(any(target_os = "android", test, feature = "testing", phone))]
    bundled(&c.cache, c.shipped, &mut all);
    if let Ok(own) = head(c.shipped, "")
        && !all.iter().any(|k| k.bad.is_none() && k.name == own.name)
    {
        put(&mut all, own);
    }
    let one = #[cold]
    |mut skill: Skill| {
        let raw = if skill.path.as_os_str().is_empty() { c.shipped.into() } else { fsx::start(&skill.path, MOST) };
        // 说明里的字读得成，前面就读得成；后面截在一个字中间的不要紧。
        let text = String::from_utf8_lossy(&raw);
        let pick = |key: &str| {
            let head = front(&text).ok()?;
            [&[key, "_", lang].concat(), key].into_iter().find_map(|key| field(head, key, true).filter(|s| !s.is_empty()))
        };
        let title = pick("display_name").unwrap_or_else(|| skill.name.clone());
        skill.about = pick("summary").unwrap_or(skill.about);
        Shown { on: !c.muted.lines().any(|name| name == skill.name), title, skill }
    };
    all.into_iter().map(one).collect()
}

/// `context` 里带着的一份（[`OPEN`] 开头的，或者包在标签里的）去掉标签。
#[boot("turn")]
pub fn bare(text: &str) -> &str {
    text.strip_prefix(CHANGED).and_then(|t| t.strip_suffix(CLOSE)).unwrap_or(text)
}

#[cfg(test)]
#[path = "skills_tests.rs"]
mod tests;
