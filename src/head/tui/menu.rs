//! 贴在输入框上沿往上长的列表：斜杠命令、会话、模型、预设、输入历史、说过的话、思考强度。属于 head 层。

use crate::base::split::lean;
use super::geo::{self, Geo};
use super::peek::Peek;
use super::style::{BOLD, Bg, Line, Role, Sty};
use super::timeline::Ends;
use super::toast::Toast;
use super::{keys, meter, opt, text, theme, tx, words};
use crate::base::fmt;
use crate::base::opt::{nth, split};
use crate::core::{Core, Live, SessionId};

mod roll;
use roll::Roll;
pub use roll::{found, uid, wanted};

/// 是哪一种列表。头一种下边框里不写按键。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd)]
pub enum Kind {
    Commands,
    Sessions,
    Models,
    Presets,
    /// 这两种新的在下面，贴着输入框；有预览和搜索那一行，每一条照 [`super::peek::item`] 写。
    History,
    Jump,
    Efforts,
    /// 会话的状态（`/status`）、命令和按键（`/help`）：只看，不选，`sel` 是从第几行露起。
    Status,
    Help,
    /// 换预设以前问的那一句，写在框里、几个选项的上面。
    Ask,
}

/// 前几种列表的标题和条数。
const HEADS: [tx::Few; 6] = [tx::COMMANDS_HEAD, tx::SESSIONS_HEAD, tx::MODELS_HEAD, tx::PRESETS_HEAD, tx::HISTORY_HEAD, tx::JUMP_HEAD];

/// 一行里的几格，用制表符隔开：键（命令的名字、会话的编号、`供应商/模型`、输入历史里的第几条、说的话在日志的第几行、思考强度的一档）、名字、别名、说明，最后一格是 [`NOW`]、
/// [`OFF`] 或者空的（会话的别名是怎么样了的两个字，见 [`HERE`]，再接工作目录），命令的是名字后面的别名、能写的内容，`/status` 的是说明里次要的那几段。名字空着的在键里：`/` 前面是供应商（[`WHOSE`]），写在说明的前面，后面是名字。几百个模型时，不重写一遍少近一半的字。
const KEY: usize = 0;
const LABEL: usize = 1;
const ALIAS: usize = 2;
const NOTE: usize = 3;
const MARK: usize = 4;
const WHOSE: usize = 5;
/// 只看的列表里，上一行折下来的：`+` 和折的地方原来有的字。
const SEAM: usize = 6;
/// 正在用的那一条，行首写 `icon.current`。
pub const NOW: &str = "*";
/// 选不了的，整行是暗的。
pub const OFF: &str = "-";
/// 会话怎么样了，两个字，换的时候别的几行不用挪。头一个：当前的那一个空闲、有事在运行；别的从 `0` 起是 [`tx::LIVE`] 里的第几个，先后同
/// [`Live`]，最后两个是还没有看过的：运行完了、出错停下了。后一个是 [`WAKES`] 的，挂着定时；是 [`THERE`] 的，见 [`both`]。
pub const HERE: u8 = b'h';
pub const HERE_BUSY: u8 = b'H';
pub const CLOSED: u8 = b'0';
pub const IDLE: u8 = CLOSED + Live::Idle as u8;
pub const BUSY: u8 = CLOSED + Live::Busy as u8;
pub const BUSY_ELSEWHERE: u8 = CLOSED + Live::BusyElsewhere as u8;
const HALTED: u8 = CLOSED + Live::Halted as u8;
pub const UNSEEN: u8 = HALTED + 1;
pub const FAILED: u8 = UNSEEN + 1;
pub const WAKES: u8 = b'w';
pub const THERE: u8 = b'e';

/// 会话 `live` 这样的，前面写什么记号：转圈的盖过圆点，圆点盖过箭头；没有的是空格。侧边栏也用它。
#[cold]
pub fn icon_of(live: u8, frame: usize) -> (char, Role) {
    match live {
        HERE_BUSY | BUSY | BUSY_ELSEWHERE => (words::nth_char(opt::ICON_SPINNER.text(tx::SPINNER), frame), Role::Dim),
        FAILED => (opt::ICON_ERROR.char(), Role::Error),
        UNSEEN => (opt::ICON_UNSEEN.char(), Role::Accent),
        HERE => (opt::ICON_HERE.char(), Role::Accent),
        HALTED => (opt::ICON_DONE.char(), Role::Dim),
        _ => (' ', Role::Text),
    }
}
/// 会话 `live` 这样、`unseen` 见 [`crate::core::Meta::unseen`] 的，在列表里写哪两个字（见 [`HERE`]）。做完了还没有看过的写成那样，
/// 它正开在别的窗口里的，后一个是 [`THERE`]。
#[inline(always)]
pub fn both(live: Live, unseen: u8) -> [u8; 2] {
    match (live, unseen) {
        (Live::Closed | Live::Halted | Live::Elsewhere, 1..) => [HALTED + unseen, if live == Live::Elsewhere { THERE } else { b' ' }],
        _ => [CLOSED + live as u8, b' '],
    }
}

/// 窗口再窄，会话的名字也留这么多列。
const LEAST: u16 = 8;
/// 会话的编号，搜的词至少有这么多个字才拿来比：几个十六进制的字，几乎总能对上哪个编号。
const ID_LEAST: usize = 4;
/// 名字后面的短编号占几列：两个空格、`#`、8 个字。
const ID_WIDE: u16 = 11;
/// `/status` 的名字和后面的字隔几列。
pub const GAP: usize = 2;
/// 照人打的字现添的那一行，总在最后（见 [`Menu::own`]）。
const TYPED: &str = "=";

pub struct Menu {
    pub kind: Kind,
    /// 选了什么是办在哪个会话上的；不分会话的没有。
    pub of: Option<SessionId>,
    /// 一行一条。模型可以有几千个，合成一段字，不一格一个字符串。会话的只有读过的几个，见 [`Roll`]。
    all: String,
    /// 对得上 `typed` 的几条在 `all` 里从哪起，会话的是第几个；照显示的先后。
    rows: Vec<u32>,
    /// 全部会话，[`Kind::Sessions`] 才有。
    pub roll: Option<Box<Roll>>,
    pub sel: usize,
    /// 搜索的字；问的是哪一张预设。
    pub typed: String,
    /// 标题后面的字；[`Kind::Ask`] 问的那一句；[`Kind::Presets`] 刚删掉的那一张，不显示，人再按一个键就清掉。
    pub about: String,
    /// 打的字也可以当模型的名字，用在哪一家：见 `Core::typable`。空的是不可以。
    pub own: String,
    /// 打的字是搜索的字。两种操作方式只差能搜索的列表打开时是不是这样。
    pub typing: bool,
    /// 按了粘贴，读到的字当成搜索的字。
    pub pasting: bool,
    /// 问的是不是也设为默认。
    pub usual: bool,
    /// 勾了几个，筛掉了的也算。
    ticked: u32,
    /// 删除问到哪一步了：0 没有问，1 问了，2 确认了、在等安静下来，3 按着没有松手。预设的只有前两步，问的话在提示里。
    pub ask: u8,
    /// 转圈的符号转到第几个。
    pub frame: usize,
    /// 列着的会话里，名字、右边写的（工作目录不算）最长的各占几列。照全部的算，滚动的时候几列不挪；会话只照读过的，只变宽。
    wide: (u16, u16),
    /// [`Kind::Ask`] 问的那一句折成几行。
    pub fold: u8,
    /// `/status` 里上下文的那一根条。
    pub bar: meter::Cells,
    /// 只看的列表是照多宽折的行；还没有写过的是 0。
    pub laid: u16,
    /// 一条都没有时写的。
    pub none: tx::T,
    /// 下边框写的键。
    pub hint: tx::T,
    /// 只看的列表里按着拖选中的字。
    pub held: Ends,
    /// 鼠标在列表上的时候，从第几条露起、至多露几条：停在哪一条上都不挪。
    pin: Option<(u32, u32)>,
    /// 预览，有的列表才有（见 [`Kind::peeks`]）。
    pub peek: Option<Box<Peek>>,
}

/// 要读写硬盘的命令：会话不留在硬盘上的时候没有它们。
#[lean]
pub fn saved(name: &str) -> bool {
    matches!(name, "sessions" | "delete" | "config" | "export")
}

/// 命令 `name` 后面能写什么；开头空一格，没有的是空的。
#[lean]
pub fn takes(name: &str) -> &'static str {
    let at = match name {
        "new" | "preset" => 0,
        "model" => 1,
        "effort" => 2,
        "loop" => 3,
        "rename" => 4,
        "context" => 5,
        _ => return "",
    };
    tx::TAKES.at(at).get()
}

/// `l` 这一行的一格。
#[lean]
fn of(l: &str, k: usize) -> &str {
    let cell = nth(l, '\t', k);
    if !matches!(k, LABEL | WHOSE) || !nth(l, '\t', LABEL).is_empty() {
        return cell;
    }
    let (id, name) = split(nth(l, '\t', KEY), '/').unwrap_or_default();
    if k == LABEL { name } else { id }
}

/// 搜索时算数的字；标点、空格只用来隔开。
fn counts(c: char) -> bool {
    !c.is_ascii() || c.is_ascii_alphanumeric()
}

/// 搜的几个词，标点去掉。
#[lean]
fn bare(typed: &str) -> String {
    typed.chars().filter(#[cold] |&c| c == ' ' || counts(c)).collect()
}

/// 一个词的字散着的加这么多，比别的都加起来还多。
const LOOSE: i32 = 1 << 20;

/// `word`（没有标点）和 `name` 差多远，越小越像；字没有照先后都在的是 `i32::MAX`。不分大小写。算法照旧版：一个字减 1，在词头的减 8，
/// 挨着前一个的减 12，隔着几个别的字加几（至多 8），起头每晚一格加 1（至多 10）；从每一个能起头的地方往后找，取最像的，它从第几个字节起写进 `from`。
#[lean]
fn distance(name: &str, word: &str, from: &mut usize) -> i32 {
    let same = #[cold] |w: Option<char>, c| w.is_some_and(|w| w.eq_ignore_ascii_case(&c));
    let mut best = i32::MAX;
    for (at, c) in name.char_indices() {
        let (mut want, mut far, mut loose) = (word.chars(), at.min(10) as i32, 0);
        let (mut next, mut head, mut near, mut gap) = (want.next(), !name[..at].ends_with(counts), false, 0);
        if !same(next, c) {
            continue;
        }
        for c in name[at..].chars() {
            let hit = same(next, c);
            if hit {
                far += gap.min(8) - 1 - if head { 8 } else { 0 } - if near { 12 } else { 0 };
                loose |= if gap > 0 { LOOSE } else { 0 };
                (next, gap) = (want.next(), 0);
                if next.is_none() {
                    if far + loose < best {
                        (best, *from) = (far + loose, at);
                    }
                    break;
                }
            } else {
                gap += counts(c) as i32;
            }
            (near, head) = (hit, !counts(c));
        }
        // 从这里起找不全的，从后面起也找不全。
        if next.is_some() {
            break;
        }
    }
    best
}

impl Kind {
    /// 能不能搜索。
    pub fn finds(self) -> bool {
        matches!(self, Kind::Sessions | Kind::Models) || self.rises()
    }

    /// 只看，没有可选的。
    pub fn shows(self) -> bool {
        matches!(self, Kind::Status | Kind::Help)
    }

    /// 新的在下面。
    fn rises(self) -> bool {
        matches!(self, Kind::History | Kind::Jump)
    }

    /// 上下移动到头停住，不绕回去（照旧版）。
    fn stops(self) -> bool {
        self.rises() || matches!(self, Kind::Sessions | Kind::Presets | Kind::Ask)
    }

    /// 露出选中那一条的全文，搜索写在框里最下面一行（照旧版，它也只有这两种）。别的列表搜索的字写在上边框。
    pub fn peeks(self) -> bool {
        self.rises()
    }

    /// 上下边框里面各空一行。一边打字一边弹的、有预览的不空，少占地方（照旧版）。
    fn airy(self) -> bool {
        self != Kind::Commands && !self.peeks()
    }
}

impl Menu {
    #[lean]
    pub fn new(kind: Kind, all: String, none: tx::T) -> Menu {
        let typing = kind == Kind::Commands || kind.finds() && !keys::vim();
        let hint = match kind {
            Kind::Sessions => tx::SESSIONS_HINT,
            Kind::History => tx::HISTORY_HINT,
            Kind::Jump => tx::JUMP_HINT,
            _ => tx::PICK_HINT,
        };
        let mut m = Menu { kind, of: None, all, rows: Vec::new(), roll: None, sel: 0, typed: String::new(), about: String::new(), own: String::new(), typing, pasting: false, usual: false, ticked: 0, ask: 0, frame: 0, wide: (0, 0), fold: 0, bar: [0; 3], none, hint, held: None, laid: 0, pin: None, peek: None };
        if kind.peeks() {
            m.peek = Some(Peek::over(&m.all));
        }
        #[cfg(test)]
        if kind == Kind::Sessions && !m.all.is_empty() {
            let all = core::mem::take(&mut m.all);
            m.of_lines(&all);
        }
        m.filter();
        m
    }

    /// 斜杠命令的列表。`ephemeral` 是会话不留在硬盘上。
    #[lean]
    pub fn commands(typed: &str, ephemeral: bool) -> Menu {
        let mut all = String::new();
        for (i, l) in tx::COMMANDS.lines().enumerate() {
            let (name, alias) = split(l, '\t').unwrap_or((l, ""));
            if !(ephemeral && saved(name)) {
                fmt::put(&mut all, &[name, "\t/", name, "\t", alias, "\t", tx::ABOUT.at(i).get(), "\t", takes(name)]);
                if !alias.is_empty() {
                    fmt::put(&mut all, &[" (", alias, ")"]);
                }
                all.push('\n');
            }
        }
        let mut m = Menu::new(Kind::Commands, all, tx::NO_MATCH);
        m.typed.push_str(typed);
        m.filter();
        m
    }

    /// 换成 `all` 的几条，选中键是 `key` 的那一条；它说的是一家（见 [`Menu::whole`]）、现在有了模型的，选中头一个。
    pub fn fill(&mut self, all: String, key: &str) {
        let mut clean = String::new();
        // 名字、强度也有配置里、日志里来的。
        text::tidy(&all, &mut clean);
        self.all = if clean.is_empty() { all } else { clean };
        let (was, pin) = (self.sel, self.pin);
        self.filter();
        let find = #[cold] |more: bool| (0..self.rows.len()).find(#[cold] |&i| self.cell(i, KEY).strip_prefix(key).is_some_and(#[cold] |rest| more || rest.is_empty()));
        self.sel = find(false).or_else(#[cold] || find(!key.is_empty())).unwrap_or(self.sel);
        self.repin(was, pin);
    }

    /// 全部的条，一行一条。
    #[cfg(test)]
    pub fn all(&self) -> &str {
        &self.all
    }

    /// 滚 `by` 行，两头停下。`room` 同 [`Menu::height`]。
    #[cold]
    pub fn roll(&mut self, by: isize, room: u16) {
        let most = self.rows.len().saturating_sub(self.inside(self.height(room)));
        self.sel = self.sel.saturating_add_signed(by).min(most);
    }

    /// 高 `height` 行的，内容的头一行画在第几行、露着的头一行是第几行内容、露着几行。只有只看的列表用它。
    #[cold]
    pub fn window(&self, height: u16) -> (u16, usize, usize) {
        (1 + self.fit(height).1, self.sel, self.inside(height).min(self.rows.len()))
    }

    /// 第 `i` 行内容和上一行之间隔着什么：折下来的不换行。
    #[cold]
    pub fn seam(&self, i: usize) -> &str {
        self.cell(i, SEAM).strip_prefix('+').unwrap_or("\n")
    }

    #[cold]
    fn bare(&self) -> String {
        bare(&self.typed)
    }

    /// `word` 和 `l` 这一条差多远，见 [`distance`]。
    #[lean]
    fn least(&self, l: &str, word: &str) -> i32 {
        let key = match nth(l, '\t', KEY) {
            _ if self.kind.rises() => "",
            // 只看短编号里有没有连着的这几个字。
            id if self.kind == Kind::Sessions => Some(short(id)).filter(#[cold] |id| word.len() >= ID_LEAST && fmt::find(id.as_bytes(), word.to_ascii_lowercase().as_bytes()).is_some()).unwrap_or(""),
            key => key,
        };
        let other = if self.kind == Kind::Commands { ALIAS } else { LABEL };
        // 有预览的，头一行后面的几行也找。
        let rest = if self.kind.peeks() { of(l, WHOSE) } else { "" };
        distance(key, word, &mut 0).min(distance(of(l, other), word, &mut 0)).min(distance(rest, word, &mut 0))
    }

    /// 写 `s`，至多 `room` 列，交回占几列。搜到的字用 `hit`，别的用 `sty`；第 `i` 条不是靠这几个散着的字列出来的，散着的不标。
    #[lean]
    fn found(&self, i: usize, s: &str, room: usize, [sty, hit]: [Sty; 2], line: &mut Line) -> usize {
        let mut shown = String::new();
        text::truncate(s, room, &mut shown);
        let hits = self.hits(i, &shown);
        let (mut at, mut used) = (0, 0);
        for (c, wide) in text::clusters(&shown) {
            let here = at..at + c.len();
            line.push(c, if hits.iter().any(#[cold] |k| here.contains(k)) { hit } else { sty });
            (at, used) = (here.end, used + wide);
        }
        used
    }

    /// `shown` 是第 `i` 条的字：里面搜到的几个字各从第几个字节起。
    #[lean]
    pub fn hits(&self, i: usize, shown: &str) -> Vec<usize> {
        let mut hits = Vec::new();
        for w in self.bare().split_ascii_whitespace() {
            let (mut from, mut want) = (0, w.chars().peekable());
            let far = distance(shown, w, &mut from);
            if far >= LOOSE / 2 && (far == i32::MAX || self.least(self.row(i), w) < LOOSE / 2) {
                continue;
            }
            for (k, c) in shown[from..].char_indices() {
                if want.next_if(#[cold] |w| w.eq_ignore_ascii_case(&c)).is_some() {
                    hits.push(from + k);
                }
            }
        }
        hits
    }

    /// 重新找对得上 `typed` 的，越像的越前，一样像的照原来的先后。用空格隔开的几个词各找各的，在键里或者在名字、别名里（会话、输入历史、说过的话的键是编号，不找）；标点不看，`opus5.5` 找得到
    /// `claude-opus-5-5`。有连着对上的，就不列字散着的：Enter 会改配置，宁可少列。
    #[lean]
    pub fn filter(&mut self) {
        self.pin = None;
        if self.turn() {
            self.score();
        }
    }

    /// 照 `typed` 筛留着的几条，选中头一条。
    #[lean]
    fn score(&mut self) {
        let own = self.offer();
        let bare = self.bare();
        let far = #[cold] |l: &str| bare.split_ascii_whitespace().try_fold(0, #[cold] |far, w| Some(self.least(l, w)).filter(#[cold] |d| *d < i32::MAX).map(#[cold] |d| far + d));
        let (mut found, mut next): (Vec<(i32, u32)>, u32) = (Vec::new(), 0);
        if let Some(r) = &self.roll {
            for i in 0..r.len() {
                let l = r.text(i, &self.all);
                found.extend(far(l).filter(#[cold] |_| !l.is_empty()).map(#[cold] |far| (far, i as u32)));
            }
        } else {
            for l in self.all[..own].lines() {
                found.extend(far(l).map(#[cold] |far| (far, next)));
                next += l.len() as u32 + 1;
            }
        }
        // 分数只有几百种：数出每一种排到第几条为止，从后往前各放各的地方，一样的照原来的先后。一条一条往前插的话，几万条要挪一秒多；标准库的
        // 排序要多带三四 kB。
        let best = found.iter().map(#[cold] |f| f.0).min().unwrap_or(0);
        let far = #[cold] |f: &(i32, u32)| (f.0 - best) as usize;
        found.retain(#[cold] |f| far(f) < LOOSE as usize / 2);
        let mut ends = vec![0u32; found.iter().map(far).max().unwrap_or(0) + 1];
        for f in &found {
            ends[far(f)] += 1;
        }
        for k in 1..ends.len() {
            ends[k] += ends[k - 1];
        }
        self.rows = vec![0; found.len()];
        for f in found.iter().rev() {
            let end = &mut ends[far(f)];
            *end -= 1;
            self.rows[*end as usize] = f.1;
        }
        if own < self.all.len() {
            self.rows.push(own as u32);
        }
        // 模型分级的三档排在最前，不停在选不了的上面。
        self.sel = (0..self.rows.len()).find(#[cold] |&i| !self.tier(i) || self.cell(i, MARK) != OFF).unwrap_or(0);
        // 交来的时候新的在前，画的时候倒过来：最像的、最新的贴着输入框。
        if self.kind.rises() {
            self.rows.reverse();
            self.sel = self.rows.len().saturating_sub(1);
        }
        self.measure();
    }

    /// 重新量 [`Menu::wide`]。
    #[cold]
    #[inline(never)]
    fn measure(&mut self) {
        if self.kind == Kind::Sessions {
            let most = #[cold] |f: &dyn Fn(usize) -> usize| (0..self.rows.len()).map(f).max().unwrap_or(0) as u16;
            let wide = (most(&#[cold] |i| text::width(self.cell(i, LABEL)).min(opt::NAME_WIDTH.get() as usize)), most(&#[cold] |i| text::width(&self.notes(i))));
            // 没有在搜索的时候只读过一部分，翻的时候几列不来回挪。
            self.wide = if self.sought().is_some() { wide } else { (wide.0.max(self.wide.0), wide.1.max(self.wide.1)) };
        }
    }

    /// 露出 `n` 条的时候从第几条起：选中的保持在正中；鼠标定住了的照它，地方变小了、露不出那么多的不照。
    #[cold]
    pub fn top(&self, n: usize) -> usize {
        let all = self.rows.len();
        let pin = self.pin.filter(#[cold] |&(_, most)| most == u32::MAX || n >= all.min(most as usize));
        pin.map_or(first(self.sel, n, all), #[cold] |(at, _)| (at as usize).min(all.saturating_sub(n)))
    }

    /// 重写以前选中的是第 `was` 条、定在 `pin`：鼠标正停在上面的，选中的那一条还在原来那一行。
    #[cold]
    fn repin(&mut self, was: usize, pin: Option<(u32, u32)>) {
        self.pin = pin.map(#[cold] |(at, n)| ((at as usize + self.sel).saturating_sub(was) as u32, n));
    }

    /// 窗口变了：鼠标定下的不算了。
    #[cold]
    pub fn unpin(&mut self) {
        self.pin = None;
    }

    /// 鼠标在框的第 `row` 行、屏幕的第 `x` 列，框高 `height` 行，列表先滚 `by` 条：底下有一条的选中它，交回 `true`。右边的预览算选中的那一条。滚会话、模型
    /// 的列表不换选中的（照旧版）。
    #[lean]
    pub fn point(&mut self, g: &Geo, (x, row): (u16, u16), height: u16, by: isize) -> bool {
        if self.stale() {
            return false;
        }
        let (n, shown) = (self.rows.len(), self.inside(height));
        let from = self.top(shown).saturating_add_signed(by).min(n.saturating_sub(shown));
        self.pin = Some((from as u32, if by == 0 { shown as u32 } else { u32::MAX }));
        if by != 0 && matches!(self.kind, Kind::Sessions | Kind::Models) {
            return false;
        }
        let (air, over) = if self.peek.is_some() { (0, 0) } else { (self.fit(height).1, self.over(height) as u16) };
        let inside = g.box_x < x && x + 1 < g.box_x + g.box_w;
        let Some(k) = row.checked_sub(1 + air + over).filter(#[cold] |k| inside && (*k as usize) < shown) else { return false };
        let at = match &self.peek {
            Some(p) if p.shape.side > 0 && x >= g.text_x - 2 + p.shape.side => Some(self.sel),
            // 放不满的，空的在上面。
            Some(_) => (from + k as usize).checked_sub(shown.saturating_sub(n)),
            None => Some(from + k as usize),
        };
        let was = self.sel;
        let on = at.filter(#[cold] |&at| at < n).inspect(#[cold] |&at| self.sel = at).is_some();
        // 换了一条，等着问的也不问了。
        self.roll.iter_mut().filter(#[cold] |_| self.sel != was).for_each(#[cold] |r| r.wait = false);
        on
    }

    /// 屏幕的第 `x` 列是会话前面勾选的那一格：有勾着的才画着它。名字左边的都算，点偏了也不会切换过去。
    #[cold]
    pub fn boxes(&self, g: &Geo, x: u16) -> bool {
        self.ticked > 0 && x < g.text_x + 2
    }

    /// 可以当模型名字的，把打的字添成最后一行（上一回添的去掉）；列着的不再添。交回它从哪里起，没有添的是 `all` 有多长。
    /// `/` 结尾的不算：那样的一行说的是一家，见 [`Menu::whole`]。
    #[lean]
    fn offer(&mut self) -> usize {
        let last = self.all.trim_end_matches('\n').rfind('\n').map_or(0, |i| i + 1);
        if self.all.ends_with("\t=\n") {
            self.all.truncate(last);
        }
        let (at, name) = (self.all.len(), self.typed.trim());
        if let Some((to, via)) = split(&self.own, '\t').filter(|_| !name.is_empty() && !name.ends_with('/') && !name.contains(text::barred)) {
            let mut key = String::from(to);
            key.push_str(name);
            if !self.all.lines().any(|l| nth(l, '\t', KEY) == key) {
                fmt::put(&mut self.all, &[&key, "\t", name, "\t\t", via, "\t", TYPED, "\n"]);
            }
        }
        at
    }

    /// 选中的是照打的字添的那一行。
    #[cold]
    pub fn typed_name(&self) -> bool {
        self.cell(self.sel, MARK) == TYPED
    }

    /// 重新开始搜索，或者不搜了。
    #[cold]
    pub fn seek(&mut self, typing: bool) {
        let now = self.id(self.sel);
        self.typing = typing;
        self.typed.clear();
        self.filter();
        if let Some(r) = self.roll.as_mut().filter(#[cold] |_| typing) {
            r.back = r.back.or(now);
            self.sel = 0;
        }
    }

    /// 露出来的第 `i` 条的一格；没有这一条的是空的。
    #[cold]
    fn cell(&self, i: usize, k: usize) -> &str {
        of(self.row(i), k)
    }

    #[lean]
    fn row(&self, i: usize) -> &str {
        match (self.rows.get(i), &self.roll) {
            (Some(&i), Some(r)) => r.text(i as usize, &self.all),
            (Some(&at), None) => self.all[at as usize..].lines().next().unwrap_or(""),
            _ => "",
        }
    }

    /// 第 `i` 条不是一个模型，说的是一家供应商怎么了：键里没有模型的名字。
    #[cold]
    fn whole(&self, i: usize) -> bool {
        self.kind == Kind::Models && self.cell(i, KEY).ends_with('/')
    }

    /// 第 `i` 条是模型分级的一档。
    #[cold]
    fn tier(&self, i: usize) -> bool {
        self.kind == Kind::Models && self.cell(i, KEY).starts_with('@') && Core::tier(self.cell(i, KEY)) > 0
    }

    /// 选中的那一条说的是一家供应商的，它写着的原因。
    pub fn stuck(&self) -> Option<&str> {
        self.whole(self.sel).then(|| self.cell(self.sel, NOTE))
    }

    /// 开着时在按键表里看哪一组。
    pub fn group(&self) -> u8 {
        keys::LIST | if self.typing { keys::TYPING } else { 0 }
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// 重写了一遍，`was` 是原来的：选中的还是原来那一条，它没有了的，选中原来那一行。`made` 是可能刚建了一条，先选中头一条原来没有的；刚删了又回来的
    /// 那一条（`was.about`），人还没有动过的，回到它上面。
    #[lean]
    pub fn follow(&mut self, was: &Menu, made: bool) {
        let new = (0..self.rows.len()).find(#[cold] |&i| self.cell(i, KEY) == was.about || made && (0..was.rows.len()).all(#[cold] |k| was.cell(k, KEY) != self.cell(i, KEY)));
        self.sel = new.unwrap_or(if self.key() == was.key() { self.sel } else { was.sel.min(self.rows.len().saturating_sub(1)) });
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// 有预览的列表（见 [`super::peek::item`]）里第 `i` 条的头一行、多久以前、后面还有几行。
    #[cold]
    pub fn label(&self, i: usize) -> &str {
        self.cell(i, LABEL)
    }

    #[cold]
    pub fn time(&self, i: usize) -> &str {
        self.cell(i, NOTE)
    }

    #[cold]
    pub fn extra(&self, i: usize) -> &str {
        self.cell(i, MARK)
    }

    /// 选中的那一条的全文在文件的哪里。
    #[cold]
    pub fn place(&self) -> &str {
        self.cell(self.sel, ALIAS)
    }

    /// 还没有打字的时候，搜索那一行写的。
    #[cold]
    pub fn about_search(&self) -> tx::T {
        if self.kind == Kind::Jump { tx::FILTER_JUMP } else { tx::FILTER_HISTORY }
    }

    /// 照窗口排好：问的那一句照现在的宽度折行；有预览的见 [`Peek::lay`]，交回的也是它的。
    #[lean]
    pub fn lay(&mut self, g: &Geo, room: u16) -> bool {
        if self.kind == Kind::Ask {
            self.fold = self.asked(g).len() as u8;
        }
        let row = self.rows.get(self.sel).copied().unwrap_or(u32::MAX - 1);
        self.peek.as_mut().is_some_and(#[cold] |p| p.lay(g, room, row))
    }

    /// 选中的那一条的键；一条都没有的是空的。
    pub fn key(&self) -> &str {
        self.cell(self.sel, KEY)
    }

    /// 第 `i` 个会话有事在运行。
    #[cold]
    fn works(&self, i: usize) -> bool {
        self.kind == Kind::Sessions && matches!(self.cell(i, ALIAS).as_bytes(), [HERE_BUSY | BUSY | BUSY_ELSEWHERE, ..])
    }

    /// 有一个在别的窗口里做着，上一次去读已经过了 `ms` 毫秒：那边要是被强行结束了，不会来说一声。
    #[lean]
    pub fn doubts(&mut self, ms: u64) -> bool {
        let now = fmt::mono_ms();
        let due = self.roll.as_mut().is_some_and(#[cold] |r| {
            let due = !r.again && r.near.is_none() && now.saturating_sub(r.asked) > ms;
            r.asked = if due { now } else { r.asked };
            due
        });
        due && (0..self.rows.len()).any(#[cold] |i| self.cell(i, ALIAS).as_bytes().first() == Some(&BUSY_ELSEWHERE))
    }

    /// 高 `height` 行的，露出来的几条里有转着圈的。
    #[cold]
    pub fn spins(&self, height: u16) -> bool {
        let shown = self.inside(height);
        let from = self.top(shown);
        (from..from + shown).any(#[cold] |i| self.works(i))
    }

    /// 第 `i` 条右边写的：供应商和说明；会话的是定时的记号、在哪里开着、多久以前，当前的那一个只写记号。
    #[lean]
    fn notes(&self, i: usize) -> String {
        let mut out = String::new();
        if self.kind != Kind::Sessions {
            fmt::put(&mut out, &[self.cell(i, WHOSE), self.cell(i, NOTE)]);
            return out;
        }
        let &[live, wakes, ..] = self.cell(i, ALIAS).as_bytes() else { return out };
        if wakes == WAKES {
            words::put(opt::ICON_WAKEUP.char(), " ", &mut out);
        }
        if live.is_ascii_digit() {
            fmt::put(&mut out, &[tx::LIVE.at((live - CLOSED) as usize).get(), words::sep(), self.cell(i, NOTE)]);
        }
        out.truncate(out.trim_ascii_end().len());
        out
    }

    /// 空格现在是勾选，不是搜索的字。
    #[cold]
    pub fn ticks(&self) -> bool {
        self.kind == Kind::Sessions && (!self.typing || !keys::vim() && self.typed.is_empty())
    }

    /// 露出来的几条的键，照先后。
    #[cfg(test)]
    pub fn keys(&self) -> Vec<String> {
        (0..self.rows.len()).map(|i| self.name(i)).collect()
    }

    /// 看的、按的是别的了：不再问删不删，也不等着数清是哪几个再问。
    #[cold]
    pub fn unask(&mut self) {
        self.ask = 0;
        self.roll.iter_mut().for_each(#[cold] |r| r.wait = false);
    }

    /// 问着删不删，或者等着数清是哪几个再问。
    pub fn asking(&self) -> bool {
        self.ask > 0 || self.roll.as_ref().is_some_and(#[cold] |r| r.wait)
    }

    /// 会话的列表里按了一次 `Ctrl+D` 以后问的那一句，弹在列表上面；没有在问的没有。
    #[lean]
    pub fn question(&self) -> Option<Toast> {
        if self.ask == 0 || self.kind != Kind::Sessions {
            return None;
        }
        let mut text = String::new();
        match self.marked()[..] {
            [i] => {
                let mut name = String::new();
                text::truncate(self.cell(i, LABEL), opt::NAME_WIDTH.get() as usize, &mut name);
                tx::DELETE_ONE.put(&[fmt::Arg::S(&name)], &mut text);
            }
            ref all => tx::DELETE_MANY.num(all.len() as u64, &mut text),
        }
        Some(Toast { text, good: false })
    }

    /// 键或者名字就是 `word` 的那一条，不分大小写；不止一条的不算。
    #[lean]
    pub fn named(&self, word: &str) -> Option<usize> {
        for k in [KEY, LABEL] {
            let (mut hit, mut n) = (None, 0);
            for i in 0..self.rows.len() {
                if !self.whole(i) && same(self.cell(i, k), word) {
                    (hit, n) = (Some(i), n + 1);
                }
            }
            if n == 1 {
                return hit;
            }
        }
        None
    }

    /// 换到下一条、上一条，到头绕回去；有的到头停住，见 [`Kind::stops`]。
    #[lean]
    pub fn step(&mut self, down: bool) {
        self.pin = None;
        let n = self.rows.len().max(1);
        if !self.kind.stops() || self.sel != if down { n - 1 } else { 0 } {
            self.sel = (self.sel + if down { 1 } else { n - 1 }) % n;
        }
    }

    /// 翻一页，到头停下。`room` 同 [`Menu::height`]。
    #[lean]
    pub fn page(&mut self, down: bool, room: u16) {
        self.pin = None;
        let n = self.inside(self.height(room));
        self.sel = if down { (self.sel + n).min(self.rows.len().saturating_sub(1)) } else { self.sel.saturating_sub(n) };
    }

    /// 地方够的话露出几行，上下边框里面各空几行：空不下的不空。`room` 同 [`Menu::height`]，写它交回的高度也一样。
    #[cold]
    fn fit(&self, room: u16) -> (usize, u16) {
        let n = self.few(room);
        (n, (self.kind.airy() && n + self.over(room) + 4 <= room as usize) as u16)
    }

    /// 地方够的话露出几条。
    #[cold]
    fn few(&self, room: u16) -> usize {
        let max = match self.kind {
            Kind::Status | Kind::Help => room as usize,
            Kind::Commands => opt::MENU_ROWS.get() as usize,
            _ => opt::SESSION_ROWS.get() as usize,
        };
        // 鼠标定住了的，不为多露几条往上补：指着的那一行会挪。
        let most = self.pin.map_or(max, #[cold] |(_, n)| max.min(n as usize));
        self.rows.len().min(most).min((room as usize).saturating_sub(2)).max(1)
    }

    /// 几个选项上面，问的那一句和它下面的空行占几行；放不下的不写在里面，写在上边框。`room` 同 [`Menu::height`]，写它交回的高度也一样。
    #[cold]
    fn over(&self, room: u16) -> usize {
        let n = self.fold as usize + 1;
        if self.kind == Kind::Ask && self.few(room) + n + 2 <= room as usize { n } else { 0 }
    }

    #[cold]
    fn asked(&self, g: &Geo) -> Vec<(u32, u32)> {
        let mut cuts = Vec::new();
        text::wrap(&self.about, g.text_w as usize, &mut cuts);
        cuts
    }

    /// 连边框占几行；`room` 是输入框上面剩下的行数。
    #[cold]
    pub fn height(&self, room: u16) -> u16 {
        if let Some(p) = &self.peek {
            return if room < 3 { 0 } else { p.shape.height() };
        }
        let (n, air) = self.fit(room);
        if room < 3 { 0 } else { (n + self.over(room)) as u16 + 2 + 2 * air }
    }

    /// 高 `height` 行的，里面放得下几条。
    #[cold]
    pub fn inside(&self, height: u16) -> usize {
        if let Some(p) = &self.peek {
            return p.shape.rows as usize;
        }
        (height.saturating_sub(2 + 2 * self.fit(height).1) as usize).saturating_sub(self.over(height))
    }

    /// 一个会话：名字、短编号，贴着右边的是不在这里的工作目录、怎么样了、多久以前。窗口窄了先让名字，工作目录只用剩下的地方（照旧版）；名字
    /// 让到最窄还放不下的，不写短编号，怎么样了、多久以前写全。
    #[lean]
    fn session(&self, g: &Geo, at: usize, picked: bool, line: &mut Line) {
        let sty = #[cold] |role| tint(picked, Sty::of(role));
        let mut room = g.text_w;
        // 有勾上的，名字前面才多出这一列。
        if self.ticked > 0 {
            line.mark(if self.picked(at) { opt::ICON_TICKED.char() } else { ' ' }, sty(Role::Warn));
            room = room.saturating_sub(2);
        }
        let (names, notes) = self.wide;
        let wide = if names.min(LEAST) + ID_WIDE + 1 + notes > room { 0 } else { ID_WIDE };
        let column = names.min(room.saturating_sub(notes + 1 + wide).max(LEAST)).min(room) as usize;
        let (name, faint) = (self.cell(at, LABEL), sty(Role::Faint));
        // 搜到的字是强调色、加粗；选中的那一条整行一个颜色，搜的时候只有它们加粗。
        let used = if self.typed.is_empty() {
            line.cut(name, column, sty(Role::Text).with(if picked { BOLD } else { 0 }))
        } else {
            self.found(at, name, column, [sty(Role::Text), sty(if picked { Role::Text } else { Role::Accent }).with(BOLD)], line)
        };
        geo::pad(line, column - used, sty(Role::Text));
        let mut id = String::from("  #");
        id.push_str(short(&self.name(at)));
        let mut left = room as usize - column;
        left -= line.cut(&id, left.min(wide as usize), faint);
        let mut said = self.notes(at);
        let gap = if said.is_empty() { 0 } else { 2 };
        let mut cwd = String::new();
        tail(self.cell(at, ALIAS).get(2..).unwrap_or_default(), left.saturating_sub(1 + gap + text::width(&said)), &mut cwd);
        if !cwd.is_empty() {
            cwd.push_str(&"  "[..gap]);
            said.insert_str(0, &cwd);
        }
        geo::pad(line, left.saturating_sub(text::width(&said)).max(1).min(left), sty(Role::Text));
        line.cut(&said, left.saturating_sub(1), faint);
        close(g, sty(Role::Text), line);
    }

    /// 第 `row` 行（0 是上边框），整个列表高 `height` 行。
    #[cold]
    #[inline(never)]
    pub fn draw(&self, g: &Geo, row: u16, height: u16, line: &mut Line) {
        let (air, shown, over) = (self.fit(height).1, self.inside(height), self.over(height));
        let mut said = String::new();
        if row == 0 {
            let head = HEADS.get(self.kind as usize);
            let n = (0..self.rows.len()).filter(|&i| !self.whole(i) && !self.tier(i)).count() + self.beyond();
            // 预设不写有几张。
            head.into_iter().filter(|_| self.kind != Kind::Presets).for_each(|h| h.at(1).num(n as u64, &mut said));
            let name = if self.kind > Kind::Efforts { if over > 0 { "" } else { &self.about } } else { head.map_or(tx::EFFORT, |h| h.at(0)).get() };
            let finding = self.kind.finds() && !self.kind.peeks() && (self.typing && keys::vim() || !self.typed.is_empty());
            let about = match self.kind {
                _ if finding => tx::SEARCH.get(),
                Kind::Models | Kind::Efforts | Kind::Jump => &self.about,
                _ => "",
            };
            if !about.is_empty() {
                fmt::put(&mut said, &[words::sep(), about]);
            }
            let mut ticked = String::new();
            if self.ticked > 0 {
                ticked.push_str(words::sep());
                tx::TICKED.num(self.ticked as u64, &mut ticked);
            }
            edge(g, true, [name, &said, if finding { &self.typed } else { "" }, &ticked], finding && self.typing, line);
            return self.peek.iter().for_each(#[cold] |p| p.joint(g, "┬", line));
        }
        if row == height - 1 {
            if self.kind == Kind::Commands {
                return edge(g, false, [""; 4], false, line);
            }
            let (vim, mut out) = (keys::vim(), String::new());
            let finding = vim && self.kind.finds() && self.typing;
            if vim && self.kind.finds() && !finding {
                out.push_str(tx::FIND_HINT.get());
            }
            // 头一个 `%` 是上下移动的，第二个是「只切换」的按键，会话的是「勾选」。预设的只有「只切换」。
            let steps = if finding {
                // 正在打字的时候，单独的字不是按键。改过按键的写哪一种都一定按得出来的。
                const USUAL: (u32, u32) = (opt::SPEC[opt::LIST_DOWN as usize].1, opt::SPEC[opt::LIST_UP as usize].1);
                String::from(if (opt::LIST_DOWN.get(), opt::LIST_UP.get()) == USUAL { "Ctrl+J/K" } else { "↑/↓" })
            } else {
                keys::steps(opt::LIST_DOWN, opt::LIST_UP)
            };
            let other = match self.kind {
                Kind::Sessions if self.ticks() => tx::TICK_HINT.get().into(),
                Kind::Sessions => String::new(),
                // 这个列表里单独的字都是按键，两种操作方式都写头一个。
                Kind::Presets => {
                    let mut once = String::new();
                    crate::base::keys::name(opt::LIST_ONCE.get(), &mut once);
                    once
                }
                _ => keys::listed(opt::LIST_ONCE),
            };
            let hint = if finding { tx::FINDING_HINT } else { self.hint };
            hint.put(&[fmt::Arg::S(&steps), fmt::Arg::S(&other)][(self.kind == Kind::Presets) as usize..], &mut out);
            keys::told(&out, usize::MAX, &mut said);
            return hints(g, &said, line);
        }
        if let Some(p) = &self.peek {
            return self.inner(p, g, row - 1, line);
        }
        if air > 0 && (row == 1 || row == height - 2) {
            open(g, ' ', theme::TEXT, line);
            return close(g, theme::TEXT, line);
        }
        if ((row - 1 - air) as usize) < over {
            open(g, ' ', theme::TEXT, line);
            let cut = self.asked(g).get((row - 1 - air) as usize).copied().unwrap_or_default();
            line.push(self.about[cut.0 as usize..cut.1 as usize].trim_end(), theme::TEXT);
            return close(g, theme::TEXT, line);
        }
        let (shows, row) = (self.kind.shows(), row - 1 - air - over as u16);
        let from = if shows { self.sel } else { self.top(shown) };
        let at = from + row as usize;
        // `/status` 的这一格写在说明后面，别的是记号。
        let (rest, mark) = if shows { (self.cell(at, MARK), "") } else { ("", self.cell(at, MARK)) };
        let picked = at == self.sel && !self.is_empty() && !shows;
        let sty = |role| tint(picked, Sty::of(if mark == OFF { Role::Faint } else { role }));
        // 会话的先后：有事在运行的，运行完了还没有看过的，当前的那一个。选中了也照样写着，整行的底色看得出选中的是它。
        let (icon, role) = match self.cell(at, ALIAS).as_bytes().first() {
            _ if mark == NOW => (opt::ICON_CURRENT.char(), Role::Accent),
            Some(&live) if self.kind == Kind::Sessions && icon_of(live, self.frame).0 != ' ' => icon_of(live, self.frame),
            _ => (if picked { opt::ICON_PROMPT.char() } else { ' ' }, Role::Text),
        };
        open(g, icon, sty(role), line);
        if self.kind == Kind::Sessions && !self.is_empty() {
            return self.session(g, at, picked, line);
        }
        // 说明各在一列，靠左。
        let mut room = (g.box_x + g.box_w - 1).saturating_sub(g.text_x) as usize;
        if self.is_empty() {
            line.cut(if self.finding() { "" } else { self.none.get() }, room, sty(Role::Faint));
            return close(g, sty(Role::Text), line);
        }
        // `/help` 每一段的左边各自对齐，补齐了宽度才交来，不用量。
        let help = self.kind == Kind::Help;
        // 名字这一列和露出来的几条里最长的一样宽；`/status` 照全部的算，滚动的时候不变窄。放不下的时候，说明至多占五分之二，别的都给名字；一家取不来的原因多长都不算。
        let all = if help { 0..0 } else if shows { 0..self.rows.len() } else { from..from + shown };
        let widest = #[cold]
        |f: &dyn Fn(usize) -> usize| all.clone().map(f).max().unwrap_or(0);
        // 命令的名字后面跟着别名，或者能写什么。
        let after = #[cold] |i| if self.kind == Kind::Commands { self.cell(i, MARK) } else { "" };
        let names = widest(&#[cold] |i| text::width(self.cell(i, LABEL)) + text::width(after(i)));
        let notes = widest(&#[cold] |i| if self.whole(i) { 0 } else { text::width(&self.notes(i)) + if shows { text::width(self.cell(i, MARK)) } else { 0 } });
        let space = if shows { GAP } else { 3 };
        let column = names.min(room.saturating_sub(notes.min(room * 2 / 5) + space));
        let column = if help { text::width(self.cell(at, LABEL)).min(room) } else { column };
        // 模型的供应商、窗口也是要看的，比命令的说明亮一级。
        let (name, note) = if shows != help { (Role::Dim, Role::Text) } else if self.kind == Kind::Presets { (Role::Text, Role::Faint) } else if self.kind >= Kind::Sessions { (Role::Text, Role::Dim) } else { (Role::Dim, Role::Faint) };
        let head = help && !self.cell(at, LABEL).starts_with(' ');
        let name = if head { Role::Dim } else { name };
        // 模型的名字开头是哪一家的，末尾是版本：截中间。
        let mut label = self.cell(at, LABEL);
        let good = shows && label == tx::ST_NAMES.at(7).get();
        let barred = shows && label == tx::ST_NAMES.at(4).get();
        if self.kind == Kind::Models {
            text::middle(label, column, &mut said);
            label = &said;
        }
        // 搜到的字是强调色、加粗；选中的那一条整行一个颜色，搜的时候只有它们加粗。
        let find = self.kind.finds() && !self.typed.is_empty();
        let hit = #[cold] |role| [sty(role), sty(if picked { role } else { Role::Accent }).with(BOLD)];
        let mut used = if find { self.found(at, label, column, hit(name), line) } else { line.cut(label, column, sty(name).with(if picked || head { BOLD } else { 0 })) };
        used += line.cut(after(at), column.saturating_sub(used), sty(Role::Faint));
        said = self.notes(at);
        let mut gap = (column + space).min(room) - used;
        // 预设的说明只有几个字，紧跟着名字。
        if self.kind == Kind::Presets {
            gap = gap.min(2);
        }
        geo::pad(line, gap, sty(Role::Text));
        room -= used + gap;
        let bar = if barred { meter::tint(&said, self.bar, line) } else { 0 };
        room = room.saturating_sub(text::width(&said[..bar]));
        // 模型也照供应商的编号找。
        room -= if find && self.kind == Kind::Models { self.found(at, &said, room, hit(note), line) } else { line.cut(&said[bar..], room, sty(if good { Role::Good } else { note })) };
        line.cut(rest, room, sty(Role::Dim));
        close(g, sty(Role::Text), line);
    }
}

// 贴在输入框上沿的框都用下面这几个：左右和输入框对齐，指针和输入框的提示符同列，字和框里的字同列。

/// 一共 `all` 行、只露 `shown` 行时从第几行露起：第 `mid` 行保持在正中。
pub fn first(mid: usize, shown: usize, all: usize) -> usize {
    mid.saturating_sub(shown / 2).min(all.saturating_sub(shown))
}

/// 会话的短编号：最后 8 个字；前面的照时刻排，挨着建的几个都一样。
#[cold]
pub fn short(id: &str) -> &str {
    id.get(id.len().saturating_sub(8)..).unwrap_or(id)
}

/// 把 `s` 截到 `width` 列以内接在 `out` 后面，截的是开头，换成 `…`；一个字都放不下的不写。
#[lean]
fn tail(s: &str, width: usize, out: &mut String) {
    let (mut rest, mut left) = (s, text::width(s));
    if left > width {
        while left + 1 > width && !rest.is_empty() {
            let (n, w) = text::cluster(rest);
            (rest, left) = (&rest[n..], left - w);
        }
        if rest.is_empty() {
            return;
        }
        out.push('…');
    }
    out.push_str(rest);
}

/// `s` 里认名字时算数的字：标点（全角的也是）、空格、表情都不算（同旧版）。
#[lean]
fn letters(s: &str) -> String {
    let apart = #[cold] |c: char| matches!(c, '\u{2000}'..='\u{2bff}' | '\u{3000}'..='\u{3004}' | '\u{3008}'..='\u{3020}' | '\u{fe00}'..='\u{fe0f}' | '\u{ff00}'..='\u{ff0f}' | '\u{ff1a}'..='\u{ff20}' | '\u{1f000}'..='\u{1faff}');
    s.chars().filter(#[cold] |&c| counts(c) && !apart(c)).collect()
}

/// `/` 后面打的是哪个命令，认别名；没有这个命令的是空的，`ephemeral` 时 [`saved`] 说的那几个也算没有。后一个是跟在它后面的话。
#[lean]
pub fn named(typed: &str, ephemeral: bool) -> (&'static str, &str) {
    let (name, rest) = typed.split_at(typed.find(char::is_whitespace).unwrap_or(typed.len()));
    let line = tx::COMMANDS.lines().find(|l| !name.is_empty() && l.split('\t').any(|n| n == name));
    (line.map(|l| nth(l, '\t', 0)).filter(|n| !(ephemeral && saved(n))).unwrap_or(""), rest.trim())
}

/// 像不像一个命令的名字：英文字母打头，只有英文字母、数字、`-`、`_`；还没有打的也算。路径、`/你吃了吗` 不像。
#[cold]
pub fn like(name: &str) -> bool {
    name.bytes().enumerate().all(|(i, b)| b.is_ascii_alphabetic() || i > 0 && (b.is_ascii_digit() || matches!(b, b'-' | b'_')))
}

/// 输入框里的 `text` 是哪个命令；`None` 是一句话，空的是光写了一个没有的命令。后面还有字的，命令带得了参数才算命令。
#[inline]
pub fn asked(text: &str, ephemeral: bool) -> Option<&'static str> {
    // 平常的话不走少用的代码。
    if text.starts_with('/') { command(&text[1..], ephemeral) } else { None }
}

#[lean]
fn command(typed: &str, ephemeral: bool) -> Option<&'static str> {
    let (name, rest) = named(typed, ephemeral);
    let alone = if name.is_empty() { like(typed.trim_end()) } else { rest.is_empty() };
    (alone || matches!(name, "new" | "sessions" | "rename" | "compact" | "context" | "loop" | "model" | "effort" | "preset")).then_some(name)
}

/// 两个名字一样，不分大小写。不内联：用它的两处各展开一份要多三百多字节。
#[lean]
pub fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// 上边框、下边框：里面嵌着的字先是亮的，再是暗的，再是亮的（搜的字）、暗的，放不下就截；都是空的就只有一条线。`typing` 是正在搜的字后面打字，
/// 那里有光标。
#[lean]
pub fn edge(g: &Geo, top: bool, said: [&str; 4], typing: bool, line: &mut Line) {
    let border = Sty::of(Role::Border);
    let (left, right) = if top { ("╭", "╮") } else { ("╰", "╯") };
    geo::clear(line);
    geo::pad(line, g.box_x as usize, theme::TEXT);
    line.push(left, border);
    let end = (g.box_x + g.box_w - 1) as usize;
    if said != [""; 4] {
        line.push("─ ", border);
        for (i, s) in said.into_iter().enumerate() {
            line.cut(s, end.saturating_sub(text::width(&line.text) + 1 + top as usize + (typing && i < 3) as usize), [theme::TEXT, theme::DIM][i % 2]);
            if typing && i == 2 {
                words::put(opt::ICON_CARET.char(), "", &mut line.text);
                line.paint(Sty::of(Role::Accent));
            }
        }
        line.push(" ", theme::TEXT);
    }
    geo::rep(line, "─", end.saturating_sub(text::width(&line.text)), border);
    line.push(right, border);
}

/// 写着按键的下边框。放不下的从后往前一条一条去掉，`Enter` 和最后一条（怎么关）留着，不切半条（照旧版的配置界面）；
/// 只剩这两条还放不下的才截。
#[lean]
pub fn hints(g: &Geo, all: &str, line: &mut Line) {
    let mut said = String::new();
    // 先都写，放不下就从后往前一次少写一条。
    for most in (0..9).rev() {
        let (mut rest, mut i) = (all, 0);
        said.clear();
        while !rest.is_empty() {
            let (key, more) = split(rest, '·').unwrap_or((rest, ""));
            if i < most || more.is_empty() || key.trim_ascii_start().starts_with("Enter") {
                let sep = if said.is_empty() { "" } else { "·" };
                fmt::put(&mut said, &[sep, key]);
            }
            (rest, i) = (more, i + 1);
        }
        // 两头的角、空格，和左边的一格横线。
        if text::width(&said) <= g.box_w.saturating_sub(5) as usize {
            break;
        }
    }
    edge(g, false, ["", said.trim_ascii_start(), "", ""], false, line);
}

/// 框里一行的开头：左边框、留白、`icon` 和它后面的一个空格。
#[lean]
pub fn open(g: &Geo, icon: char, sty: Sty, line: &mut Line) {
    geo::clear(line);
    geo::pad(line, g.box_x as usize, theme::TEXT);
    line.push("│", Sty::of(Role::Border));
    geo::pad(line, (g.text_x - g.box_x - 3) as usize, sty);
    line.mark(icon, sty);
}

/// 框里一行的末尾：铺到右边框。
#[cold]
pub fn close(g: &Geo, sty: Sty, line: &mut Line) {
    geo::pad(line, ((g.box_x + g.box_w - 1) as usize).saturating_sub(text::width(&line.text)), sty);
    line.push("│", Sty::of(Role::Border));
}

/// 选中的那一条的样子；没选中的照 `sty`。
pub fn tint(picked: bool, sty: Sty) -> Sty {
    if picked { Sty { role: Role::OnAccent, bg: Bg::Picked, ..sty } } else { sty }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 搜出来的先后和老老实实排一遍的一样：越像的越前，一样像的照原来的先后，差得远的不列。几万条、越像的越晚来的，也不随条数的平方变慢。
    #[test]
    fn results_are_in_order_however_many_there_are() {
        for (n, typed) in [(5000, "句尾"), (5000, "尾 a句"), (5000, ""), (200_000, "句尾")] {
            let name = |i: usize| match i % 7 {
                3 => format!("{}句字尾", "a".repeat(i % 5)),
                5 => "对不上的😀".into(),
                _ => format!("{}{}句尾😀", "a".repeat(10 - i * 11 / n), if i % 3 == 0 { "-" } else { "" }),
            };
            let all: String = (0..n).map(|i| format!("{i}\t{}\t\t\t\n", name(i))).collect();
            let mut want = Vec::new();
            for i in 0..n {
                let far: Vec<i32> = typed.split(' ').filter(|w| !w.is_empty()).map(|w| distance(&name(i), w, &mut 0)).collect();
                if !far.contains(&i32::MAX) {
                    want.push((far.iter().sum::<i32>(), i as u32));
                }
            }
            want.sort_by_key(|w| w.0);
            let most = want[0].0 + LOOSE / 2;
            want.retain(|w| w.0 < most);
            let mut m = Menu::new(Kind::Sessions, all, tx::NO_MATCH);
            m.typed = typed.into();
            let at = crate::testkit::peek::cpu_ms();
            m.filter();
            let took = crate::testkit::peek::cpu_ms() - at;
            assert_eq!(m.rows.len(), want.len(), "{typed}");
            assert!(m.rows.iter().eq(want.iter().map(|w| &w.1)), "{typed}");
            assert!(took < 5000, "{took}");
        }
    }

    #[test]
    fn prefix_matches_come_first_then_fuzzy_ones() {
        let keys = |typed, ephemeral| {
            let m = Menu::commands(typed, ephemeral);
            (0..m.rows.len()).map(|i| m.cell(i, KEY).to_string()).collect::<Vec<_>>()
        };
        assert_eq!(keys("", false), ["new", "sessions", "rename", "delete", "undo", "redo", "edit", "jump", "clear", "compact", "context", "loop", "stop", "model", "effort", "preset", "config", "status", "color", "copy", "export", "icons", "help", "exit"]);
        assert_eq!(keys("co", false), ["compact", "context", "config", "color", "copy", "icons"]);
        // resume 是 sessions 的别名，reset 是 clear 的，开头对上的排前；e 开头的排前，别的看 e 有多靠前。
        assert_eq!(keys("res", false), ["sessions", "clear", "preset"]);
        assert_eq!(keys("e", false), ["edit", "effort", "export", "exit", "new", "sessions", "rename", "delete", "undo", "redo", "clear", "config", "help", "preset", "model", "context"]);
        // 会话不留在硬盘上：没有要读写硬盘的两条，照别名、中间的字也找不到。
        assert_eq!(keys("", true), ["new", "rename", "undo", "redo", "edit", "jump", "clear", "compact", "context", "loop", "stop", "model", "effort", "preset", "status", "color", "copy", "icons", "help", "exit"]);
        assert_eq!((keys("co", true), keys("res", true), keys("sett", true), keys("ession", true)), (vec!["compact".into(), "context".into(), "color".into(), "copy".into(), "icons".into()], vec!["clear".into(), "preset".into()], vec![], vec![]));
        let mut m = Menu::commands("", false);
        m.step(false);
        assert_eq!(m.sel, 23);
        m.step(true);
        assert_eq!(m.sel, 0);
        assert_eq!((m.height(20), m.height(4), m.height(2)), (7, 4, 0));
        let g = Geo::of(60, 20);
        let mut line = Line::new();
        m.draw(&g, 0, 7, &mut line);
        assert_eq!(line.text, format!(" ╭─ 命令 24 条 {}╮", "─".repeat(43)));
        m.draw(&g, 1, 7, &mut line);
        assert!(line.text.starts_with(&format!(" │❯ /new [<预设名>]{}新建会话 ", " ".repeat(8))), "{:?}", line.text);
        assert_eq!(text::width(&line.text), 59);
        m.draw(&g, 2, 7, &mut line);
        assert!(line.text.starts_with(" │  /sessions (resume)     切换会话 "), "{:?}", line.text);
        let _back = opt::Back;
        assert_eq!(opt::config(&[("icon.prompt", "»")]), []);
        m.draw(&g, 1, 7, &mut line);
        assert!(line.text.starts_with(" │» /new ") && text::width(&line.text) == 59, "{:?}", line.text);
    }

    #[test]
    fn models_are_found_by_pieces_of_their_names() {
        let ids = ["a/gpt-5.5", "b/claude-opus-5-5", "b/claude-sonnet-5", "b/opus-mini", "c/模型😀", "c/gpt-5.5"];
        let mut m = Menu::new(Kind::Models, String::new(), tx::NO_MATCH);
        let all = ids.map(|id| format!("{id}\t\t\t · 9k\t\n")).concat();
        m.fill(all.clone(), "b/opus-mini");
        assert_eq!((m.rows.len(), m.key()), (6, "b/opus-mini"));
        for (typed, want) in [
            // 开头的在前。
            ("opus", &["b/opus-mini", "b/claude-opus-5-5"][..]),
            ("OPUS5.5", &["b/claude-opus-5-5"]),
            // 几个词各找各的，先后不论；供应商也算。
            ("5 b/", &["b/claude-opus-5-5", "b/claude-sonnet-5"]),
            ("b/ ", &["b/claude-opus-5-5", "b/claude-sonnet-5", "b/opus-mini"]),
            ("型😀", &["c/模型😀"]),
            ("qq", &[]),
        ] {
            m.typed = typed.into();
            m.filter();
            assert_eq!((0..m.rows.len()).map(|i| m.cell(i, KEY)).collect::<Vec<_>>(), want, "{typed}");
            assert!(m.sel == 0 && m.is_empty() == want.is_empty() && m.key() == want.first().copied().unwrap_or(""));
        }
        m.typed.clear();
        // 选中的说的是一家：它的模型取来了，选中头一个。
        m.fill("a/x\tx\t\ta\t\nb/\tb\t\t正在加载😀\t-\n".into(), "b/");
        assert_eq!((m.sel, m.stuck(), m.named("b")), (1, Some("正在加载😀"), None));
        // 夹着控制字符、改方向的字的，洗过才画。
        m.fill("a/坏\u{9d}0;标题\u{7}名\u{202e}😀\t红\x1b[31m字\t\t\t\na/好\t好\t\t\t\n".into(), "a/好");
        assert_eq!((m.sel, m.cell(0, KEY), m.cell(0, LABEL)), (1, "a/坏名😀", "红字"));
        m.fill(all.clone(), "b/");
        assert_eq!((m.key(), m.stuck()), ("b/claude-opus-5-5", None));
        m.fill(all, "没有的");
        // 翻页到头停下；一次一条的绕回去，新的在下面的停住。
        let mut went = |f: &dyn Fn(&mut Menu)| (f(&mut m), m.sel).1;
        assert_eq!([went(&|m| m.page(true, 6)), went(&|m| m.page(true, 6)), went(&|m| m.page(false, 6)), went(&|m| m.page(false, 6)), went(&|m| m.step(false))], [4, 5, 1, 0, 5]);
        for kind in [Kind::History, Kind::Jump] {
            let mut m = Menu::new(kind, "1\t新\t\t\t\n0\t旧😀\t\t\t\n".into(), tx::NO_MATCH);
            let went = [true, false, false, true, true].map(|down| (m.step(down), m.key().to_owned()).1);
            assert_eq!(went, ["1", "0", "0", "1", "1"]);
            m.fill(String::new(), "");
            m.step(true);
            assert_eq!(m.sel, 0);
        }
        // 只写名字的，两家都有就不算；写全了的算，不分大小写。
        assert_eq!(["gpt-5.5", "C/GPT-5.5", "opus-mini", "opus", ""].map(|w| m.named(w)), [None, Some(5), Some(3), None, None]);
    }

    /// 模型分级的三档：不算进个数；打开、搜索以后不停在没有填的那一档上；两种写法都找得到。名字以 `@` 开头的模型不是一档。
    #[test]
    fn tiers_are_not_counted_and_an_empty_one_is_not_where_it_starts() {
        let tiers = "@flagship\t@旗舰\t\tflagship · 未设置\t-\n@normal\t@普通\t\tnormal · b/模型😀\t\n@lite\t@轻量\t\tlite · 未设置\t-\n";
        let mut m = Menu::new(Kind::Models, String::new(), tx::NO_MATCH);
        let count = |m: &Menu| {
            let mut line = Line::new();
            m.draw(&Geo::of(60, 20), 0, 7, &mut line);
            line.text.split(' ').filter_map(|w| w.parse::<usize>().ok()).next().unwrap()
        };
        let all = |tiers: &str| [tiers, "@cf/meta/llama\t\t\t · 9k\t\nb/模型😀\t\t\t · 9k\t\n"].concat();
        for (key, want) in [("", "@normal"), ("b/模型😀", "b/模型😀"), ("@flagship", "@flagship"), ("@cf/", "@cf/meta/llama")] {
            m.fill(all(tiers), key);
            assert_eq!((m.key(), count(&m), m.stuck()), (want, 2, None), "{key}");
        }
        for (typed, want) in [("flag", "@flagship"), ("旗舰", "@flagship"), ("普通", "@normal"), ("模型", "b/模型😀"), ("lla", "@cf/meta/llama")] {
            m.typed = typed.into();
            m.filter();
            assert_eq!(m.key(), want, "{typed}");
        }
        m.typed.clear();
        // 一档都没有填：停在头一个模型上；一个模型都没有的停在头一档。
        let none = tiers.replace("b/模型😀\t", "未设置\t-");
        m.fill(all(&none), "");
        assert_eq!((m.key(), m.sel), ("@cf/meta/llama", 3));
        m.fill(none, "");
        assert_eq!((m.key(), count(&m)), ("@flagship", 0));
        m.fill(all(tiers), "");
        assert_eq!(["@旗舰", "@FLAGSHIP", "旗舰", "@轻量"].map(|w| m.named(w)), [Some(0), Some(0), None, Some(2)]);
    }

    /// 应急模式：打的字添在最后，写着用在哪一家；列着的、空的、一家的名字、带控制字符的不添。平常不添。
    #[test]
    fn a_name_that_is_not_listed_can_be_typed_in_rescue_mode() {
        let mut m = Menu::new(Kind::Models, String::new(), tx::NO_MATCH);
        let rows = |m: &Menu| (0..m.rows.len()).map(|i| format!("{}{}", m.cell(i, KEY), if i == m.sel && m.typed_name() { "=" } else { "" })).collect::<Vec<_>>().join(" ");
        for (own, all, cases) in [
            ("p/\tp", "p/甲😀\t甲😀\t\tp\t*\nq/乙\t乙\t\tq\t\n", &[("", "p/甲😀 q/乙"), ("乙", "q/乙 p/乙"), ("甲😀", "p/甲😀"), (" 丙😀 ", "p/丙😀="), ("厂/丁", "p/厂/丁="), ("厂/", ""), ("  ", "p/甲😀 q/乙"), ("戊\u{202e}", ""), ("!!", "p/甲😀 q/乙 p/!!"), ("", "p/甲😀 q/乙")][..]),
            ("\t192.0.2.1", "救急的😀\t救急的😀\t\t192.0.2.1\t*\n", &[("另一个", "另一个="), ("救急的😀", "救急的😀"), ("救急", "救急的😀 救急")]),
            ("", "p/甲😀\t甲😀\t\tp\t*\n", &[("丙", ""), ("甲", "p/甲😀")]),
            ("\t192.0.2.1", "", &[("另一个", "另一个="), ("", "")]),
        ] {
            m.own = own.into();
            m.typed.clear();
            m.fill(all.into(), "");
            for (typed, want) in cases {
                m.typed = (*typed).into();
                m.filter();
                assert_eq!(rows(&m), *want, "{own:?} {typed:?}");
            }
            m.typed.clear();
            m.filter();
            assert_eq!(m.all, all, "添的那一行不留下");
        }
        // 列表重新列过，选着的还是它。
        m.typed = "另一个".into();
        m.fill("救急的😀\t救急的😀\t\t192.0.2.1\t*\n".into(), "另一个");
        assert_eq!((m.key(), m.typed_name(), m.cell(0, NOTE)), ("另一个", true, "192.0.2.1"));
    }

    /// 看一张预设开了什么、换以前问的那一句：标题放不下就截，关着的是暗的；下边框写着按键。
    #[test]
    fn a_question_and_its_answers_fit_any_width() {
        let draw = |m: &Menu, w, row| {
            let mut line = Line::new();
            m.draw(&Geo::of(w, 20), row, 4, &mut line);
            assert_eq!(text::width(&line.text), w as usize - 1, "{:?}", line.text);
            line
        };
        let mut m = Menu::new(Kind::Ask, "yes\t确认\t\t\t\nno/\t取消\t\t\t\n".into(), tx::NO_MATCH);
        (m.about, m.hint) = (tx::ASK.get().into(), tx::ASK_HINT);
        assert_eq!(draw(&m, 60, 0).text, " ╭─ 会话中切换预设会导致缓存断裂，确认要继续吗？ ─────────╮");
        assert_eq!(draw(&m, 30, 0).text, " ╭─ 会话中切换预设会导致… ──╮");
        assert_eq!([1, 2, 3].map(|r| draw(&m, 60, r).text.trim_end_matches([' ', '│', '─', '╯']).to_string()), [" │❯ 确认", " │  取消", " ╰─ j/k 选择 · Enter 确定 · Esc 取消"]);
        // 只有模型的键末尾是 `/` 时说的是一家：别的照样数、照样选得中。
        m.step(true);
        assert_eq!((m.stuck(), m.named("取消")), (None, Some(1)));
    }

    /// 地方够的时候问的那一句写在框里，照宽度折行，和选项隔一行；放不下的写在上边框里。哪一种都看得见选中的那一条，高度也对得上。
    #[test]
    fn the_question_is_written_in_the_box_when_there_is_room() {
        let _back = opt::Back;
        let mut line = Line::new();
        for lines in [1, 2, 10] {
            opt::SESSION_ROWS.set(lines);
            for (w, room) in (12..=100).flat_map(|w| (3..24).map(move |room| (w, room))) {
                let mut m = Menu::new(Kind::Ask, "yes\t确认\t\t\t\ncompact\t压缩并切换\t\t\t\nno\t取消\t\t\t\n".into(), tx::NO_MATCH);
                (m.about, m.hint) = (tx::ASK.get().into(), tx::ASK_HINT);
                m.lay(&Geo::of(w, 40), 30);
                for label in ["确认", "压缩并切换", "取消"] {
                    let high = m.height(room);
                    let rows: Vec<String> = (0..high).map(|r| (m.draw(&Geo::of(w, 40), r, high, &mut line), line.text.clone()).1).collect();
                    assert!(high <= room && rows.iter().all(|l| text::width(l) <= w as usize), "{w}×{room}：{rows:#?}");
                    let inside: Vec<&str> = rows[1..high as usize - 1].iter().map(|l| l.trim_matches([' ', '│'])).collect();
                    let first = inside.iter().position(|l| l.starts_with('❯')).unwrap();
                    assert!(w < 24 || inside[first].ends_with(label), "{w}×{room}：{rows:#?}");
                    // 写在框里的一个字不少，下面空一行；写不下的在上边框里。
                    let asked: String = inside.iter().take_while(|l| !["确认", "压缩并切换", "取消"].contains(&l.trim_start_matches(['❯', ' ']))).copied().collect();
                    let boxed = room as usize >= m.fold as usize + 3 + 3.min(lines as usize);
                    if lines > 2 && w >= 24 {
                        assert_eq!(asked, if boxed { tx::ASK.get() } else { "" }, "{w}×{room}：{rows:#?}");
                    }
                    assert!(rows[0].contains("会话中") != boxed || w < 20, "{w}×{room}：{rows:#?}");
                    m.step(true);
                }
            }
        }
        opt::SESSION_ROWS.set(10);
        let mut m = Menu::new(Kind::Ask, "yes\t确认\t\t\t\nno\t取消\t\t\t\n".into(), tx::NO_MATCH);
        (m.about, m.hint) = (tx::ASK.get().into(), tx::ASK_HINT);
        m.lay(&Geo::of(60, 40), 30);
        assert_eq!(m.height(20), 8);
        let all = [0, 1, 2, 3, 4, 5, 6, 7].map(|r| (m.draw(&Geo::of(60, 40), r, 8, &mut line), line.text.trim_end_matches([' ', '│', '─', '╮', '╯']).to_owned()).1);
        assert_eq!(all, [" ╭", "", " │  会话中切换预设会导致缓存断裂，确认要继续吗？", "", " │❯ 确认", " │  取消", "", " ╰─ j/k 选择 · Enter 确定 · Esc 取消"]);
    }

    /// 预设的记号隔两格紧跟着名字，比名字暗一级；`●` 照着交来的记号画。
    #[test]
    fn what_a_preset_is_comes_right_after_its_name() {
        let mut m = Menu::new(Kind::Presets, "bare\t无功能\t\t内置\t\na\t只看\t\t\t\nb\t名字很长的一张😀\t\t默认 · 当前会话\t*\n".replace('*', NOW), tx::NO_MATCH);
        m.hint = tx::PRESET_HINT;
        m.sel = 1;
        let mut line = Line::new();
        let mut row = |m: &Menu, r| {
            m.draw(&Geo::of(80, 40), r, 7, &mut line);
            line.text.trim_end_matches([' ', '│', '─', '╮', '╯']).to_owned()
        };
        assert_eq!([0, 2, 3, 4, 6].map(|r| row(&m, r)), [" ╭─ 预设", " │  无功能  内置", " │❯ 只看", " │● 名字很长的一张😀  默认 · 当前会话", " ╰─ Enter 设默认 · s 只切换 · 空格 详情 · e 编辑 · a 新建 · d 删除 · Esc 关闭"]);
        // 问删不删的话在提示里，下边框不变。
        m.ask = 1;
        assert!(row(&m, 6).ends_with("d 删除 · Esc 关闭"));
    }

    /// 下边框写的按键跟着操作方式，也跟着配置；正在搜索的，标题里写着搜索的字。
    #[test]
    fn the_border_names_the_keys_that_work() {
        let _back = opt::Back;
        let edges = |kind, typed: &str, typing: bool| {
            let mut m = Menu::new(kind, "a/一\t\t\t\t\n".into(), tx::NO_MATCH);
            (m.typed, m.typing) = (typed.into(), m.typing || typing);
            m.filter();
            let mut line = Line::new();
            [0, 2].map(|row| {
                m.draw(&Geo::of(80, 20), row, 3, &mut line);
                line.text.trim_matches([' ', '─', '╭', '╮', '╰', '╯']).to_string()
            })
        };
        let sessions = |typed, typing| edges(Kind::Sessions, typed, typing);
        assert_eq!(sessions("", false), ["会话  1 个", "/ 搜索 · j/k 选择 · Enter 切换 · 空格 勾选 · Ctrl+D 删除 · Esc 关闭"]);
        assert_eq!(sessions("", true), ["会话  1 个 · 搜索：▏", "输入以搜索 · Ctrl+J/K 选择 · Enter 完成 · Esc 取消"]);
        assert_eq!(sessions("一", false), ["会话  1 个 · 搜索：一", "/ 搜索 · j/k 选择 · Enter 切换 · 空格 勾选 · Ctrl+D 删除 · Esc 关闭"]);
        assert_eq!(edges(Kind::Models, "", false)[1], "/ 搜索 · j/k 选择 · Enter 设默认 · s 只切换 · Esc 关闭");
        assert_eq!(edges(Kind::Efforts, "", false)[1], "j/k 选择 · Enter 设默认 · s 只切换 · Esc 关闭");
        assert_eq!(opt::config(&[("keys.list_search", "ctrl+f"), ("keys.list_down", "n"), ("keys.list_up", "alt+n p")]), []);
        assert_eq!(sessions("", false)[1], "Ctrl+F 搜索 · n/Alt+N 选择 · Enter 切换 · 空格 勾选 · Esc 关闭", "按键改长了放不下，去掉靠后的「Ctrl+D 删除」");
        assert_eq!(edges(Kind::Models, "", false)[1], "Ctrl+F 搜索 · n/Alt+N 选择 · Enter 设默认 · s 只切换 · Esc 关闭");
        opt::MODE.set(0);
        // 打了字以后空格是搜索的字，提示里就没有它。
        assert_eq!(sessions("", false), ["会话  1 个", "↑/↓ 选择 · Enter 切换 · 空格 勾选 · Ctrl+D 删除 · Esc 关闭"]);
        assert_eq!(sessions("一", false), ["会话  1 个 · 搜索：一▏", "↑/↓ 选择 · Enter 切换 · Ctrl+D 删除 · Esc 关闭"]);
        assert_eq!(edges(Kind::Models, "", false)[1], "↑/↓ 选择 · Enter 设默认 · Ctrl+S 只切换 · Esc 关闭");
        // 80 列里哪一种都写得完。
        opt::config(&[]);
        for (lang, vim) in [("zh", 0), ("zh", 1), ("en", 0), ("en", 1)] {
            opt::LANGUAGE.set(tx::language(lang).unwrap());
            opt::MODE.set(vim);
            for (kind, hint) in [(Kind::Sessions, tx::SESSIONS_HINT), (Kind::Models, tx::SWITCH_HINT), (Kind::Models, tx::PICK_HINT), (Kind::Presets, tx::PRESET_HINT), (Kind::Presets, tx::PRESET_RESCUE_HINT), (Kind::Ask, tx::ASK_HINT)] {
                for typing in [false, true] {
                    let mut m = Menu::new(kind, String::new(), tx::NO_MATCH);
                    (m.hint, m.typing) = (hint, m.typing || typing && kind.finds());
                    let mut line = Line::new();
                    m.draw(&Geo::of(80, 20), 2, 3, &mut line);
                    assert!(!line.text.contains('…') && line.text.contains("Esc") && !line.text.contains('{'), "{}", line.text);
                    assert!(kind != Kind::Sessions || vim == 1 && typing || line.text.contains("Ctrl+D"), "{}", line.text);
                }
            }
        }
    }

    /// 由命令打开的列表上下各空一行，放不下全部的时候不空；命令列表、输入历史一直不空。露出来的条数、翻页都照空掉以后的算。
    #[test]
    fn a_list_opened_by_a_command_has_room_to_breathe() {
        let _back = opt::Back;
        let all: String = (0..12).map(|i| format!("{i}\t第 {i} 条😀\t\t\t\n")).collect();
        let mut line = Line::new();
        // 有预览的两种，见 `peek.rs`。
        for kind in [Kind::Commands, Kind::Sessions, Kind::Models, Kind::Presets, Kind::Efforts, Kind::Status, Kind::Help] {
            for (n, room) in (0..=12).flat_map(|n| (0..30).map(move |room| (n, room))) {
                let mut m = Menu::new(kind, all.split_inclusive('\n').take(n).collect(), tx::NO_MATCH);
                let most = match kind {
                    Kind::Commands => 5,
                    k if k.shows() => 99,
                    _ => 10,
                };
                let (rows, high) = (n.clamp(1, most), m.height(room));
                let air = kind != Kind::Commands && rows + 4 <= room as usize;
                let want = if room < 3 { 0 } else { (rows + if air { 4 } else { 2 }).min(room as usize) };
                assert_eq!((high as usize, m.inside(high)), (want, want.saturating_sub(if air { 4 } else { 2 })), "第 {} 种，{n} 条，{room} 行", kind as u8);
                if high == 0 {
                    continue;
                }
                // 一条一条走过去，每一帧里：空的两行在两头，别的行都有字，选中的露着。
                for _ in 0..=n {
                    let shown: Vec<String> = (1..high - 1).map(|row| (m.draw(&Geo::of(60, 30), row, high, &mut line), line.text.trim_matches([' ', '│']).to_owned()).1).collect();
                    let blank: Vec<usize> = (0..shown.len()).filter(|&i| shown[i].is_empty()).collect();
                    assert_eq!(blank, if air { vec![0, shown.len() - 1] } else { vec![] }, "第 {} 种，{n} 条，{room} 行：{shown:?}", kind as u8);
                    assert!(n == 0 || kind.shows() || shown.iter().any(|l| l.starts_with('❯') && l.contains(&format!("第 {} 条", m.key()))), "{shown:?}");
                    if kind.shows() { m.roll(1, room) } else if m.sel + 1 < n || !kind.stops() { m.step(true) }
                }
            }
        }
    }

    /// 放不下的按键说明整条去掉，从后往前；怎么确定、怎么关一直写着，直到只剩它们还放不下。
    #[test]
    fn hints_that_do_not_fit_leave_whole() {
        let _back = opt::Back;
        let mut line = Line::new();
        for (lang, vim) in [("zh", 0), ("zh", 1), ("en", 0), ("en", 1)] {
            opt::LANGUAGE.set(tx::language(lang).unwrap());
            opt::MODE.set(vim);
            for (kind, hint) in [(Kind::Sessions, tx::SESSIONS_HINT), (Kind::Models, tx::PICK_HINT), (Kind::Presets, tx::PRESET_HINT), (Kind::Jump, tx::JUMP_HINT), (Kind::Status, tx::STATUS_HINT), (Kind::Help, tx::HELP_HINT)] {
                let mut m = Menu::new(kind, "a/一\t\t\t\t\n".into(), tx::NO_MATCH);
                m.hint = hint;
                let mut at = |w| {
                    m.draw(&Geo::of(w, 20), 2, 3, &mut line);
                    assert!(text::width(&line.text) <= w as usize, "{}", line.text);
                    line.text.trim_matches([' ', '─', '╰', '╯']).to_owned()
                };
                let all = at(200);
                let whole: Vec<&str> = all.split(" · ").collect();
                let must: Vec<&str> = whole.iter().enumerate().filter(|(i, k)| k.starts_with("Enter") || i + 1 == whole.len()).map(|(_, k)| *k).collect();
                let least = text::width(&must.join(" · "));
                for w in 20..=100 {
                    let (got, room) = (at(w), Geo::of(w, 20).box_w as usize - 5);
                    if least > room {
                        assert!(got.contains('…'), "{w}：{got}");
                        continue;
                    }
                    // 留下的照原来的先后，一条不缺一半；去掉的是靠后的，再多留一条就放不下。
                    let kept: Vec<&str> = got.split(" · ").collect();
                    let gone: Vec<usize> = (0..whole.len()).filter(|&i| !kept.contains(&whole[i])).collect();
                    assert_eq!(kept, whole.iter().enumerate().filter(|(i, _)| !gone.contains(i)).map(|(_, k)| *k).collect::<Vec<_>>());
                    assert!(must.iter().all(|k| kept.contains(k)) && text::width(&got) <= room, "{w}：{got}");
                    if let Some(&first) = gone.first() {
                        assert!((first..whole.len()).all(|i| gone.contains(&i) || must.contains(&whole[i])), "{w}：{got}");
                        assert!(text::width(&got) + text::width(whole[first]) + 3 > room, "{w}：{got} 还放得下 {}", whole[first]);
                    }
                }
            }
        }
    }

    /// 会话的名字是亮的，时间是暗的，贴着框里的字右边那一列；窄得放不下的截掉，不出框。命令列表、`/model` 的说明不靠右。
    #[test]
    fn times_line_up_on_the_right() {
        let mut line = Line::new();
        let all = "a\t短\t\t刚才\t\nb\t名字很长很长很长很长很长很长很长很长很长很长很长，结尾是表情😀\t\t12 分钟前\t\nc\t没有时间\t\t\t\n";
        for (kind, tick) in [(Kind::Sessions, false), (Kind::Sessions, true), (Kind::Commands, false), (Kind::Models, false)] {
            // 会话的右边写着怎么样了，再是多久以前。
            let all = if kind == Kind::Sessions { all.replace("\t\t", "\t0 \t") } else { all.to_string() };
            let mut m = Menu::new(kind, all, tx::NO_MATCH);
            m.sel = 1;
            if tick { m.tick() }
            for w in 20..=200 {
                let (g, high) = (Geo::of(w, 30), m.height(20));
                let end = (g.text_x + g.text_w) as usize;
                for (i, time) in [(0, "刚才"), (2, "")] {
                    m.draw(&g, (high - m.inside(high) as u16) / 2 + i, high, &mut line);
                    assert_eq!(text::width(&line.text), (g.box_x + g.box_w) as usize, "{w}：{}", line.text);
                    let of = |role| {
                        let from = [0].into_iter().chain(line.spans.iter().map(|s| s.0));
                        line.spans.iter().zip(from).filter(|(s, _)| s.1 == Sty::of(role)).map(|(s, from)| &line.text[from as usize..s.0 as usize]).collect::<String>()
                    };
                    let timed = kind == Kind::Sessions;
                    // 会话的右边还写着怎么样了，窗口再宽一些才放得下。
                    if w >= if kind == Kind::Sessions { 50 } else { 40 } && !time.is_empty() {
                        let at = line.text.find(time).unwrap();
                        assert_eq!(text::width(&line.text[..at]) + 4 == end, timed || end < 24, "第 {} 种，{w}：{}", kind as u8, line.text);
                        assert!(of(if matches!(kind, Kind::Commands | Kind::Sessions) { Role::Faint } else { Role::Dim }).contains(time), "{w}");
                    }
                    if kind != Kind::Commands {
                        assert!(of(Role::Text).contains(['短', '没'][i as usize / 2]), "{w}：{}", line.text);
                    }
                }
            }
        }
    }

    /// 搜到的字标出来：每个词的字照先后都标上，别的不标；选中的那一条只有它们加粗。字散在供应商、窗口里，名字里又连着的，散着的不标。
    #[test]
    fn letters_that_match_the_search_stand_out() {
        let mut line = Line::new();
        // 标上的字、一整行；`picked` 是看选中的那一条。
        let mut marks = |m: &Menu, w: u16, picked: bool| {
            let (g, high) = (Geo::of(w, 30), m.height(20));
            let i = if picked { m.sel } else { (m.sel + 1) % m.rows.len() } as u16;
            m.draw(&g, (high - m.inside(high) as u16) / 2 + i, high, &mut line);
            assert_eq!(text::width(&line.text), (g.box_x + g.box_w) as usize, "{}", line.text);
            let from = [0].into_iter().chain(line.spans.iter().map(|s| s.0));
            let hit = |s: Sty| if picked { s.attr & BOLD > 0 } else { s == Sty::of(Role::Accent).with(BOLD) };
            assert!(picked || line.spans.iter().all(|s| hit(s.1) == (s.1.attr & BOLD > 0)));
            (line.spans.iter().zip(from).filter(|(s, _)| hit(s.1)).map(|(s, from)| &line.text[from as usize..s.0 as usize]).collect::<Vec<_>>().join("|"), line.text.clone())
        };
        let find = |kind, all: &str, typed: &str| {
            let mut m = Menu::new(kind, all.into(), tx::NO_MATCH);
            m.typed.push_str(typed);
            m.filter();
            m
        };
        let models = "deep/deepseek-v4-pro\t\t\t · 200k\t\nopen/deepseek-flash\t\t\t · 100k\t\n";
        for (typed, picked, other) in [("deep", "deep", "deep"), ("DEEP seek", "deepseek", "deepseek"), ("dsf", "d|s|f", ""), ("open", "open", ""), ("200", "", ""), ("", "deepseek-v4-pro", "")] {
            let m = find(Kind::Models, models, typed);
            if m.is_empty() { continue }
            let (got, said) = marks(&m, 100, true);
            // 名字、供应商的编号都对得上的，两处都标。
            assert!(got.split('|').collect::<String>().contains(&picked.replace('|', "")), "{typed}：{got}，{said}");
            if m.rows.len() > 1 && !other.is_empty() {
                assert!(marks(&m, 100, false).0.contains(other), "{typed}");
            }
        }
        assert_eq!(marks(&find(Kind::Models, "opr/x-pro\t\t\t · 1k\t\n", "pro"), 100, true).0, "pro");
        assert_eq!(marks(&find(Kind::Models, "opr/x-pro\t\t\t · 1k\t\n", "opr"), 100, true).0, "opr");
        // 标的是最像的那一处，前面散着的不标。
        assert_eq!(marks(&find(Kind::Sessions, "1\ta 和 b，后面是 ab 了😀\t\t\t\n", "ab"), 100, true).0, "ab");
        let two = "1\t修 a.rs 的 bug😀，结尾是中文\t\t刚才\t\n2\t修了 b.rs 又改 a\u{301}bc👨‍👩‍👧\t\t1 天前\t\n";
        for w in 20..=200 {
            for (typed, want) in [("修 rs", "修|rs"), ("RS", "rs"), ("rs 修", "修|rs"), ("修.", "修")] {
                let m = find(Kind::Sessions, two, typed);
                for picked in [true, false] {
                    let (got, said) = marks(&m, w, picked);
                    // 截掉的没有得标；露全了的一个不少。
                    assert!(want.starts_with(&got) || got.is_empty(), "{typed}，{w}：{got}，{said}");
                    assert!(got == want || said.contains('…'), "{typed}，{w}：{got}，{said}");
                }
            }
        }
        // 一个「字」由几个字符拼成的，标就标整个。
        assert_eq!(marks(&find(Kind::Sessions, two, "👩"), 100, true).0, "👨‍👩‍👧");
        // 命令列表是照开头弹出来的，不标。
        assert!(marks(&Menu::commands("mo", false), 100, true).0.starts_with("/model"));
    }

    /// 搜的字是亮的，正在打字的时候后面有光标，多长都露着；完成了搜索就没有。
    #[test]
    fn the_search_shows_where_the_typing_goes() {
        let _back = opt::Back;
        let mut line = Line::new();
        for vim in [0, 1] {
            opt::MODE.set(vim);
            for kind in [Kind::Sessions, Kind::Models] {
                for (typed, typing) in [("", false), ("", true), ("修 rs😀", true), ("修 rs😀", false), (&*"很长的内容".repeat(60), true)] {
                    let mut m = Menu::new(kind, "1/一\t一\t\t\t\n".into(), tx::NO_MATCH);
                    m.typed.push_str(typed);
                    m.typing = typing;
                    let shown = !typed.is_empty() || typing && vim == 1;
                    for w in 20..=200 {
                        let g = Geo::of(w, 30);
                        m.draw(&g, 0, 5, &mut line);
                        assert_eq!(text::width(&line.text), (g.box_x + g.box_w) as usize, "{}", line.text);
                        let from = [0].into_iter().chain(line.spans.iter().map(|s| s.0));
                        let spans: Vec<_> = line.spans.iter().zip(from).map(|(s, from)| (&line.text[from as usize..s.0 as usize], s.1)).collect();
                        assert!(line.text.ends_with(" ─╮") || line.text.ends_with("──╮"), "{}", line.text);
                        assert_eq!(spans.iter().filter(|s| *s == &("▏", Sty::of(Role::Accent))).count(), (shown && typing) as usize, "{w}：{}", line.text);
                        assert_eq!(line.text.contains("搜索："), shown && w >= 60 || shown && line.text.contains("搜索："), "{w}：{}", line.text);
                        if w >= 60 && shown && typed.len() < 20 {
                            let (at, tail) = (line.text.find("搜索：").unwrap() + 9, if typing { "▏ ─" } else { " ─" });
                            assert!(line.text[at..].starts_with(&[typed, tail].concat()), "{}", line.text);
                            assert!(typed.is_empty() || spans.iter().any(|s| s.0.starts_with(typed) && s.1 == theme::TEXT), "{}", line.text);
                        }
                    }
                }
            }
        }
    }

    /// 能在后面写东西的命令，写的是什么跟在名字后面，更暗；补全、选中的还是命令的名字，搜不到它。
    #[test]
    fn commands_name_what_they_take() {
        let _back = opt::Back;
        let mut line = Line::new();
        for (lang, all) in [("zh", ["[<预设名>]", "[<模型名>]", "[<档位>]", "[[<间隔>] <要做的事> | off]", "[<大小> | default]"]), ("en", ["[<preset>]", "[<model>]", "[<level>]", "[[<interval>] <prompt> | off]", "[<size> | default]"])] {
            opt::LANGUAGE.set(tx::language(lang).unwrap());
            for (name, takes) in [("new", all[0]), ("preset", all[0]), ("model", all[1]), ("effort", all[2]), ("loop", all[3]), ("context", all[4]), ("compact", ""), ("undo", "")] {
                let m = Menu::commands(name, false);
                assert_eq!(m.key(), name);
                for w in 20..=200 {
                    m.draw(&Geo::of(w, 20), 1, 3, &mut line);
                    assert!(text::width(&line.text) <= w as usize, "{}", line.text);
                    if w < 60 {
                        continue;
                    }
                    let want = if takes.is_empty() { format!("❯ /{name} ") } else { format!("❯ /{name} {takes} ") };
                    assert!(line.text.contains(&want), "{lang}，{w}：{}", line.text);
                    let from = [0].into_iter().chain(line.spans.iter().map(|s| s.0));
                    let spans: Vec<_> = line.spans.iter().zip(from).map(|(s, from)| (line.text[from as usize..s.0 as usize].trim(), s.1)).collect();
                    assert!(spans.iter().any(|s| s.0 == format!("/{name}") && s.1.attr & BOLD > 0), "{spans:?}");
                    assert!(takes.is_empty() || spans.iter().any(|s| s.0.starts_with(takes) && s.1.attr & BOLD == 0), "{spans:?}");
                }
            }
        }
        opt::LANGUAGE.set(tx::language("zh").unwrap());
        assert!(Menu::commands("预设名", false).is_empty());
        // 没选中的：后面的比名字暗。
        let mut m = Menu::commands("", false);
        m.step(true);
        m.draw(&Geo::of(100, 30), 1, 7, &mut line);
        let end = |what: &str| (line.text.find(what).unwrap() + what.len()) as u32;
        assert!(line.spans.contains(&(end("/new"), Sty::of(Role::Dim))) && line.spans.contains(&(end("[<预设名>]"), Sty::of(Role::Faint))), "{:?}", line.spans);
    }

    /// 当前用着的那一项，前面的记号是强调色；选中的时候整行一个颜色。勾上的是警示色，和待办的方框不是一个符号。
    #[test]
    fn marks_have_their_own_colour() {
        let mut line = Line::new();
        let mut at = |m: &Menu, i: u16| {
            let high = m.height(20);
            m.draw(&Geo::of(100, 30), (high - m.inside(high) as u16) / 2 + i, high, &mut line);
            let from = [0].into_iter().chain(line.spans.iter().map(|s| s.0));
            let got = line.spans.iter().zip(from).map(|(s, from)| (line.text[from as usize..s.0 as usize].trim().to_owned(), s.1));
            got.filter(|x| ["●", "✓", "❯"].contains(&&*x.0)).collect::<Vec<_>>()
        };
        for kind in [Kind::Models, Kind::Presets, Kind::Efforts] {
            let mut m = Menu::new(kind, format!("a\t甲\t\t\t{NOW}\nb\t乙\t\t\t\n"), tx::NO_MATCH);
            assert_eq!(at(&m, 0), [("●".into(), tint(true, Sty::of(Role::Accent)))]);
            m.step(true);
            assert_eq!((at(&m, 0), at(&m, 1)), (vec![("●".into(), Sty::of(Role::Accent))], vec![("❯".into(), tint(true, Sty::of(Role::Text)))]));
        }
        let mut m = Menu::new(Kind::Sessions, "a\t甲\t\t\t \nb\t乙\t\t\t \n".into(), tx::NO_MATCH);
        m.tick();
        m.step(true);
        assert_eq!(at(&m, 0), [("✓".into(), Sty::of(Role::Warn))]);
    }

    /// 勾上的记号跟着那一条走：搜索、恢复全部都不丢，筛掉了的也算在要删的里面。去掉几条以后，选中的还是原来那一条；它也没了的，是它下面的
    /// 那一条。
    #[test]
    fn ticks_stay_with_their_rows() {
        let all = "1\t甲 ab\t0 \t刚才\t \n2\t乙 abc+\t0 \t1 天前\t \n3\t丙 x😀\t0 \t1 天前\t \n4\t丁 ab\t0 \t1 天前\t \n";
        let mut m = Menu::new(Kind::Sessions, all.into(), tx::NO_MATCH);
        let rows = |m: &Menu| {
            let (mut line, high) = (Line::new(), m.height(6));
            (0..high).map(|row| {
                m.draw(&Geo::of(50, 20), row, high, &mut line);
                assert_eq!(text::width(&line.text), 49, "{:?}", line.text);
                line.text.trim_matches([' ', '─', '╭', '╮', '╰', '╯', '│']).split_whitespace().collect::<Vec<_>>().join(" ")
            }).filter(|l| !l.is_empty()).collect::<Vec<_>>()
        };
        let keys = "/ 搜索 · j/k 选择 · Enter 切换 · Esc 关闭";
        assert_eq!(m.doomed(), ["1"], "没有勾的，是选中的那一条");
        m.typed = "没有这个".into();
        m.filter();
        m.tick();
        assert_eq!((m.doomed().len(), m.ticked), (0, 0), "搜不到东西，也没有勾的，没有可删的");
        m.seek(false);
        assert_eq!(rows(&m), ["会话 4 个", "❯ 甲 ab #1 未打开 · 刚才", "乙 abc+ #2 未打开 · 1 天前", "丙 x😀 #3 未打开 · 1 天前", "丁 ab #4 未打开 · 1 天前", keys]);
        m.tick();
        m.sel = 2;
        m.tick();
        assert_eq!(m.doomed(), ["1", "3"]);
        assert_eq!(rows(&m), ["会话 4 个 · 已选 2", "✓ 甲 ab #1 未打开 · 刚才", "乙 abc+ #2 未打开 · 1 天前", "❯ ✓ 丙 x😀 #3 未打开 · 1 天前", "丁 ab #4 未打开 · 1 天前", keys]);
        // 再勾一次就不勾了；搜索只剩两条，勾着的还在。
        m.tick();
        m.sel = 3;
        m.tick();
        m.typed = "乙".into();
        m.filter();
        assert_eq!((m.key(), m.doomed(), m.ticked), ("2", vec![], 2), "勾着的都筛掉了：不删，也不改成删选中的那一条");
        // 只删搜到的里勾着的，另一个还勾着。
        m.typed = "丁".into();
        m.filter();
        assert_eq!(m.doomed(), ["4"]);
        m.ask = 1;
        let asked = |m: &Menu| m.question().map(|t| t.text);
        assert_eq!((asked(&m).unwrap().as_str(), &*rows(&m)[2]), ("再按一次 Ctrl+D 删除「丁 ab」", keys), "弹在上面，底边照旧");
        m.ask = 0;
        assert_eq!(asked(&m), None);
        // 搜不到东西：空格什么都不勾，也没有可删的。
        m.typed = "没有这个".into();
        m.filter();
        m.tick();
        assert_eq!((m.key(), m.doomed(), m.ticked), ("", vec![], 2));
        m.seek(false);
        assert_eq!(m.doomed(), ["1", "4"]);
        // 选中的回到搜索以前的那一条。
        assert_eq!(rows(&m), ["会话 4 个 · 已选 2", "✓ 甲 ab #1 未打开 · 刚才", "乙 abc+ #2 未打开 · 1 天前", "丙 x😀 #3 未打开 · 1 天前", "❯ ✓ 丁 ab #4 未打开 · 1 天前", keys]);
        // 问的那一句：几个的写个数，一个的写标题。
        m.ask = 1;
        assert_eq!(asked(&m).unwrap(), "再按一次 Ctrl+D 删除 2 个会话");
        m.sel = 2;
        m.without(&["1"].map(uid));
        assert_eq!((m.sel, m.key(), m.doomed(), m.ask), (1, "3", vec!["4".to_string()], 0));
        m.ask = 3;
        assert_eq!(asked(&m).unwrap(), "再按一次 Ctrl+D 删除「丁 ab」");
        // 选中的和勾着的都没了：下面没有别的，是最后一条。
        m.without(&["1", "3", "4"].map(uid));
        assert_eq!((m.sel, m.key(), m.doomed()), (0, "2", vec!["2".to_string()]));
        assert_eq!(rows(&m)[..2], ["会话 1 个", "❯ 乙 abc+ #2 未打开 · 1 天前"]);
        m.without(&["2"].map(uid));
        assert_eq!((m.doomed().len(), rows(&m)[1].as_str()), (0, "没有其他会话"));
        m.tick();
        assert!(m.doomed().is_empty() && m.ticked == 0);
    }

    /// 有连着对上的，就不列字散着的；越挨着、越在词头、越靠前的越前（同旧版）。
    #[test]
    fn scattered_letters_are_listed_only_when_nothing_has_them_together() {
        let ids = ["go/tidepool-alpha-free relay", "go/deepseek-v4.1-flash", "go/glm-5-flash-x", "go/f-l-a-s-h", "x/fallas-h", "x/flash", "x/newflash"];
        let mut m = Menu::new(Kind::Models, String::new(), tx::NO_MATCH);
        m.fill(ids.map(|id| format!("{id}\t{}\t\t说明😀\t\n", id.split_once('/').unwrap().1)).concat() + "openrouter/\topenrouter\t\t正在加载\t-\n", "");
        for (typed, want) in [
            ("flash", &["x/flash", "go/glm-5-flash-x", "go/deepseek-v4.1-flash", "x/newflash", "go/f-l-a-s-h"][..]),
            // 一个词散着的，别的词还是要连着。
            ("flash dpsk", &["go/deepseek-v4.1-flash"]),
            ("flsh go", &["go/f-l-a-s-h", "go/glm-5-flash-x", "go/deepseek-v4.1-flash"]),
            ("fsh", &["go/f-l-a-s-h", "x/flash", "go/glm-5-flash-x", "x/fallas-h", "go/deepseek-v4.1-flash", "x/newflash"]),
            ("openr", &["openrouter/"]),
            ("opentr", &["openrouter/"]),
        ] {
            m.typed = typed.into();
            m.filter();
            assert_eq!((0..m.rows.len()).map(|i| m.cell(i, KEY)).collect::<Vec<_>>(), want, "{typed}");
        }
        // 说一家怎么了的不算一个模型。
        let mut line = Line::new();
        m.draw(&Geo::of(60, 20), 0, 3, &mut line);
        assert!(line.text.starts_with(" ╭─ 模型  0 个 · 搜索：opentr ─"), "{:?}", line.text);
    }

    /// 每一种会话各写什么记号、右边写什么：没有做完的是正文里「已暂停」的那一个，出错停下的是步骤出错的那一个；没有开着、开着又没有事的不写记号。
    #[test]
    fn every_state_of_a_session_has_its_own_mark_and_words() {
        let said = |live: u8| (icon_of(live, 0), tx::LIVE.at((live - CLOSED) as usize).get());
        assert_eq!(said(CLOSED), ((' ', Role::Text), "未打开"));
        assert_eq!(said(IDLE), ((' ', Role::Text), "在后台"));
        assert_eq!(said(BUSY_ELSEWHERE - 1), ((' ', Role::Text), "已在其他窗口打开"));
        assert_eq!(said(HALTED), (('▣', Role::Dim), "已暂停"));
        assert_eq!(said(UNSEEN), (('●', Role::Accent), "已完成"));
        assert_eq!(said(FAILED), (('✗', Role::Error), "出错"));
        assert_eq!((tx::LIVE.at((FAILED - CLOSED) as usize).get(), FAILED - CLOSED), ("出错", 7));
    }

    /// 会话的那一行：行首只写一个记号，有事在运行的转圈，运行完了还没有看过的是圆点，当前的是箭头，前面的盖住后面的，选中了也写着；右边写在哪里
    /// 开着、多久以前，当前的那一个不写。换记号的时候别的字不动，几个字放不下的时候定时的记号留得住。
    #[test]
    fn a_session_shows_how_it_is_going_in_front_and_on_the_right() {
        let _back = opt::Back;
        assert_eq!(opt::config(&[("icon.spinner", "xy"), ("icon.current_session", ">"), ("icon.unseen_session", "*")]), []);
        let ids = ["a1", "a2", "a3", "a4", "a5", "a6", "a7"];
        let all: String = ids.iter().zip(["H ", "hw", "6 ", "2w", "4 ", "3 ", "0w"]).map(|(id, live)| format!("{id}\t会话 {id}😀\t{live}\t3 分钟前\t \n")).collect();
        let mut m = Menu::new(Kind::Sessions, all, tx::NO_MATCH);
        let rows = |m: &Menu, w: u16| {
            let (g, h) = (Geo::of(w, 30), m.height(20));
            let mut line = Line::new();
            (2..h - 2).map(|r| {
                m.draw(&g, r, h, &mut line);
                assert_eq!(text::width(&line.text), w as usize - 1, "{}", line.text);
                line.text.trim_matches([' ', '│']).split("  ").filter(|s| !s.is_empty()).map(str::trim).collect::<Vec<_>>().join("|")
            }).collect::<Vec<_>>()
        };
        let want = ["x 会话 a1😀|#a1", "> 会话 a2😀|#a2|◷", "* 会话 a3😀|#a3|已完成 · 3 分钟前", "x 会话 a4😀|#a4|◷ 在后台运行中 · 3 分钟前", "x 会话 a5😀|#a5|在其他窗口运行中 · 3 分钟前", "会话 a6😀|#a6|已在其他窗口打开 · 3 分钟前", "会话 a7😀|#a7|◷ 未打开 · 3 分钟前"];
        assert_eq!(rows(&m, 80), want);
        assert!(m.spins(m.height(20)));
        m.frame = 3;
        m.sel = 5;
        let got = rows(&m, 80);
        assert_eq!((&*got[0], &*got[5]), ("y 会话 a1😀|#a1", "❯ 会话 a6😀|#a6|已在其他窗口打开 · 3 分钟前"));
        // 换一个：长短不变；没有列着的、和原来一样的都不算变。
        assert!(m.mark("a4", [UNSEEN, b' ']) && !m.mark("a4", [UNSEEN, b' ']) && !m.mark("会话", [IDLE, b' ']) && m.mark("a1", [HERE, b' ']));
        let got = rows(&m, 80);
        assert_eq!((&*got[0], &*got[3], &*got[4]), ("> 会话 a1😀|#a1", "* 会话 a4😀|#a4|已完成 · 3 分钟前", "y 会话 a5😀|#a5|在其他窗口运行中 · 3 分钟前"));
        assert_eq!((m.key(), m.rows.len()), ("a6", 7));
        // 转着圈的滚到了外面，就不用再转。
        assert_eq!(opt::config(&[("tui.session_rows", "2")]), []);
        m.sel = 6;
        // 用滚轮滚回来的，选中的还在外面，照露着的几条算。
        m.point(&Geo::of(80, 30), (0, 0), m.height(20), -2);
        assert!(m.sel == 6 && m.spins(m.height(20)));
        m.unpin();
        assert!(!m.spins(m.height(20)) && m.mark("a5", [CLOSED, b' ']));
        // 窗口窄了，名字先让，再去掉短编号：写在右边的一个字不少。连它们也放不下了才从后往前裁。
        assert_eq!(rows(&m, 54), ["会话 a6…|#a6|已在其他窗口打开 · 3 分钟前", "❯ 会话 a7…|#a7|◷ 未打开 · 3 分钟前"]);
        assert_eq!(rows(&m, 53), ["会话 a6😀|已在其他窗口打开 · 3 分钟前", "❯ 会话 a7😀|◷ 未打开 · 3 分钟前"]);
        assert_eq!(rows(&m, 43), ["会话 a6… 已在其他窗口打开 · 3 分钟前", "❯ 会话 a7…|◷ 未打开 · 3 分钟前"]);
        assert!(rows(&m, 40)[0].contains(" 已在其他窗口打开 · 3") && rows(&m, 40)[1].ends_with("|◷ 未打开 · 3 分钟前"), "{:?}", rows(&m, 40));
    }

    /// 会话的列表一行一个，中间不夹别的（不写「最近」「近 7 天」这样的标题）。窗口多矮，选中的都看得见；高度和露出来的条数对得上。
    #[test]
    fn sessions_take_one_row_each_and_every_height_shows_the_selected_one() {
        let _back = opt::Back;
        for (max, count) in [(10, 10), (10, 25), (3, 5), (1, 4), (50, 8), (5, 1), (10, 0)] {
            opt::SESSION_ROWS.set(max);
            let all: String = (0..count).map(|i| format!("{i:02}\t第 {i} 个😀\t0 \t{i} 天前\t \n")).collect();
            let mut m = Menu::new(Kind::Sessions, all, tx::NO_MATCH);
            for (sel, room) in (0..count.max(1)).flat_map(|s| (3..30).map(move |r| (s, r))) {
                m.sel = sel;
                let (h, mut line) = (m.height(room), Line::new());
                let air = m.fit(h).1;
                assert_eq!((m.height(h), m.fit(h)), (h, m.fit(room)), "{count} {sel} {room}");
                assert!(h >= 3 && h <= room);
                let mut rows = Vec::new();
                for r in 1 + air..h - 1 - air {
                    m.draw(&Geo::of(60, 30), r, h, &mut line);
                    assert_eq!(text::width(&line.text), 59, "{}", line.text);
                    rows.push(line.text.trim_matches([' ', '│', '❯']).to_string());
                }
                if count == 0 {
                    assert_eq!(rows, ["无匹配项"]);
                    continue;
                }
                let ids: Vec<usize> = rows.iter().map(|l| l.split_once('#').unwrap().1[..2].parse().unwrap()).collect();
                assert!(ids.contains(&sel) && ids.is_sorted_by(|a, b| a + 1 == *b) && ids.len() == m.inside(h) && ids.len() <= max as usize, "{count} {sel} {room}：{rows:?}");
                assert!(rows.iter().zip(&ids).all(|(l, i)| l.starts_with(&format!("第 {i} 个😀")) && l.ends_with(&format!("未打开 · {i} 天前"))), "{rows:?}");
            }
        }
    }

    /// 屏幕上写着一条的那一行，点到的就是它；别的行（边框、空着的、问的那一句）什么都不是。选中以后别的行一个字都不挪。
    #[test]
    fn the_mouse_picks_the_row_it_is_on_and_nothing_moves() {
        let _back = opt::Back;
        let g = Geo::of(60, 40);
        for (kind, max, all) in [(Kind::Sessions, 10, 10), (Kind::Sessions, 10, 25), (Kind::Sessions, 1, 4), (Kind::Models, 10, 15), (Kind::Commands, 3, 5), (Kind::Ask, 10, 3), (Kind::Presets, 10, 0)] {
            opt::SESSION_ROWS.set(max);
            let mut m = Menu::new(kind, (0..all).map(|i| format!("k{i:02}\t第 {i:02} 个😀\t0 \t\t \n")).collect(), tx::NO_MATCH);
            if kind == Kind::Ask {
                m.about = tx::ASK.get().into();
                m.lay(&g, 30);
            }
            for (sel, room, by) in (0..all.max(1)).flat_map(|s| (3..30).flat_map(move |r| [-1, 0, 1].map(|by| (s, r, by)))) {
                (m.sel, m.pin) = (sel, None);
                let h = m.height(room);
                let rows = |m: &Menu| {
                    let (h, mut line) = (m.height(room), Line::new());
                    (0..h).map(|r| (m.draw(&g, r, h, &mut line), line.text.replace('❯', " ")).1).collect::<Vec<_>>()
                };
                m.point(&g, (0, 0), h, by);
                assert_eq!(m.height(room), h);
                let want = rows(&m);
                let mut hit = 0;
                for r in 0..h {
                    let was = m.sel;
                    let on = m.point(&g, (30, r), h, 0);
                    let key = want[r as usize].split_once("第 ").map(|l| format!("k{}", &l.1[..2]));
                    assert_eq!(on.then(|| m.key().to_string()), key, "{all} {sel} {room} {r}：{want:#?}");
                    assert!(on || m.sel == was);
                    assert_eq!(rows(&m), want, "{all} {sel} {room} {r}");
                    hit += on as usize;
                }
                assert_eq!(hit, m.inside(h).min(all));
                assert!(!m.point(&g, (g.box_x, 1), h, 0) && !m.point(&g, (g.box_x + g.box_w - 1, 1), h, 0));
            }
        }
        // 正停在上面的时候重写：多了、少了几条，指着的还是那一条。
        opt::SESSION_ROWS.set(5);
        let all = |from: usize| (from..40).map(|i| format!("k{i}\t第 {i} 个\t\t\t \n")).collect::<String>();
        let mut m = Menu::new(Kind::Models, all(20), tx::NO_MATCH);
        let h = m.height(20);
        assert!(m.point(&g, (30, 5), h, 3) || m.point(&g, (30, 5), h, 0));
        let (key, row) = (m.key().to_string(), m.sel - m.top(5));
        m.fill(all(10), &key);
        assert_eq!((m.key(), m.sel - m.top(5)), (&*key, row));
        // 会话的删了几条，也一样。
        let mut m = Menu::new(Kind::Sessions, all(10), tx::NO_MATCH);
        m.sel = 15;
        assert!(m.point(&g, (30, 5), h, 0));
        let (key, row) = (m.key().to_string(), m.sel - m.top(5));
        m.without(&["k10", "k11", "k12", "k13", "k14"].map(uid));
        assert_eq!((m.key(), m.sel - m.top(5)), (&*key, row));
        // 地方变小了，露不出那么多的，回到选中的那一条。
        assert!((m.top(2)..m.top(2) + 2).contains(&m.sel));
        // 只有两条的时候指着一条，又来了几条：框不跟着长高，不然指着的会往上挪；动了键盘才多露几条。
        let mut m = Menu::new(Kind::Models, all(38), tx::NO_MATCH);
        let h = m.height(20);
        assert!((1..h).any(|r| m.point(&g, (30, r), h, 0)));
        let key = m.key().to_string();
        m.fill(all(10), &key);
        assert_eq!((m.height(20), m.key(), m.sel - m.top(2)), (h, &*key, 0));
        m.step(false);
        assert_eq!(m.height(20), h + 3);
    }

    /// 名字、短编号、右边的几样：名字一列照全部会话里最长的；不在这里的工作目录写在前面，放不下的截开头，再放不下的不写；窗口窄了名字先让，至少
    /// 留 8 列。
    #[test]
    fn the_directory_gives_way_first_and_the_name_next() {
        let _back = opt::Back;
        let all = "019b3bbc-fd40-7000-8000-0000a1b2c3d4\t一个长一些的名字，说了好多的话😀\t0 ~/项目/甲乙\t3 分钟前\t \n019b3bbc-fd40-7000-8000-0000ffffffff\t短\th /别处\t刚才\t \n";
        let mut m = Menu::new(Kind::Sessions, all.into(), tx::NO_MATCH);
        let show = |m: &Menu, w: u16, want: &str| {
            let (h, mut line) = (m.height(20), Line::new());
            (2..h - 2).find_map(|r| {
                m.draw(&Geo::of(w, 20), r, h, &mut line);
                line.text.contains(want).then(|| line.text.trim_matches([' ', '│', '❯']).to_string())
            })
        };
        assert_eq!(show(&m, 100, "c3d4").unwrap(), "一个长一些的名字，说了好多的话😀  #a1b2c3d4          ~/项目/甲乙  未打开 · 3 分钟前");
        let here = show(&m, 100, "短").unwrap();
        assert!(here.starts_with(&format!("❱ 短{}#ffffffff ", " ".repeat(32))) && here.ends_with(" /别处"), "{here:?}");
        // 照字算出来的几条，对每一种宽度都成立。
        for w in 20..130 {
            let l = show(&m, w, "未").unwrap_or_default();
            let (g, said) = (Geo::of(w, 20), "未打开 · 3 分钟前");
            let full = g.text_w as usize >= 34 + 11 + 1 + text::width(said);
            assert!(!full || l.starts_with("一个长一些的名字，说了好多的话😀  #a1b2c3d4 ") && l.ends_with(said), "{w} {l}");
            if let Some(dir) = l.split("  ").find(|p| p.trim_start().starts_with('…')) {
                assert!("~/项目/甲乙".ends_with(dir.trim_start().trim_start_matches('…')) && full, "{w} {l}");
            }
        }
        // `/sessions` 后面写的：标题整个一样，或者编号的开头，只有一条的才算；大小写、标点、空格、表情不管。
        for (word, want) in [
            ("短", Some(1)), ("短😀。", Some(1)), ("一个长一些的名字说了好多的话", Some(0)), ("一个", None), ("#A1B2C3d4", Some(0)), ("a1b2", Some(0)), ("#a1b", None),
            ("c3d4", None), ("019b3bbc-fd40-7000-8000-0000a1b2c", Some(0)), ("019b3bbcfd407000800000 00ffff", Some(1)), ("019b3bbc", None), ("", None), ("#", None), ("😀", None),
        ] {
            assert_eq!(m.meant(word), want, "{word}");
        }
        // 照短编号找：连着四个字以上，大写的也认；再短的、别的几段里的都不算。
        for (typed, n) in [("a1b2", 1), ("C3D4", 1), ("a1b2c3d4", 1), ("ffff", 1), ("a1b", 0), ("a1c3", 0), ("019b3bbc", 0), ("7000", 0)] {
            m.typed = typed.into();
            m.filter();
            assert_eq!(m.rows.len(), n, "{typed}");
        }
    }

    /// 名字一列照露出来的几条里最长的，后面的对齐；放不下的截中间。正在用的一直写着 `icon.current`，选中的移开以后也看得出来。
    #[test]
    fn the_columns_line_up_and_the_one_in_use_stays_marked() {
        let all = "a/短\t\t\t · 1M\t*\na/anthropic/claude-haiku-4-5-20251001\tanthropic/claude-haiku-4-5-20251001\t\topenrouter · 200k\t\nb/\tb\t\t无法连接模型服务：一个很长很长的原因，两边都放不下它\t-\nc/一个比上面的都长得多的名字，不在露出来的几条里，不管它\t一个比上面的都长得多的名字，不在露出来的几条里，不管它\t\tc\t\n";
        let mut m = Menu::new(Kind::Models, String::new(), tx::NO_MATCH);
        m.fill(all.into(), "a/短");
        let show = |m: &Menu, w| {
            let mut line = Line::new();
            [1, 2, 3].map(|row| {
                m.draw(&Geo::of(w, 20), row, 5, &mut line);
                assert_eq!(text::width(&line.text), w as usize - 1, "{:?}", line.text);
                line.text.trim_end_matches('│').trim_end().to_string()
            })
        };
        let pad = |n| " ".repeat(n);
        let wide = |a, b| [format!(" │{a} 短{}a · 1M", pad(36)), format!(" │{b} anthropic/claude-haiku-4-5-20251001   openrouter · 200k"), format!(" │  b{}无法连接模型服务：一个很长很长的原…", pad(37))];
        assert_eq!(show(&m, 80), wide('●', ' '));
        m.step(true);
        assert_eq!(show(&m, 80), wide('●', '❯'));
        assert_eq!(show(&m, 40), [format!(" │● 短{}a · 1M", pad(19)), " │❯ anthropic…20251001   openrouter ·…".into(), format!(" │  b{}无法连接模型…", pad(20))]);
        m.sel = 3;
        assert!(show(&m, 80)[2].starts_with(" │❯ 一个比上面的都长得多的名字，不在露出来的几条里，不管它   c"));
    }
}
