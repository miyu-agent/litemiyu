//! 后台面板：贴在输入框上沿的一个框，这个会话的后台命令一条一行，展开的一条下面写它的命令和输出的最后几行。属于 head 层。
//!
//! 有哪几条、怎么样了都向核心问，这里只留画着的那几行字；面板关着就什么都不留。样子和用字照旧版的 `ui/jobs_panel.rs`。

use crate::base::split::lean;
use super::geo::Geo;
use super::style::{BOLD, Bg, Line, Role, Sty};
use super::timeline::Ends;
use super::{geo, keys, menu, meter, opt, text, theme, timeline, tx, words};
use crate::base::keys::name;
use crate::base::{fmt, json};
use crate::core::{Core, JobAt, SessionId};

/// 一条后台命令是怎么没的：它的回报里多记的几格。退出码、信号、用时没有的是 [`NONE`]。
pub struct Ended {
    /// 是子代理的报告：`reason` 是它为什么报告。
    pub agent: bool,
    pub title: String,
    pub reason: String,
    pub exit: u64,
    pub signal: u64,
    pub ms: u64,
}

pub const NONE: u64 = u64::MAX;

impl Ended {
    /// `raw` 是那条回报的原文，一个 JSON 对象。
    #[lean]
    pub fn of(raw: &str) -> Ended {
        let text = |key| {
            let mut s = String::new();
            json::get(raw, &[key]).map(|v| v.unescape_into(&mut s));
            s
        };
        let num = |key| json::get(raw, &[key]).and_then(|v| v.as_u64()).unwrap_or(NONE);
        let agent = json::get(raw, &["agent"]).is_some();
        Ended { agent, title: text("title"), reason: text(if agent { "report" } else { "reason" }), exit: num("exit"), signal: num("signal"), ms: num("ms") }
    }

    /// 怎么样了，数字的先后见 [`tx::JOB_ENDED`]、[`tx::AGENT_ENDED`]。
    #[cold]
    pub fn how(&self) -> usize {
        if self.agent {
            // 出错了却没有用时的，是上次退出时没有做完的，见 `kids::lost`。
            let how = crate::base::opt::index("done\naborted\nstopped\nwaiting\nscheduled\n", b'\n', &self.reason);
            how.filter(|&how| how != 1 || self.ms != NONE).unwrap_or(2)
        } else if self.reason == "exited" {
            (self.exit != 0) as usize
        } else {
            2
        }
    }

    /// 失败了的后面写的：` · 退出码 1`、` · 信号 9`。
    #[cold]
    pub fn code(&self, out: &mut String) {
        out.push_str(words::sep());
        self.told(out);
    }

    /// `退出码 1`、`信号 9`。
    #[cold]
    pub fn told(&self, out: &mut String) {
        let (what, n) = if self.signal != NONE { (tx::JOB_SIGNAL, self.signal) } else { (tx::JOB_EXIT, self.exit) };
        what.num(n, out);
    }

    /// 面板里怎么写：`（完成 8s）`、`（失败 · 退出码 1）`、`（已停止 · 运行超时）`。
    #[lean]
    pub fn state(&self) -> (String, Role) {
        if self.reason == "exited" && self.exit == 0 {
            return timed(tx::DONE, self.ms);
        }
        let mut said = String::new();
        let tone = if self.reason == "exited" {
            said.push_str(tx::STATE_FAILED.get());
            self.code(&mut said);
            Role::Error
        } else {
            said.push_str(tx::STATE_STOPPED.get());
            super::timeline::because(&self.reason, &mut said);
            if matches!(&*self.reason, "timed_out" | "too_large") { Role::Warn } else { Role::Faint }
        };
        (state(&said), tone)
    }
}

/// 结束了的（[`Ended::how`]）前面的记号和它的颜色：时间线里的步骤和回报、后台面板都是它。
#[cold]
pub fn mark(how: usize) -> (char, Role) {
    match how {
        0 => (opt::ICON_JOB.char(), Role::Good),
        1 => (opt::ICON_ERROR.char(), Role::Error),
        _ => (opt::ICON_JOB.char(), Role::Dim),
    }
}

/// `（运行中 2s）`。
#[lean]
pub fn timed(what: tx::T, ms: u64) -> (String, Role) {
    let mut said = String::from(what.get());
    said.push(' ');
    meter::clock(ms / 1000, &mut said);
    (state(&said), Role::Faint)
}

/// 括号里的状态。
#[lean]
pub fn state(what: &str) -> String {
    let mut said = String::new();
    tx::STATE.put(&[fmt::Arg::S(what)], &mut said);
    said
}

const NO_MARK: (char, Role) = (' ', Role::Text);

/// 面板里的一条。
struct Row {
    /// 哪一条命令；编号是 0 的是「展开 N 个已结束的命令」「收起已结束的命令」，只有一条，总在最后。
    at: JobAt,
    /// 命令的第一行、结束了的是怎么结束的、它的记号：头一次画到它的时候才读。
    head: String,
    state: Option<(String, Role)>,
    mark: (char, Role),
}

#[derive(Default)]
pub struct Panel {
    /// 是哪个会话的：编号各会话各数各的，画的、停的都照它认。
    sid: SessionId,
    rows: Vec<Row>,
    /// 选中的是第几条。
    sel: usize,
    /// 结束了的全列出来。
    all: bool,
    /// `rows` 是照什么排的：日志重建过几次、有几行，几条在跑。
    seen: (u32, usize, usize),
    /// 展开着第几条命令，0 是没有；它又有了新输出。
    pub open: u32,
    pub fresh: bool,
    /// 它排第几，下面的几行：空行、状态（画的时候才写）、命令、空行、输出、空行，矮窗口里不留空行（见 [`Panel::air`]）。前 `cmd` 行照
    /// `size`（宽、框里有几行）排好了，来了新输出只重排它们后面的。中间的一格：0 另起一行，1 是上一行折下来的，2 折的地方还有一个空格。
    at: usize,
    body: Vec<(Role, u8, String)>,
    cmd: usize,
    size: (usize, usize),
    /// 这一帧露出来的从第几行起、有几行；框里上下各空几行（放得下才空）。
    first: usize,
    n: usize,
    pad: usize,
    /// 选中的是鼠标停着的那一条：画面不为它滚，不然鼠标底下又换成了另一条。
    still: bool,
    /// 按着拖选中的字。有它的时候，按下了还没有拖的也算，这里的内容都停在原地。
    pub held: Ends,
    /// 停着的时候有要重排的了。
    late: bool,
}

impl Panel {
    pub fn of(sid: SessionId) -> Panel {
        Panel { sid, ..Panel::default() }
    }

    /// 照现在的重排：在跑的在前；结束了的多于一条时只露最后结束的（和展开着的），别的收成一行。选中的跟着那一条命令走，
    /// 不然它前面的一结束，`x` 停的就是另一条了；它自己收起来了就落在收起的那一行，连那一行也没有的谁也不选。
    fn sync(&mut self, core: &Core) {
        let sid = self.sid;
        let seen = (core.log(sid).rev(), core.log(sid).len(), core.standing(sid).0);
        let news = core::mem::replace(&mut self.seen, seen) != seen;
        if self.held.is_some() {
            // 一条都不挪，不然指着的、选中的就成了别的字；结束了的在原地换记号和状态。
            if news {
                self.late = true;
                for j in core.jobs(sid) {
                    self.rows.iter_mut().filter(|r| r.at.n == j.n).for_each(|r| r.at = j);
                }
            }
            return;
        }
        if !core::mem::take(&mut self.late) && !news {
            return;
        }
        let picked = self.rows.get(self.sel).map(|r| r.at.n);
        let (mut old, jobs) = (core::mem::take(&mut self.rows), core.jobs(sid));
        let last = jobs.iter().map(|j| j.report).max();
        for i in 0..2 * jobs.len() {
            let (at, on) = (jobs[i % jobs.len()], i < jobs.len());
            if at.since.is_some() == on && (on || self.all || Some(at.report) == last || at.n == self.open) {
                // 读过的留着用。
                let mut row = Row { at, head: String::new(), state: None, mark: NO_MARK };
                if let Some(o) = old.iter_mut().find(|o| o.at.n == at.n) {
                    core::mem::swap(&mut row.head, &mut o.head);
                    core::mem::swap(&mut row.state, &mut o.state);
                    row.mark = o.mark;
                }
                self.rows.push(row);
            }
        }
        let hid = jobs.len() - self.rows.len();
        if hid > 0 || self.all && jobs.len() > seen.2 + 1 {
            let mut head = String::new();
            (if self.all { tx::LESS_ENDED } else { tx::MORE_ENDED }).num(hid as u64, &mut head);
            self.rows.push(Row { at: JobAt { n: 0, line: 0, since: None, report: 0 }, head, state: None, mark: NO_MARK });
        }
        let find = |n| self.rows.iter().position(|r| r.at.n == n);
        self.sel = if old.is_empty() { 0 } else { picked.and_then(find).or_else(|| find(0)).unwrap_or(self.rows.len()) };
    }

    /// 日志第 `line` 行启动的那一条展开的几行该读的读好。连它自己一起放得进 `size.1` 行：命令太长的截掉、写省略了几行，给输出至多
    /// 留一半；输出露最后几行，至少一行。
    fn unfold(&mut self, core: &Core, line: u32, size: (usize, usize)) {
        let ((width, room), rows, sid) = (size, opt::JOB_ROWS.get() as usize, self.sid);
        if self.size != size {
            (self.size, self.fresh) = (size, true);
            self.body.clear();
            self.blank();
            self.push(Role::Dim, "");
            let most = room.saturating_sub(2 + 3 * self.air() + rows.min(room / 2)).max(1);
            let (all, mut buf, mut cuts, mut n) = (core.job_command(sid, line), String::new(), Vec::new(), 0);
            for l in timeline::washed(all.trim(), false, &mut buf).split('\n') {
                text::wrap(l, width, &mut cuts);
                for &(from, to) in &cuts {
                    n += 1;
                    if n <= most {
                        self.push(Role::Text, l[from as usize..to as usize].trim_end());
                        if let Some(row) = self.body.last_mut().filter(#[cold] |_| from > 0) {
                            row.1 = 1 + l[..from as usize].ends_with(' ') as u8;
                        }
                    }
                }
            }
            if n > most {
                self.body.pop();
                self.push(Role::Dim, &timeline::omitted((n - most + 1) as u32, false, theme::DIM).text);
            }
            self.blank();
            self.cmd = self.body.len();
        }
        if core::mem::take(&mut self.fresh) {
            self.body.truncate(self.cmd);
            let mut raw = Vec::new();
            let read = timeline::job_tail(core, sid, line, &mut raw);
            let out = read.as_deref().unwrap_or("");
            for l in timeline::cut(out, rows.min(room.saturating_sub(self.cmd + 1 + self.air())).max(1) as u32, width).lines() {
                self.push(Role::Text, l);
            }
            if self.body.len() == self.cmd {
                // 读到了字节、交回来的是空的：有二进制的整截不交。
                self.push(Role::Dim, (if read.is_none() { tx::OUTPUT_GONE } else if out.is_empty() && !raw.is_empty() { tx::OUTPUT_BINARY } else { tx::NO_OUTPUT }).get());
            }
            self.blank();
        }
    }

    /// 展开的几行之间空几行：一条命令一行、一行输出也放得下的才空。
    fn air(&self) -> usize {
        (self.size.1 > 8) as usize
    }

    fn blank(&mut self) {
        if self.air() > 0 {
            self.push(Role::Dim, "");
        }
    }

    #[lean]
    fn push(&mut self, role: Role, s: &str) {
        self.body.push((role, 0, s.into()));
    }

    /// 连边框占几行；`room` 是输入框上面剩下的行数。这一帧要画的字都在这里读好。
    #[lean]
    pub fn height(&mut self, core: &Core, g: &Geo, room: u16) -> u16 {
        if room < 3 {
            return 0;
        }
        self.sync(core);
        let room = room as usize - 2;
        match self.rows.iter().position(|r| r.at.n == self.open && r.at.n > 0) {
            // 展开的几行也停着，不选了再读新的输出。
            _ if self.held.is_some() => {}
            Some(at) => {
                self.at = at;
                self.unfold(core, self.rows[at].at.line, (g.text_w as usize, room));
            }
            None => (self.body, self.size) = (Vec::new(), (0, 0)),
        }
        let (body, all) = (self.body.len(), self.rows.len() + self.body.len());
        (self.n, self.pad) = (all.min(room), (all + 2 <= room) as usize);
        // 选中的那一条连同它展开的整个露出来。
        let own = if self.sel == self.at { 1 + body } else { 1 }.min(self.n);
        let sel = self.sel + if self.sel > self.at { body } else { 0 };
        self.still &= (self.first..self.first + self.n).contains(&sel) && self.first + self.n <= all;
        if !self.still {
            self.first = menu::first(sel + own / 2, self.n, all);
        }
        for row in 0..self.n {
            self.read(core, (1 + self.pad + row) as u16);
        }
        (self.n + 2 * self.pad) as u16 + 2
    }

    /// 框的第 `row` 行要写的一条命令读好，读过的不再读。
    #[lean]
    fn read(&mut self, core: &Core, row: u16) {
        let (sid, Some((i, None))) = (self.sid, self.spot(row)) else { return };
        let r = &mut self.rows[i];
        if r.head.is_empty() {
            r.head = timeline::first_line(&core.job_command(sid, r.at.line), timeline::LINE_KEEP, " …");
            // 日志被外面改过、找不到命令了。
            if r.head.is_empty() {
                r.head.push('j');
                fmt::num(r.at.n as u64, &mut r.head);
            }
        }
        if r.at.n > 0 && r.at.since.is_none() && r.state.is_none() {
            let e = Ended::of(&core.job_report(sid, r.at.report));
            // 右边写着怎么结束的，只有失败的另外要一个记号。
            (r.state, r.mark) = (Some(e.state()), if e.how() == 1 { mark(1) } else { NO_MARK });
        }
    }

    /// 内容的头一行画在框的第几行、露着的头一行是第几行内容、露着几行。
    #[cold]
    pub fn window(&self) -> (u16, usize, usize) {
        (1 + self.pad as u16, self.first, self.n)
    }

    /// 从第 `first` 行内容露起，头一行要写的读好：复制滚出去了的几行。
    #[cold]
    pub fn peek(&mut self, core: &Core, first: usize) {
        self.first = first;
        self.read(core, 1 + self.pad as u16);
    }

    /// 按着拖出了框，滚 `by` 行，两头停下。选中的那一条滚出去了的，换成露着的里面离它最近的。
    #[lean]
    pub fn roll(&mut self, by: isize) {
        let most = (self.rows.len() + self.body.len()).saturating_sub(self.n);
        let first = self.first.saturating_add_signed(by).min(most);
        if first == self.first {
            return;
        }
        (self.first, self.still) = (first, true);
        let ends = [1, self.n].map(#[cold] |row| self.spot((self.pad + row) as u16));
        if let [Some((a, k)), Some((b, _))] = ends {
            // 顶上露着的是展开的几行的话，它那一条已经滚出去了。
            self.sel = self.sel.clamp((a + k.is_some() as usize).min(b), b);
        }
    }

    /// 第 `i` 行内容和上一行之间隔着什么：折下来的不换行。
    #[cold]
    pub fn seam(&self, i: usize) -> &'static str {
        match i.checked_sub(self.at + 1).and_then(#[cold] |k| self.body.get(k)) {
            Some((_, 1, _)) => "",
            Some((_, 2, _)) => " ",
            _ => "\n",
        }
    }

    /// 框的第 `row` 行（0 是上边框）是第几条；是它展开的那几行的话，是其中第几行。边框和上下的空行不算。
    #[cold]
    fn spot(&self, row: u16) -> Option<(usize, Option<usize>)> {
        let y = (row as usize).checked_sub(1 + self.pad).filter(|&y| y < self.n)? + self.first;
        Some(match y.checked_sub(self.at + 1) {
            Some(k) if k < self.body.len() => (self.at, Some(k)),
            Some(_) => (y - self.body.len(), None),
            None => (y, None),
        })
    }

    /// 框的第 `row` 行是一条在跑的，左边的盲文要转。
    #[cold]
    pub fn turns(&self, row: u16) -> bool {
        matches!(self.spot(row), Some((i, None)) if self.rows[i].at.since.is_some())
    }

    /// 框的第 `row` 行，整个框高 `height` 行；在跑的左边转到第 `frame` 格。
    pub fn draw(&self, g: &Geo, row: u16, height: u16, frame: usize, line: &mut Line) {
        let mut said = String::new();
        if row == 0 {
            said.push_str(words::sep());
            tx::PANEL_COUNT.num(self.seen.2 as u64, &mut said);
            return menu::edge(g, true, [tx::PANEL.get(), &said, "", ""], false, line);
        }
        if row == height - 1 {
            let (step, mut stop) = (keys::steps(opt::JOB_DOWN, opt::JOB_UP), String::new());
            name(opt::JOB_STOP.get(), &mut stop);
            tx::PANEL_HINT.put(&[fmt::Arg::S(&step), fmt::Arg::S(&stop)], &mut said);
            return menu::hints(g, &said, line);
        }
        let Some((i, k)) = self.spot(row) else {
            menu::open(g, ' ', theme::TEXT, line);
            return menu::close(g, theme::TEXT, line);
        };
        let (r, picked) = (&self.rows[i], k.is_none() && i == self.sel);
        let sty = |role| if k.is_some() { Sty { bg: Bg::Shade, ..Sty::of(role) } } else { menu::tint(picked, Sty::of(role)) };
        let (state, tone) = match r.at.since {
            Some(t0) => timed(tx::RUNNING, fmt::mono_ms() - t0),
            None => r.state.clone().unwrap_or((String::new(), Role::Faint)),
        };
        // 左边的字和它的颜色、贴着右边的状态。
        let (left, role, right) = match k {
            Some(k) if k == self.air() => (&state, if tone == Role::Error { tone } else { Role::Dim }, ""),
            Some(k) => (&self.body[k].2, self.body[k].0, ""),
            None => (&r.head, if r.at.since.is_some() { Role::Text } else { Role::Dim }, &*state),
        };
        // 有记号的写记号，选中的看底色（照旧版的会话列表，不另占一列）。
        let (icon, hue) = match r.at.since {
            _ if k.is_some() => NO_MARK,
            Some(_) => (words::nth_char(opt::ICON_SPINNER.text(tx::SPINNER), frame), Role::Dim),
            None if r.mark == NO_MARK && picked => (opt::ICON_PROMPT.char(), Role::Text),
            None => r.mark,
        };
        menu::open(g, icon, sty(hue), line);
        // 状态和命令之间空一列；窄得放不下的只写命令。
        let width = g.text_w as usize;
        let used = Some(text::width(right)).filter(|&w| w > 0 && w + 1 < width).unwrap_or(0);
        text::truncate(left, width - used - (used > 0) as usize, &mut said);
        line.push(&said, sty(role).with(if picked { BOLD } else { 0 }));
        if used > 0 {
            geo::pad(line, width - used - text::width(&said), sty(Role::Text));
            line.push(right, sty(tone));
        }
        menu::close(g, sty(Role::Text), line);
    }

    pub fn step(&mut self, down: bool) {
        self.still = false;
        self.sel = if down { (self.sel + 1).min(self.rows.len().saturating_sub(1)) } else { self.sel.saturating_sub(1) };
    }

    /// 选中的命令展开（一次只展开一条）、收起；最后那一行是把结束了的都列出来、再收起。
    #[cold]
    pub fn enter(&mut self) {
        let Some(r) = self.rows.get(self.sel) else { return };
        if r.at.n == 0 {
            self.all = !self.all;
        } else {
            self.open = if self.open == r.at.n { 0 } else { r.at.n };
        }
        (self.size, self.seen, self.still, self.held) = ((0, 0), (0, 0, 0), false, None);
    }

    /// 鼠标挪到了框的第 `row` 行：选中那一条。换了的交回真。
    #[cold]
    pub fn point(&mut self, row: u16) -> bool {
        let Some((i, _)) = self.spot(row).filter(|s| s.0 != self.sel) else { return false };
        (self.sel, self.still) = (i, true);
        true
    }

    /// 点在框的第 `row` 行：选中那一条，展开或者收起。
    pub fn click(&mut self, row: u16) {
        if let Some((i, _)) = self.spot(row) {
            self.sel = i;
            self.enter();
        }
    }

    /// 选中的命令还在跑的话，它是哪个会话的第几条。
    pub fn running(&self) -> Option<(SessionId, u32)> {
        self.rows.get(self.sel).filter(|r| r.at.since.is_some()).map(|r| (self.sid, r.at.n))
    }
}

#[cfg(test)]
#[path = "jobs_tests.rs"]
mod tests;
