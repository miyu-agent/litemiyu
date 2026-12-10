//! 随时间变的画面（帮手一百一十五，2026-12-01）：画的代码取时间的唯一入口。这里记下这一帧用到了哪几样随时间变的东西；
//! 只有转圈、运行状态行在变的帧（等模型出字的时候）由主循环走快路径（`run.rs` 的 `fast`、这里的 [`quick`]），不重摆整屏，只改这几格。
//!
//! 登记的规矩：
//! - 画的时候要时间的，一律从这里取，不直接读 `Instant::now()`、`SystemTime::now()`、`elapsed()`。取法有三种：
//!   - [`spin`]：转圈的字形（`timeline.spinner`），记 [`SPIN`]。主循环画的帧里，这一段字的格子带上记号 [`MARK`]，画完照记号
//!     找到字形落在哪几格（被后画的盖住了的找不到，也不用改）。快路径只换这几格的字形：字形一样宽、样子不变。
//!   - [`pulse`]：运行状态行（`status.rs`）取的「现在」，记 [`PULSE`]。它整块画在 `areas.pulse` 里（[`pulse_row`]），快路径
//!     照它底下原来的格子重画这一块。
//!   - 别的一律照 [`now`]、[`system`]、[`stamp`]、[`beat`] 取，记 [`OTHER`]：用到了的帧以后，下一帧照旧整帧画。
//! - 新加随时间变的画面照第三种取就对了（走整帧）；要让它也走快路径，在这里加一种取法、在 [`Live::advance`] 里加对应的改法。
//!   不从这里取时间、自己读钟的，快路径看不见它，会画错：所以画的代码里不许直接读钟（`live/tests.rs` 查 `ui/` 下的源码）；
//!   画的时候调到的 `ui/` 以外的函数也一样（`transcript/steps.rs` 的 `Step::elapsed` 照调的一方给的钟）。
//! - 主循环只在「上一帧以后什么都没变（没有消息、按键、窗口变化），到点的只有转圈和跳秒这两种节拍」时才试快路径
//!   （`App::deadlines`）；这一帧取过别的时间、运行状态行被后画的东西盖了、转圈的字形宽窄不一，都走整帧。

use std::cell::Cell;
use std::time::{Instant, SystemTime};

use ratatui::buffer::{Buffer, Cell as Grid};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;
use unicode_width::UnicodeWidthStr;

use super::Frame;
use crate::app::App;

/// 这一帧用到了转圈的字形（[`spin`]）。
pub const SPIN: u8 = 1;
/// 这一帧画了运行状态行（[`pulse`]）。
pub const PULSE: u8 = 2;
/// 这一帧取过别的时间：下一帧整帧画。
pub const OTHER: u8 = 4;

/// 转圈那一段字的记号：修饰里 ratatui 没用的最高一位。写给终端（`screen.rs`）只认九种修饰，看不到它；画完收拾宽字时
/// 一律去掉（`wide.rs`），留在格子里的只有画的那一会儿。
pub const MARK: Modifier = Modifier::from_bits_retain(1 << 15);

/// 这一帧的钟：画的代码取的时间都是它。
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    /// 这一帧的时刻。
    pub now: Instant,
    /// 界面起来的时刻：转圈照它算第几格。
    pub started: Instant,
    /// 转圈走一格的间隔（`timeline.spinner_ms`）。
    pub spin_ms: u64,
    /// 转圈那一段字带不带 [`MARK`]：主循环画的帧带，别处（测试、shell 集成）不带。
    pub marks: bool,
}

impl Clock {
    /// 转圈转到第几格。
    pub fn index(&self) -> usize {
        let ran = self.now.saturating_duration_since(self.started).as_millis();
        usize::try_from(ran / u128::from(self.spin_ms.max(1))).unwrap_or(0)
    }
}

/// 转圈落下的拍子不追：这一帧离上一帧转到的那一格隔了不止一格（进程被系统晚叫醒、整机忙，`last` 记着上一帧那一格），把起点
/// `started` 往后挪，让这一帧只走一格，之后照挪过的起点对拍子（醒的时刻也照它，`app/deadline.rs`）。原来照钟算第几格，晚醒
/// 的那一帧一下跳过两三格（CI-1，2026-12-10：GitHub 的 macOS 机器上、借来的 Mac 用后台优先级跑时都看到）。没晚的照旧。
pub fn pace(started: &mut Instant, last: &mut Option<u128>, now: Instant, spin_ms: u64) {
    let ms = u128::from(spin_ms.max(1));
    let slot = now.saturating_duration_since(*started).as_millis() / ms;
    match *last {
        Some(before) if slot > before + 1 => {
            let behind = u64::try_from((slot - before - 1) * ms).unwrap_or(u64::MAX);
            *started += std::time::Duration::from_millis(behind);
            *last = Some(before + 1);
        }
        _ => *last = Some(slot),
    }
}

thread_local! {
    /// 画着的这一帧的钟（[`begin`]）；还没开始画过的照当时读钟。
    static CLOCK: Cell<Option<Clock>> = const { Cell::new(None) };
    /// 这一帧用到了的几样（[`SPIN`]、[`PULSE`]、[`OTHER`]）。
    static USED: Cell<u8> = const { Cell::new(0) };
}

/// 开始画一帧：照 `clock` 取时间，用到了的从头记。
pub fn begin(clock: Clock) {
    CLOCK.set(Some(clock));
    USED.set(0);
}

/// 从 [`begin`] 起用到了的几样，交回以后从头记。
pub fn taken() -> u8 {
    USED.replace(0)
}

fn note(what: u8) {
    USED.set(USED.get() | what);
}

fn current() -> Clock {
    CLOCK.get().unwrap_or_else(|| {
        let now = Instant::now();
        Clock {
            now,
            started: now,
            spin_ms: 1,
            marks: false,
        }
    })
}

/// 这一帧的时刻（别的随时间变的画面用）。
pub fn now() -> Instant {
    note(OTHER);
    current().now
}

/// 墙上的时间（「几分钟前」这类）。
pub fn system() -> SystemTime {
    note(OTHER);
    SystemTime::now()
}

/// 墙上的时间，毫秒（`time.rs`）。
pub fn stamp() -> crate::time::Timestamp {
    note(OTHER);
    crate::time::Timestamp::now()
}

/// 转圈转到第几格，给照它走的别的动画用（压缩那一行的流光）。
pub fn beat() -> usize {
    note(OTHER);
    current().index()
}

/// 运行状态行取的「现在」（只给 `status.rs`）。
pub fn pulse() -> Instant {
    note(PULSE);
    current().now
}

/// 转圈：这一帧的字形接着 `rest` 照字形给的那一截，样子 `style`。整段一个片段；主循环画的帧带上 [`MARK`]。
pub fn spin(glyphs: &[String], style: Style, rest: impl FnOnce(&str) -> String) -> Span<'static> {
    note(SPIN);
    let clock = current();
    let style = match clock.marks {
        true => style.add_modifier(MARK),
        false => style,
    };
    let shown = glyph(glyphs, clock.index());
    Span::styled(format!("{shown}{}", rest(shown)), style)
}

/// 第 `index` 格的字形；没有字形的是空的。
pub fn glyph(glyphs: &[String], index: usize) -> &str {
    glyphs
        .get(index % glyphs.len().max(1))
        .map_or("", String::as_str)
}

/// 画运行状态行（`status.rs`），登记它画在哪、底下原来是什么、画成了什么（[`Live::advance`] 照它重画）。
/// 两份格子用上一帧留下的（[`Live::begin`]），不每帧放掉再要。
pub fn pulse_row(frame: &mut Frame, area: Rect, app: &mut App) {
    let live = &mut app.screen.live;
    let mut pulse = live
        .pulse
        .take()
        .unwrap_or_else(|| std::mem::take(&mut live.spare));
    cells(frame.buffer_mut(), area, &mut pulse.under);
    let (seen, screen) = app.parts();
    super::status::draw(frame, area, &seen, &mut screen.pulse);
    cells(frame.buffer_mut(), area, &mut pulse.drawn);
    pulse.area = area.intersection(frame.area());
    app.screen.live.pulse = Some(pulse);
}

/// `area` 里的格子，一行行接起来（伸出缓冲的不算），换掉 `out` 里原来的（留着的地方接着用）。
fn cells(buf: &Buffer, area: Rect, out: &mut Vec<Grid>) {
    out.clear();
    for row in lines(buf, area) {
        out.extend_from_slice(row);
    }
}

/// `area` 里的格子一行行（伸出缓冲的不算）。
fn lines(buf: &Buffer, area: Rect) -> impl Iterator<Item = &[Grid]> {
    let area = area.intersection(buf.area);
    let width = usize::from(area.width);
    (area.top()..area.bottom())
        .filter(move |_| width > 0)
        .map(move |y| {
            let at = buf.index_of(area.x, y);
            &buf.content[at..at + width]
        })
}

/// `area` 里的格子和 `kept`（[`cells`] 接起来的）一样。
fn same_cells(buf: &Buffer, area: Rect, kept: &[Grid]) -> bool {
    let mut rest = kept;
    for row in lines(buf, area) {
        match rest.split_at_checked(row.len()) {
            Some((head, tail)) if head == row => rest = tail,
            _ => return false,
        }
    }
    rest.is_empty()
}

/// 运行状态行：画在哪、底下原来的格子、画成的格子（都还没收拾宽字、没铺底色）。
#[derive(Debug, Default)]
pub struct Pulse {
    area: Rect,
    under: Vec<Grid>,
    drawn: Vec<Grid>,
}

/// 上一帧留给快路径的：能不能走、运行状态行、转圈的格子，和有登记的那几行（收拾过宽字、还没铺底色、没换色深）。
///
/// 整帧开头上一帧留的不要了，可是装格子的地方留着接着用（`spare`、`free`）：流式出字一秒二三十帧整帧，原来每帧放掉再照
/// 这一帧的大小要回来，发版的程序用 musl 的分配器，这几块一组只占一页、全放掉就整页还给系统，一帧多一两对 `mmap`/`munmap`
/// （帮手一百二十三）。
#[derive(Debug, Default)]
pub struct Live {
    ready: bool,
    /// 上一帧画了转圈（[`spin`]）：照转圈的节拍醒来重画（`app/deadline.rs`，SA-1b：会话列表、侧边栏「最近会话」里有事在运行
    /// 的会话的转圈也转）。
    spun: bool,
    pulse: Option<Pulse>,
    spots: Vec<Position>,
    rows: Vec<(u16, Vec<Grid>)>,
    /// 上一帧运行状态行的两份格子，这一帧画运行状态行时接着用（[`pulse_row`]）。
    spare: Pulse,
    /// 上一帧有登记的那几行装格子的地方，这一帧接着用。
    free: Vec<Vec<Grid>>,
}

/// 快路径改好的一行：第几行、最后的样子（铺过底色、换过色深）。
pub type Row = (u16, Vec<Grid>);

impl Live {
    /// 开始画整帧：上一帧留的都不要了（装格子的地方留着，这一帧接着用）。
    pub fn begin(&mut self) {
        self.ready = false;
        if let Some(pulse) = self.pulse.take() {
            self.spare = pulse;
        }
        self.spots.clear();
        self.free
            .extend(self.rows.drain(..).rev().map(|(_, cells)| cells));
    }

    /// 整帧画完（`ui::draw` 以后、铺底色以前）：收拾宽字（顺手去掉记号、找到转圈的格子），看这一帧能不能留给快路径，
    /// 能的留下有登记的那几行。`glyphs` 是转圈的字形。
    pub fn finish(&mut self, buf: &mut Buffer, glyphs: &[String]) {
        let used = taken();
        let clock = current();
        // 运行状态行画完以后被后画的（列表、提示、按钮……）改过一格：不知道下一帧它会怎么盖，整帧画。
        let pulse_ok = self
            .pulse
            .as_ref()
            .is_none_or(|p| same_cells(buf, p.area, &p.drawn));
        self.spots.clear();
        let spin = used & SPIN != 0;
        self.spun = spin;
        super::wide::tidy_marked(buf, spin.then_some(&mut self.spots));
        let shown = glyph(glyphs, clock.index());
        self.spots.retain(|at| buf[(at.x, at.y)].symbol() == shown);
        let even = !spin || glyphs.iter().all(|g| g.width() == 1);
        self.ready = clock.marks && used & OTHER == 0 && pulse_ok && even;
        self.free
            .extend(self.rows.drain(..).rev().map(|(_, cells)| cells));
        if !self.ready {
            return;
        }
        let mut ys: Vec<u16> = self.spots.iter().map(|at| at.y).collect();
        if let Some(p) = &self.pulse {
            ys.extend(p.area.top()..p.area.bottom());
        }
        ys.sort_unstable();
        ys.dedup();
        let width = usize::from(buf.area.width);
        for y in ys {
            let at = buf.index_of(buf.area.x, y);
            let mut row = self.free.pop().unwrap_or_default();
            row.clear();
            row.extend_from_slice(&buf.content[at..at + width]);
            self.rows.push((y, row));
        }
    }

    /// 上一帧画了转圈：要照转圈的节拍醒（[`Live::spun`] 那一格）。
    pub fn spun(&self) -> bool {
        self.spun
    }

    /// 快路径：上一帧以后只有时间在走，照 `clock` 改好有登记的那几行，交回它们最后的样子（铺过底色、换过色深）。拿不准的
    /// 交回 `None`，照旧整帧画（运行状态行已经照这一刻走过一次，整帧画时再走一次结果一样，`pulse.rs`）。
    pub fn advance(&mut self, app: &mut App, clock: Clock) -> Option<Vec<Row>> {
        if !self.ready {
            return None;
        }
        self.ready = false;
        begin(clock);
        if let Some(pulse) = &mut self.pulse {
            let mut scratch = Buffer {
                area: pulse.area,
                content: pulse.under.clone(),
            };
            let (seen, screen) = app.parts();
            super::status::draw(
                &mut Frame::new(&mut scratch),
                pulse.area,
                &seen,
                &mut screen.pulse,
            );
            if taken() & !PULSE != 0 || !fits(&pulse.drawn, &scratch.content, pulse.area) {
                return None;
            }
            for y in pulse.area.top()..pulse.area.bottom() {
                let from = usize::from(y - pulse.area.y) * usize::from(pulse.area.width);
                let new = &scratch.content[from..from + usize::from(pulse.area.width)];
                let row = &mut self.rows.iter_mut().find(|(at, _)| *at == y)?.1;
                let x = usize::from(pulse.area.x);
                row.get_mut(x..x + new.len())?.clone_from_slice(new);
            }
            pulse.drawn = scratch.content;
        }
        let shown = glyph(&app.config.timeline.spinner, clock.index());
        for at in &self.spots {
            let row = &mut self.rows.iter_mut().find(|(y, _)| *y == at.y)?.1;
            row.get_mut(usize::from(at.x))?.set_symbol(shown);
        }
        let mut out = Vec::with_capacity(self.rows.len());
        for (y, row) in &mut self.rows {
            let width = u16::try_from(row.len()).ok()?;
            let mut line = Buffer {
                area: Rect::new(0, *y, width, 1),
                content: std::mem::take(row),
            };
            super::wide::tidy(&mut line);
            row.clone_from(&line.content);
            crate::theme::paint(&mut line);
            crate::theme::degrade(&mut line);
            out.push((*y, line.content));
        }
        self.ready = true;
        Some(out)
    }
}

/// 主循环画整帧（`run.rs`）：照 `at` 这一刻画进缓冲（`ui::draw`），收拾宽字、铺底色（`tui.theme_background`，在换色深
/// 之前：16 色、NO_COLOR 照色深换掉，同 Miyu 终端）、换色深，顺手留下随时间变的那几格给快路径。交回这一帧的光标。
pub fn frame(buf: &mut Buffer, app: &mut App, at: Instant) -> crate::caret::Caret {
    app.screen.at = Some(at);
    app.screen.live.begin();
    super::draw(&mut Frame::new(buf), app);
    app.screen.live.finish(buf, &app.config.timeline.spinner);
    crate::theme::paint(buf);
    crate::theme::degrade(buf);
    app.screen.caret
}

/// 主循环的快路径（`run.rs`）：上一帧以后只有时间在走，照 `at` 这一刻改好随时间变的那几行交回（[`Live::advance`]）；
/// 拿不准的交回 `None`。
pub fn quick(app: &mut App, at: Instant) -> Option<Vec<Row>> {
    let spin_ms = app.config.timeline.spinner_ms;
    pace(&mut app.screen.started, &mut app.screen.spun, at, spin_ms);
    let clock = Clock {
        now: at,
        started: app.screen.started,
        spin_ms: app.config.timeline.spinner_ms,
        marks: true,
    };
    let mut live = std::mem::take(&mut app.screen.live);
    let rows = live.advance(app, clock);
    app.screen.live = live;
    rows
}

/// 运行状态行从 `old` 变成 `new`，快路径照得出整帧的样子：变了的格子原来不是什么都没有的空白（画完以后被后画的东西写上
/// 一模一样的空白，整帧画时那一格是后画的，这里看不出来），最右边一列两边都不是宽字（宽字收拾时会伸出这一块）。
fn fits(old: &[Grid], new: &[Grid], area: Rect) -> bool {
    let width = usize::from(area.width.max(1));
    old.iter().zip(new).enumerate().all(|(i, (a, b))| {
        let last = i % width == width - 1;
        (a == b || !plain(a)) && !(last && (a.symbol().width() > 1 || b.symbol().width() > 1))
    })
}

/// 什么都没有的空白：空格、默认的颜色、没有修饰。
fn plain(cell: &Grid) -> bool {
    cell.symbol() == " "
        && cell.fg == Color::Reset
        && cell.bg == Color::Reset
        && cell.modifier.is_empty()
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_reuse;
