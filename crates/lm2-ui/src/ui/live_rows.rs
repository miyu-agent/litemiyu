//! 还在流的回答排成正文的行（帮手四十）：前一截已经定下来的排好的行记着，每帧只排
//! 后面那一截（`markdown/split.rs` 判切口），两截接起来和整段排的一字不差。
//!
//! 前一截的行分成几块记，越往前的块越大（新定下来的一块不比前一块小就并起来）：每帧只交几块的引用，不再整份复制。
//!
//! 记着的行是没悬停时的样子（同 `md_cache.rs` 记的）：悬停在这一条的 `<details>` 标题上时，交出去的那几块里点中它的拷一份
//! 变亮，记着的不变。流完（`Entry::live` 变回假，又来了一块、这一轮完了）的那一帧由 `rows.rs` 的 `reply_parts` 交给
//! [`settle`]：排的条件没变的，记着的几块接上最后一截就是定稿的行，不再把整段交给 pulldown-cmark（帮手一百一十六：3 万
//! token 的回答整段重排的临时内存约 1.65 MB，是那一刻内存的最高点）；条件变了的、没记着的照旧整段排。

use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use super::rows::{Ctx, Laid, MdPack, Packer, Target};
use crate::markdown::{self, MdLine, Stream};
use crate::transcript::Entry;

/// 一次最多把这么多字节的原文交给 pulldown-cmark（审计 L-1）：一大段字一口气到了（流得快、整段重排）时一截截往后排，每截
/// 新定下来的行当场装进同一块，不先把整段的行都造出来（4 MB 的回答造出来没装的行约 117 MB，是装好的三倍）。一截里切不开的
/// 下一截加倍。平常一帧新来的字远不到这么多，照旧一次排完。
const STEP: usize = 64 * 1024;

/// 流的时候新定下来的一块并进前一块，两块加起来最多这么多行（LR-1）：再大的不再并，已经完成的块照旧引用。并的时候新旧两份
/// 同时在，不封顶的话最后几次并块要多占整篇那么大的一份；封顶以后块数多出来的只有总行数 ÷ 它那么几块。
const JOIN_UP_TO: usize = 4096;

/// 一条还在流的回答记着的：排的条件、前一截（原文和带到后一截的）、前一截排好的正文的行。
#[derive(Debug, Default)]
pub struct Live {
    /// 排的条件的指纹（[`key`]）：变了就整段重排。
    key: u64,
    stream: Stream,
    /// 前一截的行，几块，越往前越大。
    parts: Vec<Rc<Laid>>,
}

impl Live {
    /// 记着的前一截有多少字节。
    #[cfg(test)]
    pub fn settled(&self) -> usize {
        self.stream.settled()
    }
}

/// 第 `index` 条（还在流的回答）排成的几块行。
pub fn parts(index: usize, entry: &Entry, ctx: &Ctx) -> Vec<Rc<Laid>> {
    let text = entry.text.trim_matches('\n');
    let key = key(index, entry, ctx);
    let mut live = ctx
        .md
        .borrow_mut()
        .take_live(entry.id)
        .filter(|live| live.key == key)
        .unwrap_or_default();
    live.key = key;
    let (head, tail) = advance(&mut live, text, (index, entry), ctx);
    if let Some(head) = head {
        push(&mut live.parts, Rc::new(head.finish()));
    }
    let mut out = live.parts.clone();
    out.push(rows(index, tail, ctx));
    if live.stream.settled() > 0 {
        ctx.md.borrow_mut().keep_live(entry.id, live);
    }
    // 悬停在这一条的 `<details>` 标题上：点中它的那几块拷一份变亮（同 `reply_parts`）。
    if let Some(hover @ Target::Details(i, _)) = ctx.hover
        && i == index
    {
        for part in &mut out {
            if part.any_target(hover) {
                *part = Rc::new(part.lit(hover));
            }
        }
    }
    out
}

/// 第 `index` 条回答流完了：`live` 是流的时候记着的（`md_cache.rs` 的 `take_live` 拿出来的）。排的条件和记着的一样的，
/// 记着的几块接上最后没定下来的那一截交回；没记着的、条件变了的交 `None`，调的一方照旧整段排。
///
/// 不长的（不过 [`STEP`]）接成一块，和整段排（`rows.rs` 的 `md_laid`、不悬停）装出来的每一样都一样；长的（LR-1）记着的几块
/// 照旧引用、后面接上最后那一截装成的一块，不再接成一整块（接的时候新旧两份同时在，整篇那么大的一份白占一倍），一行行看和
/// 整段排的一样。
pub fn settle(index: usize, entry: &Entry, ctx: &Ctx, live: Option<Live>) -> Option<Vec<Rc<Laid>>> {
    let mut live = live.filter(|live| live.key == key(index, entry, ctx))?;
    let text = entry.text.trim_matches('\n');
    let last = finish(&mut live, text, (index, entry), ctx).finish();
    if live.parts.is_empty() {
        return Some(vec![Rc::new(last)]);
    }
    if text.len() > STEP {
        let mut parts = live.parts;
        if !last.is_empty() {
            parts.push(Rc::new(last));
        }
        return Some(parts);
    }
    let mut all: Vec<&Laid> = live.parts.iter().map(|part| &**part).collect();
    all.push(&last);
    Some(vec![Rc::new(Laid::concat(&all))])
}

/// 没记着的整段排（`rows.rs` 的 `reply_parts`）：长过 [`STEP`] 的照流式那样一截截排、装进同一块，和一口气整段排的
/// 每一样都一样；不长的交 `None`，调的一方照旧一口气排。
pub fn whole(index: usize, entry: &Entry, ctx: &Ctx) -> Option<Laid> {
    let text = entry.text.trim_matches('\n');
    if text.len() <= STEP {
        return None;
    }
    Some(finish(&mut Live::default(), text, (index, entry), ctx).finish())
}

/// 照记着的前一截把 `text` 排完（流完的那一帧、没记着的很长的一篇），交回接在记着的几块（`live.parts`，记着的不算了的先
/// 扔掉）后面的那一块。能切开的照 [`advance`] 一截截排；一截里切不开的（连续的长列表这类）不再加倍重排，余下的一口气
/// 排完，排出来的行一行行装进去（`Stream::finish`），不攒成一整份（LR-1：512 KiB 的连续列表攒出来的行有二十来 MB）。
fn finish(live: &mut Live, text: &str, (index, entry): (usize, &Entry), ctx: &Ctx) -> Packer {
    let kit = kit(ctx);
    let mut head: Option<Packer> = None;
    let mut stuck = false;
    loop {
        let from = live.stream.settled();
        let mut end = from.saturating_add(STEP).min(text.len());
        while !text.is_char_boundary(end) {
            end += 1;
        }
        if end == text.len() || stuck {
            let mut sink = Lines {
                out: head.unwrap_or_else(|| Packer::new(0)),
                pack: MdPack::new(index, ctx, false),
            };
            let stream = std::mem::take(&mut live.stream);
            let width = ctx.width;
            if stream.finish(text, entry.rewrites, width, &kit, &entry.details, &mut sink) {
                live.parts.clear();
            }
            return sink.out;
        }
        let got = live.stream.next(
            &text[..end],
            entry.rewrites,
            ctx.width,
            &kit,
            &entry.details,
        );
        if got.reset {
            live.parts.clear();
            head = None;
        }
        if !got.head.is_empty() {
            let out = head.get_or_insert_with(|| Packer::new(got.head.len()));
            super::rows::md_pack(out, index, got.head, ctx, false);
        }
        stuck = live.stream.settled() <= from;
    }
}

/// 收尾时排出来一行装一行（[`markdown::Sink`]）。
struct Lines<'c, 'a> {
    out: Packer,
    pack: MdPack<'c, 'a>,
}

impl markdown::Sink for Lines<'_, '_> {
    fn line(&mut self, line: MdLine) {
        self.pack.line(&mut self.out, line);
    }

    fn restart(&mut self) {
        self.out = Packer::new(0);
    }
}

/// 排 Markdown 用的几样（照这一帧的配置）。
fn kit<'c>(ctx: &'c Ctx) -> markdown::Kit<'c> {
    markdown::Kit {
        languages: ctx.config.languages(),
        scripts: ctx.config.scripts(),
        labels: &ctx.config.text().markdown,
        tab: ctx.config.layout.tab,
        addresses: ctx.addresses,
    }
}

/// 照记着的前一截排 `text`：交回这一帧新定下来的行（装好的一块，没有的是 `None`）和后面没定的那一截的行；记着的不算了的
/// （字不是接着往后长的、整段有后面会改前面的写法）先扔掉记着的几块。新来的字长过 [`STEP`] 的一截截往后排。
fn advance(
    live: &mut Live,
    text: &str,
    (index, entry): (usize, &Entry),
    ctx: &Ctx,
) -> (Option<Packer>, Vec<MdLine>) {
    let kit = kit(ctx);
    let mut head: Option<Packer> = None;
    let mut step = STEP;
    loop {
        let from = live.stream.settled();
        let mut end = from.saturating_add(step).min(text.len());
        while !text.is_char_boundary(end) {
            end += 1;
        }
        let got = live.stream.next(
            &text[..end],
            entry.rewrites,
            ctx.width,
            &kit,
            &entry.details,
        );
        if got.reset {
            live.parts.clear();
            head = None;
        }
        if !got.head.is_empty() {
            let out = head.get_or_insert_with(|| Packer::new(got.head.len()));
            super::rows::md_pack(out, index, got.head, ctx, false);
        }
        if end == text.len() {
            return (head, got.tail);
        }
        if live.stream.settled() <= from {
            step = step.saturating_mul(2);
        }
    }
}

/// 排好的 Markdown 行做成正文的行（不悬停的样子）。
fn rows(index: usize, lines: Vec<MdLine>, ctx: &Ctx) -> Rc<Laid> {
    Rc::new(super::rows::md_laid(index, lines, ctx, false))
}

/// 新定下来的一块接到后面：不比前一块小的并进前一块（两块加起来不过 [`JOIN_UP_TO`] 行），块数只有对数那么多（加上总行数
/// ÷ [`JOIN_UP_TO`]），每一行一共只多复制对数那么多次。
fn push(parts: &mut Vec<Rc<Laid>>, rows: Rc<Laid>) {
    parts.push(rows);
    while let [.., before, last] = parts.as_slice()
        && last.len() >= before.len()
        && before.len() + last.len() <= JOIN_UP_TO
    {
        let joined = Rc::new(Laid::join(before, last));
        parts.truncate(parts.len() - 2);
        parts.push(joined);
    }
}

/// 排的条件：行里带着条目的位置（`<details>` 点中的东西）、缩进、宽度、颜色的换代数、语言（连同是不是自动）、图标那一套、
/// 制表位、点过的 `<details>`。同 `row_cache` 的 `fingerprint`、`rows.rs` 的 `cache_key` 认的那几样；悬停不在里面（记着的
/// 是没悬停的样子，交出去时再变亮）。
fn key(index: usize, entry: &Entry, ctx: &Ctx) -> u64 {
    let mut h = DefaultHasher::new();
    (
        index,
        &ctx.indent,
        ctx.width,
        crate::theme::generation(),
        (ctx.config.language.code(), ctx.config.auto),
        &ctx.config.icons.name,
        ctx.config.layout.tab,
        &entry.details,
        // 链接画不画地址（MD-1）：全屏界面和 shell 集成排出来的行不一样。
        ctx.addresses,
    )
        .hash(&mut h);
    h.finish()
}

#[cfg(test)]
#[path = "live_rows/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "live_rows/settle_tests.rs"]
mod settle_tests;

#[cfg(test)]
#[path = "live_rows/whole_tests.rs"]
mod whole_tests;

#[cfg(test)]
#[path = "live_rows/long_tests.rs"]
mod long_tests;
