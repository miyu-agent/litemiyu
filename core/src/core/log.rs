//! 会话日志：只追加的 JSONL，`"k"` 写在第一位（格式和旧版的一样）。磁盘上的日志是正本；
//! 内存里每行只留一个 16 字节的索引项，读某一行用 `pread`。写都交给写盘线程（[`Out`]），还排着的从队列里读。平常不 fsync。
//!
//! 日志是普通文件，别人（模型、人）可以从外面改它：[`Log::sync`] 照大小、修改时间、文件编号认出来，重建索引。
//! 但同时只许一个进程把它当会话开着（[`Log::open`] 加的排他锁）：两个进程各拿一份索引往同一个文件里追加，会互相写坏。
//! 读不了的行（不是 JSON 对象）是坏行：只跳过它自己，记成一个 [`BAD`] 项，后面的照常读，文件里原样留着。
//! 只有一种内容会被删掉：文件末尾没有换行、又不是一条完整记录的半行。那是写到一半断掉的（断电、崩溃、磁盘满），
//! 打开时截掉；自己写一行没写成的，接着用这份日志以前也这样截（[`Log::sync`]）。
//!
//! `withdraw` 记录撤掉前面的几行：行还在文件里，索引里它们的种类改成 [`OTHER`]，读的一方和拼请求的一方都不再理。
//!
//! 索引项里的 `enc`、`flags`、`n` 是协议驱动替这一行算的（编进请求以后多长等），日志自己不解释。
//!
//! 一行可以有几百 kB（一条长思考）：建索引、读一行里的某个值都是一块一块走扫描器，不把整行读进内存。

use crate::base::split::lean;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering::{Acquire, Relaxed};

use crate::base::disk::{self, Base, Out};
use crate::base::json::{Scan, Tok};
use crate::base::opt::nth;
use crate::base::split::{apart, boot};
use super::prompt::word;
use crate::base::{fmt::{self, Arg::{N, S}, fill}, fsx, json};
use super::prompt;

pub const OTHER: u8 = 0;
pub const USER: u8 = 1;
pub const ASSISTANT: u8 = 2;
pub const TOOL: u8 = 3;
pub const END: u8 = 4;
/// 读不了的一行（不是 JSON 对象）。
pub const BAD: u8 = 5;
/// 前几行换成了检查点（见 [`super::list`]）。
pub const COMPACT: u8 = 6;

/// 索引项的 `flags` 里这几位由驱动记，界面照它们分段、写概要，不用读那一行。回答行：有思考（`reasoning` 是不空的
/// 字符串）、有字（`text` 解了转义以后有不是空白的字）。工具结果：没成功、是一条命令（`shell`）。别的位是驱动自己的。
pub const THOUGHT: u8 = 8;
pub const INKED: u8 = 16;
/// 同上：回答行里有 `kept`，不是 chat 平常会带回去的那两种（驱动的两位里高的一位）。里面有密文，可以比字长得多；思考也多半是摘要（[`SUMMED`]）。
pub const KEPT: u8 = 64;
/// 思考是对方写的摘要，回答行在 `kept` 后面、用量前面写着这个。
pub const SUMMED: &str = ",\"summarized\":true";
pub const FAILED: u8 = 32;
pub const COMMAND: u8 = 64;
/// 人这一边的行：这一句不是人说的，是到点交进会话的（有 `woke` 这一格，见 [`user`]），或者是后台命令结束的回报（有 `job`）。
/// 界面照它换一种画法，撤回不撤它。
/// 和工具结果的「没成功」是同一位，各用各的。
pub const WOKE: u8 = 32;
/// 人这一边的行：上一条回答没说完就断了、是空的，这一句是告诉模型接着说的（有 `cut` 这一格）。界面不画它。
/// 和「是一条命令」是同一位，各用各的。
pub const CUT: u8 = 64;
/// [`CUT`] 的 `n`：行里没有字，是旧版的 `{"k":"cut"}`；写到输出上限的（`{"k":"cut","why":"output_limit"}`）是它的两倍。字见 [`prompt::marked`]。
pub const MARK: u16 = 1 << 14;
/// 工具结果：带着图。和换行、有字那几位一样是驱动用的（见 `api::HAS_IMG`），界面也看它。
pub const PICTURE: u8 = 2;
/// 工具结果：约下了 `schedule_wakeup` 或者改了它（`woke` 这一格是它的编号），取消了它（`woke` 是空的，编号算 0；
/// 旧版只认字符串，不能写 null）。和回答行的「有思考」是同一位，各用各的。
pub const TIMED: u8 = 8;
/// 工具结果：你打断了，它没有跑完、没有跑（有 `cancelled` 这一格）。它也是「没成功」，界面不当它出错。和回答行的「有字」是同一位，
/// 各用各的。
pub const CANCELLED: u8 = 16;
/// 人这一边的行：告诉模型它约的定时没等到点就没了（有 `woke`，又有 `reason`）。和回答行的「有字」是同一位，各用各的。
pub const GONE: u8 = 16;
/// 人这一边的行：这一句是别的会话、外面的程序发来的（有 `from` 这一格），或者旧版记下的别的会话空闲了（有 `peer`）。不是人说的。
/// 和别的几种行里驱动自己的那一位是同一位，各用各的。
pub const PEER: u8 = 4;
/// 人这一边的行：`text` 是交给模型的整块，`typed` 这一格才是人敲的字，界面、标题、撤回都用它。算人说的，没有 [`WOKE`] 这一位。和回答行的
/// 「有思考」是同一位，各用各的。
pub const TYPED: u8 = 8;
/// 其中用 `/loop` 开循环的那一句：还有 `woke` 这一格。
pub const LOOP: u8 = 2;
/// 人这一边的行：人自己运行的一条命令（有 `shell` 这一格，它就是那条命令；`text` 是交给模型的整块，`output` 是界面画的输出）。人敲的话、没了的定时不会
/// 同时有，两位都有的就是它。
pub const SHELL: u8 = TYPED | GONE;
/// 换了预设的一行：它在索引里是 [`OTHER`]，`n` 是这个数。
pub const PRESET: u16 = u16::MAX;
/// 后台合好的最早几轮（见 `session::fold::merged`）、没有写成回答的一次请求用掉的（`spent`）：同样是 [`OTHER`]，`n` 是这个数。
/// 它记在一轮的中间，不是「撤到了这里」。
pub const EARLY: u16 = PRESET - 1;
/// 没有写成回答的一次请求，对方不认带回去的思考：那一行的开头。
pub const UNSEALED: &str = "{\"k\":\"spent\",\"unsealed\":true";
/// 只给人看的一行（`{"k":"note","said":{"key":…,"fields":{…}}}`）：同样是 [`OTHER`]，`n` 是这个数。旧版不认识 `note`，跳过它。
pub const NOTE: u16 = EARLY - 1;
/// 从这里起接着做上次退出时没有做完的那一轮（`{"k":"resume"}`，见 `session::resume`）：同样是 [`OTHER`]，`n` 是这个数。
pub const RESUME: u16 = NOTE - 1;
/// 默认多模态模型把一张图写成的文字（`described`，见 `session::sight`；旧版写的没有 `name`、`usage`、`at`）：同样是 [`OTHER`]，`n` 是这个数。
/// 它也记在一轮的中间。`enc` 是 0 的撤掉了；别的照人这一边的字发给看不了图的模型。
pub const DESCRIBED: u16 = RESUME - 1;
/// 说的是一条后台命令（有 `job` 这一格）：工具结果是启动了它，人这一边的行是它结束的回报。
pub const JOB: u8 = 128;
/// 说的是一个子代理（见 `session::kids`）：人这一边的行是它的报告（有 `job`，又有 `agent`），另外还有 [`WOKE`]；不算数的行（[`OTHER`]）是派出了
/// 它，`n` 是编号，见 [`Entry::agent`]。
pub const AGENT: u8 = JOB | GONE;
/// 回报那一行的 `n` 往右挪这么多位，是那条命令的编号（低几位照旧是事实）。
pub const JOB_AT: usize = super::prompt::FACTS;
/// 命令成功了、一个字都没有输出的，结果是这一句。
pub const NO_OUTPUT: &str = "No output\n";

/// 人说的话那一行的 `n`，低几位是带着哪几样事实（[`super::prompt::seen`]），再上面的两位是：带着图（`images`）；有贴的长的字（`pasted`）。照 [`pasted`] 看。
pub const PICTURED: u16 = 1 << super::prompt::FACTS;
pub const PASTED: u16 = 2 << super::prompt::FACTS;

/// 人那一边的一行贴了什么（[`PICTURED`]、[`PASTED`]）。有 `job`、`woke` 的几种，那几位是编号，不是贴的。
pub fn pasted(flags: u8, n: u16) -> u16 {
    if flags & (WOKE | LOOP) == 0 { n & (PICTURED | PASTED) } else { 0 }
}

/// 人说的话在那一行的哪一格，照它的 `flags`。
#[inline(never)]
pub fn said_in(flags: u8) -> &'static str {
    match flags & SHELL {
        SHELL => "shell",
        f if f & TYPED != 0 => "typed",
        _ => "text",
    }
}

/// 一条回答里记下的两处之间至少隔这么多字节（见 [`Meta::parts`]）。比界面读日志的一块（4 kB）小：从记下的一处读一块，
/// 后面那个部件要么就在这一块里，要么自己记着一处。
const PART_GAP: u32 = 3072;

/// 走到了一条回答的第 `part` 个部件，它在这一行的第 `at` 个字节：离行首、离上一处够远就记下。
pub fn note(parts: &mut Vec<(u32, u16)>, at: u32, part: u16) {
    if at >= parts.last().map_or(0, |p| p.0) + PART_GAP {
        parts.push((at, part));
    }
}

/// 一个 JSON 字符串的原文（不带两头的引号，可以分几块喂）解了转义以后有没有不是空白的字（照 `char::is_whitespace`）。
#[derive(Clone, Copy, Default)]
pub struct Ink {
    pub any: bool,
    /// 没走完的一个字：收了的字节、还差几个；`esc` 是 1 刚过反斜杠，2 在 `\u` 的四位里。
    got: [u8; 4],
    n: u8,
    need: u8,
    esc: u8,
}

impl Ink {
    pub fn feed(&mut self, raw: &[u8]) {
        for &b in raw {
            if self.any {
                return;
            }
            // 走完一个字时是 `Some`：里面是这个字（不成字的是 `None`，算不是空白）。
            let done = if self.esc == 1 {
                self.esc = (b == b'u') as u8 * 2;
                self.n = 0;
                (!matches!(b, b'n' | b't' | b'r' | b'f' | b'u')).then_some(None)
            } else if self.esc == 2 || self.need > 0 {
                self.got[self.n as usize] = b;
                self.n += 1;
                if self.esc == 2 {
                    (self.n == 4).then(|| {
                        self.esc = 0;
                        core::str::from_utf8(&self.got).ok().and_then(|h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32)
                    })
                } else {
                    self.need -= 1;
                    (self.need == 0).then(|| core::str::from_utf8(&self.got[..self.n as usize]).ok().and_then(|s| s.chars().next()))
                }
            } else if b == b'\\' {
                self.esc = 1;
                None
            } else if b >= 0xc0 {
                (self.got[0], self.n, self.need) = (b, 1, 1 + (b >= 0xe0) as u8 + (b >= 0xf0) as u8);
                None
            } else {
                Some((b < 0x80).then_some(b as char))
            };
            if let Some(c) = done {
                self.any = !c.is_some_and(char::is_whitespace);
            }
        }
    }
}

/// 驱动替一行算的几个数。
#[derive(Clone, Default)]
#[cfg_attr(any(test, feature = "testing"), derive(PartialEq, Eq, Debug))]
pub struct Meta {
    pub enc: u32,
    pub flags: u8,
    pub n: u16,
    /// 回答行里几个部件在哪（在这一行里的第几个字节，第几个部件），隔得够远才记一处（[`note`]）：0 是思考末尾的
    /// 那个引号（只在思考排在这一行最前面时记，自己写的都是），k 是第 k 个调用的开头。界面拿它直接读到一个调用、
    /// 一段回答，不用读过它前面的。
    pub parts: Vec<(u32, u16)>,
}

/// 驱动数一行的口子：这一行一块一块喂给它，喂完交回它替这一行算的几个数。
pub trait Measure {
    fn start(&mut self, kind: u8);
    fn feed(&mut self, b: &[u8]);
    /// 这一行是不是恰好一个合法的 JSON 值也由它说：不是就交回 `None`。
    fn end(&mut self) -> Option<Meta>;
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Entry {
    /// 这一行在文件里的起点。
    pub off: u64,
    pub enc: u32,
    pub n: u16,
    pub kind: u8,
    pub flags: u8,
}

const _: () = assert!(core::mem::size_of::<Entry>() == 16);

/// 这几行里说了话的最后一条回答：子代理报上去的、等着一个回合的程序拿到的都是它。
#[inline]
pub fn spoken(e: &[Entry]) -> Option<usize> {
    e.iter().rposition(|e| e.kind == ASSISTANT && e.flags & INKED != 0)
}

impl Entry {
    /// 是合好的最早几轮、没有写成回答的请求，见 [`EARLY`]。
    pub fn early(&self) -> bool {
        (self.kind, self.n) == (OTHER, EARLY)
    }

    /// 记在一轮的中间的一行，不是「撤到了这里」：同上，或者派出了一个子代理、写下了一张图是什么、说给人听的一句。
    pub fn midway(&self) -> bool {
        self.early() || self.described() || self.agent().is_some() || (self.kind, self.n) == (OTHER, NOTE)
    }

    /// 一张图写成的文字，见 [`DESCRIBED`]；撤掉了的也是。
    #[cold]
    pub fn described(&self) -> bool {
        (self.kind, self.n) == (OTHER, DESCRIBED)
    }

    /// 是哪一个的回报：后台命令、子代理的编号。
    #[cold]
    pub fn reports(&self) -> Option<u32> {
        (self.kind == USER && self.flags & JOB != 0).then_some((self.n >> JOB_AT) as u32)
    }

    /// 派出了一个子代理的一行（撤掉了的不算）：它的编号。
    #[cold]
    pub fn agent(&self) -> Option<u32> {
        ((self.kind, self.flags) == (OTHER, AGENT)).then_some(self.n as u32)
    }

    /// 同上，撤掉了的。
    #[cold]
    pub fn unsent(&self) -> Option<u32> {
        ((self.kind, self.flags) == (OTHER, AGENT | LOOP)).then_some(self.n as u32)
    }
}

/// [`Log::scan`] 每走一步看到的：扫描器、记号、这一步用掉的字节、记号是 `Value` 时那个值的头一个字节。交回 false
/// 就不往下读了。
pub type Step<'a> = dyn FnMut(&Scan, Tok, &[u8], u8) -> bool + 'a;

pub struct Log {
    out: Arc<Out>,
    idx: Vec<Entry>,
    /// 各行的 [`Meta::parts`]：（行号，在行里的哪里，第几个部件），照先后排着，至多是日志大小的千分之四。行号在一份索引里
    /// 不会变：撤回只改种类，坏行也占一项，只有末尾撕裂的那一项会被拿掉（它没有）；索引重建时这张表一起重建。
    parts: Vec<(u32, u32, u16)>,
    end: u64,
    /// 最后一行没有换行：再往后写之前先补上。
    open: bool,
    /// 旧版的几次撤回（`revert`）还算数：这里不认它们，见 [`Log::fit`]。
    undone: u16,
    /// 人正要说话：目录没有了的，重新建，见 [`Log::remake`]。
    pub(crate) anew: bool,
    path: PathBuf,
    /// 索引整个重建过几次；在那以后每次撤掉几行，从第几行起变了样。读的一方拿它们认出自己记的哪些行不作数了
    ///（[`Log::rev`]、[`Log::kept`]）。
    rev: u32,
    hid: Vec<u32>,
    /// 还没扫完。
    walk: Option<Box<Walk>>,
}

/// 照行首认种类。
pub fn kind_of(line: &[u8]) -> u8 {
    let name = line.strip_prefix(br#"{"k":""#).unwrap_or_default();
    // 到收尾的引号为止；没有写完的不认。
    match &name[..name.iter().position(|b| *b == b'"').unwrap_or(0)] {
        b"user" => USER,
        b"assistant" => ASSISTANT,
        b"tool" => TOOL,
        b"end" => END,
        b"compact" => COMPACT,
        _ => OTHER,
    }
}

const WITHDRAW: &[u8] = br#"{"k":"withdraw""#;
const SEEN: &[u8] = br#"{"k":"described""#;
/// 旧版撤回了一轮、又恢复了它。迁移的脚本把还算数的 `revert` 改写成 [`WITHDRAW`]，恢复过的一对留着。
const REVERT: &[u8] = br#"{"k":"revert""#;
const UNREVERT: &[u8] = br#"{"k":"unrevert""#;
/// 扫的时候正在走的这一行，记进索引时是 [`PRESET`]、[`EARLY`]、[`NOTE`]、[`RESUME`]。
const SWITCH: u8 = 7;
const MIDWAY: u8 = 8;
const TOLD: u8 = 9;
const AGAIN: u8 = 10;
/// 正在走的这一行可能是派出了一个子代理。
const INNER: u8 = 11;
/// 数、编 [`DESCRIBED`] 的一行的时候是这一种，不进索引。
pub const SIGHT: u8 = 12;
/// 派出子代理的那一行的开头，后面是编号。写的只有 `session::kids`，所以照着字比就行；旧版写的那一种不认：它的子代理早就跟着它退出、报过了。
pub const SENT: &str = apart!("cold", "{\"k\":\"inner\",\"name\":\"subagent\",\"said\":{\"key\":\"agent/started\",\"fields\":{\"job\":\"j");
/// 正在走的是 [`REVERT`]、[`UNREVERT`]。
const TAKEN: u8 = 13;
const GIVEN: u8 = 14;
/// 正在走的是旧版的 `cut`，见 [`MARK`]：断了的，写到上限的。
const HALF: u8 = 15;
const LIMIT: u8 = 16;
/// 认种类要看行首的这么多字节。
const HEAD: usize = 16;

/// 第 `from` 行到第 `to` 行（不含）从此不算数：不进请求，也不占长度。
fn hide(idx: &mut [Entry], from: usize, to: usize) {
    let to = to.min(idx.len());
    idx[from.min(to)..to].iter_mut().for_each(|e| {
        // 派出子代理的那一行本来就是这一种，另记一位，见 [`Entry::unsent`]。
        if e.agent().is_some() {
            e.flags |= LOOP;
        }
        (e.enc, e.kind) = (0, OTHER);
    });
}

/// 一块一块读一条 `withdraw` 记录，记下它的 `skip:[[从,到),…]`。整行读完、确实是好的才生效（[`Skips::apply`]）：
/// 行坏了的、`skip` 不是一串成对的行号的，一对都不算。
#[derive(Default)]
struct Skips {
    scan: Scan,
    /// 在 `skip` 的值里。
    on: bool,
    /// 正在读一个数。
    num: bool,
    pair: [usize; 2],
    k: usize,
    pairs: Vec<[usize; 2]>,
    bad: bool,
}

impl Skips {
    fn feed(&mut self, mut b: &[u8]) {
        loop {
            let (n, tok) = self.scan.next(b);
            if self.num {
                for &c in &b[..n] {
                    // 行号只认一串数字：带小数点、指数、负号的不算。
                    let next = self.pair[self.k].checked_mul(10).and_then(|v| v.checked_add((c as usize).wrapping_sub(b'0' as usize)));
                    match next {
                        Some(v) if c.is_ascii_digit() => self.pair[self.k] = v,
                        _ => self.bad |= c.is_ascii_digit() || matches!(c, b'.' | b'e' | b'E' | b'-' | b'+'),
                    }
                }
            }
            b = &b[n..];
            match (tok, self.scan.depth()) {
                (Tok::More | Tok::Bad, _) => return,
                (Tok::Value, 1) => {
                    self.on = self.scan.key() == b"skip";
                    self.bad |= self.on && b[0] != b'[';
                }
                (Tok::Value, 2) if self.on => {
                    (self.pair, self.k) = ([0; 2], 0);
                    self.bad |= b[0] != b'[';
                }
                (Tok::Value, 3) if self.on => {
                    self.num = b[0].is_ascii_digit() && self.k < 2;
                    self.bad |= !self.num;
                }
                (Tok::End, 3) if self.on => {
                    self.num = false;
                    self.k += 1;
                }
                (Tok::End, 2) if self.on => {
                    self.bad |= self.k != 2;
                    self.pairs.push(self.pair);
                }
                (Tok::End, 1) => self.on = false,
                _ => {}
            }
        }
    }

    /// 交回从第几行起变了样。
    fn apply(&self, idx: &mut [Entry]) -> u32 {
        let good = if self.bad { &[][..] } else { &self.pairs };
        good.iter().fold(u32::MAX, |low, p| {
            hide(idx, p[0], p[1]);
            low.min(p[0] as u32)
        })
    }
}

/// 扫日志时正在走的这一行：还没看行首；是一条记录；到现在为止全是空白；读不了（跳到行尾为止）。
#[derive(Clone, Copy, PartialEq)]
enum Line {
    New,
    Rec,
    Blank,
    Skip,
}

/// 扫日志的一块：扫一块（热的约 0.2 毫秒）回一次事件循环，按键不等整份扫完。
const STEP: usize = 64 * 1024;

/// 扫到一半的日志。正在走的这一行从 [`Log::end`] 起，可能跨着几块。
struct Walk {
    /// 文件里从 `base` 起的一块，走到了它的第 `at` 个字节。走过的留到读下一块为止：读刚记下的几行不用再读盘（[`Log::fetch`]）。
    buf: Vec<u8>,
    base: u64,
    at: usize,
    line: Line,
    kind: u8,
    skips: Option<Skips>,
    /// 走到头了，末尾有写到一半断掉的半行，还没截掉。
    torn: bool,
}

impl Walk {
    fn new() -> Box<Walk> {
        Box::new(Walk { buf: Vec::new(), base: 0, at: 0, line: Line::New, kind: OTHER, skips: None, torn: false })
    }
}

/// 日志 `path` 的头 `len` 个字节，要正好到一行的末尾。
#[cold]
fn before(path: &Path, len: u64) -> std::io::Result<Base> {
    let (file, mut last) = (File::open(path)?, [0]);
    fsx::read_at(&file, &mut last, len.checked_sub(1).ok_or(std::io::ErrorKind::UnexpectedEof)?)?;
    if last == *b"\n" { Ok(Base { file, len, path: path.into() }) } else { Err(std::io::ErrorKind::Other.into()) }
}

impl Log {
    /// 打开（没有就建）日志，还没扫（见 [`Log::step`]）。
    ///
    /// 一份日志同时只许一个进程开着：打开时给文件加排他的锁，别的进程拿着锁时交回 `WouldBlock`。
    #[cold]
    #[inline(never)]
    pub fn begin(path: &Path) -> std::io::Result<Log> {
        let file = fsx::open_append(path)?;
        // 刚在这个进程里关掉的那一份，写完最后几段才放开锁。锁在别的进程手里、这边又正写着别的会话的，多等这一次。
        fsx::lock(&file).or_else(|_| {
            disk::wait();
            #[cfg(any(test, feature = "testing"))]
            fsx::let_go(&file);
            fsx::lock(&file)
        })?;
        Log::start(file, path)
    }

    /// 打开日志，一口气扫完。
    pub fn open(path: &Path, m: &mut dyn Measure) -> std::io::Result<Log> {
        Log::begin(path)?.whole(m)
    }

    /// 还没建的日志：空的。写第一行的时候写盘线程照 `path` 建（[`Out::later`]）。`path` 是空的，不留在硬盘上（[`fsx::nameless`]）。
    #[boot]
    pub(crate) fn unborn(path: &Path) -> std::io::Result<Log> {
        let kept = !path.as_os_str().is_empty();
        let log = Log::empty(if kept { fsx::nothing()? } else { fsx::nameless(path)? }, path)?;
        if kept {
            log.out.later(path);
            log.out.ear.store(Out::BIND, Relaxed);
        }
        Ok(log)
    }

    /// 什么都不记、也写不进去的日志：删掉的会话留下的空位子用它。
    #[lean]
    pub(crate) fn nowhere() -> std::io::Result<Log> {
        Log::empty(fsx::nothing()?, Path::new(""))
    }

    /// 数据目录：日志在它下面的 `sessions/<编号>/` 里。不留在硬盘上的没有。
    #[cold]
    pub fn data(&self) -> Option<&Path> {
        self.path.ancestors().nth(3)
    }

    /// 现在这几行的一份：索引抄一遍，文件还是那一个。以后写下的、撤掉的不在里面。
    #[lean]
    pub fn copy(&self) -> Log {
        Log { out: self.out.clone(), idx: self.idx.clone(), parts: self.parts.clone(), end: self.end, open: self.open, undone: 0, anew: false, path: PathBuf::new(), rev: 0, hid: Vec::new(), walk: None }
    }

    /// 命令里怎么写这份日志的路径，写给第 `at` 行的压缩：JSON 字符串的内容，外面有引号。从别的会话分出来的，它自己的几行在另一个文件里；分出来以前
    /// 就有的压缩照那边的写，请求的前面才一字不差。
    #[lean]
    pub fn place(&self, at: usize) -> String {
        let own = if self.path.as_os_str().is_empty() { fsx::in_proc(fsx::number(&self.out.file)) } else { word(word::LOG).into() };
        match self.origin().filter(#[cold] |_| at >= self.own()) {
            Some(from) => fill("@\\\" (up to line %; line % is line 1 of the next file) and \\\"%", &[S(&from.to_string_lossy()), N(self.own() as u64), N(self.own() as u64 + 1), S(&own)]),
            None => own,
        }
    }

    /// 只看一份日志：不加锁，不截掉什么。整份扫完：第一句话可能在后面被撤掉。`skip` 是分叉以前有几行（见 [`Log::own`]），不去读，只占着行号：撤回记的
    /// 行号从那里数起。
    #[lean]
    pub(crate) fn skim(path: &Path, skip: usize, m: &mut dyn Measure) -> std::io::Result<Log> {
        let mut log = Log::start(File::open(path)?, path)?;
        log.idx.resize(skip, Entry { off: 0, enc: 0, n: NOTE, kind: OTHER, flags: 0 });
        while log.walk(m, true)?.is_none() {}
        Ok(log)
    }

    /// 已经打开（并且锁着）的日志，从头扫起。
    fn start(file: File, path: &Path) -> std::io::Result<Log> {
        let mut log = Log::empty(file, path)?;
        log.walk = Some(Walk::new());
        Ok(log)
    }

    /// 空的，不用扫。
    fn empty(file: File, path: &Path) -> std::io::Result<Log> {
        Ok(Log { out: Out::new(file)?, idx: Vec::new(), parts: Vec::new(), end: 0, open: false, undone: 0, anew: false, path: path.to_path_buf(), rev: 0, hid: Vec::new(), walk: None })
    }

    /// 前面接上别的日志的头 `len` 个字节：从那个会话分出来的。行号从那里的第一行数起，从头扫起（还没建的也是）。那一段以后不会变：
    /// 日志只往后接。对不上的（文件短了、那里不是一行的末尾）报错，不当成没有前面的对话。
    #[cold]
    pub(crate) fn graft(&mut self, path: &Path, len: u64) -> std::io::Result<()> {
        self.regraft(Some(Arc::new(before(path, len)?)))
    }

    /// 从这里分出去的一份，日志建在 `path`：前面是这一份的头 `rows` 行，已经都写进文件了的（见 [`Log::filed`]）。索引抄过去，不用再扫一遍；读它们用另开的
    /// 只读的句柄，不碰这一份的锁。
    #[lean]
    pub(crate) fn branch(&self, rows: usize, path: &Path) -> std::io::Result<Log> {
        let base = before(&self.path, self.upto(rows))?;
        if !fsx::fstat(&base.file)?.same_file(&self.out.stamp()) {
            return Err(std::io::ErrorKind::Other.into());
        }
        let mut log = Log::unborn(path)?;
        log.end = base.len;
        log.out.graft(Arc::new(base))?;
        log.idx.extend_from_slice(&self.idx[..rows]);
        log.parts.extend(self.parts.iter().take_while(#[cold] |p| (p.0 as usize) < rows));
        Ok(log)
    }

    /// 头 `rows` 行一共多少字节。
    #[cold]
    fn upto(&self, rows: usize) -> u64 {
        self.idx.get(rows).map_or(self.end, #[cold] |e| e.off)
    }

    /// 头 `rows` 行都写进文件了没有。
    #[cold]
    pub(crate) fn filed(&self, rows: usize) -> bool {
        self.out.stamp().size >= self.upto(rows)
    }

    /// 自己的头一行是第几行：从别的会话分出来的，前面的是那边的，不算它做过的事、用掉的。别的都是 0。
    #[inline]
    pub fn own(&self) -> usize {
        if self.forked() { self.past() } else { 0 }
    }

    #[cold]
    #[inline(never)]
    fn past(&self) -> usize {
        self.idx.partition_point(#[cold] |e| e.off < self.out.before())
    }

    /// 给人看的从第几行起：分出来的是它自己的头一行，替那边答的几条结果也跳过；别的是 0。
    #[cold]
    #[inline(never)]
    pub fn top(&self) -> usize {
        let own = self.own();
        // 不照头一句 `USER` 找：撤回了的那一行不再是它。
        own + self.idx[own..].iter().take_while(#[cold] |e| own > 0 && e.kind == TOOL).count()
    }

    /// 是从别的会话分出来的；还没有扫完的也认得。
    #[inline]
    pub fn forked(&self) -> bool {
        self.out.before() > 0
    }

    /// 从哪一份日志分出来的，见 [`Log::own`]。
    #[cold]
    pub(crate) fn origin(&self) -> Option<PathBuf> {
        self.out.base().map(#[cold] |b| b.path.clone())
    }

    #[cold]
    fn regraft(&mut self, base: Option<Arc<Base>>) -> std::io::Result<()> {
        if let Some(base) = base {
            self.out.graft(base)?;
            self.walk = Some(Walk::new());
        }
        Ok(())
    }

    /// 剩下的一口气扫完。
    #[cold]
    fn whole(mut self, m: &mut dyn Measure) -> std::io::Result<Log> {
        loop {
            if let Some(torn) = self.walk(m, true)? {
                self.fit()?;
                if torn {
                    self.trim()?;
                }
                return Ok(self);
            }
        }
    }

    /// 往下扫一块，不等硬盘：交回有没有进展，扫完了的是 `None`。没扫完时索引里是走过的那几行。`m` 替每一行算驱动的几个数，它可能
    /// 数到一行的一半，每次都要给同一个。
    ///
    /// 扫的时候文件被别人动过的，照现在的文件一口气重来（同 [`Log::sync`]）。记下的行后来变了样（重来过、被 `withdraw` 藏起来了）
    /// 的，扫完时重建次数加了一。
    #[cold]
    #[inline(never)]
    pub fn step(&mut self, m: &mut dyn Measure) -> std::io::Result<Option<bool>> {
        let torn = match self.walk(m, false) {
            Ok(Some(torn)) => torn,
            Ok(None) => return Ok(Some(true)),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(Some(false)),
            Err(e) => return Err(e),
        };
        self.fit()?;
        // 动过的不能照这边走到的地方截：后面可能是别人刚写的。
        if fsx::stat(&self.path).ok() != Some(self.out.stamp()) {
            self.sync(m)?;
        } else if torn {
            self.trim()?;
        }
        Ok(None)
    }

    /// 走到头了：里面有没有转换过的撤回的，不是给这里读的，报 `InvalidData`，一个字节都不写。照着读下去，撤回过的话又会发给模型。
    /// 只看一眼的（[`Log::skim`]）不管：标题照样补得出来。
    #[cold]
    fn fit(&self) -> std::io::Result<()> {
        if self.undone > 0 { Err(std::io::ErrorKind::InvalidData.into()) } else { Ok(()) }
    }

    /// 截掉末尾的半行。没截成的留着记号，再扫的时候接着截。
    #[lean]
    fn trim(&mut self) -> std::io::Result<()> {
        self.out.cut(self.end)?;
        self.walk = None;
        Ok(())
    }

    /// 走一块。文件里的每一行在索引里占一项（行号对得上）：空行、只有空白的行是不算数的一项；读不了的行（不是 JSON 对象、有不是
    /// UTF-8 的字节）是一个 [`BAD`] 项，只跳过它自己，后面的照常读。最后一行没有换行的：是一条完整的记录就照样认，不是的是写到
    /// 一半断掉的半行，不记。走到头了的交回 `Some`：末尾有没有这样的半行（在 `end` 后面，归调用方截）。`wait` 见 [`fsx::read_some`]。
    #[cold]
    #[inline(never)]
    fn walk(&mut self, m: &mut dyn Measure, wait: bool) -> std::io::Result<Option<bool>> {
        let Log { idx, parts, end, hid, out, undone, .. } = self;
        let out = &**out;
        let Some(w) = &mut self.walk else { return Ok(Some(false)) };
        if w.torn {
            return Ok(Some(true));
        }
        // 一行走完了：记一项。
        let mut close = #[cold] |line: Line, kind: u8, start: u64, skips: &mut Option<Skips>, m: &mut dyn Measure| {
            let meta = match line {
                Line::Rec => m.end().map(|meta| (kind, meta)),
                Line::Blank => Some((OTHER, Meta::default())),
                _ => None,
            };
            if let (Some(_), Some(s)) = (&meta, skips.take()) {
                hid.push(s.apply(idx));
            }
            let (kind, mut meta) = meta.unwrap_or((BAD, Meta::default()));
            parts.extend(meta.parts.iter().map(|p| (idx.len() as u32, p.0, p.1)));
            let (kind, n, flags) = match kind {
                SWITCH => (OTHER, PRESET, 0),
                MIDWAY => (OTHER, EARLY, 0),
                TOLD => (OTHER, NOTE, 0),
                AGAIN => (OTHER, RESUME, 0),
                TAKEN | GIVEN => {
                    *undone = if kind == TAKEN { undone.saturating_add(1) } else { undone.saturating_sub(1) };
                    (OTHER, 0, 0)
                }
                HALF | LIMIT => {
                    let n = MARK << (kind - HALF);
                    meta.enc = prompt::marked(n).len() as u32;
                    (USER, n, CUT)
                }
                SIGHT => (OTHER, DESCRIBED, meta.flags),
                INNER => {
                    let mut b = [0; SENT.len() + 6];
                    let got = out.peek(&mut b, start, true, false).unwrap_or(0);
                    match b[..got].strip_prefix(SENT.as_bytes()) {
                        Some(n) => {
                            let k = n.iter().take_while(|c| c.is_ascii_digit()).count();
                            let n = core::str::from_utf8(&n[..k]).ok().and_then(fmt::parse_u64);
                            (OTHER, n.and_then(|n| u16::try_from(n).ok()).unwrap_or(0), AGENT)
                        }
                        None => (OTHER, 0, 0),
                    }
                }
                _ => (kind, meta.n, meta.flags),
            };
            idx.push(Entry { off: start, enc: meta.enc, n, kind, flags });
        };
        loop {
            w.buf.drain(..w.at);
            w.base += w.at as u64;
            w.at = 0;
            let have = w.buf.len();
            // 小的日志不占满一块。
            let left = (out.before() + out.stamp().size).saturating_sub(w.base) as usize;
            w.buf.resize(STEP.min(left.max(4096) + 1), 0);
            let got = out.peek(&mut w.buf[have..], w.base + have as u64, wait, true);
            w.buf.truncate(have + *got.as_ref().unwrap_or(&0));
            let (n, have) = (got?, w.buf.len());
            // 只走合法 UTF-8 的那一截；切在一个字中间的尾巴留到下一块（文件到头了还缺半个字的，照坏字节算）。
            let (good, junk) = match core::str::from_utf8(&w.buf) {
                Ok(_) => (have, 0),
                Err(e) => (e.valid_up_to(), e.error_len().unwrap_or(if n == 0 { have - e.valid_up_to() } else { 0 })),
            };
            let mut at = 0;
            while at < good {
                let rest = &w.buf[at..good];
                let nl = rest.iter().position(|&c| c == b'\n');
                if w.line == Line::New {
                    // 行首还不够认种类的，等下一块一起看。
                    if nl.is_none() && rest.len() < HEAD && n > 0 && junk == 0 {
                        break;
                    }
                    w.line = match rest[0] {
                        b'{' => Line::Rec,
                        c if c.is_ascii_whitespace() => Line::Blank,
                        _ => Line::Skip,
                    };
                    if w.line == Line::Rec {
                        w.kind = kind_of(rest);
                        m.start(w.kind);
                        w.skips = rest.starts_with(WITHDRAW).then(Skips::default);
                        if rest.starts_with(br#"{"k":"preset""#) {
                            w.kind = SWITCH;
                        } else if rest.starts_with(br#"{"k":"early""#) || rest.starts_with(br#"{"k":"spent""#) {
                            w.kind = MIDWAY;
                        } else if rest.starts_with(br#"{"k":"inner""#) {
                            w.kind = INNER;
                        } else if rest.starts_with(br#"{"k":"note""#) {
                            w.kind = TOLD;
                        } else if rest.starts_with(br#"{"k":"resume""#) {
                            w.kind = AGAIN;
                        } else if rest.starts_with(SEEN) {
                            w.kind = SIGHT;
                            m.start(SIGHT);
                        } else if rest.starts_with(br#"{"k":"cut""#) {
                            w.kind = if rest.get(10) == Some(&b',') { LIMIT } else { HALF };
                        } else if rest.starts_with(REVERT) {
                            w.kind = TAKEN;
                        } else if rest.starts_with(UNREVERT) {
                            w.kind = GIVEN;
                        }
                    }
                }
                let part = &rest[..nl.unwrap_or(rest.len())];
                match w.line {
                    Line::Rec => {
                        m.feed(part);
                        if let Some(s) = &mut w.skips {
                            s.feed(part);
                        }
                    }
                    Line::Blank if !part.iter().all(u8::is_ascii_whitespace) => w.line = Line::Skip,
                    _ => {}
                }
                at += part.len();
                if nl.is_none() {
                    break;
                }
                close(w.line, w.kind, *end, &mut w.skips, m);
                at += 1;
                *end = w.base + at as u64;
                w.line = Line::New;
            }
            if junk > 0 && at == good {
                // 这一行里有不是 UTF-8 的字节：整行读不了。越过它们接着找行尾。
                w.line = Line::Skip;
                at += junk;
            }
            w.at = at;
            if n == 0 && at == have {
                break;
            }
            // 没读满的一块多半到头了：再读一次就收尾，小的日志一次扫完。
            if have == STEP {
                return Ok(None);
            }
        }
        // 最后一行没有换行：是一条完整的记录就认，不是的是写到一半断掉的半行。
        self.open = w.line == Line::Rec && {
            close(w.line, w.kind, *end, &mut w.skips, m);
            idx.pop_if(|e| e.kind == BAD).is_none()
        };
        let torn = w.line != Line::New && !self.open;
        if !torn {
            *end = w.base + w.at as u64;
        }
        w.torn = torn;
        if !torn {
            self.walk = None;
        }
        Ok(Some(torn))
    }

    /// 没有建成过，重新来过。要不要顺便开套接字照原来说的（`ear`）：派出去的子代理，套接字是看收件目录的时候开的，这里再开一个，前面那个就没有人
    /// 关了。
    #[lean]
    fn unborn_again(path: &Path, ear: i32) -> std::io::Result<Log> {
        let log = Log::unborn(path)?;
        log.out.ear.store(ear, Relaxed);
        Ok(log)
    }

    /// 日志被别人动过没有（大小、修改时间、文件编号有一样对不上，或者文件没了）；动过就照现在的文件重新打开、
    /// 重建索引（没了的新建一个空的），交回 true。写日志、拼请求之前调。自己有一行没写成的也这样重来：写到一半的那一行
    /// 截掉，没写进去的几行从索引里去掉，撤回的那种补记上。没建成的重新来过，下次写的时候再建。
    pub fn sync(&mut self, m: &mut dyn Measure) -> std::io::Result<bool> {
        // 写盘线程这时可能正在建它、写它，几样要照这个先后问：没写成的以后不会再动，下面看到的都是最后的样子；
        // 还没建的，路径上就是没有；建好了的，`own` 要是新文件的。
        let (lost, unborn) = (self.out.lost(), self.out.unborn());
        #[cfg(any(test, feature = "testing"))]
        tests::LATE.take().map(disk::tests::go_on);
        // 自己写的还没写完，大小和修改时间正在变：这时只认得出文件换没换，在原地改的等写完再看。
        let (busy, own) = (self.out.busy(false), self.out.stamp());
        let now = if self.path.as_os_str().is_empty() { fsx::fstat(&self.out.file) } else { fsx::stat(&self.path) };
        let same = |now: &fsx::Stamp| if busy { now.same_file(&own) } else { *now == own && self.out.before() + own.size == self.end };
        if (unborn || now.as_ref().is_ok_and(same)) && !lost {
            return Ok(false);
        }
        self.remake(now.is_ok_and(|now| now.same_file(&own)), unborn, m)?;
        Ok(true)
    }

    /// 照现在的文件重来。`same`：还是原来那个文件。
    #[cold]
    #[inline(never)]
    fn remake(&mut self, same: bool, mut unborn: bool, m: &mut dyn Measure) -> std::io::Result<()> {
        let (rev, mut ear) = (self.rev() + 1, self.ear());
        // 目录整个没有了，人又接着说：照新会话那样建，套接字也一起开。它不是 `/delete` 删的：锁在手里，别的窗口删不掉。
        if self.anew && fsx::stat(self.path.parent().unwrap_or(&self.path)).is_err_and(#[cold] |e| e.kind() == std::io::ErrorKind::NotFound) {
            (unborn, ear) = (true, Out::BIND);
        }
        *self = if same {
            // 在原地改的：接着用手里这个句柄，锁一直拿着。
            self.again(m)?
        } else {
            // 没有建成的；换成了别的文件、没了的另开一个，锁加在新的上面。
            let mut log = if unborn { Log::unborn_again(&self.path, ear)? } else { Log::begin(&self.path)? };
            log.regraft(self.out.base())?;
            log.whole(m)?
        };
        self.rev = rev;
        // 建好了、头一行却没写成的：刚开的套接字接着用。
        if ear > 0 {
            self.out.ear.store(ear, Relaxed);
        }
        Ok(())
    }

    /// 往后写之前：最后一行没有换行的（别人留下的完整的一行），先给它补上。
    pub(crate) fn mend(&mut self) -> std::io::Result<()> {
        if self.out.lost() {
            return Err(std::io::ErrorKind::Other.into());
        }
        if self.open {
            self.out.append(b"\n".to_vec());
            (self.open, self.end) = (false, self.end + 1);
        }
        Ok(())
    }

    /// 正在写的文件。有一行没写成的（磁盘满了、只写进去一截），下一次 [`Log::sync`] 收拾，换成另一个。
    pub fn out(&self) -> Arc<Out> {
        self.out.clone()
    }

    /// 门那边有什么新的（见 [`Out::ear`]），取走。
    pub fn ear(&self) -> i32 {
        let n = self.out.ear.load(Acquire);
        if n > 0 {
            self.out.ear.store(0, Relaxed);
        }
        n
    }

    /// 写日志的几段都进了文件没有。还没有的是 `None`，办完一段时叫一声事件循环；没写成的是 `Some(false)`。
    pub fn landed(&self) -> Option<bool> {
        (!self.out.busy(true)).then(|| !self.out.lost())
    }

    /// 自己写的一行记进索引。
    fn push(&mut self, kind: u8, len: u64, m: Meta) {
        self.parts.extend(m.parts.iter().map(|p| (self.idx.len() as u32, p.0, p.1)));
        self.idx.push(Entry { off: self.end, enc: m.enc, n: m.n, kind, flags: m.flags });
        self.end += len;
    }

    /// 追加一行：`build` 把这条记录写出来，一边写一边交给写盘线程（经 `pen`）、一边交给 `m` 数。写成了没有要等写完才知道
    /// （见 [`Log::landed`]）；当场报错的是前面已经有一行没写成。不内联：记结束的两处各抄一遍，最小构建多约 1 kB。
    #[inline(never)]
    pub fn append(&mut self, pen: &mut Pen, m: &mut dyn Measure, build: &mut dyn FnMut(&mut dyn Sink)) -> std::io::Result<()> {
        self.mend()?;
        pen.wrote = 0;
        let mut rec = Rec { out: &self.out, pen, m: Some(m), kind: OTHER };
        build(&mut rec);
        // 记录的尾巴先交去数，再连着换行一起写。
        rec.measure();
        let (kind, meta) = (rec.kind, m.end().unwrap_or_default());
        pen.w.push(b'\n');
        pen.flush(&self.out);
        self.push(kind, pen.wrote, meta);
        Ok(())
    }

    /// 撤掉第 `from` 行起到末尾的几行：追加一条 `withdraw{skip:[[从,到)]}`（和旧版的一样，没有 `at`），
    /// 索引里把它们藏起来。索引改写了，重建次数加一。报错的（前面有一行没写成）也藏起来了，下一次 [`Log::sync`] 补记。
    #[lean]
    pub fn withdraw(&mut self, from: usize, pen: &mut Pen, m: &mut dyn Measure) -> std::io::Result<()> {
        let to = self.idx.len();
        let wrote = self.append(pen, m, &mut #[cold] |out| {
            let o = out.buf();
            o.extend_from_slice(WITHDRAW);
            o.extend_from_slice(b",\"skip\":[[");
            fmt::u64(from as u64, o);
            o.push(b',');
            fmt::u64(to as u64, o);
            o.extend_from_slice(b"]]}");
        });
        hide(&mut self.idx, from, to);
        self.hid.push(from as u32);
        wrote
    }

    /// 照手里这个文件从头扫一份。有没写成的，没写进文件的几次撤回再记一次：它们撤掉的几行可能早就在文件里。又没写成的，下次再来。
    /// 有没有到这里再问：[`Log::sync`] 开头问的时候，写盘线程可能还没写到那一行，看文件变没变的时候已经写过了。
    #[lean]
    fn again(&self, m: &mut dyn Measure) -> std::io::Result<Log> {
        let mut log = Log::start(self.out.file.try_clone()?, &self.path)?;
        log.regraft(self.out.base())?;
        let mut log = log.whole(m)?;
        if self.out.lost()
            && let Some(new) = self.hid.get(log.hid.len()..)
            && let Some(&from) = new.iter().min()
            && (from as usize) < log.idx.len()
        {
            log.withdraw(from as usize, &mut Pen::default(), m)?;
        }
        Ok(log)
    }

    /// 刚写的一行是 [`PRESET`]、[`EARLY`]、[`NOTE`]、[`RESUME`] 里的哪一种。
    #[cold]
    pub fn mark(&mut self, n: u16) {
        self.idx.last_mut().into_iter().for_each(|e| e.n = n);
    }

    /// 记下一张图写成的文字：`row` 是这一行到 `at` 前面为止的样子。
    #[cold]
    pub(crate) fn describe(&mut self, row: &str, pen: &mut Pen, m: &mut dyn Measure) -> std::io::Result<()> {
        self.append(pen, m, &mut #[cold] |o| whole(o, row))?;
        self.sight(&[row.as_bytes(), b"}"], m);
        Ok(())
    }

    /// 刚写的一行（分成的几截是 `row`）是 [`DESCRIBED`]：照它进请求的样子再数一遍。
    #[lean]
    fn sight(&mut self, row: &[&[u8]], m: &mut dyn Measure) {
        m.start(SIGHT);
        row.iter().for_each(#[cold] |b| m.feed(b));
        if let (Some(e), Some(meta)) = (self.idx.last_mut(), m.end()) {
            (e.enc, e.flags, e.n) = (meta.enc, meta.flags, DESCRIBED);
        }
    }

    /// 刚写的一行派出了第 `n` 个子代理，见 [`SENT`]。
    #[cold]
    pub fn sent(&mut self, n: u32) {
        self.idx.last_mut().into_iter().for_each(|e| (e.n, e.flags) = (u16::try_from(n).unwrap_or(0), AGENT));
    }

    /// 开始流式地写一条回答，写在末尾。
    pub fn stream(&mut self) -> std::io::Result<Streamed> {
        self.mend()?;
        Ok(Streamed { out: self.out.clone(), pen: Pen::default(), tally: None, phase: 0, text: 0, reasoning: 0, ink: Ink::default(), parts: Vec::new() })
    }

    /// 流式写的那一条写完了：记进索引。已经知道没写成的不记，交回 false。
    pub(crate) fn commit(&mut self, st: &Streamed, m: Meta) -> bool {
        self.close(ASSISTANT, st.pen.wrote, m)
    }

    /// 自己往 [`Log::out`] 里分几次接的一行接完了（连换行 `len` 个字节），同 [`Log::commit`]。
    pub fn close(&mut self, kind: u8, len: u64, m: Meta) -> bool {
        let wrote = !self.out.lost();
        if wrote {
            self.push(kind, len, m);
        }
        wrote
    }

    /// 流式写到一半的那一条里界面已经收到的思考（`text` 是 false）或者回答（还转义着，见 [`Streamed::given`]）：从它的
    /// 第 `off` 个字节起的一块读进 `buf`，交回读到了多少。
    #[lean]
    pub fn pending(&self, st: &Streamed, text: bool, off: usize, buf: &mut [u8]) -> usize {
        // 回答的字接在思考（有的话）后面。
        let at = match (text, st.reasoning as usize) {
            (false, _) => OPEN_THOUGHT.len(),
            (true, 0) => OPEN_TEXT.len(),
            (true, before) => OPEN_THOUGHT.len() + before + THEN_TEXT.len(),
        };
        let n = (st.given(text) as usize).saturating_sub(off).min(buf.len());
        // 前面的已经交去写了，后面的还在它的缓冲里。
        let at = at + off;
        let filed = (st.pen.wrote as usize).saturating_sub(at).min(n);
        if self.out.read_at(&mut buf[..filed], self.end + at as u64).is_err() {
            return 0;
        }
        if filed < n {
            let from = at + filed - st.pen.wrote as usize;
            buf[filed..n].copy_from_slice(&st.pen.w[from..from + n - filed]);
        }
        n
    }

    pub fn rev(&self) -> u32 {
        self.rev + self.hid.len() as u32
    }

    /// 重建次数还是 `rev` 的时候看到的，现在前几行还作数：撤掉几行的，那几行前面的都作数；整份重建过的，一行都不作数。
    pub fn kept(&self, rev: u32) -> u32 {
        let since = rev.checked_sub(self.rev).and_then(|k| self.hid.get(k as usize..));
        since.map_or(0, |hid| hid.iter().copied().min().unwrap_or(u32::MAX))
    }

    pub fn len(&self) -> usize {
        self.idx.len()
    }

    /// 文件有多长，还排着要写的也算。
    #[cold]
    pub fn size(&self) -> u64 {
        self.end + self.open as u64
    }

    pub fn entries(&self) -> &[Entry] {
        &self.idx
    }

    /// 换了数法的时候改索引里的几个数（见 [`super::body::recount`]）。
    pub(crate) fn entries_mut(&mut self) -> &mut [Entry] {
        &mut self.idx
    }

    /// 人说的第一句（撤掉的不算）是第几行，他的字在哪一格。
    #[cold]
    pub(crate) fn first_said(&self) -> Option<(usize, &'static str)> {
        let i = self.own() + self.idx[self.own()..].iter().position(|e| e.kind == USER && e.flags & (WOKE | CUT | PEER) == 0)?;
        Some((i, said_in(self.idx[i].flags)))
    }

    /// 最后一条（不认识的、坏了的行、压缩不算）。
    pub fn last(&self) -> Option<&Entry> {
        self.idx.iter().rfind(|e| !matches!(e.kind, OTHER | BAD | COMPACT))
    }

    /// 日志停在一轮的中间。最后一件事是撤回的不是（撤到了一轮的中间；后来又压缩过、记过只给人看的一行也一样）。
    #[cold]
    #[inline(never)]
    pub(crate) fn halfway(&self, io: &mut [u8]) -> bool {
        let e = &self.idx;
        let last = e.iter().rfind(|e| e.kind != COMPACT && !e.midway());
        last.is_some_and(|e| e.kind != OTHER)
            && (0..e.len()).rfind(|&i| !matches!(e[i].kind, OTHER | BAD | COMPACT) && !self.aside(i, io)).is_some_and(|i| e[i].kind != END)
    }

    /// 第 `i` 行是旧版记在一轮外面的回报：退出时停掉的后台命令这类，不叫醒模型的（有 `quiet` 这一格）。它不开一轮。
    pub fn aside(&self, i: usize, io: &mut [u8]) -> bool {
        self.idx[i].kind == USER && self.idx[i].flags & JOB != 0 && self.quiet(i, io)
    }

    #[cold]
    fn quiet(&self, i: usize, io: &mut [u8]) -> bool {
        self.value(i, "quiet", io, &mut Vec::new())
    }

    /// 后台命令启动的比回报的多：最后启动的那一条的编号。撤掉的不算，子代理的报告不算。
    #[cold]
    pub fn owed(&self) -> Option<u64> {
        let of = |kind, bits| self.idx.iter().filter(move |e| e.kind == kind && e.flags & bits == JOB);
        of(TOOL, JOB).next_back().filter(#[cold] |_| of(TOOL, JOB).count() > of(USER, AGENT).count()).map(#[cold] |e| e.n as u64)
    }

    /// 第 `i` 行里第 `part` 个部件前面最近记下的一处（见 [`Meta::parts`]）：（在这一行的哪里，第几个部件）；
    /// 没有就是 (0, 0)，从行首读起。
    pub fn part(&self, i: usize, part: u16) -> (u32, u16) {
        let k = self.parts.partition_point(|p| (p.0, p.2) <= (i as u32, part));
        self.parts[..k].last().filter(|p| p.0 == i as u32).map_or((0, 0), |p| (p.1, p.2))
    }

    /// 每一轮从第几行起：上一轮结束以后头一条人这一边的行，不管是谁说的；不在一轮里的手动压缩、清空自己算一轮。退出以后接着做的是同一轮。
    /// 撤掉的不算。
    #[cold]
    #[inline(never)]
    pub fn turns(&self) -> Vec<usize> {
        let (mut all, mut open) = (Vec::new(), false);
        for (i, e) in self.idx.iter().enumerate().skip(self.own()) {
            match e.kind {
                END => open &= e.n == prompt::RESTARTED,
                USER | COMPACT if !open && (e.kind == USER || !self.starts(i, "\"trigger\":\"auto\"")) => {
                    all.push(i);
                    open = e.kind == USER;
                }
                _ => {}
            }
        }
        all
    }

    /// 第 `i` 行的开头一截里有 `what`。
    #[cold]
    #[inline(never)]
    fn starts(&self, i: usize, what: &str) -> bool {
        self.near(i, false).after(what).is_some()
    }

    /// 最后一次撤回、压缩、清空在第几行（从 1 数），没有过的是 0。会话只是变长的，这个数不变；换一个进程来看也一样。
    #[cold]
    pub fn changed(&self) -> usize {
        // 换模型、换强度的行在索引里和撤回的一样，看了行首才分得开。
        let is = #[cold] |i: &usize| match self.idx[*i] {
            Entry { kind: OTHER, n: 0, flags: 0, .. } => self.starts(*i, "{\"k\":\"withdraw\""),
            e => e.kind == COMPACT,
        };
        (0..self.idx.len()).rev().find(is).map_or(0, #[cold] |i| i + 1)
    }

    /// 第 `i` 行有多少字节（不算换行）。
    pub fn line_len(&self, i: usize) -> usize {
        let next = self.idx.get(i + 1).map_or(self.end + self.open as u64, |e| e.off);
        (next - self.idx[i].off - 1) as usize
    }

    /// 只有 `want` 认的那几行的一份，给别的线程读，这里不等硬盘。每一行后面垫一项，记着它到哪为止。
    #[cold]
    #[inline(never)]
    pub fn only(&self, want: fn(&Entry) -> bool) -> Log {
        let mut idx = Vec::new();
        for (i, &e) in self.idx.iter().enumerate().filter(#[cold] |(_, e)| want(e)) {
            idx.extend([e, Entry { off: e.off + self.line_len(i) as u64 + 1, enc: 0, n: 0, kind: OTHER, flags: 0 }]);
        }
        Log { out: self.out.clone(), idx, parts: Vec::new(), end: self.end, open: self.open, undone: 0, anew: false, path: PathBuf::new(), rev: 0, hid: Vec::new(), walk: None }
    }

    /// 第 `i` 行从第 `off` 个字节起的一块读进 `buf`，交回读到了多少（到行尾为止，不带换行）。
    pub fn read_part(&self, i: usize, off: usize, buf: &mut [u8]) -> usize {
        let n = self.line_len(i).saturating_sub(off).min(buf.len());
        self.fetch(self.idx[i].off + off as u64, &mut buf[..n])
    }

    /// 文件里从 `off` 起的一块读进 `buf`（可以跨行，到日志末尾为止），不等硬盘：交回读到了多少，可能短一截；读不到的是 0，一点都不在
    /// 内存里的是 `None`。`ahead` 见 [`fsx::read_some`]。
    pub fn read_now(&self, off: u64, buf: &mut [u8], ahead: bool) -> Option<usize> {
        let n = (self.end.saturating_sub(off) as usize).min(buf.len());
        match self.out.read_now(&mut buf[..n], off, ahead) {
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => None,
            got => Some(got.unwrap_or(0)),
        }
    }

    /// 从 `off` 起读满 `buf`，交回读到了多少（读不到的是 0）。正扫着的，刚走过的那一块在手里，不读盘。
    fn fetch(&self, off: u64, buf: &mut [u8]) -> usize {
        let held = self.walk.as_ref().and_then(|w| w.buf.get(off.checked_sub(w.base)? as usize..)?.get(..buf.len()));
        match held {
            Some(b) => buf.copy_from_slice(b),
            None if self.out.read_at(buf, off).is_err() => return 0,
            None => {}
        }
        buf.len()
    }

    /// 第 `i` 行一块一块（经 `io`）走扫描器，每一步交给 `f`。
    #[cold]
    #[inline(never)]
    pub fn scan(&self, i: usize, io: &mut [u8], f: &mut Step) {
        let (mut scan, mut off) = (Scan::default(), 0);
        loop {
            let n = self.read_part(i, off, io);
            let mut b = &io[..n];
            off += n;
            loop {
                let (used, tok) = scan.next(b);
                if tok == Tok::Bad || !f(&scan, tok, &b[..used], *b.get(used).unwrap_or(&0)) {
                    return;
                }
                b = &b[used..];
                if tok == Tok::More {
                    break;
                }
            }
            if n == 0 {
                return;
            }
        }
    }

    /// 第 `i` 行最外层的 `key` 的值（头一个）的原文接到 `out` 后面；读到它为止，后面的不读。交回找到没有。
    /// 五处用，合成一份省 190 字节。
    #[inline(never)]
    pub fn value(&self, i: usize, key: &str, io: &mut [u8], out: &mut Vec<u8>) -> bool {
        let (mut on, mut found) = (false, false);
        self.scan(i, io, &mut #[cold] |s, tok, used, _| {
            if on {
                out.extend_from_slice(used);
                found = tok == Tok::End && s.depth() == 1;
                return !found;
            }
            on = tok == Tok::Value && s.depth() == 1 && s.key() == key.as_bytes();
            true
        });
        found
    }

    /// 从第 `from` 行起每一笔用掉的，一笔叫一次 `f`：回答、写摘要、没有写成回答的、写成文字的图，还有子代理报上来的（一个模型一份，第三个是假的）。
    /// 撤掉的也在内；那一行没有报用量的也叫，里面没有数。分叉以前的不是它用的。
    #[lean]
    pub fn bills(&self, from: usize, io: &mut [u8], f: &mut dyn FnMut(&Entry, &Near, bool)) {
        for (i, e) in self.idx.iter().enumerate().skip(from.max(self.own())) {
            // 撤掉的只换了种类，几位还在。
            if matches!(e.kind, USER | OTHER) && e.flags & AGENT == AGENT {
                let mut raw = Vec::new();
                self.value(i, "spent", io, &mut raw);
                json::Raw(core::str::from_utf8(&raw).unwrap_or_default()).each(&mut #[cold] |x| f(e, &Near::of(x.0.as_bytes()), false));
            } else if matches!(e.kind, ASSISTANT | COMPACT | OTHER) {
                f(e, &self.near(i, true), true);
            }
        }
    }

    /// 第 `i` 行的开头，`end` 是末尾。每一轮都用它找最近的用量（`session::told`）。
    pub fn near(&self, i: usize, end: bool) -> Near {
        let mut b = [0; NEAR];
        let off = if end { self.line_len(i).saturating_sub(NEAR) } else { 0 };
        let n = self.read_part(i, off, &mut b);
        Near(b, n)
    }
}

/// 一个会话到现在一共用掉多少，写在 `meta.json` 里，列会话的时候不用读日志。和 [`Log::bills`] 从头加的是同一个数：撤掉的也算，那一行还在。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Paid {
    /// 已经加到日志的第几行。
    pub rows: u32,
    /// 发的、收的一共多少 token。
    pub tokens: u64,
    /// 一种币一份，照用到的先后。
    pub cost: Vec<Cost>,
}

impl Paid {
    /// 接着加 `log` 里新的几行，一行读末尾的一小截：平常每一轮只有新的几行。
    #[optimize(size)]
    #[inline(never)]
    pub fn count(&mut self, log: &Log) {
        self.fit(log);
        for i in self.rows as usize..log.len() {
            let e = &log.entries()[i];
            if e.kind == ASSISTANT {
                self.add(&log.near(i, true));
            } else if matches!(e.kind, COMPACT | OTHER) || e.kind == USER && e.flags & AGENT == AGENT {
                self.odd(log, i);
            }
            self.rows += 1;
        }
    }

    /// 日志短了的从头加；分叉以前的几行不加。
    #[inline]
    fn fit(&mut self, log: &Log) {
        if self.rows as usize > log.len() || (self.rows as usize) < log.own() {
            (#[cold] || *self = Paid { rows: log.own() as u32, ..Paid::default() })();
        }
    }

    /// 同 [`Paid::count`]，打开会话的时候用：没有记着的旧会话可能有几万行，`io` 有多大就一次读多大。
    #[lean]
    pub fn catch_up(&mut self, log: &Log, io: &mut [u8]) {
        self.fit(log);
        // 手里的一块从文件的哪里起、有多长。
        let (mut base, mut have) = (0, 0);
        for i in self.rows as usize..log.len() {
            let (e, len) = (&log.entries()[i], log.line_len(i));
            if matches!(e.kind, ASSISTANT | COMPACT) || e.kind == OTHER && e.flags & AGENT != AGENT {
                let (from, n) = (e.off + len.saturating_sub(NEAR) as u64, len.min(NEAR));
                if from < base || from + n as u64 > base + have as u64 {
                    (base, have) = (from, io.len().min((log.size() - from) as usize));
                    if log.out.read_at(&mut io[..have], from).is_err() {
                        have = 0;
                    }
                }
                let at = (from - base) as usize;
                self.add(&Near::of(io[..have].get(at..at + n).unwrap_or_default()));
            } else if matches!(e.kind, OTHER | USER) && e.flags & AGENT == AGENT {
                self.odd(log, i);
            }
            self.rows += 1;
        }
    }

    /// 写成 `meta.json` 里的 `spent` 那一格，前面带着逗号；美元的不写 `currency`。
    #[optimize(size)]
    #[inline(never)]
    pub fn put(&self, out: &mut Vec<u8>) {
        let mut put = |key: &str, n| {
            out.extend_from_slice(key.as_bytes());
            fmt::u64(n, out);
        };
        put(",\"spent\":{\"rows\":", self.rows as u64);
        put(",\"tokens\":", self.tokens);
        let mut key = ",\"cost\":[{\"n\":";
        for c in &self.cost {
            out.extend_from_slice(core::mem::replace(&mut key, "},{\"n\":").as_bytes());
            fmt::u64(c.n, out);
            if c.unit[0] > 0 {
                currency(&c.unit, out);
            }
        }
        out.extend_from_slice(if self.cost.is_empty() { b"}" } else { b"}]}" });
    }

    /// 不是回答的一行，同 [`Log::bills`]：子代理的报告里一个模型一份。
    #[lean]
    fn odd(&mut self, log: &Log, i: usize) {
        if log.entries()[i].kind == COMPACT || log.entries()[i].flags & AGENT != AGENT {
            return self.add(&log.near(i, true));
        }
        let mut raw = Vec::new();
        log.value(i, "spent", &mut [0; 4096], &mut raw);
        let all = json::Raw(core::str::from_utf8(&raw).unwrap_or_default());
        let mut at = 1;
        while let Some((_, one, next)) = all.item(at) {
            self.add(&Near::of(one.0.as_bytes()));
            at = next;
        }
    }

    /// 加上 `row` 里的 `usage` 那一格，见 [`Near::usage`]：平常每一轮都走，所以不叫那一个。
    #[optimize(size)]
    #[inline(never)]
    fn add(&mut self, row: &Near) {
        if row.after("\"usage\":{").is_none() {
            return;
        }
        for key in ["\"input\":", "\"output\":"] {
            self.tokens = self.tokens.saturating_add(row.number(key).unwrap_or(0));
        }
        let Some(n) = row.number("\"cost\":") else { return };
        let unit = row.unit();
        match self.cost.iter_mut().find(|x| x.unit == unit) {
            Some(x) => x.n = x.n.saturating_add(n),
            None => self.cost.push(Cost { n, unit }),
        }
    }
}

/// [`Near`] 有这么多字节：一条回答的用量、一次压缩的几个数都离行首、行尾不到这么远。
pub const NEAR: usize = 512;

/// 一行开头或者末尾的一小截，和它有多少字节。
pub struct Near([u8; NEAR], usize);

impl Near {
    /// `text` 开头的一小截，一样地找。
    #[cold]
    pub fn of(text: &[u8]) -> Near {
        let (mut b, n) = ([0; NEAR], text.len().min(NEAR));
        b[..n].copy_from_slice(&text[..n]);
        Near(b, n)
    }

    /// `key`（带着引号、冒号）后面从哪起。字符串里的引号都转义了，认不错。
    pub fn after(&self, key: &str) -> Option<&[u8]> {
        let b = &self.0[..self.1];
        Some(&b[fmt::find(b, key.as_bytes())? + key.len()..])
    }

    /// 里面的 `usage` 那一格；没有的都是 0。
    #[lean]
    pub fn usage(&self) -> Usage {
        let names = "\"input\":|\"output\":|\"cache_read\":|\"cache_write\":|\"cost\":";
        if self.after("\"usage\":{").is_none() {
            return Usage::default();
        }
        let [input, output, cache_read, cache_write, n] = [0, 1, 2, 3, 4].map(#[cold] |i| self.number(nth(names, '|', i)).unwrap_or(0));
        Usage { input, output, cache_read, cache_write, broke: false, cost: Cost { n, unit: self.unit() } }
    }

    /// 是哪一种币，见 [`Cost::unit`]。
    fn unit(&self) -> [u8; 3] {
        // 写出来的时候不洗，所以只认字母。
        let unit = self.after("\"currency\":\"").and_then(|b| b.first_chunk().copied());
        unit.filter(|u: &[u8; 3]| u.iter().all(u8::is_ascii_uppercase)).unwrap_or_default()
    }

    /// `key` 后面的那个数。
    pub fn number(&self, key: &str) -> Option<u64> {
        let b = self.after(key)?;
        fmt::parse_u64(core::str::from_utf8(&b[..b.iter().take_while(|c| c.is_ascii_digit()).count()]).ok()?)
    }
}

/// 写记录的一方往里接字的口子：字接进 [`Sink::buf`]，接了一截以后调 [`Sink::spill`]，攒够一块的就交给写盘线程。
pub trait Sink {
    fn buf(&mut self) -> &mut Vec<u8>;
    fn spill(&mut self);
    /// 这条记录到现在写了多少字节。
    fn pos(&self) -> u32;
}

/// 测试里把记录写进内存看。
#[cfg(any(test, feature = "testing"))]
impl Sink for Vec<u8> {
    fn buf(&mut self) -> &mut Vec<u8> {
        self
    }

    fn spill(&mut self) {}

    fn pos(&self) -> u32 {
        self.len() as u32
    }
}

/// 攒够这么多就交去写。
const BLOCK: usize = 4096;
/// 两次 `spill` 之间最多接这么多：转义以后最长的一截（[`PIECE`] 个字节，每个最多变成 6 个）和几个键。
const BURST: usize = 2048;
/// 长字符串一次转义这么多字节。
const PIECE: usize = 256;
/// 短的一行先占这么多，写过一半就换成 `BLOCK + BURST`。
const SHORT: usize = 1024;

/// 一条正在写的记录还没交去写的那一小块，和已经交了多少。
#[derive(Default)]
pub struct Pen {
    w: Vec<u8>,
    wrote: u64,
}

impl Pen {
    fn flush(&mut self, out: &Arc<Out>) {
        self.wrote += self.w.len() as u64;
        // 整块交过去，写完了由那一边放掉：这里不留着。
        out.append(core::mem::take(&mut self.w));
    }
}

/// 往日志末尾写的一条记录。
struct Rec<'a> {
    out: &'a Arc<Out>,
    pen: &'a mut Pen,
    /// 一边写一边数；没有的是照字数算（见 [`Streamed::m`]）。
    m: Option<&'a mut dyn Measure>,
    kind: u8,
}

impl Rec<'_> {
    /// 缓冲里的这一块交去数（头一块带着行首，种类在这时认）。
    fn measure(&mut self) {
        let Some(m) = &mut self.m else { return };
        if self.pen.wrote == 0 {
            self.kind = kind_of(&self.pen.w);
            m.start(self.kind);
        }
        m.feed(&self.pen.w);
    }
}

impl Sink for Rec<'_> {
    fn buf(&mut self) -> &mut Vec<u8> {
        // 多半的行很短，正在收回答的每个会话又各有一块：短的只占一点，写长了才换成整块的。
        let w = &mut self.pen.w;
        let want = if w.len() <= SHORT / 2 { SHORT } else { BLOCK + BURST };
        if w.capacity() < want {
            w.reserve_exact(want - w.len());
        }
        w
    }

    fn spill(&mut self) {
        if self.pen.w.len() >= BLOCK {
            self.measure();
            self.pen.flush(self.out);
        }
    }

    fn pos(&self) -> u32 {
        self.pen.wrote as u32 + self.pen.w.len() as u32
    }
}

/// 一段原样的字（长的分成几截接）。
fn put(out: &mut dyn Sink, bytes: &[u8]) {
    for part in bytes.chunks(BURST) {
        out.buf().extend_from_slice(part);
        out.spill();
    }
}

/// 一个字符串。
fn esc(out: &mut dyn Sink, s: &str) {
    out.buf().push(b'"');
    inner(out, s);
    out.buf().push(b'"');
}

/// 字符串引号里面的一段：一截一截转义。
fn inner(out: &mut dyn Sink, mut s: &str) {
    while !s.is_empty() {
        let mut n = s.len().min(PIECE);
        while !s.is_char_boundary(n) {
            n -= 1;
        }
        json::esc_inner(&s[..n], out.buf());
        out.spill();
        s = &s[n..];
    }
}

/// 一句话后面没有读完的：先是 `buf` 里开头的 `have` 个字节，再是一次次读来的。`read` 收到的数是已经读了多少，交回 0 是读完了；
/// 读得比硬盘写得快、要等一等的，由它等。
pub struct More<'a> {
    pub buf: &'a mut [u8],
    pub have: usize,
    pub read: &'a mut dyn FnMut(usize, &mut [u8]) -> usize,
}

/// 字符串里接上读到的，读一块写一块，不攒整份。不是 UTF-8 的字节换成 `\u{fffd}`；切在一个字中间的尾巴等下一块。
#[cold]
#[inline(never)]
fn pour(out: &mut dyn Sink, more: &mut More) {
    let mut all = 0;
    loop {
        let n = (more.read)(all, &mut more.buf[more.have..]);
        (all, more.have) = (all + n, more.have + n);
        let got = &more.buf[..more.have];
        let keep = if n > 0 { fmt::torn(got) } else { 0 };
        inner(out, &String::from_utf8_lossy(&got[..got.len() - keep]));
        if n == 0 {
            return;
        }
        more.buf.copy_within(more.have - keep..more.have, 0);
        more.have = keep;
    }
}

fn open_record(out: &mut dyn Sink, kind: &str) {
    let o = out.buf();
    o.clear();
    o.extend_from_slice(b"{\"k\":\"");
    o.extend_from_slice(kind.as_bytes());
    o.push(b'"');
}

fn key(out: &mut dyn Sink, name: &str) {
    let o = out.buf();
    o.extend_from_slice(b",\"");
    o.extend_from_slice(name.as_bytes());
    o.extend_from_slice(b"\":");
}

fn num(out: &mut dyn Sink, name: &str, v: u64) {
    key(out, name);
    fmt::u64(v, out.buf());
}

fn close_record(out: &mut dyn Sink) {
    num(out, "at", fmt::now_ms());
    out.buf().push(b'}');
}

/// `user{context,text,…,at}`；`context` 空的不写。`tail` 是别处交进会话的那一句（不是人说的）多记的几格，已经写成
/// `,"键":值` 的样子，原样接上；人说的是空的。拼请求只认 `context`、`text`。`more` 是接在 `text` 后面的，见 [`pour`]。
pub fn user_with(out: &mut dyn Sink, context: &str, text: &str, more: Option<&mut More>, tail: &[&str]) {
    open_record(out, "user");
    if !context.is_empty() {
        key(out, "context");
        esc(out, context);
    }
    key(out, "text");
    out.buf().push(b'"');
    inner(out, text);
    if let Some(m) = more {
        pour(out, m);
    }
    out.buf().push(b'"');
    tail.iter().for_each(|t| put(out, t.as_bytes()));
    close_record(out);
}

#[cfg(any(test, feature = "testing"))]
pub fn user(out: &mut dyn Sink, context: &str, text: &str, tail: &str) {
    user_with(out, context, text, None, &[tail]);
}

/// 一次回答里的一个调用：编号、名字，和已经是 JSON 字符串内容的参数原文。
pub struct CallRef<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub args_raw: &'a [u8],
}

/// 一次请求用掉的 token，和它们值多少。
#[derive(Clone, Copy, Debug, Default)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// 前面发过的变了，缓存从那里起不作数。
    pub broke: bool,
    pub cost: Cost,
}

/// 一笔钱；不知道是多少的是 0。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cost {
    /// 多少个万亿分之一元。
    pub n: u64,
    /// 哪一种币，三个大写字母；美元是三个 0。
    pub unit: [u8; 3],
}

/// `usage` 那一格。没有断的不写 `broke`（写成数：旧版的这一格里只认数），不知道花了多少的不写 `cost`，美元的不写 `currency`。
pub fn usage(u: &Usage, out: &mut Vec<u8>) {
    let names = ",\"usage\":{\"input\":|,\"output\":|,\"cache_read\":|,\"cache_write\":|,\"broke\":|,\"cost\":";
    for (i, n) in [u.input, u.output, u.cache_read, u.cache_write, u.broke as u64, u.cost.n].into_iter().enumerate() {
        if i < 4 || n > 0 {
            out.extend_from_slice(nth(names, '|', i).as_bytes());
            fmt::u64(n, out);
        }
    }
    if u.cost.n > 0 && u.cost.unit[0] > 0 {
        currency(&u.cost.unit, out);
    }
    out.push(b'}');
}

#[lean]
fn currency(unit: &[u8], out: &mut Vec<u8>) {
    [b",\"currency\":\"", unit, b"\""].iter().for_each(|s| out.extend_from_slice(s));
}

/// 驱动要原样记进 `kept` 那一格的几段：先到的先放在这里，调用写完了才轮到它们。平常 4～20 kB；超过 [`HELD`] 的写进一个没有名字的文件。
#[derive(Default)]
struct Held {
    w: Vec<u8>,
    out: Option<Arc<Out>>,
    len: u64,
}

const HELD: usize = 64 * 1024;

impl Held {
    /// `dir` 是文件开在哪个目录里。
    #[cold]
    #[inline(never)]
    fn add(&mut self, raw: &[u8], dir: &Path) {
        self.w.extend_from_slice(raw);
        if self.w.len() < if self.out.is_some() { BLOCK } else { HELD } {
            return;
        }
        if self.out.is_none() {
            self.out = fsx::nameless(dir).and_then(Out::new).ok();
        }
        if let Some(out) = &self.out {
            self.len += self.w.len() as u64;
            out.append(core::mem::take(&mut self.w));
        }
    }

    /// 都写出去，文件里的一块一块抄。
    #[cold]
    #[inline(never)]
    fn pour(&self, out: &mut dyn Sink) {
        let (mut buf, mut at) = ([0; BURST], 0);
        while let Some(file) = self.out.as_ref().filter(|_| at < self.len) {
            let n = BURST.min((self.len - at) as usize);
            // 读不回来的，这一行就是一条坏行：重开的时候跳过它。
            if file.read_at(&mut buf[..n], at).is_err() {
                return;
            }
            put(out, &buf[..n]);
            at += n as u64;
        }
        put(out, &self.w);
    }
}

/// 一边写一边数的回答才有的。chat 没有：它的长度照字数就算得出来，也没有要先放着的。
struct Tally {
    m: Box<dyn Measure>,
    held: Held,
}

/// 回答的后半条：`calls,kept,usage,model,first,ms,at` 和收尾的 `}`。每个调用从哪起记进 `parts`（见 [`Meta::parts`]）。`kept` 见 [`Streamed::finish`]。
#[allow(clippy::too_many_arguments)]
fn assistant_tail(out: &mut dyn Sink, calls: &[CallRef], kept: &str, held: Option<&Held>, usage: &Usage, model: &str, first: Option<u64>, ms: u64, parts: &mut Vec<(u32, u16)>) {
    if !calls.is_empty() {
        key(out, "calls");
        out.buf().push(b'[');
        for (i, c) in calls.iter().enumerate() {
            if i > 0 {
                out.buf().push(b',');
            }
            note(parts, out.pos(), i as u16 + 1);
            out.buf().extend_from_slice(b"{\"id\":");
            esc(out, c.id);
            key(out, "name");
            esc(out, c.name);
            key(out, "args");
            out.buf().push(b'"');
            put(out, c.args_raw);
            out.buf().extend_from_slice(b"\"}");
        }
        out.buf().push(b']');
    }
    if !kept.is_empty() {
        key(out, "kept");
        out.buf().extend_from_slice(kept.as_bytes());
        if let Some(held) = held {
            held.pour(out);
        }
    }
    self::usage(usage, out.buf());
    key(out, "model");
    esc(out, model);
    if let Some(f) = first {
        num(out, "first", f);
    }
    num(out, "ms", ms);
    close_record(out);
}

/// `assistant{text,reasoning,calls,usage,model,first,ms,at}` 一次写成（测试里造日志用）。
#[cfg(any(test, feature = "testing"))]
pub fn assistant(out: &mut Vec<u8>, text_raw: &[u8], reasoning_raw: &[u8], calls: &[CallRef], usage: &Usage, model: &str, first: Option<u64>, ms: u64) {
    open_record(out, "assistant");
    for (name, raw) in [("text", text_raw), ("reasoning", reasoning_raw)] {
        if !raw.is_empty() {
            key(out, name);
            out.push(b'"');
            out.extend_from_slice(raw);
            out.push(b'"');
        }
    }
    assistant_tail(out, calls, "", None, usage, model, first, ms, &mut Vec::new());
}

/// 流式地把一条 `assistant` 记录写进日志：思考和回答的字一边收一边交去写（经一块 4 kB 的小缓冲），不在内存里攒整段。
/// 模型流过来的字已经是转义好的 JSON 字符串内容，原样写。写完调 [`Log::commit`]；一个字都没收到的可以直接丢掉
/// （这时什么都还没写）。
///
/// 一条记录里先写 `reasoning` 再写 `text`（到达的先后；读的一方按名字认，拼请求时也照这个先后出）。回答的字开始以后才到的思考
/// 不进日志（那一格已经收口了）。
pub struct Streamed {
    out: Arc<Out>,
    pen: Pen,
    tally: Option<Box<Tally>>,
    phase: u8,
    /// 写进去的回答、思考各多少字节（转义后的）。
    pub text: u32,
    pub reasoning: u32,
    /// 回答里有没有不是空白的字。
    pub ink: Ink,
    /// 这一条的 [`Meta::parts`]，写完后半条就齐了。
    pub parts: Vec<(u32, u16)>,
}

const OPEN_THOUGHT: &[u8] = b"{\"k\":\"assistant\",\"reasoning\":\"";
/// 排在一行最前面的思考，它的头一个字在这一行的第几个字节。
pub const THOUGHT_AT: u32 = OPEN_THOUGHT.len() as u32;
const OPEN_TEXT: &[u8] = b"{\"k\":\"assistant\",\"text\":\"";
const THEN_TEXT: &[u8] = b"\",\"text\":\"";

impl Streamed {
    /// 回答（`text`）、思考的原文到这里有多少个字节：界面收到的就是这么多。
    pub fn given(&self, text: bool) -> u32 {
        if text { self.text } else { self.reasoning }
    }

    /// 不内联：几处各抄一遍，最小构建多约 600 字节。
    #[inline(never)]
    fn put(&mut self, bytes: &[u8]) {
        put(&mut Rec { out: &self.out, pen: &mut self.pen, m: self.tally.as_mut().map(|x| &mut *x.m as _), kind: ASSISTANT }, bytes);
    }

    pub fn thought(&mut self, raw: &[u8]) {
        match self.phase {
            // 刚开始想，还没有字。
            0 if raw.is_empty() => return,
            0 => {
                self.put(OPEN_THOUGHT);
                self.phase = 1;
            }
            1 => {}
            _ => return,
        }
        self.reasoning += raw.len() as u32;
        self.put(raw);
    }

    pub fn said(&mut self, raw: &[u8]) {
        match self.phase {
            0 => self.put(OPEN_TEXT),
            1 => self.put(THEN_TEXT),
            _ => {}
        }
        self.phase = 2;
        self.text += raw.len() as u32;
        self.ink.feed(raw);
        self.put(raw);
    }

    /// 收到过字没有。
    pub fn any(&self) -> bool {
        self.phase != 0
    }

    /// 从头起一边写一边数，写完了照 `m` 数的记进索引。
    #[cold]
    #[inline(never)]
    pub fn count(&mut self, m: Box<dyn Measure>) {
        self.tally = Some(Box::new(Tally { m, held: Held::default() }));
    }

    pub fn counted(&self) -> bool {
        self.tally.is_some()
    }

    /// `kept` 那一格里又到了一段，见 [`Held`]。只有一边写一边数的才有。
    #[cold]
    pub fn hold(&mut self, raw: &str, dir: &Path) {
        if let Some(x) = &mut self.tally {
            x.held.add(raw.as_bytes(), dir);
        }
    }

    /// 写完后半条和行尾的换行；写成了没有由 [`Log::commit`] 交回。`kept` 是驱动要原样记下的一格（JSON），后面接收着的几段
    /// （[`Streamed::hold`]）；空的是不记。
    pub fn finish(&mut self, calls: &[CallRef], kept: &str, usage: &Usage, model: &str, first: Option<u64>, ms: u64) {
        self.put(if self.phase == 0 { b"{\"k\":\"assistant\"" } else { b"\"" });
        if self.reasoning > 0 {
            note(&mut self.parts, THOUGHT_AT + self.reasoning, 0);
        }
        let (m, held) = self.tally.as_mut().map(|x| (&mut *x.m as _, &x.held)).unzip();
        let mut rec = Rec { out: &self.out, pen: &mut self.pen, m, kind: ASSISTANT };
        assistant_tail(&mut rec, calls, kept, held, usage, model, first, ms, &mut self.parts);
        rec.measure();
        self.pen.w.push(b'\n');
        self.pen.flush(&self.out);
    }

    /// 一边写一边数的，写完了交回数出来的。
    #[cold]
    pub fn meta(&mut self) -> Meta {
        self.tally.as_mut().and_then(|x| x.m.end()).unwrap_or_default()
    }
}

/// 工具交回的一张图：日志里只记它存着的那一份（[`super::pics`]）叫什么、从哪里看的、类型、宽高和大小。没有存的（`blob` 是空的），
/// 内容留在原来的文件里。大小是发出去以前对一对用的：断电会留下空的、半截的。
pub struct ImageRef<'a> {
    pub blob: &'a str,
    pub path: &'a str,
    pub mime: &'a str,
    pub size: u64,
    pub width: u32,
    pub height: u32,
}

/// `tool{id,name,ok,output,images,…,at}`。`tail` 同 [`user`] 的：启动后台命令的那一次多记它的编号和说明，动了定时的记 `woke`
/// （见 [`TIMED`]），被打断的记 `cancelled`（见 [`CANCELLED`]），别的是空的；不发给模型。
pub fn tool(out: &mut dyn Sink, id: &str, name: &str, ok: bool, output: &str, image: Option<&ImageRef>, tail: &str) {
    open_record(out, "tool");
    key(out, "id");
    esc(out, id);
    key(out, "name");
    esc(out, name);
    key(out, "ok");
    out.buf().extend_from_slice(if ok { b"true" } else { b"false" });
    key(out, "output");
    esc(out, output);
    if let Some(im) = image {
        key(out, "images");
        out.buf().extend_from_slice(b"[{\"type\":");
        esc(out, im.mime);
        key(out, "path");
        esc(out, im.path);
        num(out, "width", im.width as u64);
        num(out, "height", im.height as u64);
        num(out, "size", im.size);
        if !im.blob.is_empty() {
            key(out, "blob");
            esc(out, im.blob);
        }
        out.buf().extend_from_slice(b"}]");
    }
    put(out, tail.as_bytes());
    close_record(out);
}

/// 别处写好了的一条：`form` 是到 `at` 前面为止的样子。
pub fn whole(out: &mut dyn Sink, form: &str) {
    put(out, form.as_bytes());
    close_record(out);
}

/// `end{reason,error,at}`。
pub fn end(out: &mut dyn Sink, reason: &str, error: Option<&str>) {
    open_record(out, "end");
    key(out, "reason");
    esc(out, reason);
    if let Some(e) = error {
        key(out, "error");
        esc(out, e);
    }
    close_record(out);
}

/// 测试里造日志、看日志用。
#[cfg(any(test, feature = "testing"))]
impl Log {
    /// 原样追加一行。
    pub fn put_raw(&mut self, line: &[u8], m: &mut dyn Measure) -> std::io::Result<()> {
        self.append(&mut Pen::default(), m, &mut |o| put(o, line))?;
        if line.starts_with(br#"{"k":"early""#) || line.starts_with(br#"{"k":"spent""#) {
            self.mark(EARLY);
        }
        if line.starts_with(SEEN) {
            self.sight(&[line], m);
        }
        Ok(())
    }

    /// 另开一份不加锁的（原来的那一份还开着），拿来对照索引。看的是文件，所以等写完再看。
    pub fn peek(path: &Path, m: &mut dyn Measure) -> std::io::Result<Log> {
        disk::wait();
        Log::start(fsx::open_append(path)?, path)?.whole(m)
    }

    pub fn line(&self, i: usize) -> Vec<u8> {
        let mut buf = vec![0; self.line_len(i)];
        assert_eq!(self.read_part(i, 0, &mut buf), buf.len());
        buf
    }
}

#[cfg(any(test, feature = "testing"))]
#[cfg_attr(not(test), allow(dead_code, unused_imports))] // 里面的测试没有编进来
pub mod tests {
    use std::io::Write;

    use super::*;
    use crate::base::fsx::test_dir;
    use crate::testkit::Enc;

    thread_local! {
        /// [`Log::sync`] 问过「有没有没写成的」以后，放掉这一个再往下走。
        pub static LATE: core::cell::Cell<Option<std::io::PipeReader>> = const { core::cell::Cell::new(None) };
    }

    /// 只数字节数的：一行多长就记多长，合法不合法照扫描器说的；另数一共数过几行。
    #[derive(Default)]
    struct Plain {
        scan: Scan,
        n: u32,
        bad: bool,
        lines: u32,
    }

    impl Measure for Plain {
        fn start(&mut self, _: u8) {
            *self = Plain { lines: self.lines + 1, ..Plain::default() };
        }

        fn feed(&mut self, mut b: &[u8]) {
            self.n += b.len() as u32;
            loop {
                let (n, tok) = self.scan.next(b);
                b = &b[n..];
                match tok {
                    Tok::More => return,
                    Tok::Bad => return self.bad = true,
                    _ => {}
                }
            }
        }

        fn end(&mut self) -> Option<Meta> {
            (!self.bad && self.scan.end()).then_some(Meta { enc: self.n, ..Meta::default() })
        }
    }

    impl Log {
        /// 写一行，等它写完；没写成的收拾好再报错。
        fn put(&mut self, line: &[u8]) -> std::io::Result<()> {
            self.put_raw(line, &mut Plain::default())?;
            disk::wait();
            if self.out.lost() {
                self.sync(&mut Plain::default())?;
                return Err(std::io::ErrorKind::Other.into());
            }
            Ok(())
        }
    }

    fn open(path: &Path) -> Log {
        Log::open(path, &mut Plain::default()).unwrap()
    }

    /// 一块一块读来的话，和整份拿到再写的一字不差；不是 UTF-8 的字节换成 `\u{fffd}`。
    #[test]
    fn a_message_read_piece_by_piece_is_written_whole() {
        let bits: [&[u8]; 9] = [b"a", "é".as_bytes(), "中".as_bytes(), "😀".as_bytes(), b"\"\\\n", b"\x01", b"\xff", b"\xe4\xb8", b"\xf0\x9f\x98"];
        let mut seed = 7u32;
        for round in 0..60 {
            let mut input = Vec::new();
            for _ in 0..round * 40 {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                input.extend_from_slice(bits[(seed >> 16) as usize % bits.len()]);
            }
            let have = round.min(input.len()).min(3);
            let mut buf = [0; 1024];
            buf[..have].copy_from_slice(&input[..have]);
            let (mut got, mut want, mut at) = (Vec::new(), Vec::new(), 0);
            // 每次读到的长短不一，也有一次只来一个字节的。
            let mut read = |all: usize, buf: &mut [u8]| {
                assert_eq!(all, at);
                let left = &input[have + at..];
                let n = [1, 2, 3, 1024, 7, 500][all % 6].min(left.len()).min(buf.len());
                buf[..n].copy_from_slice(&left[..n]);
                at += n;
                n
            };
            user_with(&mut got, "事实", "开头，", Some(&mut More { buf: &mut buf, have, read: &mut read }), &[""]);
            user(&mut want, "事实", &format!("开头，{}", String::from_utf8_lossy(&input)), "");
            let body = |v: &[u8]| String::from_utf8(v.to_vec()).unwrap().rsplit_once(",\"at\":").unwrap().0.to_owned();
            assert_eq!(body(&got), body(&want), "第 {round} 轮");
        }
    }

    #[test]
    fn records_have_k_first_and_the_fields_of_the_old_format() {
        let mut v = Vec::new();
        user(&mut v, "<env/>\n", "第1轮：\"好\"😀", "");
        let s = String::from_utf8(v.clone()).unwrap();
        assert!(s.starts_with(r#"{"k":"user","context":"<env/>\n","text":"第1轮：\"好\"😀","at":"#), "{s}");
        assert!(json::valid(&s));
        user(&mut v, "", "hi", "");
        assert!(v.starts_with(br#"{"k":"user","text":"hi","at":"#));
        let usage = Usage { input: 10, output: 5, cache_read: 3, ..Default::default() };
        assistant(&mut v, "好的😀".as_bytes(), r"想\n一想".as_bytes(), &[CallRef { id: "call_1", name: "shell", args_raw: br#"{\"command\":\"ls\"}"# }], &usage, "p/m", Some(120), 900);
        let s = String::from_utf8(v.clone()).unwrap();
        assert!(
            s.starts_with(
                r#"{"k":"assistant","text":"好的😀","reasoning":"想\n一想","calls":[{"id":"call_1","name":"shell","args":"{\"command\":\"ls\"}"}],"usage":{"input":10,"output":5,"cache_read":3,"cache_write":0},"model":"p/m","first":120,"ms":900,"at":"#
            ),
            "{s}"
        );
        assert!(json::valid(&s));
        assistant(&mut v, b"", b"", &[], &usage, "m", None, 1);
        assert!(v.starts_with(br#"{"k":"assistant","usage":{"#));
        // 知道花了多少的接在后面；不是美元的再写是哪一种币。
        for (cost, want) in [
            (Cost { n: 0, unit: *b"CNY" }, r#"3,"cache_write":0},"#),
            (Cost { n: u64::MAX, unit: [0; 3] }, r#"3,"cache_write":0,"cost":18446744073709551615},"#),
            (Cost { n: 7, unit: *b"CNY" }, r#"3,"cache_write":0,"cost":7,"currency":"CNY"},"#),
        ] {
            v.clear();
            assistant(&mut v, b"", b"", &[], &Usage { cost, ..usage }, "m", None, 1);
            let s = core::str::from_utf8(&v).unwrap();
            assert!(json::valid(s) && s.contains(want), "{s}");
        }
        tool(&mut v, "call_1", "shell", true, "a\tb\n结尾😀", None, "");
        let s = String::from_utf8(v.clone()).unwrap();
        assert!(s.starts_with(r#"{"k":"tool","id":"call_1","name":"shell","ok":true,"output":"a\tb\n结尾😀","at":"#), "{s}");
        let mut im = ImageRef { blob: "", path: "/图/a.png", mime: "image/png", size: 68, width: 3, height: 2 };
        tool(&mut v, "c", "view", true, "", Some(&im), "");
        let s = String::from_utf8(v.clone()).unwrap();
        assert!(s.contains(r#""output":"","images":[{"type":"image/png","path":"/图/a.png","width":3,"height":2,"size":68}],"at":"#), "{s}");
        // 存着一份的。
        im.blob = "ab12";
        tool(&mut v, "c", "view", true, "", Some(&im), "");
        let s = String::from_utf8(v.clone()).unwrap();
        assert!(s.contains(r#""images":[{"type":"image/png","path":"/图/a.png","width":3,"height":2,"size":68,"blob":"ab12"}],"at":"#), "{s}");
        end(&mut v, "error", Some("HTTP 500: 坏了😀"));
        let s = String::from_utf8(v.clone()).unwrap();
        assert!(s.starts_with(r#"{"k":"end","reason":"error","error":"HTTP 500: 坏了😀","at":"#));
        end(&mut v, "completed", None);
        assert!(v.starts_with(br#"{"k":"end","reason":"completed","at":"#));
        assert_eq!(kind_of(&v), END);
        assert_eq!(kind_of(br#"{"k":"compact","upto":1}"#), COMPACT);
        assert_eq!([r#"{"k":"user"}"#, r#"{"k":"assistant""#, r#"{"k":"tool","#].map(|l| kind_of(l.as_bytes())), [USER, ASSISTANT, TOOL]);
        for l in ["", r#"{"k":""#, r#"{"k":"user"#, r#"{"k":"users""#, r#"{"k":"用户😀""#, r#"{"k":"""#, r#" {"k":"end""#, r#"{"k":"end"#] {
            assert_eq!(kind_of(l.as_bytes()), OTHER, "{l}");
        }
    }

    #[test]
    fn append_reopen_and_half_line() {
        let dir = test_dir("log");
        let path = dir.join("log.jsonl");
        let mut log = open(&path);
        let lines: Vec<Vec<u8>> = vec![
            br#"{"k":"user","text":"a"}"#.to_vec(),
            r#"{"k":"assistant","text":"结尾是表情😀"}"#.as_bytes().to_vec(),
            br#"{"k":"tool","id":"c","output":""}"#.to_vec(),
            br#"{"k":"end","reason":"completed"}"#.to_vec(),
        ];
        for l in &lines {
            log.put(l).unwrap();
        }
        let check = |log: &Log| {
            assert_eq!(log.len(), 4);
            for (i, l) in lines.iter().enumerate() {
                assert_eq!(&log.line(i), l);
                assert_eq!(log.line_len(i), l.len());
                assert_eq!(log.entries()[i].enc as usize, l.len());
            }
            assert_eq!(log.entries().iter().map(|e| e.kind).collect::<Vec<_>>(), [USER, ASSISTANT, TOOL, END]);
        };
        check(&log);
        drop(log);
        // 末尾多了没写完的半行（切在一个中文字中间）：重开时截掉。
        let whole = std::fs::read(&path).unwrap();
        let mut broken = whole.clone();
        broken.extend_from_slice(&"{\"k\":\"user\",\"text\":\"半行中".as_bytes()[..24]);
        std::fs::write(&path, &broken).unwrap();
        let mut log = open(&path);
        check(&log);
        assert_eq!(std::fs::read(&path).unwrap(), whole);
        // 截掉以后接着追加，位置对。
        let more = br#"{"k":"user","text":"b"}"#.to_vec();
        log.put(&more).unwrap();
        assert_eq!(log.line(4), more);
        drop(log);
        let log = open(&path);
        assert_eq!(log.len(), 5);
        // 跨过 8 kB 读缓冲的长行
        let path2 = dir.join("long.jsonl");
        let long = format!("{{\"k\":\"user\",\"text\":\"{}\"}}", "长😀".repeat(5000));
        std::fs::write(&path2, format!("{long}\n{long}\n")).unwrap();
        let log = open(&path2);
        assert_eq!(log.len(), 2);
        assert_eq!(log.line(1), long.as_bytes());
    }

    /// 换一个明显不同的修改时间：同一个时钟滴答里的改动，文件系统记的时间可能一样。
    fn touch(path: &Path, secs: u64) {
        let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        f.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(secs)).unwrap();
    }

    fn texts(log: &Log) -> Vec<String> {
        (0..log.len()).map(|i| String::from_utf8_lossy(&log.line(i)).into_owned()).collect()
    }

    const A: &str = r#"{"k":"user","text":"第一句"}"#;
    const B: &str = r#"{"k":"assistant","text":"回答，结尾是中文"}"#;
    const C: &str = r#"{"k":"end","reason":"completed"}"#;

    fn three(name: &str) -> (std::path::PathBuf, Log) {
        let path = test_dir(name).join("log.jsonl");
        let mut log = open(&path);
        for l in [A, B, C] {
            log.put(l.as_bytes()).unwrap();
        }
        (path, log)
    }

    #[test]
    fn own_writes_are_not_taken_for_outside_changes() {
        let (path, mut log) = three("log-own");
        let mut count = Plain::default();
        assert!(!log.sync(&mut count).unwrap());
        // 流式写的一条回答也不算。
        let mut st = log.stream().unwrap();
        st.said("流式的回答，结尾是中文".as_bytes());
        st.finish(&[], "", &Usage { input: 1, output: 1, ..Default::default() }, "m", None, 1);
        assert!(log.commit(&st, Meta::default()));
        assert!(!log.sync(&mut count).unwrap());
        log.put(A.as_bytes()).unwrap();
        assert!(!log.sync(&mut count).unwrap());
        assert!(!log.sync(&mut count).unwrap());
        assert_eq!(count.lines, 0);
        assert_eq!(log.len(), 5);
        assert!(texts(&log)[3].starts_with(r#"{"k":"assistant","text":"流式的回答，结尾是中文","usage""#));
        // 重开一遍，和内存里的一样。
        let again = Log::peek(&path, &mut Plain::default()).unwrap();
        assert_eq!(texts(&again), texts(&log));
    }

    #[test]
    fn a_log_in_use_cannot_be_opened_a_second_time() {
        let (path, mut log) = three("log-locked");
        // 回答正流到一半：文件末尾是没有换行的半行。这时别人（另一个进程）来开同一份日志。
        let mut st = log.stream().unwrap();
        st.said("很长的一段回答😀".repeat(1000).as_bytes());
        disk::wait();
        let mid = std::fs::read(&path).unwrap();
        assert!(mid.len() > 20_000 && !mid.ends_with(b"\n"));
        let second = Log::open(&path, &mut Plain::default());
        assert_eq!(second.err().map(|e| e.kind()), Some(std::io::ErrorKind::WouldBlock));
        assert_eq!(std::fs::read(&path).unwrap(), mid, "打不开的那一次不许动文件");
        st.said("后半段，结尾是中文".as_bytes());
        st.finish(&[], "", &Usage { input: 1, output: 1, ..Default::default() }, "m", None, 1);
        assert!(log.commit(&st, Meta::default()));
        // 流式写用的是同一个文件：它没放开，锁就还在。
        drop(log);
        assert!(Log::open(&path, &mut Plain::default()).is_err());
        drop(st);
        let again = open(&path);
        assert_eq!(again.entries().iter().map(|e| e.kind).collect::<Vec<_>>(), [USER, ASSISTANT, END, ASSISTANT]);
        // 外面在原地改了文件：重扫用的还是原来的句柄，锁不丢；文件被换掉的，锁跟到新文件上。
        let mut again = again;
        std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(format!("{C}\n").as_bytes()).unwrap();
        assert!(again.sync(&mut Plain::default()).unwrap());
        assert!(Log::open(&path, &mut Plain::default()).is_err());
        let other = path.with_extension("new");
        std::fs::write(&other, format!("{A}\n")).unwrap();
        std::fs::rename(&other, &path).unwrap();
        assert!(again.sync(&mut Plain::default()).unwrap());
        assert_eq!(again.len(), 1);
        assert!(Log::open(&path, &mut Plain::default()).is_err());
    }

    #[test]
    fn a_withdraw_line_that_is_damaged_or_malformed_hides_nothing() {
        let path = test_dir("log-withdraw-bad").join("log.jsonl");
        let lines = |w: &str| std::fs::write(&path, format!("{A}\n{B}\n{C}\n{w}\n{A}\n")).unwrap();
        // 写对了的：生效。
        for good in [r#"{"k":"withdraw","skip":[[0,2]]}"#, r#"{"k":"withdraw", "skip" : [ [ 0 , 1 ] , [1,2] ] }"#, r#"{"k":"withdraw","skip":[[0,2]],"skip":[]}"#] {
            lines(good);
            assert_eq!(kinds(&open(&path)), [OTHER, OTHER, END, OTHER, USER], "{good}");
        }
        // 整行不是合法的 JSON：是坏行，不生效。
        for bad in [r#"{"k":"withdraw","skip":[[0,2]]} 坏"#, r#"{"k":"withdraw","skip":[[0,2]],"#, r#"{"k":"withdraw","skip":[[0,2]]"#] {
            lines(bad);
            assert_eq!(kinds(&open(&path)), [USER, ASSISTANT, END, BAD, USER], "{bad}");
        }
        // 是合法的 JSON，但 `skip` 不是一串成对的行号：整条不生效（写对了的那几对也不算）。
        for odd in ["[[0,2.5]]", "[[0]]", "[[-1,2]]", "[[0,2,3]]", "[[\"0\",2]]", "[0,2]", "[[0,2],[1]]", "[[0,2],7]", "[[0,[2]]]", "[[0,2e0]]", "[[0,99999999999999999999999]]", "{\"0\":2}", "\"[[0,2]]\"", "[[0,2],null]"] {
            lines(&format!(r#"{{"k":"withdraw","skip":{odd}}}"#));
            assert_eq!(kinds(&open(&path)), [USER, ASSISTANT, END, OTHER, USER], "{odd}");
        }
    }

    #[test]
    fn the_thought_of_a_half_written_reply_reads_back_in_parts() {
        let (_, mut log) = three("log-pending");
        let mut st = log.stream().unwrap();
        let mut buf = [0u8; 100];
        assert_eq!(log.pending(&st, false, 0, &mut buf), 0);
        // 一部分已经写进文件、一部分还在缓冲里；每次读的那一块有的全在文件里、有的跨着、有的全在缓冲里。
        let piece = "一段思考，结尾是中文";
        let mut all = String::new();
        for _ in 0..300 {
            st.thought(piece.as_bytes());
            all.push_str(piece);
        }
        assert!(st.pen.wrote > 0 && !st.pen.w.is_empty());
        for size in [1, 7, 100] {
            let (mut got, mut off) = (Vec::new(), 0);
            loop {
                let n = log.pending(&st, false, off, &mut buf[..size]);
                got.extend_from_slice(&buf[..n]);
                off += n;
                if n < size {
                    break;
                }
            }
            assert_eq!(String::from_utf8(got).unwrap(), all, "一块 {size} 字节");
        }
        // 回答的字开始以后思考还是那些。
        st.said("回答".as_bytes());
        assert_eq!(log.pending(&st, false, all.len() - 6, &mut buf), 6);
        assert_eq!(&buf[..6], "中文".as_bytes());
        assert_eq!(log.pending(&st, false, all.len(), &mut buf), 0);
        // 回答也一样读得回来：接在思考后面的、前面没有思考的；一段比缓冲还长的也只经那一小块交去写。
        let (_, mut log2) = three("log-pending-text");
        let mut alone = log2.stream().unwrap();
        for (log, st) in [(&log, &mut st), (&log2, &mut alone)] {
            let long = "很长的一段回答😀".repeat(2000);
            st.said(long.as_bytes());
            assert!(st.pen.w.len() < BLOCK && st.pen.w.capacity() <= BLOCK + BURST);
            let from = st.text as usize - 13;
            assert_eq!(log.pending(st, true, from, &mut buf), 13);
            assert_eq!(&buf[..13], "一段回答😀".as_bytes()[3..].as_ref());
            assert_eq!(log.pending(st, true, 0, &mut buf[..6]), 6);
            assert_eq!(&buf[..6], if st.reasoning > 0 { "回答" } else { "很长" }.as_bytes());
        }
    }

    #[test]
    fn the_index_is_the_same_wherever_the_read_blocks_fall() {
        let path = test_dir("log-blocks").join("log.jsonl");
        // 头一行的长度一个字节一个字节地挪：后面几行的行首、多字节的字、`withdraw` 记录轮着落在一块的边界上。
        for pad in STEP - 42..STEP + 23 {
            let lines = [
                format!(r#"{{"k":"user","text":"{}"}}"#, "x".repeat(pad)),
                r#"{"k":"assistant","text":"回答，结尾是表情😀"}"#.to_string(),
                r#"{"k":"tool","id":"c","output":"输出\n"}"#.to_string(),
                r#"{"k":"withdraw","skip":[[1,2],[ 2 , 3 ]]}"#.to_string(),
                r#"{"k":"end","reason":"completed"}"#.to_string(),
            ];
            std::fs::write(&path, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
            let log = open(&path);
            assert_eq!(log.entries().iter().map(|e| e.kind).collect::<Vec<_>>(), [USER, OTHER, OTHER, OTHER, END], "{pad}");
            for (i, l) in lines.iter().enumerate() {
                let enc = if matches!(i, 1 | 2) { 0 } else { l.len() };
                assert_eq!((log.line(i), log.entries()[i].enc as usize), (l.as_bytes().to_vec(), enc), "{pad}：撤掉的不占长度");
            }
            // 切在一个字中间的半行照样截掉；半行里有不是 UTF-8 的字节也只是半行。
            for half in [&"{\"k\":\"user\",\"text\":\"半行中".as_bytes()[..24], b"{\"k\":\"user\",\"text\":\"\xFF\xFE"] {
                let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
                f.write_all(half).unwrap();
                drop(f);
                let log = Log::peek(&path, &mut Plain::default()).unwrap();
                assert_eq!((log.len(), std::fs::metadata(&path).unwrap().len()), (5, log.end), "{pad}");
            }
        }
        // 长行中间有不是 UTF-8 的字节（几种样子），后面还有别的行：只有这一行是坏的，文件不动。
        let long = format!(r#"{{"k":"user","text":"{}"}}"#, "长😀".repeat(10_000));
        for junk in [&b"\xFF"[..], b"\xE4\xB8", b"\xF0\x9F\x98\n", b"\xC0\xAF\xFF\xFE\xFD"] {
            for at in [STEP + 808, STEP - 1 - A.len() - 1, STEP - A.len() - 1, STEP + 1 - A.len() - 1] {
                let mut whole = format!("{A}\n{long}").into_bytes();
                whole.splice(A.len() + at..A.len() + at + 1, junk.iter().copied());
                // 垃圾里自己带换行的：坏行在那里断成两条。
                let bad = if junk.ends_with(b"\n") { 2 } else { 1 };
                whole.extend_from_slice(format!("\n{C}\n{B}\n").as_bytes());
                std::fs::write(&path, &whole).unwrap();
                let log = open(&path);
                let kinds = log.entries().iter().map(|e| e.kind).collect::<Vec<_>>();
                assert_eq!(kinds, [&[USER][..], &[BAD; 2][..bad], &[END, ASSISTANT]].concat(), "{junk:?} {at}");
                assert_eq!((log.entries()[1].off, log.end), (A.len() as u64 + 1, whole.len() as u64));
                assert_eq!((log.line(bad + 1), log.line(bad + 2)), (C.as_bytes().to_vec(), B.as_bytes().to_vec()));
                assert_eq!(std::fs::read(&path).unwrap(), whole);
            }
        }
    }

    #[test]
    fn a_number_is_read_from_near_its_place() {
        let path = test_dir("log-number").join("log.jsonl");
        let far = "远".repeat(NEAR);
        let line = format!(r#"{{"k":"user","n":17,"said":"\"m\":5","text":"{far}","m":18446744073709551615,"o":18446744073709551616,"p":-1,"q":"3"}}"#);
        std::fs::write(&path, line + "\n").unwrap();
        let log = open(&path);
        let (head, tail) = (|key| log.near(0, false).number(key), |key| log.near(0, true).number(key));
        assert_eq!((head(r#""n":"#), tail(r#""n":"#)), (Some(17), None));
        assert_eq!((head(r#""m":"#), tail(r#""m":"#)), (None, Some(u64::MAX)), "字符串里写着的不算");
        assert_eq!((tail(r#""o":"#), tail(r#""p":"#), tail(r#""q":"#)), (None, None, None), "放不下的、不是数的");
    }

    /// 随便造一份日志，写到超过 `most` 个字节为止：几种记录（带事实的、启动后台命令的、它的回报、压缩）、长的、空白的、坏的、有不是 UTF-8
    /// 的字节的、撤回前面几行的。
    pub fn any_log(rnd: &mut dyn FnMut(usize) -> usize, most: usize) -> Vec<u8> {
        let (mut out, mut n) = (Vec::new(), 0);
        while out.len() < most {
            let long = [3, 3, 3, 3, 40, 40, 6000][rnd(7)];
            let words = "一句话，结尾是表情😀".repeat(1 + rnd(long));
            let job = format!(r#","job":"j{}","title":"跑一下😀""#, 1 + rnd(5));
            let mut line = Vec::new();
            match rnd(14) {
                0..=2 => {
                    let env = format!("<env cwd=\"/第{}处\"/>\n<model name=\"模型{}\"/>\n", rnd(9), rnd(9));
                    // 不多掷：定死了种子的几条测试数着日志里有什么。
                    let guide = ["", "Need the result of a background command? 等😀\n", "Need the result of a subagent? 等\n\nBefore doing a job by hand: tool list 😀\n", "Before doing a job by hand: tool search\n"][n % 4];
                    user(&mut line, &[if rnd(2) == 0 { &env } else { "" }, guide].concat(), &words, "");
                }
                3 => user(&mut line, "", &words, &format!("{job},\"reason\":\"exited\"")),
                4..=6 => {
                    let calls = [CallRef { id: "c", name: "shell", args_raw: words.as_bytes() }, CallRef { id: "d", name: "view", args_raw: b"{}" }];
                    let input = rnd(9999) as u64;
                    let cost = Cost { n: input % 3 * 1_000_000_007, unit: [[0; 3], *b"CNY"][input as usize % 2] };
                    let usage = Usage { input, output: rnd(999) as u64, cache_read: 7, cache_write: 0, broke: false, cost };
                    assistant(&mut line, words.as_bytes(), if rnd(2) == 0 { words.as_bytes() } else { b"" }, &calls[..rnd(3)], &usage, "供应商/模型", Some(120), 900);
                }
                7..=9 => tool(&mut line, "c", "shell", rnd(2) == 0, &words, None, if rnd(3) == 0 { &job } else { "" }),
                10 => end(&mut line, "completed", None),
                11 if n > 0 => line = format!(r#"{{"k":"withdraw","skip":[[{},{}]]}}"#, rnd(n), rnd(n + 3)).into(),
                12 => line = [&b""[..], b" \t", "不是 JSON，结尾是中文".as_bytes(), b"{\"k\":\"user\"", b"{\"k\":\"user\",\"text\":\"\xF0\x9F\"}"][rnd(5)].to_vec(),
                // 行号对不上的也有。
                _ if n % 3 == 0 => line = format!(r#"{{"k":"compact","upto":{},"list":1,"context":"<env cwd=\"/别处\"/>\n","summary":"{words}","before":{n}00,"after":{},"at":7}}"#, n - n / 5 + n % 2 * 9, n + 1).into(),
                _ => end(&mut line, "error", Some(&words)),
            }
            out.extend_from_slice(&line);
            out.push(b'\n');
            n += 1;
        }
        out
    }

    /// 随机数：`YUJIAN_TEST_SEED` 换一个种子就是另外一批。
    pub fn dice(seed: u64) -> impl FnMut(usize) -> usize {
        let mut seed = std::env::var("YUJIAN_TEST_SEED").map_or(seed, |s| s.parse().unwrap());
        move |n| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        }
    }

    /// 别的程序动一下日志文件，交回里面现在是什么。
    pub fn meddle(path: &Path, rnd: &mut dyn FnMut(usize) -> usize) -> Vec<u8> {
        let mut now = std::fs::read(path).unwrap();
        let (cut, how) = (rnd(now.len() + 1), rnd(7));
        let more = any_log(rnd, 1);
        match how {
            // 接上几行、接上半行。
            0 => now.extend(more),
            1 => now.extend(&more[..more.len() / 2]),
            2 => now.truncate(cut),
            // 原地改掉一截，长短不变。
            3 => now[cut..].iter_mut().take(300).for_each(|b| *b = b'x'),
            4 => now = any_log(rnd, cut),
            // 换成另一个文件；删掉。
            _ => {
                now = if how == 5 { any_log(rnd, cut) } else { Vec::new() };
                std::fs::remove_file(path).unwrap();
                if how == 6 {
                    return now;
                }
            }
        }
        std::fs::write(path, &now).unwrap();
        touch(path, 5);
        now
    }

    #[test]
    fn a_log_scanned_block_by_block_is_the_same_as_scanned_at_once_whatever_happens_to_it_meanwhile() {
        type All = (Vec<(u64, u32, u16, u8, u8)>, Vec<(u32, u32, u16)>, u64, bool);
        fn all(log: &Log) -> All {
            (log.idx.iter().map(|e| (e.off, e.enc, e.n, e.kind, e.flags)).collect(), log.parts.clone(), log.end, log.open)
        }
        let dir = test_dir("log-steps");
        let (path, copy) = (dir.join("log.jsonl"), dir.join("copy.jsonl"));
        let mut rnd = dice(11);
        let (mut met, mut hidden) = ([0; 2], 0);
        for round in 0..120 {
            let most = rnd(6 * STEP);
            let mut now = any_log(&mut rnd, most);
            // 末尾有时没有换行，有时是半行。
            now.truncate(now.len() - [0, 0, 1, 2, 40][rnd(5)].min(now.len()));
            std::fs::write(&path, &now).unwrap();
            let mut log = Log::start(fsx::open_append(&path).unwrap(), &path).unwrap();
            let (mut m, mut k, hit) = (Enc::meter(false), 0, rnd(12));
            // 每一行头一次露面时的样子。
            let mut seen = Vec::new();
            let rebuilt = loop {
                if k == hit {
                    now = meddle(&path, &mut rnd);
                }
                let over = log.step(&mut m).unwrap().is_none();
                // 索引里的行读得出来，是文件里的那一行（被动过以后读到的可能是新的，不比）。
                for _ in 0..if k < hit { 9 } else { 0 } {
                    if let Some(i) = (log.len() > 0).then(|| rnd(log.len())) {
                        let off = log.idx[i].off as usize;
                        assert_eq!(log.line(i), &now[off..off + log.line_len(i)], "{round} {k} {i}");
                    }
                }
                k += 1;
                if over {
                    break log.rev() > 0;
                }
                seen.extend(all(&log).0.drain(seen.len()..));
            };
            // 记下的行后来变了样的，重建次数加了一。
            assert!(rebuilt || all(&log).0.starts_with(&seen), "{round}");
            hidden += (rebuilt && hit >= k) as usize;
            met[(hit < k) as usize] += (k > 2) as usize;
            std::fs::write(&copy, &now).unwrap();
            let want = Log::peek(&copy, &mut Enc::meter(false)).unwrap();
            assert!(all(&log) == all(&want), "{round}：{k} 块，第 {hit} 块前被动过");
            assert!(std::fs::read(&path).unwrap() == std::fs::read(&copy).unwrap(), "{round}");
            // 扫的时候动过的已经算进去了：不再当成刚被动过。
            assert!(!log.sync(&mut Enc::meter(false)).unwrap() && log.walk.is_none(), "{round}");
        }
        assert!(met[0] > 20 && met[1] > 10 && hidden > 5, "几种情形都要碰到：{met:?} {hidden}");
    }

    impl Log {
        /// 换成只能读的句柄（写不进去，也截不掉末尾的半行）；`yes` 是 false 的换回来。
        pub fn only_read(&mut self, yes: bool) {
            disk::tests::only_read(&self.out, &self.path, yes);
        }
    }

    /// 从别的会话分出来的日志：前面一段在那边的文件里。和两段抄在一起的那一份比，索引、每一行、跨着两边的读都一样；接着写、撤回、重新扫
    /// 也一样。那边以后再怎么写都不影响；那一段短了、不在一行的末尾的，报错，不当成没有前面的对话。
    #[test]
    fn a_log_that_starts_in_another_file_reads_like_the_two_put_together() {
        let dir = test_dir("log-graft");
        let (from, path, copy) = (dir.join("from.jsonl"), dir.join("log.jsonl"), dir.join("copy.jsonl"));
        let all = |l: &Log| (l.idx.iter().map(|e| (e.off, e.enc, e.n, e.kind, e.flags)).collect::<Vec<_>>(), l.parts.clone(), l.end, l.open);
        let mut rnd = dice(23);
        for round in 0..60 {
            let (a, b) = (rnd(3 * STEP) + 200, rnd(2 * STEP));
            let (mut head, tail) = (any_log(&mut rnd, a), if round % 3 == 0 { Vec::new() } else { any_log(&mut rnd, b) });
            let len = head.len() as u64;
            std::fs::write(&copy, [&head[..], &tail].concat()).unwrap();
            std::fs::write(&path, &tail).unwrap();
            // 那边后来又写了几行，还撤回到了分出来的地方以前。
            head.extend_from_slice(b"{\"k\":\"user\",\"text\":\"\xe5\x90\x8e\xe6\x9d\xa5\xe7\x9a\x84\"}\n{\"k\":\"withdraw\",\"skip\":[[0,9999]]}\n");
            std::fs::write(&from, &head).unwrap();
            let same = |log: &Log| {
                disk::wait();
                let want = Log::peek(&copy, &mut Enc::meter(false)).unwrap();
                assert!(all(log) == all(&want), "{round}");
                let whole = std::fs::read(&copy).unwrap();
                for i in 0..log.len() {
                    assert_eq!(log.line(i), want.line(i), "{round} {i}");
                }
                // 两边之间的一块：要读满的读满，不等硬盘的可以短一截。
                let at = (len as usize).saturating_sub(100);
                let to = (len as usize + 100).min(whole.len());
                let mut buf = vec![0; to - at];
                log.out.read_at(&mut buf, at as u64).unwrap();
                assert_eq!(buf, &whole[at..to], "{round}");
                let n = log.read_now(at as u64, &mut buf, false).unwrap();
                assert!(n > 0 && buf[..n] == whole[at..at + n], "{round}");
                assert!(log.out.read_at(&mut [0; 9], whole.len() as u64 - 4).is_err());
            };
            let mut log = Log::begin(&path).unwrap();
            log.graft(&from, len).unwrap();
            let mut m = Enc::meter(false);
            while log.step(&mut m).unwrap().is_some() {}
            same(&log);
            assert!(!log.sync(&mut m).unwrap());
            // 接着写两行、撤回到前面那一段里，和这时再抄在一起的一份比。
            let to = rnd(log.len());
            log.append(&mut Pen::default(), &mut Enc::meter(false), &mut |o| whole(o, r#"{"k":"user","text":"接着说😀""#)).unwrap();
            log.withdraw(to, &mut Pen::default(), &mut Enc::meter(false)).unwrap();
            disk::wait();
            std::fs::write(&copy, [&head[..len as usize], &std::fs::read(&path).unwrap()].concat()).unwrap();
            same(&log);
            assert!(!log.sync(&mut m).unwrap(), "{round}");
            // 自己的那一段被别人动过：重新扫，前面的还在。换成别的文件的也是。
            for swap in [false, true] {
                let line = b"{\"k\":\"user\",\"text\":\"\xe5\x88\xab\xe4\xba\xba\"}\n";
                let own = [&std::fs::read(&path).unwrap()[..], line].concat();
                if swap {
                    std::fs::remove_file(&path).unwrap();
                }
                std::fs::write(&path, own).unwrap();
                std::fs::write(&copy, [&std::fs::read(&copy).unwrap()[..], line].concat()).unwrap();
                assert!(log.sync(&mut m).unwrap(), "{round} {swap}");
                same(&log);
            }
        }
        // 末尾的半行只截自己的。
        std::fs::write(&from, [A.as_bytes(), b"\n"].concat()).unwrap();
        std::fs::write(&path, [B.as_bytes(), b"\n{\"k\":\"us"].concat()).unwrap();
        let mut log = Log::begin(&path).unwrap();
        log.graft(&from, A.len() as u64 + 1).unwrap();
        while log.step(&mut Enc::meter(false)).unwrap().is_some() {}
        assert_eq!((log.len(), std::fs::read(&path).unwrap()), (2, [B.as_bytes(), b"\n"].concat()));
        // 还没有建的：先看得见前面，写了才建；没有建成的重来，前面的也还在。
        let path = dir.join("new/log.jsonl");
        let mut log = Log::unborn(&path).unwrap();
        log.graft(&from, A.len() as u64 + 1).unwrap();
        let mut log = log.whole(&mut Enc::meter(false)).unwrap();
        assert_eq!((log.line(0), log.len()), (A.as_bytes().to_vec(), 1));
        log.append(&mut Pen::default(), &mut Enc::meter(false), &mut |o| whole(o, B)).unwrap();
        disk::wait();
        assert_eq!([&log.line(1)[..], b"\n"].concat(), std::fs::read(&path).unwrap());
        assert_eq!((log.len(), log.line(0)), (2, A.as_bytes().to_vec()));
        // 对不上的。
        for n in [0, 5, A.len() as u64, 9999] {
            assert!(Log::unborn(&dir.join("x")).unwrap().graft(&from, n).is_err(), "{n}");
        }
        // 打开以后那一段被别人截短了：读不到的报错，扫的时候也不当成到头了。
        let mut cut = Log::unborn(&dir.join("x")).unwrap();
        cut.graft(&from, A.len() as u64 + 1).unwrap();
        std::fs::write(&from, b"{").unwrap();
        assert!(cut.whole(&mut Enc::meter(false)).is_err() && log.out.read_at(&mut [0; 9], 2).is_err());
    }

    /// 从开着的一份分出去：抄来的索引和重新打开时扫出来的一样，每一行读出来也是；原来的那一份照常写。没有写进文件的、文件换过了的不分。
    #[test]
    fn a_branch_has_the_index_a_scan_would_make() {
        let dir = test_dir("log-branch");
        let all = |l: &Log| (l.idx.iter().map(|e| (e.off, e.enc, e.n, e.kind, e.flags)).collect::<Vec<_>>(), l.parts.clone(), l.end, l.open);
        let (mut rnd, path) = (dice(41), dir.join("log.jsonl"));
        for round in 0..40 {
            let from = dir.join(format!("from{round}.jsonl"));
            let size = rnd(3 * STEP) + 200;
            std::fs::write(&from, any_log(&mut rnd, size)).unwrap();
            let mut m = Enc::meter(false);
            let mut log = Log::open(&from, &mut m).unwrap();
            // 撤回的一行以前的种类可能改过，见 [`Log::withdraw`]：只看它以后的。
            let first = log.idx.iter().rposition(|e| e.kind == OTHER && e.n == 0).map_or(1, |i| i + 1);
            let rows = first + rnd(log.len() - first + 1);
            assert!(log.filed(rows));
            let new = log.branch(rows, &path).unwrap();
            let mut scan = Log::unborn(&path).unwrap();
            scan.graft(&from, log.upto(rows)).unwrap();
            let scan = scan.whole(&mut m).unwrap();
            assert!(all(&new) == all(&scan), "{round}");
            log.append(&mut Pen::default(), &mut m, &mut |o| whole(o, r#"{"k":"user","text":"那边接着说😀""#)).unwrap();
            assert!((0..rows).all(|i| new.line(i) == scan.line(i) && new.line(i) == log.line(i)) && (new.len(), new.own(), new.top()) == (rows, rows, rows), "{round}");
            disk::wait();
            // 一样长的另一个文件。
            let whole = std::fs::read(&from).unwrap();
            std::fs::remove_file(&from).unwrap();
            std::fs::write(&from, whole).unwrap();
            assert!(log.branch(rows, &path).is_err(), "{round}");
        }
    }

    /// 写盘线程正在建这个文件、往里写的时候一直问「动过没有」：不报错；写得成的，也不当成被换过。
    #[test]
    fn asking_while_the_file_is_being_made_finds_no_change() {
        // 建得成、一个字也写不进去的在另一个进程里试：文件最大多少是整个进程的。
        let full = std::env::var_os("YUJIAN_TEST_DISK_FULL").is_some();
        if full {
            crate::base::sys::limit_file_size(0);
        } else {
            let me = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "core::log::tests::asking_while_the_file_is_being_made_finds_no_change", "--test-threads=1"])
                .env("YUJIAN_TEST_DISK_FULL", "1")
                .output()
                .unwrap();
            assert!(me.status.success(), "{}{}", String::from_utf8_lossy(&me.stdout), String::from_utf8_lossy(&me.stderr));
        }
        let dir = test_dir(if full { "log-made-full" } else { "log-made" });
        let mut asked = 0;
        for k in 0..6000 {
            let mut m = Enc::meter(false);
            let mut log = Log::unborn(&dir.join(format!("{k}/log.jsonl"))).unwrap();
            log.append(&mut Pen::default(), &mut m, &mut |o| user(o, "", "第一句，结尾是表情😀", "")).unwrap();
            let mut busy = true;
            while busy && log.rev() == 0 {
                busy = log.out.busy(false);
                asked += 1;
                // 两条线程挤在一个核上时，一直问会把整段时间用完，写盘的线程轮不到。
                if asked % 64 == 0 {
                    std::thread::yield_now();
                }
                log.sync(&mut m).unwrap_or_else(|e| panic!("{k}：{e}"));
            }
            assert_eq!((log.len(), log.rev()), if full { (0, 1) } else { (1, 0) }, "{k}");
        }
        println!("问了 {asked} 次，写不进去 {full}");
    }

    /// 新会话的套接字由写盘线程开：开好以前、开好以后会话就关了的，都没有人来取，跟着关上。取走了的归会话关。
    #[test]
    fn a_log_closed_before_its_socket_is_taken_leaves_none_open() {
        use crate::base::{disk, sys};
        for (k, when) in ["开好以前", "开好以后", "取走了"].iter().enumerate() {
            let (dir, mut m) = (test_dir(&format!("log-ear-{k}")).join("会话😀"), Enc::meter(false));
            let stuck = (k == 0).then(disk::tests::stall);
            let mut log = Log::unborn(&dir.join("log.jsonl")).unwrap();
            log.append(&mut Pen::default(), &mut m, &mut |o| user(o, "", "第一句，结尾是表情😀", "")).unwrap();
            if stuck.is_none() {
                disk::wait();
                assert!(sys::dial(&dir, false).is_ok(), "{when}");
            }
            let ear = if k == 2 { log.ear() } else { 0 };
            drop(log);
            drop(stuck);
            disk::wait();
            // 套接字的文件还在：连不连得上，看的是还有没有人拿着它。
            assert!(dir.join("sock").exists(), "{when}");
            if ear > 0 {
                assert!(sys::dial(&dir, false).is_ok(), "{when}");
                sys::close(ear);
            }
            sys::hushed(&dir);
        }
    }

    #[test]
    fn a_log_made_at_the_second_try_opens_its_socket_only_if_it_was_asked_to() {
        for asked in [true, false] {
            let (dir, mut m) = (test_dir(&format!("log-again-{asked}")).join("会话😀"), Enc::meter(false));
            // 目录的位子上是一个文件：头一次建不成。
            std::fs::write(&dir, "").unwrap();
            let mut log = Log::unborn(&dir.join("log.jsonl")).unwrap();
            if !asked {
                log.out.ear.store(0, Relaxed);
            }
            for made in [false, true] {
                assert_eq!(log.sync(&mut m).unwrap(), made);
                log.append(&mut Pen::default(), &mut m, &mut |o| user(o, "", "第一句，结尾是表情😀", "")).unwrap();
                disk::wait();
                let ear = log.ear();
                assert_eq!((log.out.lost(), dir.join("sock").exists(), ear > 0), (!made, made && asked, made && asked));
                if ear > 0 {
                    crate::base::sys::close(ear);
                }
                let _ = std::fs::remove_file(&dir);
            }
        }
    }

    #[test]
    fn a_half_line_that_could_not_be_cut_off_is_cut_the_next_time() {
        let path = test_dir("log-uncut").join("log.jsonl");
        let whole = "{\"k\":\"user\",\"text\":\"你好😀\"}\n";
        std::fs::write(&path, format!("{whole}{{\"k\":\"assistant\",\"text\":\"说到一半")).unwrap();
        let (mut log, mut m) = (Log::start(File::open(&path).unwrap(), &path).unwrap(), Enc::meter(false));
        let mut scan = |log: &mut Log| loop {
            match log.step(&mut m) {
                Ok(Some(_)) => {}
                over => return over.is_ok(),
            }
        };
        // 只读的句柄截不了，两次都报出来。
        assert!(!scan(&mut log) && !scan(&mut log));
        log.only_read(false);
        assert!(scan(&mut log));
        assert_eq!((std::fs::read_to_string(&path).unwrap().as_str(), log.len(), log.line(0)), (whole, 1, whole.trim_end().into()));
    }

    #[test]
    fn long_records_go_to_disk_in_blocks_and_read_back_the_same() {
        let path = test_dir("log-sink").join("log.jsonl");
        let mut log = open(&path);
        let mut pen = Pen::default();
        log.append(&mut pen, &mut Plain::default(), &mut |o| user(o, "短的😀", "", "")).unwrap();
        assert_eq!(pen.w.capacity(), 0, "整块交出去了，不留着");
        // 开头垫几个字节：多字节的字、要转义的字轮着落在一截、一块的边界上。
        for k in 0..9 {
            let text = "x".repeat(k) + &"中😀\"引号\"\\\n\t\u{1}é".repeat(900);
            let mut whole = Vec::new();
            json::esc(&text, &mut whole);
            let whole = String::from_utf8(whole).unwrap();
            log.append(&mut pen, &mut Plain::default(), &mut |o| tool(o, "c\"1", "shell", true, &text, None, "")).unwrap();
            log.append(&mut pen, &mut Plain::default(), &mut |o| user(o, &text, &text, "")).unwrap();
            let got = [log.len() - 2, log.len() - 1].map(|i| String::from_utf8(log.line(i)).unwrap());
            assert!(got[0].starts_with(&format!(r#"{{"k":"tool","id":"c\"1","name":"shell","ok":true,"output":{whole},"at":"#)), "{k}");
            assert!(got[1].starts_with(&format!(r#"{{"k":"user","context":{whole},"text":{whole},"at":"#)), "{k}");
            for (i, line) in got.iter().enumerate() {
                assert!(json::valid(line) && line.ends_with('}'));
                // 一边写一边数的，和整行的长度一样。
                assert_eq!(log.entries()[log.len() - 2 + i].enc as usize, line.len());
            }
            assert_eq!(pen.w.capacity(), 0);
        }
        disk::wait();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), log.end);
        let again = Log::peek(&path, &mut Plain::default()).unwrap();
        assert_eq!(texts(&again), texts(&log));
    }

    #[test]
    fn outside_append_truncate_and_edit_rebuild_the_index() {
        let (path, mut log) = three("log-outside");
        // 外面追加一行（以中文结尾）。
        let added = r#"{"k":"user","text":"外面加的一句话"}"#;
        let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(added.as_bytes()).unwrap();
        f.write_all(b"\n").unwrap();
        drop(f);
        assert_eq!(log.rev(), 0);
        assert!(log.sync(&mut Plain::default()).unwrap());
        assert_eq!(texts(&log), [A, B, C, added]);
        assert_eq!(log.entries()[3].kind, USER);
        assert!(!log.sync(&mut Plain::default()).unwrap());
        assert_eq!(log.rev(), 1);
        // 接着自己追加：位置对，也不算外面的改动。
        log.put(C.as_bytes()).unwrap();
        assert!(!log.sync(&mut Plain::default()).unwrap());
        assert_eq!(texts(&log), [A, B, C, added, C]);

        // 外面截短：切在第二行的一个中文字中间。剩下的半行照「没写完的半行」截掉。
        let cut = A.len() + 1 + B.len() - 4;
        std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(cut as u64).unwrap();
        assert!(log.sync(&mut Plain::default()).unwrap());
        assert_eq!(texts(&log), [A]);
        assert_eq!(std::fs::read(&path).unwrap().len(), A.len() + 1);
        log.put(B.as_bytes()).unwrap();
        log.put(C.as_bytes()).unwrap();
        assert!(!log.sync(&mut Plain::default()).unwrap());

        // 外面原地改中间一行，长度不变（换了同样字节数的中文）。
        let b2 = B.replace("回答，结尾是中文", "改过，结尾是汉字");
        assert_eq!(b2.len(), B.len());
        let whole = std::fs::read_to_string(&path).unwrap().replace(B, &b2);
        let mut f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        f.write_all(whole.as_bytes()).unwrap();
        drop(f);
        touch(&path, 5);
        assert!(log.sync(&mut Plain::default()).unwrap());
        assert_eq!(texts(&log), [A, b2.as_str(), C]);
        assert!(!log.sync(&mut Plain::default()).unwrap());
        // 只动了修改时间也重扫（内容没变，结果一样）。
        touch(&path, 9);
        assert!(log.sync(&mut Plain::default()).unwrap());
        assert_eq!(texts(&log), [A, b2.as_str(), C]);
        // 每重扫一次，重建次数加一；自己的追加不算。
        assert_eq!(log.rev(), 4);
    }

    fn kinds(log: &Log) -> Vec<u8> {
        log.entries().iter().map(|e| e.kind).collect()
    }

    #[test]
    fn a_bad_line_is_skipped_alone_and_the_file_is_left_alone() {
        let (path, mut log) = three("log-bad");
        for (n, bad) in ["这一行不是 JSON，结尾是中文", r#"{"k":"user","text":"少了收尾的括号，中文""#, "\"只是一个字符串\"", " {\"k\":\"user\"}", "{\"k\":\"user\"}\u{0}尾巴"].into_iter().enumerate() {
            // 第二行换成坏行，后面还有两行好的：只有这一行不算，后面的照常读。
            let whole = [A, bad, C, A].join("\n") + "\n";
            std::fs::write(&path, &whole).unwrap();
            touch(&path, 10 + n as u64);
            assert!(log.sync(&mut Plain::default()).unwrap(), "{bad}");
            assert_eq!(kinds(&log), [USER, BAD, END, USER], "{bad}");
            assert_eq!(texts(&log), [A, bad, C, A]);
            assert_eq!(log.line_len(1), bad.len());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), whole);
            assert!(!log.sync(&mut Plain::default()).unwrap());
            // 之后自己追加的行照常能读，重开以后也在；文件里坏行原样留着。
            log.put(B.as_bytes()).unwrap();
            assert!(!log.sync(&mut Plain::default()).unwrap());
            assert_eq!(texts(&log)[4], B);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), format!("{whole}{B}\n"));
            assert_eq!(kinds(&Log::peek(&path, &mut Plain::default()).unwrap()), [USER, BAD, END, USER, ASSISTANT], "{bad}");
        }
        // 空行、只有空白的行（多长都一样）静静跳过：占一个行号，不算坏行。
        let wide = " \t".repeat(5000);
        for blank in ["", " ", "\t \r", wide.as_str()] {
            std::fs::write(&path, format!("{blank}\n{A}\n{blank}\n{blank}\n{B}\n{blank}\n")).unwrap();
            touch(&path, 20);
            assert!(log.sync(&mut Plain::default()).unwrap());
            assert_eq!(kinds(&log), [OTHER, USER, OTHER, OTHER, ASSISTANT, OTHER], "{blank:?}");
            assert_eq!((log.line(1), log.line(4), log.line_len(2)), (A.as_bytes().to_vec(), B.as_bytes().to_vec(), blank.len()));
            touch(&path, 0);
        }
        // 空白后面跟着别的字的是坏行。
        std::fs::write(&path, format!("{A}\n{wide}x\n{B}\n")).unwrap();
        touch(&path, 25);
        assert!(log.sync(&mut Plain::default()).unwrap());
        assert_eq!(kinds(&log), [USER, BAD, ASSISTANT]);
        // 坏的是最后一行、而且不是合法的 UTF-8。
        let mut whole = format!("{A}\n").into_bytes();
        whole.extend_from_slice(&"{\"k\":\"user\",\"text\":\"切断的中".as_bytes()[..27]);
        whole.push(b'\n');
        std::fs::write(&path, &whole).unwrap();
        touch(&path, 30);
        assert!(log.sync(&mut Plain::default()).unwrap());
        assert_eq!(kinds(&log), [USER, BAD]);
        // 外面把坏行修好：全部读回来。
        std::fs::write(&path, [A, B, C].join("\n") + "\n").unwrap();
        touch(&path, 40);
        assert!(log.sync(&mut Plain::default()).unwrap());
        assert_eq!(texts(&log), [A, B, C]);
    }

    #[test]
    fn a_whole_last_line_without_a_newline_is_kept_and_a_torn_one_is_cut() {
        let (path, mut log) = three("log-nonl");
        // 末行是完整的记录、只差换行（外面的编辑器存的）：照常认，文件不动；接着写之前先补上换行。
        for streamed in [false, true] {
            let mut whole = format!("{A}\n{B}").into_bytes();
            std::fs::write(&path, &whole).unwrap();
            touch(&path, 10);
            assert!(log.sync(&mut Plain::default()).unwrap());
            assert_eq!((kinds(&log), log.line(1), log.line_len(1)), (vec![USER, ASSISTANT], B.as_bytes().to_vec(), B.len()));
            assert!(!log.sync(&mut Plain::default()).unwrap());
            assert_eq!(std::fs::read(&path).unwrap(), whole);
            if streamed {
                let mut st = log.stream().unwrap();
                st.said("回答，结尾是中文".as_bytes());
                let mut part = [0u8; 64];
                let got = log.pending(&st, true, 0, &mut part);
                assert_eq!(&part[..got], "回答，结尾是中文".as_bytes());
                st.finish(&[], "", &Usage { input: 1, output: 1, ..Default::default() }, "m", None, 1);
                assert!(log.commit(&st, Meta::default()));
            } else {
                log.put(C.as_bytes()).unwrap();
            }
            disk::wait();
            assert!(!log.sync(&mut Plain::default()).unwrap());
            let disk = std::fs::read(&path).unwrap();
            whole.push(b'\n');
            assert!(disk.starts_with(&whole) && disk.ends_with(b"\n") && disk[whole.len()..].starts_with(b"{\"k\":"));
            let want = [USER, ASSISTANT, if streamed { ASSISTANT } else { END }];
            assert_eq!((kinds(&log), log.line(1)), (want.to_vec(), B.as_bytes().to_vec()));
            assert_eq!(log.line(2), &disk[whole.len()..disk.len() - 1]);
            assert_eq!(kinds(&Log::peek(&path, &mut Plain::default()).unwrap()), want);
            touch(&path, 0);
        }
        // 末行没有换行、又不是一条完整的记录：写到一半断掉的，截掉，回到最后一个完整的行后面。停在半行、断在
        // 一个表情的第二个字节、只剩一个括号、一串零字节、几个空白、半个字。
        let emoji = "{\"k\":\"assistant\",\"text\":\"好😀".as_bytes();
        let emoji = &emoji[..emoji.len() - 2];
        assert!(emoji.ends_with(&[0xF0, 0x9F]));
        let tails: [&[u8]; 7] = [r#"{"k":"user","text":"半"#.as_bytes(), emoji, b"{", &[0; 300], &[0; 9000], b" \t", b"\xE4"];
        for (n, tail) in tails.into_iter().enumerate() {
            let mut whole = format!("{A}\n{B}\n").into_bytes();
            whole.extend_from_slice(tail);
            std::fs::write(&path, &whole).unwrap();
            touch(&path, 20 + n as u64);
            assert!(log.sync(&mut Plain::default()).unwrap());
            assert_eq!(texts(&log), [A, B], "{n}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), format!("{A}\n{B}\n"), "{n}");
            log.put(C.as_bytes()).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), format!("{A}\n{B}\n{C}\n"), "{n}");
            touch(&path, 0);
        }
        // 最后一行整行没了（文件就停在上一行的换行后面）：什么都不用做。整个文件只有半行：截成空的。
        std::fs::write(&path, format!("{A}\n")).unwrap();
        touch(&path, 40);
        assert!(log.sync(&mut Plain::default()).unwrap());
        assert_eq!((texts(&log), std::fs::read_to_string(&path).unwrap()), (vec![A.to_owned()], format!("{A}\n")));
        std::fs::write(&path, &A[..A.len() - 1]).unwrap();
        touch(&path, 50);
        assert!(log.sync(&mut Plain::default()).unwrap());
        assert_eq!((log.len(), std::fs::metadata(&path).unwrap().len()), (0, 0));
        // 一串零字节后面有换行的不是半行：是中间的一条坏行，留着。
        std::fs::write(&path, format!("{A}\n\0\0\0\n")).unwrap();
        touch(&path, 60);
        assert!(log.sync(&mut Plain::default()).unwrap());
        assert_eq!((kinds(&log), std::fs::metadata(&path).unwrap().len()), (vec![USER, BAD], A.len() as u64 + 5));
    }

    /// 外面的程序一行写到一半时正好对账：已经写进去的一半被当成断掉的截了，它接着写的后一半成了坏行。没了的只有这一行：前面的一个
    /// 字节不动，后面不管谁写的都照常读。
    #[test]
    fn a_line_cut_while_another_program_is_still_writing_it_loses_only_itself() {
        use std::io::{Seek, SeekFrom, Write};
        let half = B.len() / 2;
        for append in [true, false] {
            let (path, mut log) = three("log-other-half");
            disk::wait();
            let whole = std::fs::read(&path).unwrap();
            let mut other = File::options().write(true).append(append).open(&path).unwrap();
            other.seek(SeekFrom::End(0)).unwrap();
            other.write_all(&B.as_bytes()[..half]).unwrap();
            assert!(log.sync(&mut Plain::default()).unwrap());
            assert_eq!((texts(&log), std::fs::read(&path).unwrap()), (vec![A.to_owned(), B.to_owned(), C.to_owned()], whole.clone()));
            // 它不知道被截了。接在文件末尾写的，后一半接在好的行后面；照自己记着的位置写的，中间空出来的是零字节。
            other.write_all(&B.as_bytes()[half..]).unwrap();
            other.write_all(b"\n").unwrap();
            assert!(log.sync(&mut Plain::default()).unwrap());
            assert_eq!(kinds(&log), [USER, ASSISTANT, END, BAD], "{append}");
            log.put(A.as_bytes()).unwrap();
            disk::wait();
            other.seek(SeekFrom::End(0)).unwrap();
            other.write_all(format!("{B}\n").as_bytes()).unwrap();
            assert!(log.sync(&mut Plain::default()).unwrap());
            assert_eq!(kinds(&log), [USER, ASSISTANT, END, BAD, USER, ASSISTANT], "{append}");
            assert_eq!((log.line(4), log.line(5)), (A.as_bytes().to_vec(), B.as_bytes().to_vec()));
            assert!(std::fs::read(&path).unwrap().starts_with(&whole));
        }
    }

    #[test]
    fn a_line_that_cannot_be_written_whole_is_taken_back() {
        // 文件大小的上限是整个进程的：在另起的一个进程里跑（就是这条测试自己，带着记号）。
        let Some(dir) = std::env::var_os("YUJIAN_TEST_SHORT_WRITE") else {
            let dir = test_dir("log-short-write");
            let me = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "core::log::tests::a_line_that_cannot_be_written_whole_is_taken_back", "--nocapture", "--test-threads=1"])
                .env("YUJIAN_TEST_SHORT_WRITE", &dir)
                .output()
                .unwrap();
            assert!(me.status.success(), "{}{}", String::from_utf8_lossy(&me.stdout), String::from_utf8_lossy(&me.stderr));
            return;
        };
        let path = Path::new(&dir).join("log.jsonl");
        let mut log = open(&path);
        log.put(A.as_bytes()).unwrap();
        log.put(B.as_bytes()).unwrap();
        let good = format!("{A}\n{B}\n");
        // 再写 5000 个字节文件就到顶了：长的一行只写得进去一截。
        crate::base::sys::limit_file_size(good.len() as u64 + 5000);
        let long = format!(r#"{{"k":"user","text":"{}"}}"#, "长😀".repeat(3000));
        assert!(log.put(long.as_bytes()).is_err());
        // 文件截回了这一行开始之前，索引没动，日志照常能用。
        assert_eq!((std::fs::read_to_string(&path).unwrap(), texts(&log)), (good.clone(), vec![A.to_owned(), B.to_owned()]));
        assert!(!log.out.lost() && !log.sync(&mut Plain::default()).unwrap());
        // 边收边写的回答写到一半没写成：一样截回去，不记进索引。
        let mut st = log.stream().unwrap();
        for _ in 0..20 {
            st.said("很长的一段回答😀".repeat(100).as_bytes());
        }
        disk::wait();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), good.len() as u64 + 5000);
        st.finish(&[], "", &Usage { input: 1, output: 1, ..Default::default() }, "m", None, 1);
        assert!(!log.commit(&st, Meta::default()));
        // 没写成的，收拾以前不接着写。
        assert!(log.stream().is_err() && log.put_raw(C.as_bytes(), &mut Plain::default()).is_err() && log.len() == 2);
        assert!(log.sync(&mut Plain::default()).unwrap());
        assert_eq!((std::fs::read_to_string(&path).unwrap(), log.len()), (good.clone(), 2));
        // 放得下的照常写。
        log.put(C.as_bytes()).unwrap();
        assert_eq!((std::fs::read_to_string(&path).unwrap(), kinds(&log)), (format!("{good}{C}\n"), vec![USER, ASSISTANT, END]));
        assert_eq!(kinds(&Log::peek(&path, &mut Plain::default()).unwrap()), [USER, ASSISTANT, END]);
        // 一个字节都写不进去了（盘一直满着）：每次都报错，文件一个字节都不动。
        crate::base::sys::limit_file_size(good.len() as u64 + C.len() as u64 + 1);
        for _ in 0..2 {
            assert!(log.put(A.as_bytes()).is_err());
            assert_eq!((std::fs::read_to_string(&path).unwrap(), log.len()), (format!("{good}{C}\n"), 3));
        }
    }

    /// 只要一行开头的：不在内存里的不等，也只叫系统读那一截，不像接着往下读的那样叫后面的几百 kB。
    #[test]
    fn the_head_of_a_line_is_read_without_waiting_and_nothing_after_it() {
        let path = test_dir("log-head").join("log.jsonl");
        let lines: Vec<String> = (0..40).map(|i| format!(r#"{{"k":"user","text":"第 {i} 句，{}结尾是表情😀"}}"#, "很长的一句，".repeat(3000))).collect();
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        let log = open(&path);
        for i in [0, 17, 39] {
            fsx::cool(&path);
            let (mut buf, mut got, mut tries) = ([0; 4096], 0, 0);
            while got < buf.len() {
                match log.read_now(log.idx[i].off + got as u64, &mut buf[got..], false) {
                    Some(n) => got += n,
                    None => std::thread::sleep(std::time::Duration::from_millis(1)),
                }
                tries += 1;
                assert!(tries < 5000, "一直没有读到");
            }
            assert_eq!(buf[..], lines[i].as_bytes()[..4096]);
            #[cfg(target_os = "linux")]
            {
                let ready = fsx::tests::in_memory(&std::fs::File::open(&path).unwrap(), 0);
                // 内存盘赶不出去：全在。压缩着放的盘一次读回来 128 kB。
                assert!(tries == 1 || ready <= 136 << 10, "读进来了 {ready} 字节");
            }
        }
    }

    #[test]
    fn a_stuck_disk_does_not_hold_up_the_log() {
        let (path, mut log) = three("log-stuck");
        let before = std::fs::read(&path).unwrap();
        let stuck = disk::tests::stall();
        // 长的短的几行、一条流式的回答、撤回：都排着，读得到，不算外面的改动。
        let long = format!(r#"{{"k":"tool","id":"c","output":"{}"}}"#, "很长的输出😀".repeat(2000));
        for l in [A, &long, B] {
            log.put_raw(l.as_bytes(), &mut Plain::default()).unwrap();
        }
        assert!(!log.sync(&mut Plain::default()).unwrap());
        assert_eq!(texts(&log), [A, B, C, A, &long, B]);
        let said = "流到一半的回答，结尾是表情😀".repeat(300);
        let mut st = log.stream().unwrap();
        st.said(said.as_bytes());
        for off in [0, 4000, 4090, 5000, said.len() - 9] {
            let mut buf = [0; 3000];
            let n = log.pending(&st, true, off, &mut buf);
            assert_eq!(buf[..n], said.as_bytes()[off..said.len().min(off + 3000)], "{off}");
        }
        st.finish(&[], "", &Usage { input: 1, output: 1, ..Default::default() }, "m", None, 1);
        assert!(log.commit(&st, Meta::default()));
        log.withdraw(5, &mut Pen::default(), &mut Plain::default()).unwrap();
        assert_eq!((log.landed(), std::fs::read(&path).unwrap()), (None, before));
        let seen = texts(&log);
        assert_eq!(seen.len(), 8);
        drop(stuck);
        disk::wait();
        assert_eq!((log.landed(), log.sync(&mut Plain::default()).unwrap()), (Some(true), false));
        assert_eq!(texts(&log), seen);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), seen.join("\n") + "\n");
    }

    #[test]
    fn a_log_changed_from_outside_while_its_own_lines_wait_is_still_noticed() {
        let (path, mut log) = three("log-stuck-outside");
        let stuck = disk::tests::stall();
        log.put_raw(A.as_bytes(), &mut Plain::default()).unwrap();
        // 在原地接了一行：自己的还排着，看不出来，写完以后看得出。
        std::fs::File::options().append(true).open(&path).unwrap().write_all(format!("{B}\n").as_bytes()).unwrap();
        assert!(!log.sync(&mut Plain::default()).unwrap());
        drop(stuck);
        disk::wait();
        assert!(log.sync(&mut Plain::default()).unwrap());
        assert_eq!(texts(&log), [A, B, C, B, A]);
        // 换成了另一个文件：当场看得出。排着的一行跟着原来的文件走，不写进新的。
        let stuck = disk::tests::stall();
        log.put_raw(C.as_bytes(), &mut Plain::default()).unwrap();
        let other = path.with_extension("new");
        std::fs::write(&other, format!("{B}\n")).unwrap();
        std::fs::rename(&other, &path).unwrap();
        assert!(log.sync(&mut Plain::default()).unwrap());
        log.put_raw(A.as_bytes(), &mut Plain::default()).unwrap();
        assert_eq!(texts(&log), [B, A]);
        drop(stuck);
        disk::wait();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), format!("{B}\n{A}\n"));
        assert!(!log.sync(&mut Plain::default()).unwrap());
    }

    #[test]
    fn a_log_closed_with_lines_waiting_can_be_opened_again() {
        let (path, mut log) = three("log-stuck-reopen");
        let stuck = disk::tests::stall();
        log.put_raw(A.as_bytes(), &mut Plain::default()).unwrap();
        drop(log);
        // 锁还在排着的那一行手里：等它写完。
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            drop(stuck);
        });
        let t0 = fmt::mono_ms();
        let first = Log::open(&path, &mut Plain::default());
        assert!(fmt::mono_ms() - t0 >= 90, "没有等");
        // 别的测试正起子进程的那一瞬间还可能占着锁，见 [`open`]。
        let log = first.unwrap_or_else(|_| open(&path));
        assert_eq!(texts(&log), [A, B, C, A]);
    }

    #[test]
    fn a_deleted_or_replaced_file_is_reopened() {
        let (path, mut log) = three("log-gone");
        // 删掉：照空日志新建一个，接着能写。
        std::fs::remove_file(&path).unwrap();
        assert!(log.sync(&mut Plain::default()).unwrap());
        assert_eq!(log.len(), 0);
        log.put(B.as_bytes()).unwrap();
        assert!(!log.sync(&mut Plain::default()).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), format!("{B}\n"));
        // 换成另一个文件（改名盖上来）：大小一样也认得出，读到的是新文件。
        let b2 = B.replace("回答，结尾是中文", "换过，结尾是汉字");
        let other = path.with_extension("new");
        std::fs::write(&other, format!("{b2}\n")).unwrap();
        std::fs::rename(&other, &path).unwrap();
        assert!(log.sync(&mut Plain::default()).unwrap());
        assert_eq!(texts(&log), [b2.as_str()]);
        log.put(C.as_bytes()).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), format!("{b2}\n{C}\n"));
        // 连目录都没了：报错，不崩，内存里的索引还是原来的。
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        assert!(log.sync(&mut Plain::default()).is_err());
        assert_eq!(log.len(), 2);
        assert!(log.put(C.as_bytes()).is_ok());
        assert!(log.sync(&mut Plain::default()).is_err());
    }

    #[test]
    fn withdrawn_lines_stay_in_the_file_and_leave_the_index() {
        let (path, mut log) = three("log-withdraw");
        let said = r#"{"k":"user","text":"要撤回的一句，结尾是中文"}"#;
        for l in [said, r#"{"k":"end","reason":"interrupted"}"#] {
            log.put(l.as_bytes()).unwrap();
        }
        log.withdraw(3, &mut Pen::default(), &mut Plain::default()).unwrap();
        assert_eq!(texts(&log)[5], r#"{"k":"withdraw","skip":[[3,5]]}"#);
        // 照撤以前的索引记下的，前三行还作数。
        assert_eq!((log.rev(), log.kept(0), log.kept(1)), (1, 3, u32::MAX));
        let kinds = |log: &Log| log.entries().iter().map(|e| e.kind).collect::<Vec<_>>();
        assert_eq!(kinds(&log), [USER, ASSISTANT, END, OTHER, OTHER, OTHER]);
        // 行还在文件里、还读得到；自己写的不算外面的改动。
        assert_eq!(texts(&log)[3], said);
        assert!(!log.sync(&mut Plain::default()).unwrap());
        // 重开以后照 `withdraw` 记录认出来；范围超出行数的不出错。
        log.put(A.as_bytes()).unwrap();
        log.put(&br#"{"k":"withdraw","skip":[[1,2],[6,99]]}"#.to_vec()).unwrap();
        let again = Log::peek(&path, &mut Plain::default()).unwrap();
        assert_eq!(kinds(&again), [USER, OTHER, END, OTHER, OTHER, OTHER, OTHER, OTHER]);
        assert_eq!(texts(&again), texts(&log));
    }

    /// 已经有一行没写成的时候再撤几行：当场写不进去，也当它们撤掉了，能写了和前一次的一起补上。
    #[test]
    fn lines_withdrawn_after_a_failed_write_stay_withdrawn() {
        let (path, mut log) = three("log-withdraw-lost");
        while log.out.busy(false) {
            std::thread::yield_now();
        }
        log.only_read(true);
        log.withdraw(2, &mut Pen::default(), &mut Plain::default()).unwrap();
        while !log.out.lost() {
            std::thread::yield_now();
        }
        assert!(log.withdraw(1, &mut Pen::default(), &mut Plain::default()).is_err());
        log.only_read(false);
        let kinds = |log: &Log| log.entries().iter().map(|e| e.kind).collect::<Vec<_>>();
        assert_eq!(kinds(&log)[..3], [USER, OTHER, OTHER]);
        for rebuilt in [true, false] {
            assert_eq!(log.sync(&mut Plain::default()).unwrap(), rebuilt);
            assert_eq!(kinds(&log), [USER, OTHER, OTHER, OTHER]);
        }
        let again = Log::peek(&path, &mut Plain::default()).unwrap();
        assert_eq!((kinds(&again), &texts(&again)[3][..]), (kinds(&log), r#"{"k":"withdraw","skip":[[1,3]]}"#));
    }

    /// 重建索引时问过「有没有没写成的」以后，写盘线程才写到撤回的那一行、没有写成：撤掉的几行也不会回来，能写了补记上。
    #[test]
    fn lines_withdrawn_stay_withdrawn_when_the_write_fails_in_the_middle_of_a_check() {
        let (path, mut log) = three("log-withdraw-late");
        disk::wait();
        log.only_read(true);
        LATE.set(Some(disk::tests::stall()));
        log.withdraw(1, &mut Pen::default(), &mut Plain::default()).unwrap();
        let kinds = |log: &Log| log.entries().iter().map(|e| e.kind).collect::<Vec<_>>();
        assert!(log.sync(&mut Plain::default()).unwrap());
        assert_eq!(kinds(&log), [USER, OTHER, OTHER, OTHER]);
        disk::wait();
        log.only_read(false);
        assert!(log.sync(&mut Plain::default()).unwrap());
        let again = Log::peek(&path, &mut Plain::default()).unwrap();
        assert_eq!((kinds(&again), &texts(&again)[3][..]), (kinds(&log), r#"{"k":"withdraw","skip":[[1,3]]}"#));
    }

    #[test]
    fn the_nearest_noted_part_is_found_by_line_and_part() {
        // 一处占 12 字节，隔至少 [`PART_GAP`] 才记一处，所以至多是日志大小的千分之四。
        assert!(core::mem::size_of::<(u32, u32, u16)>() * 250 <= PART_GAP as usize);
        let mut parts = Vec::new();
        for (at, part) in [(100, 0), (PART_GAP - 1, 1), (PART_GAP, 2), (PART_GAP + 5, 3), (2 * PART_GAP, 4), (9 * PART_GAP, 5)] {
            note(&mut parts, at, part);
        }
        assert_eq!(parts, [(PART_GAP, 2), (2 * PART_GAP, 4), (9 * PART_GAP, 5)]);
        let (_, mut log) = three("log-parts");
        log.parts = vec![(1, 4000, 0), (1, 9000, 3), (2, 5000, 1), (4, 3100, 0)];
        for (line, part, want) in [(0, 9, (0, 0)), (1, 0, (4000, 0)), (1, 2, (4000, 0)), (1, 3, (9000, 3)), (1, 9, (9000, 3)), (2, 0, (0, 0)), (2, 1, (5000, 1)), (3, 1, (0, 0)), (4, 0, (3100, 0))] {
            assert_eq!(log.part(line, part), want, "第 {line} 行第 {part} 个部件");
        }
    }
}
