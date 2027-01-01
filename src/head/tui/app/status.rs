//! `/status`：这个会话的编号、工作目录、预设、模型和用量，列在一个只看的列表里；`/help` 的那一个（见 `help.rs`）怎么滚动也在这里。属于 head 层。
//!
//! 数都是现成的（界面记着的用量、日志的索引、核心里的几样），开着的时候每画一帧重写一遍，关了什么都不留。

use crate::base::split::lean;
use super::{App, Core, Key, Kind, Menu, SessionId, View, fmt, help, keys, menu, meter, opt, text, tx, words};
use crate::base::fmt::Arg::S;
use crate::base::opt::{nth, split};
use crate::base::split::boot;
use crate::core::log;

/// 一共几行。
const ROWS: usize = 9;

/// 最后一行里再加一段，空的不加。行用换行隔开，一行里的几段先用制表符隔开，写出来的时候才换成 ` · `。
#[cold]
#[inline(never)]
fn add(rows: &mut String, part: &str) {
    if !part.is_empty() {
        let mut buf = String::new();
        let sep = if matches!(rows.as_bytes().last(), None | Some(b'\n')) { "" } else { "\t" };
        fmt::put(rows, &[sep, text::one_line(part, &mut buf)]);
    }
}

/// 同 [`add`]，加的是 `form` 里的 `%` 换成缩写的 `n`。
#[cold]
#[inline(never)]
fn count(rows: &mut String, form: tx::T, n: u64) {
    let (mut num, mut part) = (String::new(), String::new());
    meter::short(n, &mut num);
    form.put(&[S(&num)], &mut part);
    add(rows, &part);
}

/// 路径 `dir`，家目录写成 `~`。首页写会话的工作目录也用它。
#[boot]
#[inline(never)]
pub(super) fn tilde(dir: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let rest = dir.strip_prefix(home.trim_end_matches('/')).filter(|r| home.len() > 1 && (r.is_empty() || r.starts_with('/')));
    let mut out = String::new();
    fmt::put(&mut out, &[if rest.is_some() { "~" } else { "" }, rest.unwrap_or(dir)]);
    out
}

/// 打开着的时候不变的两行（侧边栏也用它）：工作目录、预设。预设改过没有要和 `config.toml` 比，所以不每一帧都看。
#[lean]
pub(super) fn fixed(core: &Core, sid: SessionId) -> String {
    let mut out = String::new();
    add(&mut out, &tilde(&core.cwd(sid).to_string_lossy()));
    out.push('\n');
    core.presets(sid, &mut #[cold] |p| {
        if p.now {
            add(&mut out, words::preset(p.name));
            if p.edited || p.gone {
                add(&mut out, tx::PRESET_IS.at(3 + p.gone as usize).get());
            }
        }
    });
    out
}

/// 每一行写什么（侧边栏也从这里取），先后见 [`tx::ST_NAMES`]；空着的那一行没有。`fixed` 见 [`fixed`]，上下文的那一根条至多占 `room` 列的三分之一。连同它画成了什么样一起交回。
#[cold]
#[inline(never)]
pub(super) fn facts(core: &Core, view: &View, fixed: &str, room: usize) -> (String, meter::Cells) {
    let (sid, u) = (view.sid, view.used(core));
    let (window, line, told) = (core.window(sid), core.fold_line(sid), !core.log(sid).entries().is_empty());
    let mut rows = String::new();
    // 还没有说过话的、不留在硬盘上的，不能用编号重新打开。
    if told && !core.ephemeral() {
        add(&mut rows, core.id(sid));
    }
    fmt::put(&mut rows, &["\n", fixed, "\n"]);

    let mut said = String::new();
    let [model, via, effort] = words::used(core, sid);
    add(&mut rows, model);
    add(&mut rows, via);
    if !effort.is_empty() {
        tx::ST_EFFORT.put(&[S(effort)], &mut said);
        add(&mut rows, &said);
    }
    if window > 0 {
        count(&mut rows, tx::ST_WINDOW, window);
    }
    let mean = view.mean();
    if mean > 0 {
        said.clear();
        tx::ST_SPEED.num(mean, &mut said);
        said.push_str(tx::TOK_S);
        add(&mut rows, &said);
    }
    rows.push('\n');

    let mut bar = [0; 3];
    if u.used > 0 {
        if window > 0 {
            bar = meter::bar(u.used, window, line, room as u64 / 3, &mut rows);
            rows.push_str("  ");
        }
        meter::short(u.used, &mut rows);
        if window > 0 {
            let (mut all, mut part) = (String::new(), String::new());
            meter::short(window, &mut all);
            meter::percent(u.used, window, &mut part);
            part.push('%');
            tx::ST_OF.put(&[S(&all), S(&part)], &mut rows);
        }
    }
    rows.push('\n');
    if told {
        let n = core.log(sid).entries()[core.log(sid).own()..].iter().filter(#[cold] |e| e.kind == log::COMPACT).count();
        if n > 0 || line < u64::MAX {
            said.clear();
            tx::ST_FOLDS.num(n as u64, &mut said);
            add(&mut rows, &said);
        }
        if line < u64::MAX {
            count(&mut rows, tx::ST_LINE, line);
        }
    }
    rows.push('\n');
    if u.input + u.output > 0 {
        for (form, n) in [(tx::ST_ALL, u.input + u.output), (tx::ST_IN, u.input), (tx::ST_OUT, u.output)] {
            count(&mut rows, form, n);
        }
        rows.push('\n');
        meter::percent(u.cache, u.input, &mut rows);
        rows.push('%');
        if u.breaks > 0 {
            count(&mut rows, tx::ST_BREAKS, u.breaks as u64);
        }
        rows.push('\n');
        view.cost.put("", &mut rows);
    }
    (rows, bar)
}

/// 名字那一列有多宽，连同后面空着的。
#[cold]
fn column() -> usize {
    (0..ROWS).map(#[cold] |i| text::width(tx::ST_NAMES.at(i).get())).max().unwrap_or(0) + menu::GAP
}

/// 折成 `room` 列以内，从上到下一行一行交给 `f`：名字（折下来的、空着的那一行没有）、内容里的头一段（要看的数）、别的几段（次要的）、折下来的和上一行
/// 怎么接（`+` 和折的地方原来有的字，不是折下来的是空的）。放不下的在两段之间换行，一段自己就放不下的才从中间断开。交回的见 [`facts`]。
#[lean]
fn each(core: &Core, view: &View, fixed: &str, room: usize, f: &mut dyn FnMut(&str, &str, &str, &str)) -> meter::Cells {
    let ((rows, bar), mut cuts) = (facts(core, view, fixed, room), Vec::new());
    let mut left = &rows[..];
    for i in 0..ROWS {
        // 分成两段：是哪个会话，用了多少。
        if i == 3 {
            f("", "", "", "");
        }
        let (mut row, more) = split(left, '\n').unwrap_or((left, ""));
        left = more;
        let (mut name, mut line) = (tx::ST_NAMES.at(i).get(), String::new());
        let mut main = nth(row, '\t', 0).len();
        while !row.is_empty() || !line.is_empty() {
            let (part, rest) = split(row, '\t').unwrap_or((row, ""));
            let sep = if line.is_empty() { "" } else { words::sep() };
            if !row.is_empty() && (line.is_empty() || text::width(&line) + text::width(sep) + text::width(part) <= room) {
                fmt::put(&mut line, &[sep, part]);
                row = rest;
                continue;
            }
            text::wrap(&line, room, &mut cuts);
            for &(from, to) in &cuts {
                // 断开的地方是空格的，它留在行末，会多占一列；那一根条后面空着两格。
                let mid = main.clamp(from as usize, to as usize);
                let seam = if from == 0 { words::sep() } else if line[..from as usize].ends_with(' ') { " " } else { "" };
                let seam = if name.is_empty() { ["+", seam].concat() } else { String::new() };
                f(core::mem::take(&mut name), line[from as usize..mid].trim_ascii(), line[mid..to as usize].trim_ascii_end(), &seam);
            }
            line.clear();
            main = 0;
        }
    }
    bar
}

impl App {
    /// 打开只看的一种列表：[`Kind::Status`]、[`Kind::Help`]。
    #[lean]
    pub(super) fn open_sheet(&mut self, kind: Kind) {
        let mut m = Menu::new(kind, String::new(), tx::NO_MATCH);
        m.hint = if kind == Kind::Help { tx::HELP_HINT } else { tx::STATUS_HINT };
        // 后台面板盖着列表，选中着的按钮抢列表的键。
        (self.menu, self.panel, self.focus) = (Some(m), None, super::Focus::Input);
    }

    /// 照现在的数重写一遍。`room` 同 [`Menu::height`]。
    #[lean]
    pub(super) fn restate(&mut self, room: u16) {
        let App { core, view, geo, menu: Some(m), lp, .. } = self else { return };
        let id = core.id(view.sid);
        // 按着、还有选中的字的时候停在原地，数变了也不重写；帮助只跟着宽度变。
        if m.laid == geo.text_w && (m.kind == Kind::Help || m.held.is_some() && m.key() == id) {
            return m.roll(0, room);
        }
        (m.laid, m.held) = (geo.text_w, None);
        if m.kind == Kind::Help {
            let (mut all, sel) = (String::new(), m.sel);
            help::each(core.ephemeral(), geo.text_w as usize, &mut #[cold] |name, note, seam| fmt::put(&mut all, &["\t", name, "\t\t", note, "\t\t\t", seam, "\n"]));
            m.fill(all, "");
            (m.about, m.sel) = (tx::HELP.get().into(), sel);
            return m.roll(0, room);
        }
        // 刚打开，或者底下换了会话。读配置会走到起来时的代码，同 [`App::command`]。
        if m.key() != id {
            m.typed = fixed(core, view.sid);
            lp.timer(0, super::T_IDLE);
        }
        let title = core.title(view.sid);
        m.about = if title.is_empty() { tx::NEW_TITLE.get().into() } else { text::one_line(title, &mut String::new()).into() };
        // 很窄的窗口里名字让出五分之二，同 [`Menu::draw`]。
        let wide = geo.text_w as usize;
        let (wide, mut all) = (wide.saturating_sub(column()).max(wide * 2 / 5), String::new());
        m.bar = each(core, view, &m.typed, wide, &mut #[cold] |name, head, rest, seam| fmt::put(&mut all, &[id, "\t", name, "\t\t", head, "\t", rest, "\t\t", seam, "\n"]));
        // 都露出来，停在原来的地方。
        let (fixed, sel) = (core::mem::take(&mut m.typed), m.sel);
        m.fill(all, "");
        (m.typed, m.sel) = (fixed, sel);
        m.roll(0, room);
    }

    /// 只看，没有可选的：↑ ↓ 是滚动。`c` 复制整个框，头一行是标题；窗口窄得换了行的，复制的不换行。
    #[lean]
    pub(super) fn status_key(&mut self, key: Key, mods: u8) -> bool {
        let room = self.input_y;
        // 和打开它的那一下同一批来的键，还没有画过，框里是空的。
        self.restate(room);
        let App { core, view, menu: Some(m), .. } = self else { return false };
        let page = m.inside(m.height(room)) as isize;
        let by = match (keys::act(key, mods, m.group()), key) {
            (Some(opt::LIST_UP), _) | (None, Key::Up) => -1,
            (Some(opt::LIST_DOWN), _) | (None, Key::Down) => 1,
            (None, Key::PgUp) => -page,
            (None, Key::PgDn) => page,
            (None, Key::Enter | Key::Tab) => 0,
            (None, Key::Char('c')) if mods == 0 && m.kind == Kind::Status => {
                let mut out = m.about.clone();
                each(core, view, &m.typed, usize::MAX, &mut #[cold] |name, head, rest, _| {
                    fmt::put(&mut out, &["\n", name]);
                    for _ in text::width(name)..if name.is_empty() { 0 } else { column() } {
                        out.push(' ');
                    }
                    fmt::put(&mut out, &[head, rest]);
                });
                self.copy(Some(out));
                return true;
            }
            _ => return false,
        };
        m.roll(by, room);
        true
    }
}
