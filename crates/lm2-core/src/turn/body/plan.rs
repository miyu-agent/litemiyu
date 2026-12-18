//! 排一次请求的先后（照旧程序内核 `kernel/history.rs` 的 `ordered`、`reply_first`）：以回答为界切段，一段是上一次请求带上的
//! 之后、下一次请求带上的为止；每一段里先是这一段开头的那条回答，接着是它的工具结果，然后是这一段里别的（你说的话、回合没走完
//! 的那一句）照日志的先后。第一条回答之前的那一段照日志的先后。
//!
//! 排的时候不读日志：每一行是什么、哪几条回答是晚到的（请求发出去以后、它落盘以前又写进了几行），补长度缓存时一起记下
//! （[`fill_lens`]，[`Conn`] 的 `lens`，一行一个字节，晚到的回答另记一对数），只追加，算过的不变。

use std::collections::VecDeque;
use std::io;
use std::ops::Range;

use super::Session;
use crate::record;
use crate::turn::Conn;

mod gaps;
use gaps::Calls;
use gaps::Group;
pub(super) use gaps::{NO_RESULT, is_result, missing_line};

/// 编码器的缓存（[`Conn`] 的 `lens`）：会话的编号、每一条编出来多长、每一行是什么、晚到的回答 `(seen, 第几行)`、每一条里有几个
/// 字节的字（估用量照它，`estimate.rs`）、调用和结果的编号（[`Calls`]）。都由 [`fill_lens`] 补。
pub(in crate::turn) type Lens = (
    String,
    Vec<u32>,
    Vec<u8>,
    Vec<(usize, usize)>,
    Vec<u32>,
    Calls,
);

/// 只数字节的「写」：先报长度用。
pub(in crate::turn) struct Counter(pub u64);

impl io::Write for Counter {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0 += b.len() as u64;
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 排好的一块：摘要那一块、摘要请求的指令、你说的一句话、回合没走完的那一句（`end` 那一行），回答或工具结果（一行一条）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    Lead,
    Last,
    User(usize),
    Ended(usize),
    Model(usize),
    /// 压完补的那几行（`turn/refresh.rs`）：排在第几行的位置。
    Facts(usize),
    /// 开回合时补的那几块（[`crate::prompt::opened_record`]）：记在第几行、排在哪一句前面。
    Opened(usize, usize),
    /// 没有结果的调用补的那一条（[`missing_line`]）：第几个调用（[`Calls`] 的 `calls`）。
    Missing(usize),
}

/// 一行是什么（[`Conn`] 的 `lens` 第三格）：不进请求的标记、你说的话、回答、工具结果、一轮结束（不出字的）、压缩、清空。
const OTHER: u8 = 0;
const USER: u8 = 1;
const ASSISTANT: u8 = 2;
const TOOL: u8 = 3;
const END: u8 = 4;
const COMPACT: u8 = 5;
const OPENED: u8 = 6;
/// 一轮没走完，出「回合没走完」的那一句：加上 [`ENDED`] 里的第几种。
const ENDED_BASE: u8 = 16;
/// 工具结果另带的一样记在高位（2026-11-27 帮手四十一）：带着图（OpenAI Chat 要挪到这一串结果后面）。认种类时先去掉高两位
/// （[`base`]；原来另一位记着读过写过的文件，只为重建模型看过的文件，CT-3b 跟着 `write`、`edit` 删了）。
pub(in crate::turn) const HAS_IMAGES: u8 = 0x80;

/// 去掉高两位的种类。
fn base(kind: u8) -> u8 {
    kind & 0x3F
}

/// 第 `i` 行是带着图的工具结果。
pub(super) fn images_at(conn: &Conn, i: usize) -> bool {
    conn.lens
        .borrow()
        .2
        .get(i)
        .is_some_and(|&k| base(k) == TOOL && k & HAS_IMAGES != 0)
}

/// 回合没走完的几种原因和那一句（旧程序 `assemble/texts.rs` 的 `TurnEndedTexts`：正常走完的不说）。字带着行尾的换行。最后一种不是
/// 回合的结局：回复写到一半断了、接着再来的那一句（[`crate::turn::request::REPLY_CUT`]，旧程序内核的 `reply_cut` 事实），同样是人这一边的一块。
const ENDED: [(&str, &str); 7] = [
    (
        "interrupted",
        include_str!("../../../../../resources/core/turn-ended/interrupted.txt"),
    ),
    (
        "error",
        include_str!("../../../../../resources/core/turn-ended/error.txt"),
    ),
    (
        "step_limit",
        include_str!("../../../../../resources/core/turn-ended/step_limit.txt"),
    ),
    (
        "aborted",
        include_str!("../../../../../resources/core/turn-ended/aborted.txt"),
    ),
    (
        "restarted",
        include_str!("../../../../../resources/core/turn-ended/restarted.txt"),
    ),
    (
        REPLY_CUT_REASON,
        include_str!("../../../../../resources/core/facts/reply-cut.txt"),
    ),
    (
        OUTPUT_LIMIT_REASON,
        include_str!("../../../../../resources/core/facts/output-limit.txt"),
    ),
];

/// [`ENDED`] 里回复被截断、写到输出上限截掉了调用的那两种（`end` 记录里不会有这两个原因；`turn/truncated.rs`）。
const REPLY_CUT_REASON: &str = "reply_cut";
const OUTPUT_LIMIT_REASON: &str = "output_limit";

/// 第 `i` 行是不是工具结果（有结果就有调用：请求里要带 `tools`，`body.rs`）。
pub(super) fn is_tool(conn: &Conn, i: usize) -> bool {
    conn.lens
        .borrow()
        .2
        .get(i)
        .is_some_and(|&k| base(k) == TOOL)
}

/// 第 `i` 行（一轮没走完的 `end`）出的那一句，写成 JSON 字符串的原文。
pub(super) fn ended_text(conn: &Conn, i: usize) -> Vec<u8> {
    let kind = conn.lens.borrow().2.get(i).copied().unwrap_or(OTHER);
    let text = ENDED
        .get(usize::from(kind.saturating_sub(ENDED_BASE)))
        .map_or("", |(_, text)| text);
    super::literal(text)
}

/// 这一行是什么；`before` 是前面几行的（认一轮结束出不出字：那一轮里有你说的话、回答、工具结果才出，压缩、清空单开的那一轮、
/// 什么都没有的不出，同旧程序「没有触发的那一轮不出」）。
fn kind_of(line: &[u8], before: &[u8]) -> u8 {
    if record::is_user(line) {
        return USER;
    }
    if line.starts_with(br#"{"k":"assistant""#) {
        return ASSISTANT;
    }
    if record::is_tool(line) {
        return TOOL;
    }
    if line.starts_with(br#"{"k":"compact""#) {
        return COMPACT;
    }
    if line.starts_with(br#"{"k":"opened""#) {
        return OPENED;
    }
    let cut = match line {
        l if l == crate::turn::request::REPLY_CUT => Some(REPLY_CUT_REASON),
        l if l == crate::turn::truncated::OUTPUT_LIMIT => Some(OUTPUT_LIMIT_REASON),
        _ => None,
    };
    if let Some(reason) = cut {
        let at = ENDED.iter().position(|(r, _)| *r == reason);
        return at.map_or(OTHER, |at| ENDED_BASE + at as u8);
    }
    let Some(reason) = record::end_reason(line) else {
        return OTHER;
    };
    let said = before
        .iter()
        .rev()
        .find(|&&k| k != OTHER)
        .is_some_and(|&k| matches!(base(k), USER | ASSISTANT | TOOL));
    match ENDED.iter().position(|(r, _)| *r == reason) {
        Some(at) if said => ENDED_BASE + at as u8,
        _ => END,
    }
}

/// 记着的每一条编成请求以后多长、每一行是什么补到前 `seen` 行（[`Conn`] 的 `lens`），顺带认出晚到的回答（记下的 `seen` 比它
/// 自己的行号小），交回记着的那一份。
pub(in crate::turn) fn fill_lens<'c>(
    conn: &'c Conn,
    session: &Session,
    seen: usize,
    buf: &mut Vec<u8>,
) -> io::Result<std::cell::RefMut<'c, Lens>> {
    let mut cache = conn.lens.borrow_mut();
    let (id, lens, kinds, late, words, calls) = &mut *cache;
    // 记着的长度数过以后有 blob 不在了、又存进来了（FL-7）：图和那一句说明长短不一样，整份重数。
    let gone = crate::drivers::gone::generation(&conn.blobs);
    let stale = conn.lens_gone.replace(gone) != gone;
    if stale || *id != session.meta.id || lens.len() > seen.max(session.len()) {
        id.clone_from(&session.meta.id);
        lens.clear();
        kinds.clear();
        late.clear();
        words.clear();
        *calls = Default::default();
    }
    for i in lens.len()..seen {
        session.read(i, buf)?;
        let mut c = Both(Counter(0), crate::turn::estimate::Content::new());
        if record::is_message(buf) {
            c.0.0 = 1;
            // 替看不了图的模型看过的图照转述数（`turn/sight.rs`），同编请求时一样。
            crate::drivers::media::with_described(conn.described(), conn.missing(), || {
                record::openai_chat(buf, &conn.media(true), &mut c)
            })?;
        }
        let c_words = u32::try_from(c.1.bytes).unwrap_or(u32::MAX);
        words.push(c_words);
        let c = c.0;
        if let Some(asked) = record::seen_of(buf).filter(|&asked| asked < i) {
            late.push((asked, i));
        }
        let mut kind = kind_of(buf, kinds);
        let mut c_words = c_words;
        if kind == TOOL {
            let images = record::tool_images(buf)?;
            if !images.is_empty() {
                kind |= HAS_IMAGES;
                // 估用量照旧程序内核的数法：图照固定的数，这条结果里驱动现写的那一句不算（内核的请求里没有它）。
                c_words = u32::try_from(
                    record::tool_output_words(buf)
                        + crate::turn::estimate::IMAGE_BYTES * images.len() as u64,
                )
                .unwrap_or(u32::MAX);
            }
        }
        if kind == ASSISTANT {
            // 旧程序内核另数的私有数据（调用的编号、思考从哪一格来，`estimate.rs` 的 `private`）。
            let extra = crate::turn::estimate::private(buf, conn.driver);
            c_words = c_words.saturating_add(u32::try_from(extra).unwrap_or(u32::MAX));
        }
        if let Some(w) = words.last_mut() {
            *w = c_words;
        }
        gaps::note_calls(calls, i, base(kind), buf);
        kinds.push(kind);
        lens.push(u32::try_from(c.0).map_err(|_| io::Error::other("一条消息超过 4 GB"))?);
    }
    Ok(cache)
}

/// 编一条的时候同时数长度、数字（[`crate::turn::estimate::Content`]）。
struct Both(Counter, crate::turn::estimate::Content);

impl std::io::Write for Both {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        std::io::Write::write_all(&mut self.0, b)?;
        std::io::Write::write_all(&mut self.1, b)?;
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 照先后一块块交（[`Iterator`]）：人这一边的先攒着，到下一条回答时，这条回答的请求带上了的那几块排在它前面，没带上的（它
/// 流式收着时写进来的）留到它的工具结果后面。
pub(super) struct Planner<'c> {
    conn: &'c Conn,
    lines: Range<usize>,
    skips: Vec<(usize, usize)>,
    lead: bool,
    last: bool,
    /// 压完补的那几行：记在第几行、排在哪一句前面（没有的照它记在的位置）。
    facts: Option<(usize, Option<usize>)>,
    held: VecDeque<Part>,
    ready: VecDeque<Part>,
    /// 这一条回答的调用和已经到了的结果（[`Group`]）：到下一条回答、排到最后时交出去。
    group: Option<Group>,
}

impl<'c> Planner<'c> {
    /// 排 `lines` 这几行（跳过 `skips`）；`lead`、`last` 是有没有摘要那一块、摘要请求的指令。长度缓存要先补到 `lines.end`。
    pub(super) fn new(
        conn: &'c Conn,
        lines: Range<usize>,
        skips: Vec<(usize, usize)>,
        lead: bool,
        last: bool,
        facts: Option<(usize, Option<usize>)>,
    ) -> Planner<'c> {
        Planner {
            conn,
            lines,
            skips,
            lead,
            last,
            facts,
            held: VecDeque::new(),
            ready: VecDeque::new(),
            group: None,
        }
    }
}

impl Part {
    /// 一行一条的（回答、工具结果、补的结果）：不和人这一边的并。
    pub(super) fn is_line(self) -> bool {
        matches!(self, Part::Model(_) | Part::Missing(_))
    }
}

fn line_of(part: Part) -> usize {
    match part {
        Part::User(i) | Part::Ended(i) | Part::Model(i) | Part::Facts(i) => i,
        Part::Opened(_, before) => before,
        Part::Lead | Part::Missing(_) => 0,
        Part::Last => usize::MAX,
    }
}

impl Iterator for Planner<'_> {
    type Item = Part;

    fn next(&mut self) -> Option<Part> {
        if std::mem::take(&mut self.lead) {
            return Some(Part::Lead);
        }
        loop {
            if let Some(part) = self.ready.pop_front() {
                return Some(part);
            }
            let Some(i) = self.lines.next() else {
                if self.group.is_some() {
                    self.close();
                    continue;
                }
                if let Some(part) = self.held.pop_front() {
                    return Some(part);
                }
                return std::mem::take(&mut self.last).then_some(Part::Last);
            };
            if self.skips.iter().any(|&(from, to)| (from..to).contains(&i)) {
                continue;
            }
            match self.facts {
                Some((_, Some(before))) if before == i => self.held.push_back(Part::Facts(i)),
                Some((at, None)) if at == i => self.held.push_back(Part::Facts(i)),
                _ => {}
            }
            let cache = self.conn.lens.borrow();
            let (kinds, late) = (&cache.2, &cache.3);
            let kind = kinds.get(i).copied().map_or(OTHER, base);
            // 这条回答的请求带上了前几行：晚到的记在 `late` 里，别的就是它自己的行号。
            let asked = late
                .binary_search_by_key(&i, |&(_, at)| at)
                .map_or(i, |k| late[k].0);
            drop(cache);
            match kind {
                USER => self.held.push_back(Part::User(i)),
                ASSISTANT => {
                    self.close();
                    while self.held.front().is_some_and(|&p| line_of(p) < asked) {
                        self.ready.extend(self.held.pop_front());
                    }
                    self.ready.push_back(Part::Model(i));
                    self.open(i);
                }
                TOOL => self.result(i),
                // 开回合时补的那几块：排在这一轮头一句前面，就是还没被哪一次请求带上的头一句（同旧程序挂接点注入的排在触发它的那一句
                // 前面）；排着的一句都没有的照它的位置排。
                OPENED => match self.held.iter().position(|p| matches!(p, Part::User(_))) {
                    Some(at) => {
                        let before = line_of(self.held[at]);
                        self.held.insert(at, Part::Opened(i, before));
                    }
                    None => self.held.push_back(Part::Opened(i, i)),
                },
                k if k >= ENDED_BASE => self.held.push_back(Part::Ended(i)),
                _ => {}
            }
        }
    }
}
