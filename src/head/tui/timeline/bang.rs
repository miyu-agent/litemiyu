//! 人自己运行的命令（`!`）在正文里的样子，照旧版的 `ui/shell_rows.rs`：竖线同人说的话，先写命令，下面是输出，末行写它怎么结束的。
//! 正在跑的不在日志里，画在末尾等字的那一条里（见 [`View::total`]）。属于 head 层。

use crate::base::split::lean;
use super::super::jobs::NONE;
use super::*;

const BAR: Meta = Meta { hit: 0, gut: G_BAR, shade: false };

/// 正在跑的那一条：排好的几行；`stale` 是又有了输出、还没重排。
pub(super) struct Own {
    pub rows: Vec<(Line, Meta)>,
    pub stale: bool,
}

/// `s` 洗过、照 `cw` 列折行，接到 `out` 后面；末尾的空行不要，全是空白的一行都没有。`keep` 是没有的：是命令，头一行前面写 `! `，别的行缩两格。
/// 有的是输出：前面留几行、后面留几行，前面留了的在中间写省略了几行。
#[lean]
fn fold(s: &str, cw: usize, keep: Option<(usize, usize)>, out: &mut Vec<(Line, Meta)>) {
    let (mut buf, mut wrap, mut rows, mut at) = (String::new(), Vec::new(), Vec::new(), 0);
    let s = washed(s, keep.is_some(), &mut buf).trim_end_matches('\n');
    if s.trim().is_empty() {
        return;
    }
    for l in s.split('\n') {
        text::wrap(l, cw.saturating_sub(2 * keep.is_none() as usize), &mut wrap);
        rows.extend(wrap.iter().map(#[cold] |r| (at + r.0 as usize, at + r.1 as usize)));
        at += l.len() + 1;
    }
    let (head, tail) = keep.unwrap_or((rows.len(), 0));
    let skip = rows.len().saturating_sub(head + tail);
    for (k, &(a, b)) in rows.iter().enumerate() {
        if k == head && skip > 0 && head > 0 {
            let mut said = String::new();
            tx::OMITTED.put(&[fmt::Arg::N(skip as u64), fmt::Arg::S("")], &mut said);
            out.push((Line { lead: DECOR, ..row(&[(said.trim_start(), theme::DIM)]) }, BAR));
        }
        if k < head || k >= head + skip {
            let mut l = match keep {
                None => Line { lead: 2, ..row(&[(if k == 0 { "! " } else { "  " }, Sty::of(Role::Accent)), (&s[a..b], Sty::of(Role::Accent))]) },
                Some(_) => row(&[(&s[a..b], theme::DIM)]),
            };
            l.joined = a > 0 && s.as_bytes()[a - 1] != b'\n';
            out.push((l, BAR));
        }
    }
}

/// 日志第 `l` 行的那条命令是什么时候开始跑的：写下来的时候（`at`）已经跑完了。
#[cold]
pub(super) fn began(src: &mut Src, l: u32, at: u64, buf: &mut Vec<u8>) -> u64 {
    let mut ms = 0;
    walk(src, l, (0, 0), buf, &mut #[cold] |w, _, ev| {
        if let (json::Ev::Scalar(n), 1, "ms") = (ev, w.depth(), w.key(1)) {
            ms = fmt::parse_u64(n).unwrap_or(0);
        }
        ms == 0
    });
    at.saturating_sub(ms)
}

/// 固定在顶上的那句话不是照原样交给模型的：开循环的、自己运行的命令（`shell`）。`said` 是人敲的，空着的是太长了，那一格在读到的这一块以外：
/// 交给模型的那一块里头一行是标签，下面就是他敲的，命令前面有 `$ `。
#[lean]
pub(super) fn typed(src: &mut Src, l: u32, buf: &mut Vec<u8>, shell: bool, said: &mut String) {
    if said.is_empty() {
        field(src, l, buf, "text", said);
        said.drain(..said.find('\n').unwrap_or(0));
    }
    if shell && !said.is_empty() {
        said.drain(..if said.starts_with("\n$ ") { 3 } else { 0 });
        said.insert_str(0, "! ");
    }
}

impl View {
    /// 跑完的：日志的第 `l` 行。
    #[lean]
    pub(super) fn ran(&self, src: &mut Src, l: u32, st: &mut Out) {
        let mut raw = vec![0; (src.size)(l) as usize];
        (src.part)(l, 0, &mut raw, true);
        let raw = core::str::from_utf8(&raw).unwrap_or("");
        let text = #[cold] |key| {
            let mut s = String::new();
            json::get(raw, &[key]).map(#[cold] |v| v.unescape_into(&mut s));
            s
        };
        let (e, n, mut out) = (Ended::of(raw), opt::SHELL_ROWS.get() as usize, vec![(Line::pad(), BAR)]);
        fold(text("shell").trim_start_matches('\n'), st.cw, None, &mut out);
        let had = out.len();
        fold(&text("output"), st.cw, Some((n, n)), &mut out);
        let stopped = e.reason == "interrupted";
        if stopped && out.len() == had {
            out.push((row(&[(tx::NO_OUTPUT.get(), theme::DIM)]), BAR));
        }
        let (mut said, mut sty) = (String::new(), theme::DIM);
        if stopped {
            said.push_str(tx::INTERRUPTED.get());
        } else if e.reason == "timed_out" {
            (said, sty) = (tx::TIMED_OUT.get().into(), theme::ERROR);
        } else if (e.exit, e.signal) == (NONE, NONE) {
            // 旧版写的：它退出时命令还没有跑完。
            said.push_str(tx::WHY.at(0).get());
        } else {
            e.told(&mut said);
            said.push_str(words::sep());
            meter::elapsed(e.ms, &mut said);
            sty = if e.exit == 0 { sty } else { theme::ERROR };
        }
        out.push((Line { lead: DECOR, ..row(&[(&said, sty)]) }, BAR));
        out.push((Line::pad(), BAR));
        out.into_iter().for_each(#[cold] |(l, m)| st.win.push(l, m));
    }

    /// 正在跑的那一条照现在的排：来了输出、换了宽度才重排，跑完了就放掉。
    #[lean]
    pub(super) fn own(&mut self, src: &mut Src) {
        let Some(said) = src.bang.filter(|_| self.width > 0) else { return self.own = None };
        if self.own.as_ref().is_some_and(#[cold] |o| !o.stale) {
            return;
        }
        let (cw, mut rows, mut out) = (self.width as usize, vec![(Line::pad(), BAR)], String::new());
        fold(said.trim_start_matches('\n'), cw, None, &mut rows);
        let more = (src.run)(&mut self.buf, &mut out);
        fold(&from_line(out, more), cw, Some((0, opt::SHELL_ROWS.get() as usize)), &mut rows);
        // 行高是 16 位的，几万行的命令只画得出前面的。
        rows.truncate(UNK as usize / 2);
        rows.push((row(&[(tx::RUNNING.get(), theme::DIM)]), BAR));
        rows.push((Line::pad(), BAR));
        self.own = Some(Box::new(Own { rows, stale: false }));
        self.fresh |= self.top.is_some();
    }

    /// 末尾那一条的第 `off` 行是正在跑的命令的：画到 `line` 里，交回它是不是「运行中」那一行。`i` 已经过了末尾的、不是它的没有。
    #[lean]
    pub(super) fn own_line(&self, g: &Geo, (i, off): (u32, u16), frame: usize, line: &mut Line) -> Option<bool> {
        let own = self.own.as_ref().filter(#[cold] |_| i as usize == self.items.len())?;
        let k = off.checked_sub((i > 0) as u16)? as usize;
        let ((l, m), turns) = (own.rows.get(k)?, k + 2 == own.rows.len());
        let mut turning = Line::new();
        if turns {
            turning.mark(words::nth_char(opt::ICON_SPINNER.text(tx::SPINNER), frame), theme::DIM);
            turning.push(&l.text, theme::DIM);
        }
        self.compose(g, Some((if turns { &turning } else { l }, *m)), frame, line);
        Some(turns)
    }

    /// 同上，画在屏幕的第 `y` 行：是「运行中」那一行的，记下来，它会转。不是它的交回 false。
    #[cold]
    pub(super) fn paint_own(&mut self, g: &Geo, (i, off, y): (u32, u16, u16), frame: usize, line: &mut Line) -> bool {
        let turns = self.own_line(g, (i, off), frame, line);
        if turns == Some(true) {
            self.spin.push((i, off, y));
        }
        turns.is_some()
    }

    /// 人自己运行的命令正在跑，画出来了。
    pub fn owns(&self) -> bool {
        self.own.is_some()
    }

    /// 重画「运行中」那一行的转圈字；`at` 同 [`View::spin`]，不是那一行的交回 false。
    #[cold]
    pub(super) fn spin_own(&self, scr: &mut Screen, g: &Geo, (i, off, y): (u32, u16, u16), frame: usize, line: &mut Line) -> bool {
        let its = self.own_line(g, (i, off), frame, line).is_some();
        if its {
            scr.line(y, line);
        }
        its
    }
}
