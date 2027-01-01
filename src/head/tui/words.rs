//! 值是字的配置项：图标、提示、进度字。什么样的字能写、写了的存在哪、画的时候怎么取。属于 head 层。
//!
//! 图标都是占一列的一个字，和数一样直接存在配置表里；别的几段字没有写的时候不占地方，用 `tx.rs` 里的。

use crate::base::split::lean;
use core::cell::Cell;
use core::sync::atomic::{AtomicU8, AtomicU32, Ordering::Relaxed};

use super::opt::{self, Opt, TABLE};
use super::{keys, text, tx};
use crate::base::fmt::{self, Arg};
use crate::base::split::{apart, boot};
use crate::base::{fsx, opt as table};
use crate::head::clip::Clip;
use crate::core::{ASKED, Core, SessionId};

pub mod phone;

// 配置表里 `Kind::Text` 带着的记号：能写什么。
/// 占一列的一个字。
pub const ICON: u8 = 0;
/// 几个字，每个占一列。
pub const EACH: u8 = 1;
/// 三个字，每个占一列。
pub const THREE: u8 = 2;
/// 一段字。
pub const LINE: u8 = 3;
/// 一句提示，里面可以有 `{按键的键名}`。
pub const TIP: u8 = 4;
/// 用 `|` 隔开的几句提示。
pub const TIPS: u8 = 5;
/// 用 `|` 隔开的几个词，至少两个不一样的：换词时不连着用同一个。
pub const WORDS: u8 = 6;
/// 哪一套图标。
pub const SET: u8 = 7;
/// 没有哪一项带着它，只用来说提示错在哪：花括号里写的不是按键。
pub const BRACES: u8 = 8;
/// 界面的语言。
pub const LANG: u8 = 9;
/// 操作方式。
pub const MODE: u8 = 10;
/// 明暗。
pub const LOOK: u8 = 11;
/// 铺不铺底色。
pub const GROUND: u8 = 12;

/// 不能这样写的时候怎么说。[`tx::BAD_TEXT`] 的先后和上面一样，只是 [`LINE`]、[`TIP`] 说的是同一句。
pub fn said(rule: u8) -> tx::T {
    tx::BAD_TEXT.at(rule as usize - (rule > LINE) as usize)
}

/// `tui.icons` 的写法，先后就是存的数。
const SETS: &str = "plain\nnerd\n";

/// `tui.icons` 是 `nerd`（默认）时没有单独写的这几个换成 Nerd Font 的字形，照旧版的那一套。
pub const NERD: [(Opt, char); 8] = [
    (opt::ICON_SHELL, '\u{f489}'),
    (opt::ICON_VIEW, '\u{f0f6}'),
    (opt::ICON_TOOL, '\u{f0ad}'),
    (opt::ICON_THINK, '\u{ee99}'),
    (opt::ICON_ERROR, '\u{f00d}'),
    (opt::ICON_STASH, '\u{f0c7}'),
    (opt::ICON_WAKEUP, '\u{f017}'),
    (opt::ICON_FORK, '\u{f126}'),
];

/// [`NERD`] 里的哪几个在配置里单独写了，一个一位：换另一套的时候它们不变。值和这一套的默认一样的也算写了，看值分不出来。
static OWN: AtomicU32 = AtomicU32::new(0);

thread_local! {
    /// 配置里写了的几段字，每一段前面有一个换行；表里存的是从第几个字节开始，所以 0 是没有写。只有主线程用（写盘线程不碰）。
    static TEXT: Cell<Option<&'static str>> = const { Cell::new(None) };
}

/// `val` 能不能写给记号是 `rule` 的项（[`SET`] 除外）；能的话交回它的最后一个字。
fn last(rule: u8, val: &str) -> Option<char> {
    // `edge`：前面没有字，或者前面是零宽连接符：后面要接一个占地方的字，不然它会和旁边的字并成一个，列数就对不上了。
    let (mut n, mut narrow, mut edge, mut last) = (0, true, true, ' ');
    for c in val.chars() {
        let w = text::char_width(c);
        if text::barred(c) || edge && (w == 0 || c == '|' && rule >= TIPS) {
            return None;
        }
        (n, narrow, last) = (n + 1, narrow && w == 1, c);
        edge = c == '\u{200d}' || c == '|' && rule >= TIPS;
    }
    let ok = match rule {
        ICON => n == 1 && narrow,
        EACH => narrow,
        THREE => n == 3 && narrow,
        WORDS => (1..parts(val)).any(|i| nth_part(val, i) != nth_part(val, 0)),
        _ => true,
    };
    (ok && !edge).then_some(last)
}

/// 照 `rule` 读一段，交回表里存的数；要另外存的接在 `kept` 后面。不能这样写的交回错在哪一种（见 [`said`]）。
pub fn read(rule: u8, val: &str, kept: &mut String) -> Result<u32, u8> {
    // 从 `SET` 起写的是几个名字里的一个；夹在中间的 `BRACES` 只用来报错。
    if rule >= SET {
        let names = match rule {
            SET => SETS,
            MODE => "arrows\nvim\n",
            GROUND => "false\nauto\ntrue\n",
            _ => "auto\ndark\nlight\n",
        };
        return if rule == LANG { tx::language(val) } else { table::index(names, b'\n', val).map(|i| i as u32) }.ok_or(rule);
    }
    let c = last(rule, val).ok_or(rule)?;
    if rule == ICON {
        return Ok(c as u32);
    }
    if matches!(rule, TIP | TIPS) && !keys::told(val, usize::MAX, &mut String::new()) {
        return Err(BRACES);
    }
    put('\n', val, kept);
    Ok((kept.len() - val.len()) as u32)
}

/// 整个文件读完以后：`kept` 换成现在用的，没有写语言的照系统，选了 `nerd` 那一套的补上没有单独写的几个。`line` 是哪一项写在第几行，0 是没有写。
pub fn settle(kept: String, line: &[u32]) {
    // 取到的字哪里都能留着用，所以换掉的那一份不收回；一次最多是几段字那么大，没有变的话不换。
    if *kept != *TEXT.get().unwrap_or_default() {
        TEXT.set(Some(kept.leak()));
    }
    if line[opt::LANGUAGE as usize] == 0 {
        tx::follow_system();
    }
    table::store(&OWN, NERD.iter().rev().fold(0, |own, x| own << 1 | (line[x.0 as usize] != 0) as u32));
    wear(opt::ICONS.get() != 0);
}

/// 换成 Nerd Font 的那一套，或者普通字符的那一套；单独写了的几个不变。
#[boot]
pub fn wear(nerd: bool) {
    table::store(&TABLE.now[opt::ICONS as usize], nerd as u32);
    for (i, (o, c)) in NERD.into_iter().enumerate() {
        if table::load(&OWN) >> i & 1 == 0 {
            table::store(&TABLE.now[o as usize], if nerd { c as u32 } else { TABLE.spec[o as usize].1 });
        }
    }
}

/// 往 `out` 后面写一个图标，再接 `tail`。
#[inline(never)]
pub fn put(c: char, tail: &str, out: &mut String) {
    out.push(c);
    out.push_str(tail);
}

impl Opt {
    /// 这一项是哪个图标。
    #[inline(never)]
    pub fn char(self) -> char {
        char::from_u32(self.get()).unwrap_or(' ')
    }

    /// 一段字；没有写的话是 `def`。
    pub fn text(self, def: &'static str) -> &'static str {
        let at = self.get() as usize;
        if at == 0 { def } else { table::nth(TEXT.get().and_then(|t| t.get(at..)).unwrap_or_default(), '\n', 0) }
    }
}

/// 一个字节一个字节地算（FNV-1a）；从 [`SEED`] 起。
const fn mix(h: u32, b: u8) -> u32 {
    (h ^ b as u32).wrapping_mul(0x0100_0193)
}
const SEED: u32 = 0x811c_9dc5;

/// 一句英文原文在 [`tx::FAULTS`] 里存成的数。
pub const fn key(own: &str) -> u32 {
    let (mut h, mut i) = (SEED, 0);
    while i < own.len() {
        h = mix(h, own.as_bytes()[i]);
        i += 1;
    }
    h
}

/// 少了模型、地址、密钥时，请人去哪里填：0 是配置文件（应急模式、配置程序），1 是 `mi-config`（`mi ask`、shell 的提示符），2 是 `/config`（界面），
/// 3 是只说少了什么（手机应用和别的图形界面）。
pub static SETTINGS: AtomicU8 = AtomicU8::new(0);
/// 没有填模型，后面接着的是哪一项。
const UNSET: u32 = key("no model is set; in config.toml, set models.");
/// 另有说明的几种状态码，先后同 [`tx::CODES`]。
const CODES: &str = apart!("cold", "401\n402\n403\n404\n429\n");
/// 有没有转换过的撤回：要填的是迁移的命令，核心不知道它。
const UNDONE: u32 = key(crate::core::UNDONE);
/// 少了的几样，先后同 [`tx::LACKS`]。
const LACKS: [u32; 3] = [UNSET, key("no base_url in config.toml for provider "), key("no valid key in secrets.toml or the environment for provider ")];

/// 会话留在别的窗口的后台，请它放手至多等多少毫秒：编辑器用的那一半也照这一项。
#[cold]
pub fn handover_ms() -> u64 {
    opt::HANDOVER_MS.get() as u64
}

/// 程序自己报的错换成给人看的字（见 [`tx::FAULTS`]），后面接着的照旧；不是自己报的原样交回。开头有长有短的两种都对得上的，认长的。
#[cold]
pub fn told(why: &str) -> String {
    say(why, tx::NO_TIER)
}

/// 取模型列表时的错：地址下面没有列表的另有说法，别的同 [`told`]。
#[cold]
pub fn listed(why: &str) -> String {
    if why.starts_with("HTTP 404") { [tx::NO_LIST_HERE.get(), why].concat() } else { told(why) }
}

/// 系统说的原因（[`fsx::strerror`]）照界面的语言说；没有另外的说法的原样交回。
#[cold]
pub fn os(why: &str) -> &str {
    fsx::named(why).map(#[cold] |k| tx::OS.at(k).get()).filter(|said| !said.is_empty()).unwrap_or(why)
}

/// 剪贴板里读来的一样，要放进去的：是图的话它叫什么（编号接在 `last` 后面，没有字的不是图），和它的内容；没有读成的是怎么说。
#[lean]
pub fn pasted(clip: Clip, last: &mut u64) -> Result<(String, String), String> {
    let mut out = String::new();
    match clip {
        Clip::Text(s) | Clip::File(s, _) => return Ok((out, s)),
        Clip::Image(item) => {
            *last += 1;
            tx::IMAGE_NAME.num(*last, &mut out);
            return Ok((out, item));
        }
        Clip::Big(mb, side) => tx::IMAGE_TOO_BIG.put(&[Arg::N(mb as u64), Arg::N(side as u64)], &mut out),
        Clip::Long => tx::PASTE_TOO_BIG.num(opt::PASTE_MAX_MB.get() as u64, &mut out),
        Clip::Nothing => out.push_str(tx::CLIP_EMPTY.get()),
        Clip::Missing => out.push_str(tx::CLIP_MISSING.get()),
        Clip::Late => out.push_str(tx::CLIP_LATE.get()),
        Clip::Lost => out.push_str(tx::CLIP_LOST.get()),
    }
    Err(out)
}

/// 同 [`told`]，写在一轮的末尾：用着的一档没有填模型的，也可以换一个模型。
#[cold]
pub fn ended(why: &str) -> String {
    say(why, tx::TIER_GONE)
}

/// `tier` 是界面里用着的一档没有填模型时的那一句。
#[lean]
fn say(why: &str, tier: tx::T) -> String {
    #[cfg(any(target_os = "macos", test))]
    if why == crate::core::CERTS_LATE {
        return tx::certs_late().into();
    }
    // 末尾写着要等多久的，那一截另外说。
    if let Some(at) = fmt::find(why.as_bytes(), ASKED.as_bytes()) {
        let (mut out, wait) = (say(&why[..at], tier), &why[at..]);
        let n = wait.bytes().filter(u8::is_ascii_digit).fold(0u64, |n, c| n.wrapping_mul(10).wrapping_add((c - b'0') as u64));
        (if wait.ends_with("h)") { tx::WAIT_HOUR } else { tx::WAIT_MIN }).num(n, &mut out);
        return out;
    }
    let from = if why.starts_with("HTTP ") { "HTTP 308".len() } else { 0 };
    let (mut h, mut found) = (SEED, None);
    for (i, &b) in why.as_bytes().iter().enumerate().take(LONGEST).skip(from) {
        h = mix(h, b);
        found = tx::FAULTS.0.iter().position(|&k| k == h).map(|k| (k, i + 1)).or(found);
    }
    let mut out = String::from(why);
    if let Some((k, end)) = found {
        let (mut t, mut name, place) = (tx::FAULTS.1.at(k), &why[end..], SETTINGS.load(Relaxed));
        // 「做不成」后面接的是系统说的；别的开头后面是对方的原话，不动它。
        if why.starts_with("cannot ") {
            out.truncate(end);
            out.push_str(os(name));
        }
        if tx::FAULTS.0[k] == UNDONE {
            name = tx::MOVE;
        }
        if place == 3
            && let Some(said) = phone::lacks(tx::FAULTS.0[k], name)
        {
            return said;
        }
        if tx::FAULTS.0[k] == UNSET
            && place > 0
            && let Some(n) = (1..=3).find(|&n| Core::tier_name(n, None).strip_prefix('@') == Some(name))
        {
            (t, name) = (if place == 1 { tx::TIER_ASK } else { tier }, self::tier(n));
        } else if place > 0
            && let Some(n) = LACKS.iter().position(|&l| l == tx::FAULTS.0[k])
        {
            out.clear();
            tx::LACKS.at(n).put(&[fmt::Arg::S(name)], &mut out);
            return out + tx::FILL.at(place as usize - 1).get();
        }
        match t.get() {
            // 这种语言直接用原文：开头换成大写。
            "" => out[from..=from].make_ascii_uppercase(),
            // 后面接着的名字写在这句话的中间。
            said if said.contains('%') => {
                out.truncate(from);
                t.put(&[fmt::Arg::S(name)], &mut out);
            }
            said => out.replace_range(from..end, said),
        }
    } else if let Some(k) = why.strip_prefix("HTTP ").and_then(#[cold] |w| table::index(CODES, b'\n', w.get(..3)?)) {
        // 对方拒绝了：说明写在它的原话前面。
        out.insert_str(0, tx::CODES.at(k).get());
    }
    out
}

/// 第 `n` 次重试，最多 `most` 次，因为 `why`。
pub fn retry(n: u32, most: u32, why: &str) -> String {
    let mut said = String::new();
    tx::RETRY.put(&[fmt::Arg::N(n as u64), fmt::Arg::N(most as u64)], &mut said);
    said + text::one_line(&told(why), &mut String::new())
}

/// 默认多模态模型没有看成一张图，因为 `why`：换到 `said` 里。
#[lean]
pub fn unseen(why: &str, said: &mut String) {
    said.clear();
    tx::SIGHT_FAILED.put(&[fmt::Arg::S(text::one_line(&told(why), &mut String::new()))], said);
}

/// 两句算出同一个数的，编译不过。
const _: () = {
    let (k, mut n) = (tx::FAULTS.0, 0);
    while n < k.len() * k.len() {
        assert!(n / k.len() == n % k.len() || k[n / k.len()] != k[n % k.len()]);
        n += 1;
    }
};
/// 英文原文都比这短（测试里核对），再往后不用看。
const LONGEST: usize = 80;

/// 叫 `name` 的预设显示成什么：自带的两张有自己的名字。
#[cold]
pub fn preset(name: &str) -> &str {
    match name {
        "full" => tx::ALL_ON.get(),
        "bare" => tx::ALL_OFF.get(),
        _ => name,
    }
}

/// 会话 `sid` 用的模型写成的三格：名字、供应商、思考强度。选着模型分级的一档的，名字是那一档，不写供应商：真正用的模型写在每一轮末尾。没有把强度写进
/// 请求的，写对方默认的那一档；不知道是哪一档的，那一格是空的，不写。
pub fn used(core: &Core, sid: SessionId) -> [&str; 3] {
    let ([name, via, effort], n, usual) = core.model(sid);
    let effort = if effort.is_empty() { usual } else { effort };
    if n > 0 { [tier(n), "", effort] } else { [name, via, effort] }
}

/// 能列的模型（见 [`Core::models`]），一个一行，用 NUL 隔开（为什么用不了的那几句里可能有换行）：全名、供应商占几个字节、窗口，用不了的后面还有为什么。
/// `/model` 和编辑器都从这里取，传给核心的闭包才只有一个。
#[lean]
pub fn models(core: &Core) -> String {
    let mut all = String::new();
    core.models(&mut #[cold] |full, id, window, lack| {
        fmt::put(&mut all, &[&fmt::fill("%\t%\t%", &[Arg::S(full), Arg::N(id as u64), Arg::N(window as u64)]), if lack.is_some() { "\t" } else { "" }, lack.unwrap_or(""), "\0"]);
    });
    all
}

/// [`models`] 的一行拆开。
#[lean]
pub fn model(row: &str) -> Option<(&str, usize, u64, Option<&str>)> {
    let mut c = row.split('\t');
    Some((c.next()?, fmt::parse_u64(c.next()?)? as usize, fmt::parse_u64(c.next()?)?, c.next()))
}

/// token 数的短写法，见 [`super::meter::short`]。
#[cold]
pub fn short(n: u64) -> String {
    let mut out = String::new();
    super::meter::short(n, &mut out);
    out
}

/// 模型分级的第 `n` 档（从 1 起）照界面的语言怎么写。
#[lean]
pub fn tier(n: u8) -> &'static str {
    Core::tier_name(n, Some(opt::LANGUAGE.get() as usize >> 1))
}

/// 各部分之间的分隔符。
#[inline(never)]
pub fn sep() -> &'static str {
    opt::ICON_SEPARATOR.text(tx::SEP)
}

/// `s` 的第 `i` 个字，数到头了从头再数。
#[inline(never)]
pub fn nth_char(s: &str, i: usize) -> char {
    let at = i % s.bytes().fold(0, |n, b| n + (b & 0xc0 != 0x80) as usize).max(1);
    s.chars().enumerate().find(|c| c.0 == at).map_or(' ', |c| c.1)
}

/// 现在是哪一套，照配置里的写法。
#[cold]
pub fn set() -> &'static str {
    table::nth(SETS, '\n', opt::ICONS.get() as usize)
}

/// 用 `|` 隔开的有几段。
#[inline(never)]
pub fn parts(s: &str) -> usize {
    s.bytes().fold(1, |n, b| n + (b == b'|') as usize)
}

/// 用 `|` 隔开的几段里的第 `i` 段，数到头了从头再数。
pub fn nth_part(s: &str, i: usize) -> &str {
    table::nth(s, '|', i % parts(s))
}

/// 默认的一项写成配置是什么样（文档的表里也这样写）。
#[cfg(test)]
pub fn written(o: Opt) -> String {
    match o {
        opt::LANGUAGE | opt::THEME | opt::FILL => "auto".into(),
        opt::ICONS => "nerd".into(),
        opt::MODE => "vim".into(),
        // 没有装它的时候还有下一个，见 `app::OPENERS`。
        opt::OPENER => "gio open".into(),
        opt::ICON_SEPARATOR => format!("\"{}\"", tx::SEP),
        opt::ICON_SPINNER => tx::SPINNER.into(),
        opt::ICON_BULLETS => tx::BULLETS.into(),
        opt::PULSE_WORDS => tx::PULSE.get().into(),
        opt::PULSE_LATER => tx::PULSE_LATER.get().into(),
        opt::PULSE_LATEST => tx::PULSE_LATEST.get().into(),
        opt::TIPS => (0..tx::TIPS.len()).map(|i| tx::TIPS.at(i).get()).collect::<Vec<_>>().join("|"),
        opt::HOME_TIP => tx::TIPS.at(0).get().into(),
        _ => char::from_u32(TABLE.spec[o as usize].1).unwrap().into(),
    }
}

#[cfg(test)]
#[path = "words_tests.rs"]
mod tests;
