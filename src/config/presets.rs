//! 预设那一页：列出几张，新建、编辑、删除都在上面盖一个窗，改一样当场存。`mi-config preset …` 只开其中一个窗。样子、按键照旧版。
//! 属于 config 层。

use crate::base::split::lean;
use super::*;
use crate::base::json;
use crate::core::preset::{BARE, FULL, KEYS, OLD_MEMORY, TOOL};
use servers::{SERVER, fit, servers};
use skills::SKILL;

#[path = "presets/rpc.rs"]
pub mod rpc;

/// 能开关的几样，照窗里的先后：在名单里的键、叫什么。加一样多写一行。`shell` 不在这里，它总是写明开着的；MCP 服务、技能不在这里，它们排在工具后面。
static ROWS: &[(&str, T)] = &[
    ("view", say::ON_VIEW),
    ("schedule_wakeup", say::ON_WAKEUP),
    ("sessions", say::ON_SESSIONS),
    ("send_message", say::ON_MESSAGE),
    ("subagent", say::ON_AGENT),
    ("jobs", say::ON_JOBS),
    ("session_usage", say::ON_USAGE),
    ("web", say::ON_WEB),
    ("env-time", say::ON_TIME),
    ("env-workdir", say::ON_WORKDIR),
    ("env-session", say::ON_SESSION),
    ("env-model", say::ON_MODEL),
    ("env-harness", say::ON_HARNESS),
    ("env-machine", say::ON_MACHINE),
    ("env-profile", say::ON_PROFILE),
    ("env-tool-guide", say::ON_GUIDE),
    ("memory", say::ON_MEMORY),
];
/// 两列之间空几列。
const APART: usize = 4;

/// 窗里的几组，照先后，也是应用那里的编号。前几组上面写着组名；最后一组是名单里写着、已经没有的。
const TOOLS: usize = 0;
const SERVERS: usize = 1;
const SKILLS: usize = 2;
const FACTS: usize = 3;
const MEMORY: usize = 4;
const GONE: usize = 5;
static GROUPS: [T; GONE] = [say::TOOLS, say::SERVERS, say::SKILLS, say::FACTS, say::ON_MEMORY];

/// 停着的那一张里的一样。
pub struct One {
    key: String,
    /// 叫什么；没有它了的就写它的键。
    name: String,
    on: bool,
    group: usize,
    /// 在配置里关掉了，这里打开也不能用。
    shut: bool,
}

#[derive(Default)]
pub struct Page {
    pub at: usize,
    pub names: Vec<String>,
    list: Vec<One>,
    /// 现在有的技能；开着窗的时候不再去找。
    skills: Vec<skills::One>,
    /// 窗里停在哪：0 是「名称」，`i` 是 `list` 的第 `i` 样，从 1 数起。
    here: usize,
    /// 只看，不能改。
    view: bool,
    /// 上一次画成了两列。
    two: bool,
    pub over: Option<Over>,
    /// 只开这一个窗，关了就离开。
    alone: bool,
    /// 停着的这一张是刚建的。
    made: bool,
}

pub enum Over {
    /// 停着的那一张开了什么。
    Sheet,
    /// 填名称：新建的（`true`）另开一个小窗，改名的在 `Sheet` 的「名称」那一行里填。中间是为什么收不下。
    Name(Input, String, bool),
    /// 问要不要删掉停着的那一张：停在「删除」上；是不是从 `Sheet` 来的。
    Drop(bool, bool),
}

/// 新会话用的那一张；没有设的是全部功能。
#[lean]
pub fn usual(c: &Conf) -> String {
    Some(preset::name(&c.preset)).filter(|name| !name.is_empty()).unwrap_or(FULL.into())
}

/// 配置 `text` 里能用的几张，自带的在前。
#[lean]
pub fn usable(text: &str) -> Vec<String> {
    let mut names = preset::names(text);
    names.retain(|n| preset::find(n, text).is_some());
    names
}

/// 配置里叫 `name` 的那一张的 `item`（前面带点）。名称里两种引号都有的写不出来。
#[cold]
fn key(name: &str, item: &str) -> Option<String> {
    Some(["presets.", &edit::word(name)?, item].concat())
}

/// 记忆在旧版里起初用的键：改了记忆这一样，它就不能还写着。
#[cold]
fn old(name: &str) -> Option<String> {
    key(name, &[".features.", OLD_MEMORY].concat())
}

/// 新建的一张：全部打开。`shell` 写明开着：旧版里 `unlisted` 不管它。
#[cold]
fn made(text: &str, name: &str) -> Option<String> {
    flip_all(text, name, true, &[])
}

/// 开关一样。环境信息、记忆没有写的就是开着，所以只写关掉的；这个程序没有的，从名单里去掉。
#[lean]
fn flip(text: &str, name: &str, one: &One) -> Option<String> {
    let val = match (one.group, one.on) {
        (TOOLS | SERVERS | SKILLS, false) => "true",
        (..GONE, true) => "false",
        _ => "",
    };
    let text = if one.key == "memory" { &edit::set(text, &old(name)?, "") } else { text };
    Some(edit::set(text, &key(name, &[".features.", &edit::word(&one.key)?].concat())?, val))
}

/// `list` 里的全部打开，或者全部关闭。已经没有的几样照旧；`shell` 不在窗里，关着的也照旧，不然打开了没有人知道。
#[lean]
fn flip_all(text: &str, name: &str, on: bool, list: &[One]) -> Option<String> {
    let shell = if preset::find(name, text).is_some_and(#[cold] |raw| preset::denied(preset::off(&raw), "shell")) { "false" } else { "true" };
    let mut out = edit::set(&edit::set(text, &old(name)?, ""), &key(name, ".unlisted")?, if on { "\"on\"" } else { "\"off\"" });
    for (i, item) in KEYS.lines().enumerate() {
        let val = if item == "shell" { shell } else if !on && i < TOOL as usize { "false" } else { "" };
        out = edit::set(&out, &key(name, &[".features.", item].concat())?, val);
    }
    // MCP 服务、技能没有写的照 `unlisted`。
    for one in list.iter().filter(|x| matches!(x.group, SERVERS | SKILLS)) {
        out = edit::set(&out, &key(name, &[".features.", &one.key].concat())?, "");
    }
    Some(out)
}

/// 改名：每一项挪到新的名称下面，不认识的也带上；新会话默认用它的，默认跟着改。挪出来的和原来的不一样的不算。
#[lean]
fn renamed(text: &str, old: &str, new: &str) -> Option<String> {
    let was = preset::find(old, text)?;
    let mut out = edit::moved(text, &key(old, "")?, &key(new, "")?);
    if edit::get(text, conf::DEFAULT).as_deref() == Some(old) {
        out = edit::set(&out, conf::DEFAULT, &edit::quote(new)?);
    }
    let made = preset::find(new, &out)?;
    // 名称后面的一截。
    let [a, b] = [&was, &made].map(|raw| fmt::find(raw.as_bytes(), b",\"unlisted\"").map(|at| &raw[at..]));
    (a == b).then_some(out)
}

/// 叫 `name` 的不能新建、不能改成它，是为什么。
#[lean]
fn refused(name: &str, text: &str) -> Option<T> {
    match key(name, ".unlisted") {
        _ if name.is_empty() => Some(say::NEED_NAME),
        _ if matches!(name, FULL | BARE) => Some(say::OWN_NAME),
        None => Some(say::BAD_QUOTES),
        // 写法对不对由读配置的那一段说。
        Some(at) if preset::find(name, &edit::set("", &at, "\"on\"")).is_none() => Some(say::BAD_NAME),
        _ => preset::names(text).iter().any(|n| n == name).then_some(say::TAKEN_NAME),
    }
}

/// 会话里记着的那一格（`raw`）用不用叫 `name` 的 MCP 服务：没有写的，照名单外的算。
#[cold]
fn serves(raw: &str, name: &str) -> bool {
    json::get(raw, &["features", &[SERVER, name].concat()]).or_else(#[cold] || json::get(raw, &["unlisted"])).is_none_or(#[cold] |v| v.0 == "true")
}

impl One {
    /// 后面注的一句：没有它了，或者用不了；没有的是空的。
    #[cold]
    fn note(&self) -> &'static str {
        match self.group {
            GONE => say::GONE_KEY.get(),
            _ if !self.shut => "",
            SERVERS => say::SERVER_OFF.get(),
            _ => say::SKILL_OFF.get(),
        }
    }

    fn name(&self) -> &str {
        if self.group == GONE { &self.key } else { &self.name }
    }
}

impl Page {
    fn name(&self) -> &str {
        &self.names[self.at]
    }

    /// 停着的是自带的。
    fn fixed(&self) -> bool {
        matches!(self.name(), FULL | BARE)
    }

    /// 重新读有哪几张，停在叫 `name` 的上面；没有它的停在原来那么远，交回 `false`。用不了的不列，同 `/preset`。
    #[lean]
    fn read(&mut self, text: &str, name: &str) -> bool {
        self.names = preset::names(text);
        self.names.retain(#[cold] |n| preset::find(n, text).is_some());
        let found = self.names.iter().position(|n| n == name);
        self.at = found.unwrap_or(self.at.min(self.names.len() - 1));
        self.made &= found.is_some();
        let raw = preset::find(self.name(), text).unwrap_or_default();
        let off = preset::off(&raw);
        self.list = ROWS
            .iter()
            .filter_map(#[cold] |&(key, name)| {
                let i = table::index(KEYS, b'\n', key)?;
                let group = if i >= TOOL as usize { TOOLS } else if key == "memory" { MEMORY } else { FACTS };
                Some(One { key: key.into(), name: name.get().into(), on: off >> i & 1 == 0, group, shut: false })
            })
            .collect();
        // 无功能的没有 `shell`，AI 读不到技能、叫不了 MCP 服务，会话里也就没有。
        let none = self.name() == BARE;
        // 名字不合规矩的用不了，不列。
        let served = servers(text);
        let servers = served.iter().filter(#[cold] |x| fit(&x.0)).map(#[cold] |(name, on)| One { key: [SERVER, name].concat(), name: name.clone(), on: !none && serves(&raw, name), group: SERVERS, shut: !on });
        let own = self.skills.iter().map(#[cold] |k| One { key: k.key.clone(), name: k.title.clone(), on: !none && preset::skill(&raw, &k.key[SKILL.len()..]), group: SKILLS, shut: !k.on });
        let at = self.half(1);
        self.list.splice(at..at, servers.chain(own).collect::<Vec<_>>());
        if let Some(all) = json::get(&raw, &["features"]) {
            all.fields(&mut #[cold] |item, on| {
                let mut key = String::new();
                json::unescape(item, &mut key);
                if table::index(KEYS, b'\n', &key).is_none() && !self.list.iter().any(|x| x.key == key) {
                    self.list.push(One { key, name: String::new(), on: on.0 == "true", group: GONE, shut: false });
                }
            });
        }
        self.here = self.here.min(self.list.len());
        found.is_some()
    }

    /// 一张一行，后面写它是不是自带的、默认的；`usual` 见 [`usual`]。
    #[lean]
    pub fn rows(&self, usual: &str, b: &mut Block) {
        let col = b.half(self.names.iter().map(#[cold] |n| text::width(words::preset(n))).max().unwrap_or(0) + 2);
        for (k, name) in self.names.iter().enumerate() {
            let mut note = String::new();
            for (i, _) in [matches!(&**name, FULL | BARE), name == usual].into_iter().enumerate().filter(|x| x.1) {
                let sep = if note.is_empty() { "" } else { words::sep() };
                fmt::put(&mut note, &[sep, tx::PRESET_IS.at(i).get()]);
            }
            b.row(k == self.at, (words::preset(name), theme::TEXT), col, "");
            b.put(2 + col, &note, theme::DIM);
        }
    }

    /// `list` 的第 `from` 样到第 `to` 样以前排成的一列，至多 `w` 列宽；停着的在第几行。
    #[lean]
    fn column(&self, from: usize, to: usize, w: usize) -> (Block, Option<usize>) {
        let (mut b, mut mid, mut last) = (Block { w, mark: "┃ ", rows: Vec::new() }, None, usize::MAX);
        for (i, one) in self.list.iter().enumerate().take(to).skip(from) {
            if one.group != last {
                if i > from {
                    b.rows.push(Line::new());
                }
                if let Some(name) = GROUPS.get(one.group) {
                    let many = #[cold]
                    |on: bool| decimal(self.list.iter().filter(#[cold] |x| x.group == one.group && (on || x.on)).count());
                    b.name(false, name.get(), w, theme::TEXT.with(BOLD));
                    mouse::none();
                    b.put(4 + text::width(name.get()), &[&many(false), "/", &many(true)].concat(), theme::DIM);
                }
                last = one.group;
            }
            if i + 1 == self.here {
                mid = Some(b.rows.len());
            }
            // 没有它了的、用不了的，后面那一句要写得下。
            let gone = one.note();
            let shown = [if one.on { "[*] " } else { "[ ] " }, one.name()].concat();
            b.name(i + 1 == self.here, &shown, w.saturating_sub(4 + text::width(gone)), if one.on { theme::TEXT } else { theme::DIM });
            mouse::nth(i + 1);
            if one.on {
                b.put(2, "[*]", Sty::of(Role::Accent));
            }
            let used = b.rows.last().map_or(0, |l| text::width(&l.text));
            b.put(used + 2, gone, if one.on || one.group == GONE { Sty::of(Role::Warn) } else { theme::DIM });
        }
        (b, mid)
    }

    /// 能开关的几样排在 `b` 下面：放得下就排成两列。交回停着的在第几行。
    #[lean]
    fn grid(&mut self, b: &mut Block) -> usize {
        let half = self.half(usize::MAX);
        let first = mouse::count();
        let (mut left, a) = self.column(0, half, b.w);
        let second = mouse::count();
        let (mut right, c) = self.column(half, self.list.len(), b.w);
        let wide = |b: &Block| b.rows.iter().map(|l| text::width(&l.text)).max().unwrap_or(0);
        let from = wide(&left) + APART;
        self.two = from + wide(&right) <= b.w;
        // 只铺那一格，左边的铺到最宽的那一格。
        for (col, mid, w) in [(&mut left, a, if self.two { from - APART } else { 0 }), (&mut right, c, 0)] {
            if let Some(line) = mid.map(|mid| &mut col.rows[mid]) {
                geo::pad(line, w.saturating_sub(text::width(&line.text)), theme::TEXT);
                line.spans.iter_mut().for_each(|s| s.1.bg = HERE);
            }
        }
        let mut top = b.rows.len();
        mouse::shift(second, if self.two { from } else { 0 }, if self.two { 0 } else { left.rows.len() + 1 });
        mouse::shift(first, 0, top);
        if self.two {
            left.rows.resize(left.rows.len().max(right.rows.len()), Line::new());
            for (row, l) in left.rows.iter_mut().zip(&right.rows) {
                lay(row, from, l);
            }
            b.rows.append(&mut left.rows);
        } else {
            b.rows.append(&mut left.rows);
            b.rows.push(Line::new());
            top = if a.is_none() { b.rows.len() } else { top };
            b.rows.append(&mut right.rows);
        }
        a.or(c).map_or(0, |mid| top + mid)
    }

    /// 前面几组（至多 `most` 组）一共几样：在两组之间分开，两边的行数最接近的地方，右边一列从那里起。照旧版。
    #[lean]
    fn half(&self, most: usize) -> usize {
        let all = self.list.len();
        let ends = (1..all).filter(|&i| self.list[i].group != self.list[i - 1].group).take(most);
        ends.min_by_key(#[cold] |&i| self.tall(0, i).abs_diff(self.tall(i, all))).unwrap_or(all)
    }

    /// 第 `from` 样到第 `to` 样以前排成一列有几行：组和组之间空一行，前几组多一行组名。
    #[lean]
    fn tall(&self, from: usize, to: usize) -> usize {
        let part = &self.list[from..to];
        let heads: usize = part.chunk_by(|a, b| a.group == b.group).map(|g| 1 + (g[0].group < GONE) as usize).sum();
        (part.len() + heads).saturating_sub(1)
    }

    /// 盖着的窗；没有存下的，`said` 是为什么。交回光标在哪。
    #[lean]
    pub fn draw_over(&mut self, w: usize, said: &(String, bool), rows: &mut [Line]) -> Option<(u16, u16)> {
        let mut over = self.over.take()?;
        let wrong = if said.1 { "" } else { &*said.0 };
        let mut at = None;
        if !matches!(over, Over::Name(.., true) | Over::Drop(_, false)) {
            at = self.sheet(&mut over, w, wrong, rows);
        }
        let name = words::preset(self.name());
        let mut b = Block { w: (w - 2).min(OVER_W) - 4, mark: "┃ ", rows: Vec::new() };
        match &mut over {
            Over::Name(f, why, true) => {
                let to = Some(f.show(b.w as u16 - 2, 1, &mut |s| b.row(true, (s, theme::TEXT), 0, "")));
                b.rows.push(Line::new());
                b.para(2, why, theme::ERROR);
                at = window(b, say::NEW_PRESET.get(), "", say::EDIT_KEYS.get(), w, to, rows);
            }
            Over::Drop(yes, _) => {
                let mut title = String::new();
                say::DROP_PRESET.put(&[S(name)], &mut title);
                b.para(2, say::DROP_KEEPS.get(), theme::DIM);
                b.rows.push(Line::new());
                // 矮的窗口里露出的是末尾：按钮放在最后。
                if !wrong.is_empty() {
                    b.para(2, wrong, theme::ERROR);
                    b.rows.push(Line::new());
                }
                b.buttons(*yes, say::DROP);
                at = window(b, &title, "", say::ASK_KEYS.get(), w, None, rows);
            }
            _ => {}
        }
        self.over = Some(over);
        at
    }

    /// 停着的那一张的窗，名称也在里面改。
    #[lean]
    fn sheet(&mut self, over: &mut Over, w: usize, wrong: &str, rows: &mut [Line]) -> Option<(u16, u16)> {
        let mut b = Block { w: (w - 2).min(OVER_W + 12) - 4, mark: "┃ ", rows: Vec::new() };
        let label = say::PRESET_NAME.get();
        let (name, col, mut at) = (words::preset(self.name()).to_string(), text::width(label) + 2, None);
        let (mut val, mut why, mut keys) = (name.clone(), wrong, if self.view { say::VIEW_KEYS } else { say::SHEET_KEYS }.get());
        if let Over::Name(f, no, _) = over {
            val.clear();
            at = Some((col as u16 + f.show(b.w.saturating_sub(2 + col) as u16, 1, &mut |s| val.push_str(s)).0, 0));
            if !no.is_empty() {
                why = &*no;
            }
            keys = say::EDIT_KEYS.get();
        }
        b.row(self.here == 0, (label, theme::DIM), 0, "");
        mouse::nth(0);
        b.put(2 + col, &val, theme::TEXT);
        b.rows.push(Line::new());
        let mid = self.grid(&mut b);
        // 排成一列的没有换列。
        let two = self.two || at.is_some();
        let keys = keys.split(GAP).enumerate().filter(|x| two || x.0 != 1).map(|x| x.1).collect::<Vec<_>>().join(GAP);
        let mut foot = Block { w: b.w, mark: "", rows: Vec::new() };
        if !why.is_empty() {
            foot.rows.push(Line::new());
            foot.para(2, why, theme::ERROR);
        }
        let end = foot.rows.len();
        foot.keys(2, GAP, &keys);
        // 矮的窗口里露出停着的那一段：上面三行，下面空一行、按键、空一行。
        let room = (rows.len() * 86 / 100).max(6).saturating_sub(5 + foot.rows.len()).max(1);
        let from = mouse::first(if self.here == 0 { 0 } else { mid }, room, b.rows.len());
        mouse::cut(from, room);
        b.rows = b.rows.into_iter().skip(from).take(room).chain(foot.rows.into_iter().take(end)).collect();
        // 右上角写停着的这一样在配置里的键。
        let side = self.here.checked_sub(1).map(|i| &self.list[i]).filter(|x| x.group < GONE).map_or("", |x| x.key.as_str());
        window(b, &name, side, &keys, w, at, rows)
    }

    /// 粘贴：在填名称的收下。
    #[cold]
    pub fn paste(&mut self, s: &str) {
        if let Some(Over::Name(f, why, _)) = &mut self.over {
            why.clear();
            f.paste(s.trim().replace(['\r', '\n'], " "));
        }
    }

    /// 正在填名称。
    #[cold]
    pub fn naming(&self) -> bool {
        matches!(self.over, Some(Over::Name(..)))
    }

    /// 鼠标到了窗里的第 `i` 样上。
    #[cold]
    pub fn reach(&mut self, i: usize) {
        self.here = i;
    }

    /// 窗里往上、往下、往另一列走一样：到头了停着，最上面是「名称」。
    #[lean]
    fn walk(&mut self, k: Key) {
        let (half, all) = (self.half(usize::MAX), self.list.len());
        let right = self.here > half;
        // 这一列的头一样、最后一样。
        let (first, last) = if !self.two { (1, all) } else if right { (half + 1, all) } else { (1, half) };
        // 组名、空行两边对不上：照画出来的第几行找最近的。
        let row = |i: usize| self.tall(if i > half { half } else { 0 }, i);
        self.here = match k {
            Key::Char('j') | Key::Down if self.here == 0 => 1,
            Key::Char('j') | Key::Down => (self.here + 1).min(last),
            Key::Char('k') | Key::Up => if self.here <= first { 0 } else { self.here - 1 },
            _ if self.two && self.here > 0 && right == matches!(k, Key::Char('h') | Key::Left) => {
                let at = row(self.here);
                let there = if right { 1..=half } else { half + 1..=all };
                there.min_by_key(|&i| row(i).abs_diff(at)).unwrap_or(self.here)
            }
            _ => self.here,
        };
    }
}

impl App {
    /// 打开这一页。
    #[lean]
    pub fn open_presets(&mut self) {
        let mut p = Page { skills: skills::known(&self.conf).0, ..Page::default() };
        p.read(&self.text, "");
        self.presets = Some(p);
    }

    /// 只开一个窗：新建（`new`），叫 `name` 的那一张给人看（`view`）、编辑（`edit`）。没有这一张、自带的不能编辑的，交回 `false`。
    #[lean]
    pub fn open_preset(&mut self, what: &str, name: &str) -> bool {
        self.said.0.clear();
        let mut p = Page { alone: true, view: what == "view", skills: skills::known(&self.conf).0, ..Page::default() };
        let found = p.read(&self.text, name);
        let new = what == "new";
        p.over = Some(if new { Over::Name(Input::default(), String::new(), true) } else { Over::Sheet });
        let ok = new || found && (p.view || !p.fixed());
        self.presets = Some(p).filter(|_| ok);
        ok
    }

    /// 打开停着的那一张，或者（`drop`）问要不要删掉。别的窗口刚删掉的不打开。
    #[lean]
    fn begin(&mut self, p: &mut Page, drop: bool) {
        if p.fixed() {
            return self.said = (if drop { tx::NO_DELETE } else { tx::NO_EDIT_PRESET }.get().into(), false);
        }
        self.reload();
        p.skills = skills::known(&self.conf).0;
        let name = p.name().to_string();
        if p.read(&self.text, &name) {
            (p.here, p.over) = (0, Some(if drop { Over::Drop(false, false) } else { Over::Sheet }));
        }
    }

    #[lean]
    pub fn preset_key(&mut self, k: Key, m: u8) {
        let Some(mut p) = self.presets.take() else { return };
        self.said.0.clear();
        let plain = m == 0 || !matches!(k, Key::Char(_));
        let stay = match p.over.take() {
            Some(over) => {
                p.over = self.preset_over(&mut p, over, k, m, plain);
                p.over.is_some() || !p.alone
            }
            None => !plain || self.names_key(&mut p, k),
        };
        if !stay {
            // 这一页的代码不再占着。
            split::rest();
            if self.guide.is_some() {
                // 引导里建好一张，新会话默认就用它。
                if p.made && let Some(val) = edit::quote(p.name()) {
                    self.settle_preset(Some(&val));
                }
                return;
            }
            self.quit |= p.alone;
            if !p.alone {
                self.page = None;
                return;
            }
        }
        self.presets = Some(p);
    }

    /// 列表里按下一个键；离开这一页的交回 false。
    #[lean]
    fn names_key(&mut self, p: &mut Page, k: Key) -> bool {
        match k {
            Key::Esc | Key::Char('q' | 'h') | Key::Left => return false,
            Key::Char('j') | Key::Down => p.at = Self::step(p.at, true, p.names.len()),
            Key::Char('k') | Key::Up => p.at = Self::step(p.at, false, p.names.len()),
            Key::Char('a') => p.over = Some(Over::Name(Input::default(), String::new(), true)),
            Key::Enter | Key::Char('d') => self.begin(p, k != Key::Enter),
            _ => {}
        }
        true
    }

    /// 改 `config.toml`；`change` 交回 `None` 的不写。
    #[cold]
    pub fn change(&mut self, change: &mut dyn FnMut(&str) -> Option<String>) -> bool {
        let wrote = self.file("config.toml").and_then(|f| fsx::rewrite(&f, &mut |was| change(was).filter(|new| new != was)));
        self.wrote(wrote)
    }

    /// 窗开着的时候按下一个键；关掉的交回 `None`。
    #[lean]
    fn preset_over(&mut self, p: &mut Page, over: Over, k: Key, m: u8, plain: bool) -> Option<Over> {
        let name = p.name().to_string();
        match over {
            Over::Name(_, _, new) if k == Key::Esc => (!new).then_some(Over::Sheet),
            Over::Name(f, _, new) if k == Key::Enter => {
                let (to, mut why) = (f.text().trim().to_string(), None);
                // 没有改的不写。
                let ok = !new && to == name
                    || self.change(&mut |was| {
                        why = refused(&to, was);
                        let made = if why.is_some() { return None } else if new { made(was, &to) } else { renamed(was, &name, &to) };
                        // 有一行写坏了，说不清是哪一张的：几张都用不了，存了也读不到。
                        let made = made.filter(|made| preset::find(&to, made).is_some());
                        why = made.is_none().then_some(say::BROKEN);
                        made
                    });
                let why = if ok { why.map_or(String::new(), |t| t.get().into()) } else { core::mem::take(&mut self.said.0) };
                if !why.is_empty() {
                    self.said.0.clear();
                    return Some(Over::Name(f, why, new));
                }
                if new {
                    p.here = 0;
                    self.said.0.clear();
                    say::MADE.put(&[S(&to)], &mut self.said.0);
                }
                let found = p.read(&self.text, &to);
                p.made |= new && found;
                found.then_some(Over::Sheet)
            }
            Over::Name(mut f, _, new) => {
                typed(&mut f, k, m, OVER_W);
                Some(Over::Name(f, String::new(), new))
            }
            Over::Drop(yes, sheet) if !plain => Some(Over::Drop(yes, sheet)),
            Over::Drop(yes, sheet) if matches!(k, Key::Esc | Key::Char('q')) || k == Key::Enter && !yes => sheet.then_some(Over::Sheet),
            Over::Drop(yes, sheet) if k == Key::Enter => {
                if !self.change(&mut |was| preset::dropped(was, &name)) {
                    return Some(Over::Drop(yes, sheet));
                }
                self.said = (String::new(), true);
                tx::DELETED.put(&[S(&name)], &mut self.said.0);
                p.read(&self.text, "");
                None
            }
            Over::Drop(yes, sheet) => Some(Over::Drop(choice(yes, k), sheet)),
            Over::Sheet => {
                let one = p.here.checked_sub(1).map(|i| &p.list[i]);
                match k {
                    Key::Char('a') if m == CTRL && !p.view => {
                        // 有一样关着的就全部打开。
                        let on = p.list.iter().any(|x| x.group < GONE && !x.on);
                        self.switch(&name, &mut |was| flip_all(was, &name, on, &p.list));
                    }
                    _ if !plain => {}
                    Key::Esc | Key::Char('q') => return None,
                    Key::Char(' ') if p.view => return None,
                    Key::Char('h' | 'j' | 'k' | 'l') | Key::Left | Key::Down | Key::Up | Key::Right => p.walk(k),
                    _ if p.view => {}
                    Key::Char('d') => return Some(Over::Drop(false, true)),
                    Key::Enter if one.is_none() => {
                        let mut f = Input::default();
                        f.replace(&name);
                        return Some(Over::Name(f, String::new(), false));
                    }
                    Key::Char(' ') | Key::Enter | Key::Tab if let Some(one) = one => self.switch(&name, &mut |was| flip(was, &name, one)),
                    _ => {}
                }
                // 别的窗口刚删掉的，关上。
                p.read(&self.text, &name).then_some(Over::Sheet)
            }
        }
    }

    /// 开关叫 `name` 的那一张里的几样。
    #[lean]
    fn switch(&mut self, name: &str, change: &mut dyn FnMut(&str) -> Option<String>) {
        let mut broken = false;
        self.change(&mut |was| {
            if preset::find(name, was).is_some() {
                return change(was);
            }
            // 还写着、可是读不懂了；没有写着的是别的窗口刚删掉的。
            broken = preset::names(was).iter().any(|n| n == name);
            None
        });
        if broken {
            self.said = (say::BROKEN.get().into(), false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 别的行一个字节都不变；认不得的键照旧。
    const TEXT: &str = "# 头\r\nsessions.default = \"审查\"  # 尾\r\n\r\n[presets.\"审查\"]\r\nunlisted = \"on\"\r\n\r\n[presets.\"审查\".features]\r\nview = false # 不看\r\nenv-time = false\r\n\"记事\" = true\r\n\r\n[ui]\r\nlanguage = \"zh\"\r\n";

    /// 现在有的技能，`-` 开头的在技能页关着。
    fn have(all: &str) -> Vec<skills::One> {
        let one = |s: &str| {
            let name = s.trim_start_matches('-');
            skills::One { key: [SKILL, name].concat(), title: [name, "😀"].concat(), about: String::new(), on: name == s, usual: true }
        };
        all.split_whitespace().map(one).collect()
    }

    fn page(text: &str, name: &str) -> Page {
        let mut p = Page { skills: have("pdf -web"), ..Page::default() };
        assert!(p.read(text, name), "{name}\n{text}");
        p
    }

    /// 关着的几样，照名单里的键写。
    fn off(text: &str, name: &str) -> Vec<String> {
        page(text, name).list.into_iter().filter(|x| !x.on && x.group != SKILLS).map(|x| x.key).collect()
    }

    fn turn(text: &str, item: &str) -> String {
        let p = page(text, "审查");
        flip(text, "审查", p.list.iter().find(|x| x.key == item).unwrap()).unwrap()
    }

    /// 窗里有的，和 `mi` 能关的一样多；`shell` 不列。
    #[test]
    fn every_feature_can_be_switched_here() {
        let mut all: Vec<_> = KEYS.lines().filter(|k| *k != "shell").collect();
        let mut here: Vec<_> = ROWS.iter().map(|x| x.0).collect();
        all.sort();
        here.sort();
        assert_eq!(here, all);
        // 工具在前，环境信息在后，中间不混。
        let groups: Vec<_> = page(TEXT, "审查").list.iter().map(|x| x.group).collect();
        assert!(groups.is_sorted() && groups[0] == TOOLS && groups.last() == Some(&GONE), "{groups:?}");
        for group in (0..GONE).filter(|g| *g != SERVERS) {
            assert!(groups.contains(&group), "{group}");
        }
    }

    /// 技能：没有写的照 `unlisted`，开关都写明；全部打开、关闭只改 `unlisted`，写着的几行去掉。文件夹里没有的不动，自己去掉。
    #[test]
    fn a_skill_follows_unlisted_until_it_is_switched() {
        let on = |text: &str, name: &str| {
            let of = |x: &One| [x.name(), if x.on { " 开" } else { " 关" }, if x.shut { " 用不了" } else { "" }, if x.group == GONE { " 没有" } else { "" }].concat();
            page(text, name).list.iter().filter(|x| x.key.starts_with(SKILL)).map(of).collect::<Vec<_>>()
        };
        assert_eq!(on(TEXT, "审查"), ["pdf😀 开", "web😀 开 用不了"]);
        assert_eq!([on("", FULL), on("", BARE)], [["pdf😀 开", "web😀 开 用不了"], ["pdf😀 关", "web😀 关 用不了"]]);
        let text = turn(&TEXT.replace("\"on\"", "\"off\"").replace("\"记事\" = true", "skill-gone = true"), "skill-web");
        assert_eq!(on(&text, "审查"), ["pdf😀 关", "web😀 开 用不了", "skill-gone 开 没有"]);
        assert!(text.contains("skill-web = true\r\n"), "{text}");
        let text = turn(&text, "skill-web");
        assert!(text.contains("skill-web = false\r\n"), "{text}");
        for (want, now) in [(true, "开"), (false, "关")] {
            let all = flip_all(&text, "审查", want, &page(&text, "审查").list).unwrap();
            assert_eq!(on(&all, "审查"), [["pdf😀 ", now].concat(), ["web😀 ", now, " 用不了"].concat(), "skill-gone 开 没有".into()]);
            assert!(!all.contains("skill-web") && all.contains("skill-gone = true\r\n"), "{all}");
        }
        assert!(!turn(&text, "skill-gone").contains("skill-gone"));
    }

    /// MCP 服务：几种写法的都列，排在工具后面、技能前面；开关、全部打开和关闭同技能。配置里没有的自己去掉，名字不合规矩的不列。
    #[test]
    fn a_server_is_switched_like_a_skill() {
        let more = "[mcp.docs]\r\ncommand = [\"docs\"]\r\n[mcp.issues]\r\nurl = \"https://e.com/😀\"\r\nheaders = { a = \"1\", b = \"2\" }\r\n[mcp.\"坏 的\"]\r\nurl = \"x\"\r\n[features]\r\nmcp-issues = false\r\n";
        let whole = [&TEXT.replace("\"记事\" = true", "mcp-gone = false"), more].concat();
        let on = |text: &str, name: &str| {
            let of = |x: &One| [x.name(), if x.on { " 开" } else { " 关" }, " ", x.note()].concat();
            page(text, name).list.iter().filter(|x| x.key.starts_with(SERVER)).map(of).collect::<Vec<_>>()
        };
        let off = say::SERVER_OFF.get();
        let gone = ["mcp-gone 关 ", say::GONE_KEY.get()].concat();
        assert_eq!(on(&whole, "审查"), ["docs 开 ".into(), ["issues 开 ", off].concat(), gone.clone()]);
        assert_eq!([on(&whole, FULL), on(&whole, BARE)], [["docs 开 ".into(), ["issues 开 ", off].concat()], ["docs 关 ".into(), ["issues 关 ", off].concat()]]);
        let groups: Vec<_> = page(&whole, "审查").list.iter().map(|x| x.group).collect();
        assert!(groups.is_sorted() && groups.contains(&SERVERS) && groups.contains(&SKILLS), "{groups:?}");
        assert_eq!(servers("mcp = { a-1 = { url = \"x\" }, b = { url = \"y\" } }\nmcp.c.url = \"z\"\nmcp.c.bearer = \"k\"\n").iter().map(|x| &*x.0).collect::<Vec<_>>(), ["a-1", "b", "c"]);
        let shut = turn(&whole, "mcp-docs");
        assert!(shut.contains("mcp-docs = false\r\n") && shut.ends_with(more) && on(&shut, "审查")[0] == "docs 关 ", "{shut}");
        assert!(turn(&shut, "mcp-docs").contains("mcp-docs = true\r\n"));
        for (want, now) in [(true, "开"), (false, "关")] {
            let all = flip_all(&shut, "审查", want, &page(&shut, "审查").list).unwrap();
            assert_eq!(on(&all, "审查"), [["docs ", now, " "].concat(), ["issues ", now, " ", off].concat(), gone.clone()]);
            assert!(!all.contains("mcp-docs") && all.contains("mcp-gone = false") && all.ends_with(more), "{all}");
        }
        assert!(!turn(&shut, "mcp-gone").contains("mcp-gone"));
    }

    #[test]
    fn a_switch_changes_only_its_own_line() {
        assert_eq!(off(TEXT, "审查"), ["view", "env-time"]);
        let gone = |text: &str| TEXT.lines().filter(|l| !text.lines().any(|x| x == *l)).map(String::from).collect::<Vec<_>>();
        // 环境信息开了就去掉那一行，工具写 `true`。
        let time = turn(TEXT, "env-time");
        assert_eq!((off(&time, "审查"), gone(&time)), (vec!["view".into()], vec!["env-time = false".into()]));
        let view = turn(TEXT, "view");
        assert_eq!((off(&view, "审查"), gone(&view)), (vec!["env-time".into()], vec!["view = false # 不看".into()]));
        assert!(view.contains("view = true # 不看\r\n"), "{view}");
        let more = turn(TEXT, "env-machine");
        assert_eq!(off(&more, "审查"), ["view", "env-time", "env-machine"]);
        assert!(gone(&more).is_empty(), "{more}");
        assert!(turn(TEXT, "sessions").contains("sessions = false\r\n"));
        // 这个程序没有的，从名单里去掉。
        assert_eq!(gone(&turn(TEXT, "记事")), ["\"记事\" = true"]);
    }

    /// 记忆在旧版里写在另一个键上关着的：认得出是关着；在这里开、关一次，或者全部打开、关闭，那一行都去掉，不然打不开。
    #[test]
    fn memory_shut_under_its_old_key_can_be_opened() {
        let was = TEXT.replace("env-time = false", "env-memory = false");
        assert!(was.contains("env-memory = false") && off(&was, "审查").contains(&"memory".into()));
        let one = turn(&was, "memory");
        assert!(!off(&one, "审查").contains(&"memory".into()) && !one.contains("memory"), "{one}");
        let shut = turn(&one, "memory");
        assert!(off(&shut, "审查").contains(&"memory".into()) && shut.contains("\r\nmemory = false\r\n"), "{shut}");
        for on in [true, false] {
            let all = flip_all(&was, "审查", on, &[]).unwrap();
            assert_eq!((off(&all, "审查").contains(&"memory".into()), all.contains("env-memory")), (!on, false), "{all}");
        }
        // 两个都写着的，新的那一个算数；改的时候旧的也去掉。
        let both = turn(&was.replace("env-memory = false", "env-memory = true\r\nmemory = false"), "memory");
        assert!(!off(&both, "审查").contains(&"memory".into()) && !both.contains("memory"), "{both}");
    }

    /// 全部打开、关闭：`shell` 一直写着开，认不得的照旧。
    #[test]
    fn all_of_them_can_be_switched_at_once() {
        let shell = |text: &str| preset::denied(preset::off(&preset::find("审查", text).unwrap()), "shell");
        let none = flip_all(TEXT, "审查", false, &[]).unwrap();
        assert_eq!((off(&none, "审查").len(), shell(&none), none.matches("shell = true").count()), (ROWS.len(), false, 1), "{none}");
        assert!(none.contains("unlisted = \"off\"") && !none.contains("view"), "{none}");
        let all = flip_all(&none, "审查", true, &[]).unwrap();
        assert_eq!((off(&all, "审查").len(), shell(&all), all.contains("env-")), (0, false, false), "{all}");
        for text in [&none, &all] {
            assert!(text.contains("\"记事\" = true\r\n") && text.starts_with("# 头\r\nsessions.default = \"审查\"  # 尾\r\n") && text.ends_with("[ui]\r\nlanguage = \"zh\"\r\n"), "{text}");
        }
        // 关着 `shell` 的一张，写明的、照 `unlisted` 的，改哪一样都不会把它打开。
        for shut in [TEXT.replace("\"记事\" = true", "shell = false"), TEXT.replace("\"on\"", "\"off\"")] {
            let all = flip_all(&shut, "审查", true, &[]).unwrap();
            assert!([&shut, &turn(&shut, "view"), &all, &flip_all(&all, "审查", false, &[]).unwrap()].iter().all(|text| shell(text)), "{all}");
        }
        assert_eq!(made("", "中文😀").unwrap(), "[presets.\"中文😀\"]\nunlisted = \"on\"\n\n[presets.\"中文😀\".features]\nshell = true\n");
    }

    #[test]
    fn a_renamed_preset_keeps_what_it_has_and_stays_the_default() {
        for new in ["only_look", "中文😀", "a\"b", "it's"] {
            let out = renamed(TEXT, "审查", new).unwrap();
            assert_eq!((off(&out, new), edit::get(&out, conf::DEFAULT).as_deref()), (off(TEXT, "审查"), Some(new)), "{out}");
            assert!(out.contains("\"记事\" = true") && !out.contains("审查") && out.starts_with("# 头\r\n") && out.contains("  # 尾\r\n") && out.contains("[ui]\r\nlanguage = \"zh\"\r\n"), "{out}");
        }
        // 名单外的都关着的，改了名还是。
        let none = flip_all("[presets.a]\nunlisted = \"on\"\n", "a", false, &[]).unwrap();
        assert_eq!(off(&renamed(&none, "a", "b").unwrap(), "b").len(), ROWS.len());
        assert_eq!(renamed(TEXT, "没有", "b"), None);
        // 不认识的几项也跟着走，值照原来写的样子。
        let text = "[presets.a]\nunlisted = 'off'\nnote = \"给人看的😀\"\n\n[presets.a.features]\nview = \"on\"\n";
        assert_eq!(renamed(text, "a", "b").unwrap(), text.replace("presets.a", "presets.b"));
    }

    #[test]
    fn a_name_that_cannot_be_used_says_why() {
        let long = "长".repeat(33);
        for (name, want) in [("", "NEED_NAME"), ("a'b\"c", "BAD_QUOTES"), ("a b", "BAD_NAME"), ("a.b", "BAD_NAME"), ("-a", "BAD_NAME"), (&*long, "BAD_NAME"), ("审查", "TAKEN_NAME"), ("full", "OWN_NAME"), ("bare", "OWN_NAME")] {
            let want = [("NEED_NAME", say::NEED_NAME), ("BAD_QUOTES", say::BAD_QUOTES), ("BAD_NAME", say::BAD_NAME), ("TAKEN_NAME", say::TAKEN_NAME), ("OWN_NAME", say::OWN_NAME)].into_iter().find(|x| x.0 == want).unwrap().1;
            assert_eq!(refused(name, TEXT).map(T::get), Some(want.get()), "{name}");
        }
        assert!([&long[3..], "a\"b", "中文😀", "全部功能"].iter().all(|name| refused(name, TEXT).is_none()));
        // 用不了的一张也占着名称：再写一份，两份会混在一起。
        assert_eq!(refused("坏的", "[presets.坏的]\nunlisted = \"maybe\"\n").map(T::get), Some(say::TAKEN_NAME.get()));
    }

    /// 两列之间换的时候，停在最近的一行；到头了停着，最上面是名称。
    #[test]
    fn moving_in_the_window_stops_at_the_ends() {
        let mut p = Page { skills: Vec::new(), ..page(TEXT, "审查") };
        p.read(TEXT, "审查");
        // 没有技能的，左边一列都是工具。右边多几行空的、组名。
        let (tools, all) = (p.half(usize::MAX), p.list.len());
        assert!(p.list[tools - 1].group == TOOLS && p.list[tools].group == FACTS);
        let mut go = |two: bool, from: usize, keys: &str| {
            (p.two, p.here) = (two, from);
            keys.chars().for_each(|c| p.walk(Key::Char(c)));
            p.here
        };
        assert_eq!([go(true, 0, "k"), go(true, 0, "l"), go(true, 0, "j"), go(true, 1, "k"), go(true, 1, "h")], [0, 0, 1, 0, 1]);
        assert_eq!([go(true, tools, "j"), go(true, tools + 1, "k"), go(true, all, "j")], [tools, 0, all]);
        assert_eq!([go(true, 2, "l"), go(true, tools + 2, "h"), go(true, all, "h"), go(true, tools + 1, "l")], [tools + 2, 2, tools, tools + 1]);
        assert_eq!([go(false, tools, "j"), go(false, tools + 1, "k"), go(false, tools, "l"), go(false, all, "j")], [tools + 1, tools, tools, all]);
        assert_eq!(go(false, 0, &"j".repeat(99)), all);
        // 有几个技能的：在行数最接近的地方分开，换列时停在画出来最近的一行。
        for n in [1, 3, 40] {
            p.skills = have(&(0..n).map(|i| format!("s{} ", 10 + i)).collect::<String>());
            p.read(TEXT, "审查");
            let (half, all) = (p.half(usize::MAX), p.list.len());
            assert!(p.list[half].group == FACTS && p.tall(0, half).abs_diff(p.tall(half, all)) <= p.tall(0, tools).abs_diff(p.tall(tools, all)), "{n}");
            p.two = true;
            for from in 1..=all {
                p.here = from;
                p.walk(Key::Char(if from > half { 'h' } else { 'l' }));
                let row = |i: usize| if i > half { p.tall(half, i) } else { p.tall(0, i) };
                let there = if from > half { 1..=half } else { half + 1..=all };
                assert!((p.here > half) != (from > half) && there.clone().all(|i| row(i).abs_diff(row(from)) >= row(p.here).abs_diff(row(from))), "{n} {from} {}", p.here);
            }
        }
    }
}
