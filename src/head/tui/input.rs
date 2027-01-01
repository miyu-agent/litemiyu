//! 输入框：编辑、折行、输入历史、暂存、粘贴块。属于 head 层。
//!
//! 粘贴块在原文里是第 16 平面私用区的一个字（`U+100000 + 第几块`），所以移动、删除都把它当一个字；
//! 画的时候换成 `[已粘贴 N 行]`，发送时换回原文。贴的图片、文件也是一块，见 [`halves`]。图标字体用的是 U+E000 起的私用区和第 15 平面，和它不撞；
//! 从外面来的字里落在这一段的不收。

use crate::base::split::lean;
use super::geo::{self, Geo};
use super::peek::CHIP;
use super::screen::Screen;
use super::style::{BOLD, Bg, Line, REVERSE, Role, Sty};
use super::term::{ALT, CTRL, Key, SHIFT};
use super::timeline::{self, washed};
use super::{keys, menu, opt, text, theme, tx, words};
use crate::base::disk::{self, Out};
use crate::base::opt as table;
use crate::base::fmt::Arg;
use crate::base::split::{self, boot};
use crate::base::{ev, fmt, fsx, json, sys};
use crate::head::clip::{quoted, word};
use crate::head::env;
use crate::core::SessionId;
use crate::core::acp::{self, Said};
use std::sync::{Arc, Mutex, PoisonError};

/// 从输入历史文件的末尾一次至少读这么多，至多读这么几次（见 [`read_history`]）。
const HIST_READ: usize = 32 << 10;
const HIST_READS: usize = 4;
/// 从末尾往前找的，一次读这么多（见 [`back`]）。
const BLOCK: usize = 64 << 10;
const ATOM: u32 = 0x10_0000;
const ATOMS: u32 = 0x1900;
/// 这样的一个字占几个字节。
const ATOM_LEN: usize = 4;
/// 内存里的一条历史是一段洗过的字；有块的是文件里的那一行，前面加上这一个（洗过的字里没有它）。
const LINE: &str = "\u{1}";
/// 历史里一条以它开头的是人自己运行的命令（同旧版）；是话的（贴进来的），那一行另记一格 [`WORDS`]。
const BANG: char = '!';
const WORDS: &str = ",\"words\":true";
/// 留着制表符的（[`crate::EDITS_FILE`]），制表符在框里是这个字，存的人换回去：制表符自己不占列，光标停不上去。它在上面那一段里，外面来的字里
/// 不会有。它占 `tui.tab` 列（[`text::char_width`]），折行、移动光标都不从中间拆开它；画的人把它换成空格。
pub const TAB_CHAR: char = '\u{1018ff}';

#[derive(Default)]
struct Draft {
    text: String,
    pastes: Vec<String>,
    /// 是要运行的命令，前面的 `!` 不在 `text` 里。
    bang: bool,
    /// 退回来的，输入历史里没有整条（历史关着、它太长）：只有这一份，发出别的话、又清掉几份，都不能丢。
    only: bool,
}

impl Draft {
    /// 字里已经没有了的块，原文当场放掉：一句话改很久，贴错又删掉的不该一直留到发送。块在字里写的是它排第几，所以只收末尾的，中间的留一个空位。
    #[lean]
    fn sweep(&mut self) {
        let mut n = 0;
        for (k, body) in self.pastes.iter_mut().enumerate() {
            // 还在字里的也可能是空的：历史里放不下的那几块。
            if self.text.contains(#[cold] |c| c as u32 == ATOM + k as u32) {
                n = k + 1;
            } else {
                *body = String::new();
            }
        }
        self.pastes.truncate(n);
    }

    /// 这一截里有没有块：没有删到的不扫，不然长稿里每退一格都要从头看一遍。
    #[cold]
    #[inline(never)]
    fn holds(&self, from: usize, to: usize) -> bool {
        self.text[from..to].contains(is_atom)
    }

    /// `c` 代表的那一块的内容；平常的字没有。
    fn paste_of(&self, c: char) -> Option<&str> {
        let k = (c as u32).checked_sub(ATOM).filter(|k| *k < ATOMS)?;
        self.pastes.get(k as usize).map(String::as_str)
    }

    /// 切在每一块后面的一截：块前面的字，和它末尾那一块的内容。
    #[cold]
    #[inline(never)]
    fn part<'a>(&'a self, s: &'a str) -> (&'a str, Option<&'a str>) {
        let body = s.chars().next_back().and_then(|c| self.paste_of(c));
        (&s[..s.len() - body.map_or(0, |_| ATOM_LEN)], body)
    }

    /// 人看到的字接到 `out` 后面：块写成块上的字，从哪到哪记进 `chips`。
    #[cold]
    #[inline(never)]
    fn unfold(&self, out: &mut String, chips: &mut Vec<(u32, u32)>) {
        for s in self.text.split_inclusive(is_atom) {
            let (plain, body) = self.part(s);
            out.push_str(plain);
            if let Some(body) = body {
                let from = out.len() as u32;
                label(body, out);
                chips.push((from, out.len() as u32));
            }
        }
    }

    /// 同上，要运行的命令前面有 `!`：和输入历史里的写法一样。
    #[cold]
    #[inline(never)]
    fn listed(&self) -> String {
        let mut out = String::from(if self.bang { "!" } else { "" });
        self.unfold(&mut out, &mut Vec::new());
        out
    }

    /// 里面的几张图，照先后：从第几个字节起，两样见 [`image`]。
    fn images(&self) -> impl Iterator<Item = (usize, &str, &str)> {
        self.text.char_indices().filter_map(#[cold] move |(at, c)| self.paste_of(c).and_then(image).map(#[cold] |(tag, item)| (at, tag, item)))
    }

    /// 里面的几张图在日志里写什么（`Said::images`），接在 `out` 后面。
    #[cold]
    #[inline(never)]
    fn items(&self, out: &mut String) {
        for (_, _, item) in self.images() {
            out.push_str(if out.is_empty() { "" } else { "," });
            out.push_str(item);
        }
    }

    /// 还没有读到的那几块，各从第几个字节起，和换回去的是什么（见 [`halves`]）；`next` 是排着的，不然是正在读的那一块。
    #[cold]
    #[inline(never)]
    fn held(&self, next: bool) -> Option<(usize, &str)> {
        self.text.char_indices().find_map(#[cold] |(at, c)| {
            let ("", item) = halves(self.paste_of(c)?)? else { return None };
            if next { Some((at, item.strip_prefix(LATER)?)) } else { (!item.starts_with(LATER)).then_some((at, item)) }
        })
    }

    /// 收下一块，交回代表它的字；太多了的不收。
    #[cold]
    #[inline(never)]
    fn add(&mut self, tag: &str, item: &str) -> Option<char> {
        let c = char::from_u32(ATOM + self.pastes.len() as u32).filter(|&c| is_atom(c))?;
        self.pastes.push(["\u{1}", tag, "\u{1}", item].concat());
        Some(c)
    }

    /// 一句话 `said` 写进框里的样子，块收进来：`pasted`、`images` 见 [`Input::put_back`]。
    #[lean]
    fn gather(&mut self, said: &str, pasted: &[(usize, usize, u8)], images: &str) -> String {
        let (mut s, mut at) = (String::new(), 0);
        for &(from, to, kind) in pasted {
            // 日志可能被外面改过：对不上的那一段当平常的字。
            let (Some(head), Some(body), n) = (said.get(at..from), said.get(from..to), self.pastes.len() as u32) else { continue };
            if n < ATOMS {
                s.push_str(&tidy(head.into()));
                s.extend(char::from_u32(ATOM + n));
                if kind == acp::WORDS {
                    self.pastes.push(tidy(body.into()));
                } else {
                    self.add(&named(body, kind == acp::FOLDER), body);
                }
                at = to;
            }
        }
        s.push_str(&tidy(said[at..].into()));
        if !images.is_empty() {
            self.fold_images(images, &mut s);
        }
        s
    }

    /// `s` 里写着名字的几张图换成块；没有写着的接在末尾。
    #[lean]
    fn fold_images(&mut self, images: &str, s: &mut String) {
        let all = ["[", images, "]"].concat();
        let Some(all) = json::root(&all) else { return };
        all.each(&mut #[cold] |im| {
            let mut name = String::new();
            if let Some(v) = im.child("name") {
                v.unescape_into(&mut name);
            }
            let tag = ["[", &name, "]"].concat();
            if let Some(c) = self.add(&tidy(tag.clone()), im.0) {
                let at = fmt::find(s.as_bytes(), tag.as_bytes()).map_or(s.len()..s.len(), |at| at..at + tag.len());
                s.replace_range(at, c.encode_utf8(&mut [0; 4]));
            }
        });
    }

    /// 贴的一段字，长的收成一块，原文移进去不拷。交回在框里写什么。
    fn fold(&mut self, mut s: String) -> String {
        let n = self.pastes.len() as u32;
        if long(&s) && n < ATOMS {
            s.shrink_to_fit();
            self.pastes.push(s);
            s = char::from_u32(ATOM + n).unwrap_or(' ').into();
        }
        s
    }
}

/// 不是贴的字的一块，块上写的，和它是什么。内容是两个 `U+0001` 夹着前一个，后面接后一个；贴的字洗过，不会以它开头。
/// - 图片：`[图片 3]`（发送时也是它），日志里 `images` 的那一项，`{` 开头。
/// - 文件：`[main.rs]`、`[src/]`，发送时换成的路径（有空白的加了引号）。
/// - 还没有读到的：块上不写；拖进来的是它的原文，不是文件的话换回去，剪贴板的是空的。前面有 [`LATER`] 的是排着的，正在读的一共至多一个。
fn halves(body: &str) -> Option<(&str, &str)> {
    if body.as_bytes().first() != Some(&1) || crate::EDITS_FILE {
        return None;
    }
    #[cold]
    fn two(body: &str) -> Option<(&str, &str)> {
        table::split(&body[1..], '\u{1}')
    }
    two(body)
}

const LATER: char = '\u{2}';

/// 一块是图片的话，它的两样，见 [`halves`]。
fn image(body: &str) -> Option<(&str, &str)> {
    halves(body).filter(#[cold] |b| !b.0.is_empty() && b.1.starts_with('{'))
}

/// 文件的块上写什么；`path` 是 [`quoted`] 写的。名字太长的截掉中间。
#[cold]
#[inline(never)]
pub fn named(path: &str, dir: bool) -> String {
    let mut out = String::new();
    timeline::file_chip(&fmt::chip(path, dir), &mut out);
    out
}

/// 拖进来的一段字至多这么长：几百个文件一次也够；再长的是一段话。
const DROP_MAX: usize = 256 << 10;

/// 贴进来的一段字像不像拖进来的几个文件（见 `clip::start`）：每一行开头都是绝对路径、`~/`、`file://`，前面可以有引号，没有控制字符。光一个 `/` 是要打命令。只看字，真不真要
/// 去问硬盘。
#[cold]
#[inline(never)]
pub fn like_files(s: &str) -> bool {
    let like = #[cold] |l: &str| {
        let l = l.trim_start();
        let l = l.strip_prefix(['\'', '"']).unwrap_or(l);
        l.is_empty() || l.starts_with('/') && !l.starts_with("//") && l.trim_end() != "/" || l.starts_with("~/") || l.starts_with("file://")
    };
    s.len() <= DROP_MAX && s.split(['\n', '\r']).all(like) && !s.trim().is_empty() && !s.contains(#[cold] |c: char| c.is_control() && c != '\n' && c != '\r')
}

/// 贴的一段字要不要收成一块：太多行，或者太多字。
#[inline(always)]
pub fn long(s: &str) -> bool {
    lines(s) > opt::FOLD_LINES.get() as usize || s.chars().count() > opt::FOLD_CHARS.get() as usize
}

/// 贴的字有几行，末尾的换行不算多出一行（同旧版）。收不收成块、块上写几行都照它；正文里的是边读边数的（`timeline.rs` 的 `fold`）。
pub fn lines(s: &str) -> usize {
    1 + s.trim_end_matches('\n').bytes().filter(|&b| b == b'\n').count()
}

/// 一块发送时换成什么。
fn sent(body: &str) -> &str {
    #[cold]
    fn of<'a>((tag, item): (&'a str, &'a str)) -> &'a str {
        if item.starts_with('{') && !tag.is_empty() { tag } else { item.trim_start_matches(LATER) }
    }
    halves(body).map_or(body, of)
}

#[derive(Default)]
pub struct Input {
    d: Draft,
    cur: usize,
    /// 选字的另一头，这一头是光标（见 [`Input::sel`]）。`/undo` 放回来的整段选着。
    mark: Option<usize>,
    /// 按 ↑ ↓ 翻出来的，还没改过：是命令也不弹列表，↑ ↓ 接着翻。
    pub recalled: bool,
    /// 光标停在折出来的一行的末尾：它和下一行的行首是同一个位置，这时算在上一行（End 按几次都不往下走）。
    eol: bool,
    stash: Option<Draft>,
    /// 清掉的几份，老的在前：按 ↑ 先翻它们，再翻输入历史。
    cleared: Vec<Draft>,
    hist: Vec<String>,
    /// `hist` 里只有这个会话里说的；空的是都有（见 [`Input::belong`]）。
    pub of: String,
    /// 应急模式里别的会话说的几条：没有文件可以重新读。
    others: Vec<String>,
    /// 输入历史的文件；没有的不读不记（应急模式，测试里造的）。
    path: Option<std::path::PathBuf>,
    loaded: bool,
    /// 应急模式：上边框右边写着。
    rescue: bool,
    /// 正在编辑最近说的一句（`/edit`）：哪个会话的，在它日志的哪里（见 `Core::latest`）。
    pub editing: Option<(SessionId, (u32, u32))>,
    /// 屏幕上是一个子代理的会话：它的标题，也写在那里；别的是空的。
    pub agent: Box<str>,
    /// 头一个字打 `!` 是运行命令：配置程序、shell 前端里不是。
    bangs: bool,
    /// 空着时不写提示：Windows Terminal 把没上屏的拼音插进光标那一行，和提示挤在一起。
    bare: bool,
    /// 焦点到下面去了，提示符跟着它：这里不写。
    pub left: bool,
    /// 正在读：读好了放在这里（见 [`Input::land`]）。
    coming: Option<Arc<Mutex<Option<Vec<String>>>>>,
    /// 还没读好就按了几下 ↑，要翻的比手里的更早：读好了接着翻。
    pub owed: usize,
    /// 按了回车，等着剪贴板的那一块读到了就发送；字再变就不发了。真的是按的 `Ctrl+Enter`，见 `App::submit`。
    pub sending: Option<bool>,
    /// 上一次拖进命令里的，写成的路径。
    last: String,
    /// 刚取走的那句话里带着图，拿走了的人改回假。取走时有贴的块的，本来就要走一段少用的代码，在那里记下：平常的只看这一位。
    pub pictured: bool,
    /// 说过了、还没交给写盘线程的几行（见 [`Input::save`]）。
    late: Vec<u8>,
    /// 往回翻到了第几份：先是清掉的，再是输入历史；0 是没在翻。
    back: usize,
    /// 翻之前框里的字，连同粘贴块（照旧版：翻过最新一条整个放回来）。
    draft: Draft,
    /// 开始翻的时候框里打着的字：只翻以它开头的（像 fish）。
    prefix: String,
    /// 框里的不是自己打的（`/undo` 放回来的），或者刚把那样的换掉了：清掉的都要翻得到，不照它筛。
    whole: bool,
    scroll: usize,
    /// 滚轮滚过了：露哪几行不跟着光标走，动了键盘再跟。
    free: bool,
    tip: usize,
    // 下面是排好的样子：换成显示用的字、各视觉行在其中的范围、粘贴块的范围、光标的位置。
    disp: String,
    rows: Vec<(u32, u32)>,
    chips: Vec<(u32, u32)>,
    cur_d: usize,
    /// 照多宽排的；0 是要重排。
    laid: u16,
}

/// 上边框里嵌着字：正在编辑的左边写着，右边写正看着的子代理 `agent` 叫什么、会话的名字 `name`（太长的截短），应急模式的写应急模式。放不下的不写，先顾正在编辑。
#[lean]
fn tag(g: &Geo, editing: bool, rescue: bool, agent: &str, name: Option<&str>, border: Sty, line: &mut Line) {
    let (mut room, mut right) = ((g.box_w as usize).saturating_sub(3), String::new());
    let left = if editing && text::width(tx::EDITING.get()) <= room { tx::EDITING.get() } else { "" };
    room -= text::width(left);
    match name {
        _ if !agent.is_empty() => {
            let mut buf = String::new();
            text::truncate(agent, (room + 1).saturating_sub(text::width(tx::AGENT_TAG.get())), &mut buf);
            tx::AGENT_TAG.put(&[fmt::Arg::S(&buf)], &mut right);
        }
        _ if rescue => right.push_str(tx::RESCUE.get()),
        Some(name) => {
            right.push(' ');
            text::truncate(name, (opt::NAME_WIDTH.get() as usize).min(room.saturating_sub(5)), &mut right);
            right.push(' ');
        }
        None => {}
    }
    // 名字一个字都放不下的，只剩两个空格。
    if right.len() <= 2 || text::width(&right) > room {
        right.clear();
    }
    geo::clear(line);
    geo::pad(line, g.box_x as usize, theme::TEXT);
    line.push("╭─", border);
    line.push(left, theme::DIM);
    geo::rep(line, "─", room - text::width(&right), border);
    line.push(&right, Sty::of(if rescue { Role::Warn } else { Role::Dim }));
    line.push("╮", border);
}

/// 是不是按着 Shift 移动光标：选字。↑、↓ 不算：Shift+↑、↓ 是换思考强度。配置里连 Shift 一起写着的按键，照它配的办。
/// 配置程序的窗不画选着的字，不选。
#[cold]
fn extends(act: Option<opt::Opt>, key: Key, mods: u8) -> bool {
    let own = match act {
        None => matches!(key, Key::Left | Key::Right | Key::Home | Key::End),
        Some(opt::WORD_LEFT | opt::WORD_RIGHT) => keys::act(key, mods & !SHIFT, 0).is_some(),
        _ => false,
    };
    own && !crate::EDITS_FILE
}

/// 一块在框里写成什么。
#[cold]
#[inline(never)]
fn label(body: &str, out: &mut String) {
    match halves(body) {
        Some((tag, _)) => out.push_str(tag),
        None => tx::PASTE.num(lines(body) as u64, out),
    }
}

/// 分词时和字母、数字、下划线连成一串的：各种文字都算，标点、符号、表情不算。标准库的 `is_alphanumeric` 要带进来 2 kB 的表，只列后面这几样。
fn wordy(c: char) -> bool {
    match c {
        ..'\u{c0}' => c.is_ascii_alphanumeric() || c == '_',
        '×' | '÷' | '\u{2000}'..='\u{2bff}' | '\u{2e00}'..='\u{2e7f}' | '\u{3000}'..='\u{3004}' | '\u{3008}'..='\u{3020}' | '\u{3030}' | '・' => false,
        '\u{fe00}'..='\u{fe6f}' | '\u{ff00}'..='\u{ff0f}' | '\u{ff1a}'..='\u{ff20}' | '\u{ff3b}'..='\u{ff40}' | '\u{ff5b}'..='\u{ff65}' | '\u{ffe0}'..='\u{ffff}' => false,
        _ => !('\u{1f000}'..='\u{1faff}').contains(&c),
    }
}

/// 输入历史在内存里一共最多多少字节（每条连同它的 `String` 头算；超了丢最早的，单条超过的不留在内存里），也是头一次
/// 翻历史时从文件末尾读多少。默认够留几百条平常的话，又只占对话时 1 MB 运行内存红线的一小块。
fn hist_bytes() -> usize {
    (opt::HISTORY_KB.get() as usize) << 10
}

/// 写进文件的每一条最多多少字节（默认照旧版，文件里每个粘贴块 64 KiB）；文件只追加，不裁剪。
fn entry_bytes() -> usize {
    (opt::ENTRY_KB.get() as usize) << 10
}

fn history_path() -> Option<std::path::PathBuf> {
    Some(env::state_dir()?.join("history.jsonl"))
}

/// 输入历史文件末尾的一块（`keep` 是 [`hist_bytes`]，不少于 [`HIST_READ`]）里的每一条，一次读完：文件只追加，可能很大。最后一条比这一块
/// 还长（一条至多 `entry` 个字节，见 [`entry_bytes`]，转义以后更长）时读到的都在它里面：跳过它，往前再读一块。读 [`HIST_READS`] 次够
/// 跳过默认的最长的一条；配置里把一条的上限改大了，照着多读几次。
/// 只在起来以后读一次，和起来时走的代码放在一段。它比那一段放掉得晚，读好了再放一次（[`Input::land`]）。
#[boot]
#[inline(never)]
fn read_history(path: &std::path::Path, keep: usize, entry: usize) -> Vec<String> {
    let mut hist = Vec::new();
    let Ok(f) = std::fs::File::open(path) else { return hist };
    // 读到 `end` 为止；`inside` 是 `end` 在那条超长的里面（读到的末尾半截不要）。
    let (mut end, mut inside, mut all) = (f.metadata().map_or(0, |m| m.len()), false, Vec::new());
    let mut body = 0..0;
    let block = keep.max(HIST_READ);
    for _ in 0..HIST_READS.max(2 * entry / block) {
        let from = end.saturating_sub(block as u64);
        all.resize((end - from) as usize, 0);
        if fsx::read_at(&f, &mut all, from).is_err() {
            return hist;
        }
        // 从中间读起的那一行是半截的，不要。
        let head = if from > 0 { all.iter().position(|&b| b == b'\n').map_or(all.len(), |n| n + 1) } else { 0 };
        let last = all.iter().rposition(|&b| b == b'\n');
        let stop = if inside { last.map_or(0, |n| n + 1) } else { all.len() };
        body = head..stop.max(head);
        if !body.is_empty() || from == 0 {
            break;
        }
        // 一整行都没有：读到的在超长的那一条里。它从这一块里开始的，下一次读到它前面为止；不然接着往前读。
        (end, inside) = match last.filter(|_| inside) {
            Some(n) => (from + n as u64 + 1, false),
            None => (from, true),
        };
    }
    for l in String::from_utf8_lossy(&all[body]).lines() {
        if let Some(s) = parse(own(l)) {
            remember(&mut hist, &s, keep);
        }
    }
    hist
}

/// 历史文件里的一行里自己的那一截：前一条只写进去半截的，这一条粘在它后面。话里的引号都转义过，最后一个 `{"at":`（以前写的是
/// `{"text":`）一定是这一条的开头。
#[inline(always)]
fn own(l: &str) -> &str {
    &l[last(l, b"{\"at\":").or_else(|| last(l, b"{\"text\":")).unwrap_or(0)..]
}

/// 历史文件里的一行，变成内存里的一条，和它是什么时候说的（以前没有记）；不是一条的没有。
#[lean]
pub fn kept(l: &str) -> Option<(String, Option<u64>)> {
    let l = own(l);
    Some((parse(l)?, json::get(l, &["at"]).and_then(|v| v.as_u64())))
}

/// 从文件末尾往前一行一行地读。`f` 里还没有读的到 `end` 为止，`buf` 是读了还没有交出去的，从 `end` 起，`cut` 后面的已经交了。
pub struct Back<'a> {
    f: &'a std::fs::File,
    end: u64,
    buf: Vec<u8>,
    cut: usize,
}

#[cold]
pub fn back(f: &std::fs::File) -> Back<'_> {
    Back { f, end: fsx::fstat(f).map_or(0, #[cold] |s| s.size), buf: Vec::new(), cut: 0 }
}

impl Back<'_> {
    /// 再往前的一行，连同它从第几个字节起、在文件里多长（有坏字节的，交回的字比它长）。末尾没有写完的半行也交。
    #[lean]
    pub fn next(&mut self) -> Option<([u64; 2], std::borrow::Cow<'_, str>)> {
        let at = loop {
            self.buf.truncate(self.cut);
            // 开头半截的一行留到再读一块。
            if let Some(at) = self.buf.iter().rposition(#[cold] |&b| b == b'\n').map(|at| at + 1).or((self.end == 0 && self.cut > 0).then_some(0)) {
                self.cut = at.saturating_sub(1);
                if at < self.buf.len() {
                    break at;
                }
                continue;
            }
            let n = self.end.min(BLOCK as u64) as usize;
            if n == 0 {
                return None;
            }
            self.end -= n as u64;
            self.buf.resize(self.cut + n, 0);
            self.buf.copy_within(..self.cut, n);
            if fsx::read_at(self.f, &mut self.buf[..n], self.end).is_err() {
                return None;
            }
            self.cut = self.buf.len();
        };
        Some(([self.end + at as u64, (self.buf.len() - at) as u64], String::from_utf8_lossy(&self.buf[at..])))
    }
}

/// 历史文件里的一行是不是会话 `of` 里说的；空的是哪个会话都算。以前没有记是哪个会话的，只有都算的时候才算。
#[lean]
pub fn by(l: &str, of: &str) -> bool {
    of.is_empty() || json::get(own(l), &[core::hint::black_box("session")]).is_some_and(#[cold] |v| v.0.trim_matches('"') == of)
}

/// 同 [`read_history`]，只要会话 `of` 里说的，合计至多 `keep` 个字节：它们在文件里隔着别的会话的，从末尾往前一直找到够了为止。
#[lean]
fn read_own(path: &std::path::Path, of: &str, keep: usize) -> Vec<String> {
    let (mut hist, mut left) = (Vec::new(), keep);
    let Ok(f) = std::fs::File::open(path) else { return hist };
    let mut lines = back(&f);
    while let Some((_, l)) = lines.next() {
        // 单条就放不下的跳过，同 [`remember`]。
        if by(&l, of) && let Some((s, _)) = kept(&l) && cost(&s) <= keep {
            if cost(&s) > left {
                break;
            }
            left -= cost(&s);
            hist.push(s);
        }
    }
    // 不用 `reverse`：它换位置的那个函数不带 `#[cold]`，落在平常的那一段里。
    hist.into_iter().rev().collect()
}

/// 历史文件里的一行（见 [`own`]），变成内存里的一条（见 [`LINE`]）；不是一条的没有。起来时读的和列表用的各有一份：它们不在一段里（见 `base/split.rs`）。
#[inline(always)]
fn parse(l: &str) -> Option<String> {
    // 有块的整行记着，翻到的时候再读。话里的引号都转义过，不会当成这一格。
    let whole = fmt::find(l.as_bytes(), b",\"blocks\":[").is_some() || fmt::find(l.as_bytes(), WORDS.as_bytes()).is_some();
    let mut s = String::with_capacity(l.len());
    json::get(l, &["text"])?.unescape_into(&mut s).then(|| if whole { [LINE, l].concat() } else { tidy(s) })
}

/// 开头至多 `n` 个字节，不切在一个字中间。
#[inline(never)]
fn upto(s: &str, n: usize) -> &str {
    &s[..s.floor_char_boundary(n)]
}

/// `word` 在 `l` 里最后一处从哪起。
#[inline(always)]
fn last(l: &str, word: &[u8]) -> Option<usize> {
    let mut l = l.as_bytes();
    // 先找头一个字节：一条可以有 64 kB，不用每个字节都比整个词。
    while let Some(i) = l.iter().rposition(|b| *b == word[0]) {
        if l[i..].starts_with(word) {
            return Some(i);
        }
        l = &l[..i];
    }
    None
}

/// 一条历史在文件里的一行（前面有 [`LINE`]），这一刻说的；`sid` 是哪个会话里说的，`blocks` 是 `text` 后面的那一格，原文。
fn entry(sid: &str, text: &str, blocks: &str) -> String {
    fmt::fill("\u{1}{\"at\":%,\"session\":\"@\",\"text\":\"@\"%}\n", &[Arg::N(fmt::now_ms()), Arg::S(sid), Arg::S(text), Arg::S(blocks)])
}

/// 一行画在 `line` 里从第 `lead` 个字节起，是显示用的字里从 `a` 到 `b`：选着的（`sel`）反色。
#[cold]
fn invert(line: &mut Line, lead: usize, (a, b): (usize, usize), sel: (usize, usize)) {
    line.over(lead + sel.0.clamp(a, b) - a, lead + sel.1.clamp(a, b) - a, REVERSE, 0);
}

/// 同 [`entry`]，`text` 是要运行的命令（`bang`），或者开头是 `!` 的一句话。
#[lean]
fn shouted(sid: &str, text: &str, bang: bool) -> String {
    if bang { entry(sid, &["!", text].concat(), "") } else { entry(sid, text, WORDS) }
}

/// 历史文件里图片的一块，它后面是日志里那一项（[`Said::images`]）从名字起的原文。
const IMAGE: &str = ",\"image\":true,\"name\":";

/// 图片的一块里 `text` 后面多记的几格，`item` 是日志里的那一项。
#[cold]
fn pictured(item: &str, out: &mut String) {
    fmt::put(out, &[",\"image\":true,", item.get(1..item.len().saturating_sub(1)).unwrap_or("")]);
}

/// 一条历史（见 [`LINE`]）里看得见的字；块是块上写的那几个，两头各夹一个 [`super::peek::CHIP`]。
#[lean]
pub fn shown(h: &str) -> String {
    let (d, [mut out, mut buf]) = (recall(h), [const { String::new() }; 2]);
    out.push_str(if d.bang { "!" } else { "" });
    for s in d.text.split_inclusive(is_atom) {
        let (plain, body) = d.part(s);
        out.push_str(washed(plain, false, &mut buf));
        if let Some(body) = body {
            // 块上写的字是洗过的：放进框里以前都洗（见 [`tidy`]）。
            out.push(CHIP);
            label(body, &mut out);
            out.push(CHIP);
        }
    }
    out
}

/// 内存里的一条历史是什么时候说的；只留着字的没有。
#[cold]
pub fn when(h: &str) -> Option<u64> {
    json::get(h.strip_prefix(LINE)?, &["at"])?.as_u64()
}

/// 一条历史里拿来比是不是同一句的部分：有块的那一行开头是什么时候、哪个会话里说的，不算。
#[cold]
pub fn same(h: &str) -> &str {
    let from = if h.starts_with(LINE) { fmt::find(h.as_bytes(), b"\"text\":") } else { None };
    &h[from.unwrap_or(0)..]
}

/// 内存里的一条历史（见 [`LINE`]），变回框里的样子。
fn recall(h: &str) -> Draft {
    if h.starts_with(LINE) || h.starts_with(BANG) { unusual(h) } else { Draft { text: h.into(), ..Draft::default() } }
}

/// 同上，整行记着的、开头有 `!` 的（是命令，还是一句话）。
#[cold]
#[inline(never)]
fn unusual(h: &str) -> Draft {
    let whole = h.starts_with(LINE);
    let mut d = if whole { unsaved(&h[1..]) } else { Draft { text: h.into(), ..Draft::default() } };
    if d.text.starts_with(BANG) {
        d.bang = !whole || fmt::find(h.as_bytes(), WORDS.as_bytes()).is_none();
        d.text.drain(..d.bang as usize);
    }
    d
}

/// 有块的一条历史（见 [`Input::both`]），变回框里的样子。位置对不上的块不要，块上写的字留着。
#[cold]
#[inline(never)]
fn unsaved(l: &str) -> Draft {
    let (mut d, mut at, mut s) = (Draft::default(), 0, String::new());
    if let Some(v) = json::get(l, &["text"]) {
        v.unescape_into(&mut s);
    }
    if let Some(blocks) = json::get(l, &["blocks"]) {
        blocks.each(&mut #[cold] |b| {
            let place = #[cold] |key| b.child(key).and_then(#[cold] |v| v.as_u64()).map_or(usize::MAX, #[cold] |n| n as usize);
            let (from, to) = (place("start"), place("end"));
            let Some(head) = s.get(at..from).filter(#[cold] |_| to >= from && s.is_char_boundary(to)) else { return };
            d.text.push_str(&tidy(head.into()));
            at = to;
            // 文件记着路径。旧版写的图片也只有路径，当成一个文件。
            let path = b.child("path");
            let mut body = String::new();
            if let Some(v) = path.or(b.child("text")) {
                v.unescape_into(&mut body);
            }
            body = tidy(body);
            if let Some((_, item)) = b.0.split_once(IMAGE) {
                if let Some(c) = d.add(&tidy(s[from..to].into()), &["{\"name\":", item].concat()) {
                    d.text.push(c);
                }
            } else if path.is_some() {
                let body = quoted(&body);
                let c = if body.is_empty() { None } else { d.add(&named(&body, s[from..to].ends_with("/]")), &body) };
                match c {
                    Some(c) => d.text.push(c),
                    None => d.text.push_str(&body),
                }
            } else if let Some(c) = char::from_u32(ATOM + d.pastes.len() as u32).filter(#[cold] |&c| is_atom(c)) {
                d.pastes.push(body);
                d.text.push(c);
            }
        });
    }
    d.text.push_str(&tidy(s[at..].into()));
    d
}

/// 一条历史在内存里占多少（算上 `String` 的头）。
fn cost(h: &str) -> usize {
    h.len() + size_of::<String>()
}

/// 记进内存里的历史；单条就超过 `keep` 的不留，也不挤掉别的。
fn remember(hist: &mut Vec<String>, s: &str, keep: usize) {
    if cost(s) <= keep {
        hist.push(s.into());
    }
}

/// 外面来的字（粘贴、退回来的话、输入历史）放进框以前洗一遍：回车换行、单独的回车换成换行，转义序列、控制字符不要，
/// 制表符换成几个空格（照旧版的洗法），落在粘贴块记号那一段的字不要，换行留着。所以框里的字除了换行没有控制字符。
/// 没有要洗的原样交回（不拷）；有的一趟洗进刚好够大的一块（大段粘贴时只多这一份）。
pub fn tidy(s: String) -> String {
    if !text::dirty(&s) && !s.bytes().any(|b| b == b'\t' || b == 0xf4) {
        return s;
    }
    let tab = opt::TAB.get() as usize;
    let mut out = String::with_capacity(s.len() + (tab - 1) * s.bytes().filter(|&b| b == b'\t').count());
    let mut esc = 0;
    let mut it = s.chars().peekable();
    while let Some(mut c) = it.next() {
        if c == '\r' {
            if it.peek() == Some(&'\n') {
                continue;
            }
            c = '\n';
        }
        let at = out.len();
        text::strip(&mut esc, c, &mut out);
        match out[at..].chars().next() {
            Some('\t') => {
                out.truncate(at);
                if crate::EDITS_FILE {
                    out.push(TAB_CHAR);
                } else {
                    out.extend(core::iter::repeat_n(' ', tab));
                }
            }
            Some(c) if is_atom(c) => out.truncate(at),
            _ => {}
        }
    }
    out
}

/// 落在粘贴块记号那一段里的字。
fn is_atom(c: char) -> bool {
    (c as u32).wrapping_sub(ATOM) < ATOMS
}

/// 按词移动、删除和双击照它分词，连着的同一种算一个词：空白是 0，字、标点各一种，粘贴块一个一种。
#[inline(never)]
fn kind(c: char) -> u32 {
    if c.is_whitespace() || crate::EDITS_FILE && c == TAB_CHAR {
        0
    } else if is_atom(c) {
        c as u32
    } else {
        1 + !wordy(c) as u32
    }
}

/// 输入框空着时轮着显示的有几句。
fn tips() -> usize {
    if opt::TIPS.get() == 0 { tx::TIPS.len() } else { words::parts(opt::TIPS.text("")) }
}

/// 其中的第 `i` 句，数到头了从头再数。
fn nth_tip(i: usize) -> &'static str {
    if opt::TIPS.get() == 0 { tx::TIPS.at(i % tx::TIPS.len()).get() } else { words::nth_part(opt::TIPS.text(""), i) }
}

impl Input {
    pub fn new() -> Input {
        Input { tip: (fmt::now_ms() % tips() as u64) as usize, path: history_path(), bangs: true, bare: std::env::var_os("WT_SESSION").is_some(), ..Input::default() }
    }

    /// 换成应急模式的样子：输入历史不读也不写，上边框写明。
    #[cold]
    pub fn rescue(&mut self) {
        (self.path, self.rescue) = (None, true);
    }

    pub fn is_empty(&self) -> bool {
        self.d.text.is_empty()
    }

    pub fn text(&self) -> &str {
        &self.d.text
    }

    /// 改过字以后：要重排；从有字变空时换一条占位提示。
    fn touch(&mut self, was_empty: bool) {
        (self.recalled, self.sending, self.free) = (false, None, false);
        self.mark = None;
        (self.laid, self.owed) = (0, 0);
        self.eol = false;
        self.whole &= self.d.bang || !self.is_empty();
        if !was_empty && self.is_empty() {
            // 有几句是配置定的：只有一句时没有别的可换，取的时候还要再取一次余数。
            let n = tips();
            self.tip = (self.tip + 1 + (fmt::now_ms() % (n as u64 - 1).max(1)) as usize) % n;
        }
    }

    fn set(&mut self, d: Draft) {
        let was = self.is_empty();
        self.d = d;
        self.cur = self.d.text.len();
        self.touch(was);
    }

    pub fn insert(&mut self, s: &str) {
        self.d.text.insert_str(self.cur, s);
        self.cur += s.len();
        self.touch(true);
    }

    /// 整个换成这段字（命令列表补全、撤回的那一句）。
    #[lean]
    pub fn replace(&mut self, s: &str) {
        self.set(Draft { text: tidy(s.into()), ..Draft::default() });
    }

    /// 框里的是要运行的命令。
    pub fn bang(&self) -> bool {
        self.d.bang
    }

    /// 框里的变成要运行的命令，或者变回话。原来是命令的成了后面的一段，前面补回 `!`。
    #[cold]
    pub fn turn(&mut self, bang: bool) {
        if self.d.bang && !self.is_empty() {
            self.d.text.insert(0, BANG);
            self.cur += 1;
        }
        self.d.bang = bang;
        self.touch(true);
    }

    /// 框里的是 `/命令` 的话，斜杠后面的字。要运行的命令可以是一条路径，不算。
    pub fn slash(&self) -> Option<&str> {
        self.d.text.strip_prefix("/").filter(|_| !self.d.bang)
    }

    /// 是不是应急模式。
    pub fn rescued(&self) -> bool {
        self.rescue
    }

    /// 框里的字，块写成块上的字：交给外部编辑器。
    #[cold]
    pub fn written(&self) -> String {
        let mut out = String::new();
        self.d.unfold(&mut out, &mut Vec::new());
        out
    }

    /// 外部编辑器写好的字换进框里。块上的字照先后还找得到的，接回原来的块；删掉了的不要（照旧版）。
    #[lean]
    pub fn rewritten(&mut self, text: &str) {
        let (mut d, mut text, mut from) = (core::mem::take(&mut self.d), tidy(text.into()), 0);
        for c in d.text.chars() {
            let Some(body) = d.paste_of(c) else { continue };
            let mut on = String::new();
            label(body, &mut on);
            if let Some(at) = fmt::find(&text.as_bytes()[from..], on.as_bytes()) {
                from += at;
                text.replace_range(from..from + on.len(), c.encode_utf8(&mut [0; 4]));
            }
        }
        d.text = text;
        d.sweep();
        self.set(d);
    }

    /// 没送出去的几条退回来，交回不能放进框里的。话接在一起，放在框里的字前面；命令一和别的字接上就成了别的意思，只有框里空着、退回来的又都是命令的
    /// 时候，头一条放进去。框里正写着命令的，哪一条都不放。
    #[lean]
    pub fn accept(&mut self, mut all: Vec<Said>) -> Vec<Said> {
        let rescue = self.rescue;
        let order = #[cold] |bang: bool, text: &str| bang || menu::asked(text, rescue).is_some();
        let words = all.iter().any(#[cold] |s| !order(s.bang, &s.text));
        let (mut said, mut k) = (Said::default(), 0);
        // 全是命令的，框里空着才放头一条；有话的只放话，框里正写着命令的也不放。
        let open = self.is_empty() || words && !order(self.d.bang, &self.d.text);
        if open {
            while let Some(s) = all.get(k) {
                if words && order(s.bang, &s.text) {
                    k += 1;
                    continue;
                }
                said.add(all.remove(k));
                if !words {
                    break;
                }
            }
        }
        if !said.text.is_empty() {
            self.turn(said.bang);
            self.put_back(&said.text, &said.pasted, &said.images);
        }
        all
    }

    /// 没有放进框里的几条收在清掉的几份里，按 ↑ 先翻到它们；框里的字、光标不动。输入历史里也有它们，但是历史可以关掉，太长的一条也会截断。
    ///
    /// 这几条不会挤掉：以前清掉的先挤，还放不下就这一次多留几份。发出一句话、再清一次以后照平常的来，历史里没有的（[`Draft::only`]）一直留着，直到把它发出去。
    #[lean]
    pub fn put_by(&mut self, all: Vec<Said>) {
        // 正翻着的：不翻了，框里的留着，翻之前的草稿也留一份。
        let draft = core::mem::take(&mut self.draft);
        self.back = 0;
        let new = all.len() + !draft.text.is_empty() as usize;
        self.cleared.push(draft);
        for s in &all {
            // 历史里还有别的，也记着是哪个会话说的，所以留几倍的余地。
            let only = s.text.len() * 4 >= hist_bytes().min(entry_bytes());
            let mut d = Draft { bang: s.bang, only, ..Draft::default() };
            d.text = d.gather(&s.text, &s.pasted, &s.images);
            self.cleared.push(d);
        }
        self.trim(new);
        // 不照框里的字筛。
        self.whole = true;
    }

    /// 有没有收着的几份。
    pub fn puts_by(&self) -> bool {
        !self.cleared.is_empty()
    }

    /// 收着的几份交出去：没有框可以翻的地方（shell 的命令行）自己写出来。
    #[lean]
    pub fn put_out(&mut self) -> Vec<Said> {
        let (mut all, mut cleared) = (Vec::new(), core::mem::take(&mut self.cleared));
        for d in &mut cleared {
            core::mem::swap(&mut self.d, d);
            all.push(self.both("", 0).0);
            core::mem::swap(&mut self.d, d);
        }
        all
    }

    /// 没送出去的话退回来：放在框里已有的字前面，隔一个空行；光标留在原来的字上。`pasted` 那几段、`images` 那几张（见 [`Input::both`]）照当初收成块。
    #[lean]
    pub fn put_back(&mut self, said: &str, pasted: &[(usize, usize, u8)], images: &str) {
        let s = self.d.gather(said, pasted, images);
        let was = self.is_empty();
        let old = self.d.text.len();
        if !was {
            self.d.text.insert_str(0, "\n\n");
        }
        self.d.text.insert_str(0, &s);
        self.cur += self.d.text.len() - old;
        self.touch(was);
    }

    /// 放一个块占着位置，等剪贴板，或者等拖进来的 `said` 认出来是不是文件；`later` 是前一块还没有读到，排着。它和别的块一样跟着字走；删掉它就是不贴了。
    /// 块上没有字：先写一句、读到了再换掉，光标就要左右跑两次。
    #[cold]
    #[inline(never)]
    pub fn hold(&mut self, said: &str, later: bool) -> bool {
        self.cut(true);
        let c = self.d.add("", &[if later { "\u{2}" } else { "" }, said].concat());
        self.insert(&c.map_or_else(#[cold] || tidy(said.into()), String::from));
        c.is_some()
    }

    /// 滚轮滚过，视口不跟着光标。
    #[cfg(test)]
    pub fn rolled(&self) -> bool {
        self.free
    }

    /// 框里看起来是什么样，光标在 `|` 那里；等着剪贴板的那一块看不见，写成 `⋯`。
    #[cfg(test)]
    pub fn seen(&self) -> String {
        let show = |s: &str| {
            let mut out = String::new();
            for c in s.chars() {
                match self.d.paste_of(c) {
                    Some(body) if body.starts_with("\u{1}\u{1}") => out.push('⋯'),
                    Some(body) => label(body, &mut out),
                    None => out.push(c),
                }
            }
            out
        };
        let (a, b) = self.d.text.split_at(self.cur);
        [&show(a), "|", &show(b)].concat()
    }

    #[cfg(test)]
    pub fn stashed(&self) -> bool {
        self.stash.is_some()
    }

    /// 每一份草稿：框里的在头一个，再是翻看以前的话时没有发的、暂存的、清掉的。
    #[cold]
    #[inline(never)]
    fn drafts(&mut self) -> Vec<&mut Draft> {
        let mut all = vec![&mut self.d, &mut self.draft];
        all.extend(&mut self.stash);
        all.extend(&mut self.cleared);
        all
    }

    /// 还没有读到的块在不在框里。
    #[cold]
    pub fn held(&self) -> bool {
        self.d.held(false).or_else(#[cold] || self.d.held(true)).is_some()
    }

    /// 正在读的那一块在不在，哪一份草稿里都算。
    #[cold]
    #[inline(never)]
    pub fn holds(&mut self) -> bool {
        self.drafts().iter().any(#[cold] |d| d.held(false).is_some())
    }

    /// 框里还没有读到的有没有剪贴板的。
    #[cold]
    pub fn asked(&self) -> bool {
        [false, true].iter().any(#[cold] |&next| self.d.held(next).is_some_and(#[cold] |h| h.1.is_empty()))
    }

    /// 正在读的，或者排着的，有没有拖进来的。
    #[cold]
    #[inline(never)]
    pub fn drops(&mut self) -> bool {
        self.drafts().iter().any(#[cold] |d| d.held(true).is_some() || d.held(false).is_some_and(#[cold] |h| !h.1.is_empty()))
    }

    /// 排着的头一块轮到了：交回它的原文，剪贴板的是空的。
    #[cold]
    #[inline(never)]
    pub fn next_held(&mut self) -> Option<String> {
        let d = self.drafts().into_iter().find(#[cold] |d| d.held(true).is_some())?;
        let (at, said) = d.held(true)?;
        let (said, k) = (String::from(said), d.text[at..].chars().next()? as u32 - ATOM);
        d.pastes[k as usize] = ["\u{1}\u{1}", &said].concat();
        Some(said)
    }

    /// 都不等了：拖进来的换回原文，剪贴板的去掉。
    #[cold]
    #[inline(never)]
    pub fn release(&mut self) {
        self.fill(Vec::new());
        while self.next_held().is_some() {
            self.fill(Vec::new());
        }
    }

    /// 框里有没有图。
    #[lean]
    pub fn has_image(&self) -> bool {
        self.d.text.chars().any(|c| self.d.paste_of(c).is_some_and(|s| s.as_bytes().first() == Some(&1) && image(s).is_some()))
    }

    /// 读到的几样换掉正在读的那个块，中间隔一个空格；拖进来的原文以空白结尾的（有的终端拖一次带一个空格），最后一样后面也留一个。一样都没有的，
    /// 拖进来的换回原文，剪贴板的只是去掉它。一样是一张图叫什么、日志里那一项名字后面的原文；或者一个文件块上写什么（`[` 开头）、它的路径；名字空着的
    /// 是一段字，拖进来的话是命令里的一条路径。块满了的写成路径。
    #[cold]
    #[inline(never)]
    pub fn fill(&mut self, mut got: Vec<(String, String)>) {
        let (here, mut len, mut last) = (self.d.held(false).map(#[cold] |h| h.0), 0, core::mem::take(&mut self.last));
        for d in self.drafts() {
            let Some((at, said)) = d.held(false) else { continue };
            let (mut new, dropped, spaced) = (String::new(), !said.is_empty(), said.ends_with(char::is_whitespace) && !got.is_empty());
            if got.is_empty() && dropped {
                let said = String::from(said);
                new = d.fold(tidy(said));
            }
            for (name, s) in &mut got {
                if !new.is_empty() {
                    new.push(' ');
                }
                if name.is_empty() {
                    let s = tidy(core::mem::take(s));
                    if dropped {
                        // 在命令里紧挨着上一次拖进来的：终端没有带空格的，两条路径会连成一条。`--file=` 后面的照旧连着。
                        if new.is_empty() && !last.is_empty() && d.text[..at].ends_with(&*last) {
                            new.push(' ');
                        }
                        last.clone_from(&s);
                    }
                    new.push_str(&d.fold(s));
                } else {
                    let (tag, item) = if name.starts_with('[') {
                        (core::mem::take(name), core::mem::take(s))
                    } else {
                        (["[", name, "]"].concat(), ["{\"name\":\"", name, "\"", s].concat())
                    };
                    match d.add(&tag, &item) {
                        Some(c) => new.push(c),
                        None => match json::root(&item).and_then(#[cold] |v| v.child("path")) {
                            Some(v) => {
                                let mut path = String::new();
                                v.unescape_into(&mut path);
                                new.push_str(&quoted(&path));
                            }
                            None => new.push_str(&item),
                        },
                    }
                }
            }
            new.push_str(if spaced { " " } else { "" });
            d.text.replace_range(at..at + ATOM_LEN, &new);
            len = new.len();
        }
        self.last = last;
        if let Some(at) = here {
            if self.cur > at {
                self.cur = self.cur - ATOM_LEN + len;
            }
            self.touch(false);
        }
        // 暂存里只有它的，去掉以后就是没有暂存。
        self.stash.take_if(#[cold] |d| d.text.is_empty());
    }

    /// 还没有说出去的图（框里的、暂存的、清掉还找得回来的）在日志里写什么，同 `Said::images`。
    #[cold]
    #[inline(never)]
    pub fn images(&mut self) -> String {
        let mut out = String::new();
        for d in self.drafts() {
            d.items(&mut out);
        }
        out
    }

    /// 整段选上。
    #[cold]
    pub fn pick(&mut self) {
        self.go(self.d.text.len());
        self.mark = Some(0);
        self.whole = !self.is_empty();
    }

    /// 选着的一截；一个字都没有选到的是 `None`。
    fn sel(&self) -> Option<(usize, usize)> {
        self.mark.filter(|&m| m != self.cur).map(|m| (m.min(self.cur), m.max(self.cur)))
    }

    /// 选着的字，块换回原文（图片是它的名字，文件是它的路径）。
    #[lean]
    pub fn chosen(&self) -> Option<String> {
        let (from, to) = self.sel()?;
        let mut out = String::new();
        for s in self.d.text[from..to].split_inclusive(is_atom) {
            let (plain, body) = self.d.part(s);
            fmt::put(&mut out, &[plain, body.map_or("", sent)]);
        }
        Some(out)
    }

    /// 删掉选着的一截；整段选着的算清掉的，按 ↑ 取得回来。`typed` 是接着要放进别的字。没有选着的交回 `false`。
    #[cold]
    fn cut(&mut self, typed: bool) -> bool {
        let Some((from, to)) = self.sel() else { return false };
        if to - from < self.d.text.len() {
            self.delete(from, to);
        } else {
            let bang = self.d.bang;
            self.clear();
            (self.whole, self.d.bang) = (typed, bang);
        }
        true
    }

    /// 光标在最前面时按了 `!`：框里的变成要运行的命令。前面已经有一个的交回 false，是一个字。
    #[cold]
    fn shout(&mut self) -> bool {
        if self.d.text.starts_with(BANG) {
            return false;
        }
        self.d.bang = true;
        self.touch(true);
        true
    }

    /// 按着 Shift 移动光标：选字。选着字的时候按的键（照旧版的 `input/editor.rs`）：删除的只删掉它，放进字的先删掉它，←、→ 走到它的那一头，
    /// 别的只是不再选着。不用再往下办的交回 `true`。
    #[lean]
    fn marked(&mut self, act: Option<opt::Opt>, key: Key, mods: u8) -> bool {
        if mods & SHIFT != 0 && !matches!(key, Key::Char(_)) && extends(act, key, mods) {
            self.mark.get_or_insert(self.cur);
            return false;
        }
        if self.mark.is_none() {
            return false;
        }
        let erase = match act {
            Some(act) => matches!(act, opt::DELETE_WORD),
            None => matches!(key, Key::Back | Key::Del) || key == Key::Char('h') && mods & CTRL != 0,
        };
        let typed = matches!(act, Some(opt::NEWLINE)) || act.is_none() && matches!(key, Key::Char(_)) && mods & (CTRL | ALT) == 0;
        if erase || typed {
            return self.cut(typed) && erase;
        }
        let sel = self.sel();
        self.mark = None;
        match (sel, act, key) {
            (Some((from, _)), None, Key::Left) => self.go(from),
            (Some((_, to)), None, Key::Right) => self.go(to),
            (Some(_), None, Key::Esc) => {}
            _ => return false,
        }
        true
    }

    /// 鼠标按在框里：光标放到它底下；`drag` 是按着拖，从按下的地方选到这里。`x`、`y` 从头一个字那一格数，出了边的贴到边上，拖出上下边的字跟着滚；
    /// 字宽 `width` 列，露着 `shown` 行。交回光标在第几个字节。
    #[lean]
    pub fn point(&mut self, (x, y): (i32, i32), (width, shown): (u16, u16), drag: bool) -> usize {
        self.layout(width);
        let shown = shown as i32;
        if drag && y < 0 {
            self.scroll = self.scroll.saturating_sub(1);
        } else if drag && y >= shown {
            self.scroll = (self.scroll + 1).min(self.rows.len().saturating_sub(shown as usize));
        }
        let r = (self.scroll + y.clamp(0, shown - 1) as usize).min(self.rows.len() - 1);
        let from = self.mark.filter(|_| drag);
        self.reach(r, if y < 0 { 0 } else { x.max(0) as usize }, true);
        self.mark = from.or(Some(self.cur));
        self.cur
    }

    /// 双击：选中光标那里连着的同一种字（[`kind`]，照旧版的 `word_at`）。
    #[lean]
    pub fn pick_word(&mut self) {
        let t = &self.d.text;
        // 从这一行开头看起；上一行末尾的空白和它连着，算在内。
        let line = t[..self.cur].rfind('\n').map_or(0, |n| t[..n].trim_end().len());
        let (mut from, mut at, mut last) = (line, line, None);
        while let Some(c) = t[at..].chars().next() {
            if last != Some(kind(c)) {
                if at > self.cur {
                    break;
                }
                (from, last) = (at, Some(kind(c)));
            }
            at += text::cluster(&t[at..]).0.max(c.len_utf8());
        }
        if self.cur < t.len() {
            self.go(at);
            self.mark = Some(from);
        }
    }

    /// 滚轮：只滚框里的字，光标留在原处。
    #[cold]
    pub fn roll(&mut self, by: isize) {
        (self.scroll, self.free) = (self.scroll.saturating_add_signed(by), true);
    }

    /// 收下一次粘贴：长的收成粘贴块，原文移进去不拷。
    pub fn paste(&mut self, s: String) {
        if self.mark.is_some() {
            self.cut(true);
        }
        let s = self.d.fold(tidy(s));
        self.insert(&s);
    }

    /// `at` 前一个字从哪开始（零宽的跟着前面的字走）。
    fn before(&self, mut at: usize) -> usize {
        for (i, c) in self.d.text[..at].char_indices().rev() {
            at = i;
            if text::char_width(c) > 0 || c == '\n' {
                break;
            }
        }
        at
    }

    fn after(&self, at: usize) -> usize {
        at + text::cluster(&self.d.text[at..]).0.max(self.d.text[at..].chars().next().map_or(0, char::len_utf8))
    }

    /// 往前、往后一个词的边界：走过空白，再走过连着的同一种字（[`kind`]）。
    fn word(&self, back: bool) -> usize {
        let (mut at, mut last) = (self.cur, 0);
        loop {
            let next = if back { self.before(at) } else { self.after(at) };
            let now = self.d.text[at.min(next)..].chars().next().map_or(0, kind);
            if next == at || last != 0 && now != last {
                return at;
            }
            (at, last) = (next, now);
        }
    }

    fn delete(&mut self, from: usize, to: usize) {
        let was = self.is_empty();
        let gone = !self.d.pastes.is_empty() && self.d.holds(from, to);
        self.d.text.replace_range(from..to, "");
        if gone {
            self.d.sweep();
        }
        self.cur = from;
        self.touch(was);
    }

    /// 安静下来了：排过的字留着，多占的还回去。很长的一段（外部编辑器写回来的）发走以后，那么大的两块不再一直留着。
    #[inline(never)]
    pub fn rest(&mut self) {
        // 这时少用的代码刚放掉，多占得不到一页的不值得为它载入。
        if self.disp.capacity() - self.disp.len() > 4096 {
            self.slim();
        }
    }

    #[lean]
    fn slim(&mut self) {
        self.disp.shrink_to_fit();
        self.rows.shrink_to_fit();
    }

    fn layout(&mut self, width: u16) {
        if self.laid == width {
            return;
        }
        self.laid = width;
        let Input { d, disp, rows, chips, .. } = self;
        disp.clear();
        rows.clear();
        chips.clear();
        if d.pastes.is_empty() {
            disp.push_str(&d.text);
        } else {
            d.unfold(disp, chips);
        }
        let (mut start, mut part) = (0u32, Vec::new());
        for l in disp.split('\n') {
            text::wrap(l, width as usize, &mut part);
            rows.extend(part.iter().map(|&(a, b)| (start + a, start + b)));
            start += l.len() as u32 + 1;
        }
        self.cur_d = self.to_disp(self.cur);
    }

    /// 光标在第几个视觉行。
    fn row(&self) -> usize {
        let r = self.rows.iter().rposition(|r| r.0 as usize <= self.cur_d).unwrap_or(0);
        if self.eol && r > 0 && self.rows[r].0 as usize == self.cur_d { r - 1 } else { r }
    }

    /// 原文里的位置，在显示用的字里是哪。只看有几个粘贴块，不看有多少字。字刚变过、还没有重新排的时候，块还是旧的：得到的不准，排的时候重算。
    fn to_disp(&self, at: usize) -> usize {
        self.chips.iter().fold(at, |d, &(from, to)| if d > from as usize { (d + (to - from) as usize).saturating_sub(ATOM_LEN) } else { d })
    }

    /// 反过来（落在粘贴块中间的算块前）。
    #[cold]
    fn to_text(&self, d: usize) -> usize {
        // 上一块后面是显示用的字里的 `on`、原文里的 `at`。
        let (mut on, mut at) = (0, 0);
        for &(from, to) in &self.chips {
            if d < to as usize {
                return at + d.min(from as usize) - on;
            }
            (on, at) = (to as usize, at + from as usize - on + ATOM_LEN);
        }
        at + d - on
    }

    /// 选着的一截在显示用的字里从哪到哪；没有选着的是空的。
    #[cold]
    fn sel_d(&self) -> (usize, usize) {
        self.sel().map_or((0, 0), #[cold] |(from, to)| (self.to_disp(from), self.to_disp(to)))
    }

    /// 光标放到第 `r` 行的第 `col` 列；这一列在一个宽字中间的放在它前面，`half` 是指着它的右半边就放在它后面。
    #[lean]
    fn reach(&mut self, r: usize, col: usize, half: bool) {
        let (a, b) = self.rows[r];
        let (mut d, mut w) = (a as usize, 0);
        while d < b as usize {
            let (n, cw) = text::cluster(&self.disp[d..b as usize]);
            if n == 0 || w + if half { cw.div_ceil(2) } else { cw } > col {
                break;
            }
            w += cw;
            d += n;
        }
        // 指着块的中间的，算在近的那一头。
        if half && let Some(&(from, to)) = self.chips.iter().find(#[cold] |c| (c.0 as usize) < d && d < c.1 as usize) {
            d = if d - from as usize <= to as usize - d { from } else { to } as usize;
        }
        self.go(self.to_text(d));
        // 走到折出来的一行的末尾：算在这一行。
        self.eol = d == b as usize && self.rows.get(r + 1).is_some_and(|r| r.0 == b);
    }

    /// 上下移一个视觉行，停在原来那一列；已经在头一行、末一行的交回 `false`。
    fn vertical(&mut self, down: bool, width: u16) -> bool {
        self.layout(width);
        let r = self.row();
        let to = if down { r + 1 } else { r.wrapping_sub(1) };
        if to >= self.rows.len() {
            return false;
        }
        self.reach(to, text::width(&self.disp[self.rows[r].0 as usize..self.cur_d]), false);
        true
    }

    /// 把输入历史读进内存（只读一次），不等硬盘：在另一个线程里读，读好了叫一声事件循环。界面启动以后趁空闲调；在那以前就按了 ↑ 的、说了话的，
    /// 那时候调。
    pub fn load_history(&mut self) {
        let (keep, entry) = (hist_bytes(), entry_bytes());
        let Some(path) = self.path.clone().filter(|_| !core::mem::replace(&mut self.loaded, true) && keep > 0) else { return };
        let to = self.coming.insert(Arc::default()).clone();
        sys::aside(64 << 10, move || {
            *to.lock().unwrap_or_else(PoisonError::into_inner) = Some(read_history(&path, keep, entry));
            ev::poke();
        });
    }

    /// 历史换成只有会话 `of` 里说的，空的是都要；本来就是的交回 `false`。正翻着的一条留在框里，没发的草稿收进清掉的几份。
    #[lean]
    pub fn belong(&mut self, of: &str) -> bool {
        if *self.of == *of {
            return false;
        }
        self.of = of.to_owned();
        if self.back > self.cleared.len() {
            let draft = core::mem::take(&mut self.draft);
            self.keep(draft);
            (self.back, self.recalled, self.whole) = (0, false, true);
        }
        self.owed = 0;
        let hist = core::mem::take(&mut self.hist);
        let Some(path) = self.path.clone() else {
            // 没有文件的，每一条在内存里都是文件里那样的一行。
            let mut all = core::mem::take(&mut self.others);
            all.extend(hist);
            for h in all {
                if by(&h, of) { &mut self.hist } else { &mut self.others }.push(h);
            }
            return true;
        };
        // 说过了还没有写的先写，写好了再读；这以后说的，读到的里面不会有。
        self.save(true);
        let (keep, entry) = (hist_bytes(), entry_bytes());
        (self.loaded, self.coming) = (true, None);
        if keep > 0 {
            let (to, of, written) = (self.coming.insert(Arc::default()).clone(), self.of.clone(), disk::waiter());
            sys::aside(64 << 10, #[cold] move || {
                written();
                let all = if of.is_empty() { read_history(&path, keep, entry) } else { read_own(&path, &of, keep) };
                *to.lock().unwrap_or_else(PoisonError::into_inner) = Some(all);
                ev::poke();
            });
        }
        true
    }

    /// 输入历史还在读。
    pub fn loading(&self) -> bool {
        self.coming.is_some()
    }

    /// 读好了的输入历史收进来，这时已经说过的几句接在后面。等着它的几下 ↑ 接着翻，框里的字换了交回 `true`。
    pub fn land(&mut self) -> bool {
        let Some(mut all) = self.coming.as_ref().and_then(|c| c.lock().unwrap_or_else(PoisonError::into_inner).take()) else { return false };
        self.coming = None;
        split::settled();
        self.save(false);
        all.append(&mut self.hist);
        self.hist = all;
        self.trim_history();
        let owed = core::mem::take(&mut self.owed);
        (0..owed).for_each(|_| self.browse(true));
        owed > 0
    }

    /// 说过的几句交给写盘线程记进文件。历史还在读的先攒着，读到的里面就不会有它们；`now` 是要退出了，不等。
    pub fn save(&mut self, now: bool) {
        // 打开（没有就建）也归写盘线程。
        if !self.late.is_empty()
            && (now || self.coming.is_none())
            && let Some(p) = &self.path
            && let Ok(out) = fsx::nothing().and_then(Out::new)
        {
            out.later(p);
            out.append(core::mem::take(&mut self.late));
        }
    }

    /// 内存里的历史超过 [`hist_bytes`] 就丢最早的。
    fn trim_history(&mut self) {
        let mut bytes: usize = self.hist.iter().map(|h| cost(h)).sum();
        let mut drop = 0;
        while bytes > hist_bytes() {
            bytes -= cost(&self.hist[drop]);
            drop += 1;
        }
        self.hist.drain(..drop);
    }

    /// 正看着的那一份翻走以后放回哪里；输入历史里的不放回。
    fn slot(&mut self) -> Option<&mut Draft> {
        if self.back == 0 {
            return Some(&mut self.draft);
        }
        let k = self.cleared.len().checked_sub(self.back)?;
        Some(&mut self.cleared[k])
    }

    /// 照框里的字翻，下一份是第几份；没有了的是 `None`。
    #[lean]
    fn next(&self, older: bool) -> Option<usize> {
        let all = self.cleared.len() + self.hist.len();
        // 0 是翻之前的，总要回得去；输入历史里和打的字一模一样的跳过。
        let longer = #[cold] |t: &str| t.len() > self.prefix.len() && t.starts_with(&self.prefix);
        let fits = #[cold] |k: &usize| match self.cleared.len().checked_sub(*k) {
            Some(n) => self.cleared.get(n).is_none_or(#[cold] |d| d.listed().starts_with(&self.prefix)),
            None if self.hist[all - k].starts_with(LINE) => longer(&recall(&self.hist[all - k]).listed()),
            None => longer(&self.hist[all - k]),
        };
        if older { (self.back + 1..=all).find(fits) } else { (0..self.back).rfind(fits) }
    }

    /// 挨着的一份是第几份。
    #[inline(always)]
    fn step(&self, older: bool) -> Option<usize> {
        if older { Some(self.back + 1).filter(|&k| k <= self.cleared.len() + self.hist.len()) } else { self.back.checked_sub(1) }
    }

    /// 框里有字的时候翻，下一份是第几份：先记下照什么翻。
    #[lean]
    fn sift(&mut self, older: bool) -> Option<usize> {
        if self.back == 0 || !self.recalled {
            self.prefix = if self.whole || self.is_empty() && !self.d.bang { String::new() } else { self.d.listed() };
        }
        // 历史里的一条改过了：历史照旧，改成的算清掉的一份，从它接着翻。
        let edited = self.back > self.cleared.len() && !self.recalled && !self.is_empty();
        if edited {
            let d = core::mem::take(&mut self.d);
            self.keep(d);
            self.back = 1;
        }
        let to = if self.prefix.is_empty() { self.step(older) } else { self.next(older) };
        // 没有别的了，还是刚收进去的那一份。
        if edited
            && to.is_none()
            && let Some(slot) = self.slot()
        {
            self.d = core::mem::take(slot);
        }
        to
    }

    /// 往更早（`older`）或更新翻一份。
    fn browse(&mut self, older: bool) {
        self.load_history();
        // 从空着的框翻起的一份一份翻。
        let bare = self.is_empty() && !self.d.bang || self.recalled && self.back > 0;
        let to = if bare && self.prefix.is_empty() { self.step(older) } else { self.sift(older) };
        let Some(to) = to else {
            // 更早的还在读。
            self.owed = if older && self.coming.is_some() { self.owed + 1 } else { 0 };
            return;
        };
        let all = self.cleared.len() + self.hist.len();
        // 框里空着的不用放回：它在那里的一格已经是空的，或者上面刚收进去。
        let d = core::mem::take(&mut self.d);
        if (!d.text.is_empty() || d.bang)
            && let Some(slot) = self.slot()
        {
            *slot = d;
        }
        self.back = to;
        let d = match self.slot() {
            Some(slot) => core::mem::take(slot),
            None => recall(&self.hist[all - to]),
        };
        self.set(d);
        self.recalled = true;
    }

    /// 内存里的输入历史，老的在前；它的文件，不留在内存里的（`tui.history_kb` 是 0）没有。
    pub fn past(&self) -> (&[String], Option<&std::path::Path>) {
        (&self.hist, self.path.as_deref().filter(|_| hist_bytes() > 0))
    }

    /// 框里换成一条更早的、不在内存里的历史：放在最老的那一头，发送以后照上限丢掉。
    #[cold]
    pub fn bring(&mut self, h: String) {
        self.hist.insert(0, h);
        self.recall(self.hist.len());
    }

    /// 框里换成 [`Input::past`] 里从新的数第 `n` 条（从 1 起），和一下一下按 ↑ 翻到它一样：没发的草稿、改过的都还翻得到。
    #[cold]
    pub fn recall(&mut self, n: usize) {
        while self.back > 0 {
            self.browse(false);
        }
        // 数的是第几条，不照框里的字筛。
        self.whole = true;
        for _ in 0..self.cleared.len() + n.min(self.hist.len()) {
            self.browse(true);
        }
        self.whole = false;
    }

    /// 暂存：框里有字就存起来，空的就取回，两边都有就互换。
    #[lean]
    fn swap_stash(&mut self) {
        let mine = core::mem::take(&mut self.d);
        let theirs = self.stash.take().unwrap_or_default();
        self.stash = (!mine.text.is_empty()).then_some(mine);
        self.set(theirs);
    }

    /// 清空（清掉的不进历史），也不再编辑上一句；原来就是空的、也没在编辑的交回 `false`。正翻着的时候清空，翻之前没发的那些字也留一份。
    #[lean]
    pub fn clear(&mut self) -> bool {
        let editing = self.editing.take().is_some();
        if self.is_empty() {
            return editing;
        }
        let (draft, d) = (core::mem::take(&mut self.draft), core::mem::take(&mut self.d));
        self.keep(draft);
        self.keep(d);
        self.back = 0;
        self.set(Draft::default());
        true
    }

    /// 收进清掉的几份；空的不收。`/undo` 之前清掉的草稿、撤回的原话、换掉原话又清掉的字，各算一份。
    fn keep(&mut self, d: Draft) {
        self.cleared.push(d);
        self.trim(0);
    }

    /// 空的不要，太多了的挤掉最早的几份；至少留 `least` 份。
    fn trim(&mut self, least: usize) {
        self.cleared.retain(|d| !d.text.is_empty());
        let mut over = self.cleared.len().saturating_sub(least.max(opt::CLEARED.get() as usize));
        self.cleared.retain(|d| {
            let stays = d.only || over == 0;
            over -= !stays as usize;
            stays
        });
    }

    /// 框里的话，粘贴块换回原文，记着各从第几个字节到第几个；图片换成它的名字，另记在一边。
    #[cfg(test)]
    fn said(&mut self) -> Said {
        self.both("", 0).0
    }

    /// 框里的话（粘贴块换回原文，记着各从第几个字节到第几个；图片换成它的名字，另记在一边），和有块的、开头有 `!` 的一条历史（见 [`entry`]；别的是空的）。
    /// 块的写法同旧版的：`{"start","end","text"}` 是块上写的字在 `text` 的哪里、它的原文；图片的 `text` 是块上写的字，另有 `"image":true`、
    /// `path`，再多记日志里的那几格；文件的 `text` 是发送的路径，另有不带引号的 `path`。历史里贴的字一共至多留 `left` 个字节，是 0 的不留块。
    #[cold]
    #[inline(never)]
    fn both(&mut self, sid: &str, mut left: usize) -> (Said, String) {
        let (mut said, mut text, mut blocks, mut image_in, folds) = (Said { bang: self.d.bang, ..Said::default() }, String::new(), String::new(), false, left > 0);
        text.push_str(if said.bang { "!" } else { "" });
        // 前一块是文件：路径和后面的字之间要有空白，不然分不清路径到哪里为止。
        let mut apart = false;
        for s in self.d.text.split_inclusive(is_atom) {
            let (plain, body) = self.d.part(s);
            let file = body.and_then(halves).filter(#[cold] |b| b.0.starts_with('[') && !b.1.starts_with('{'));
            // 命令里的只隔开挨着的两个文件：别的地方连着写（`--file=`）是人要的。
            if core::mem::take(&mut apart) && !s.starts_with(char::is_whitespace) && (!said.bang || file.is_some() && plain.is_empty()) {
                said.text.push(' ');
            }
            said.text.push_str(plain);
            apart = file.is_some();
            if apart && !said.bang && said.text.ends_with(#[cold] |c: char| !c.is_whitespace()) {
                said.text.push(' ');
            }
            let (at, from) = (said.text.len(), text.len() + plain.len());
            match file {
                // 命令里的由 shell 去读。
                Some((_, path)) if said.bang => said.text.push_str(&word(fmt::unquoted(path))),
                _ => said.text.push_str(body.map_or("", sent)),
            }
            fmt::put(&mut text, &[plain]);
            let Some(body) = body else { continue };
            label(body, &mut text);
            let (mut kept, mut more) = (upto(body, left), String::new());
            if let Some((name, item)) = image(body) {
                (image_in, kept) = (true, name);
                pictured(item, &mut more);
            } else {
                let mut kind = acp::WORDS;
                if let Some((tag, path)) = file {
                    kind = if tag.ends_with("/]") { acp::FOLDER } else { acp::FILE };
                    kept = path;
                    more = fmt::fill(",\"path\":\"@\"", &[Arg::S(fmt::unquoted(path))]);
                }
                // 命令里的路径照平常的字显示。
                if kind == acp::WORDS || !said.bang {
                    said.pasted.push((at, said.text.len(), kind));
                }
            }
            left = left.saturating_sub(kept.len());
            let sep = if blocks.is_empty() { ",\"blocks\":[" } else { "," };
            blocks += &fmt::fill("%{\"start\":%,\"end\":%,\"text\":\"@\"%}", &[Arg::S(sep), Arg::N(from as u64), Arg::N(text.len() as u64), Arg::S(kept), Arg::S(&more)]);
        }
        self.pictured = image_in;
        if image_in {
            self.d.items(&mut said.images);
        }
        blocks.push(']');
        blocks.push_str(if !said.bang && text.starts_with(BANG) { WORDS } else { "" });
        let line = if folds && blocks.starts_with(',') {
            entry(sid, &text, &blocks)
        } else if said.bang || said.text.starts_with(BANG) {
            shouted(sid, upto(&said.text, entry_bytes()), said.bang)
        } else {
            String::new()
        };
        (said, line)
    }

    #[cfg(test)]
    pub fn take(&mut self) -> Option<Said> {
        self.take_in("s😀")
    }

    /// 取走要在会话 `sid` 里发送的话（见 [`Input::both`]）并记进输入历史；全是空白的不取。
    pub fn take_in(&mut self, sid: &str) -> Option<Said> {
        if self.d.text.trim().is_empty() {
            return None;
        }
        let command = menu::asked(&self.d.text, self.rescue).is_some();
        // 记进历史的截到 `entry_bytes`，送出去的是整条：框里的字先占，剩下的给贴的字；都占满了的不留块。
        let left = entry_bytes().saturating_sub(self.d.text.len());
        // 没有块、开头也没有 `!` 的不走上面那一段少用的代码。
        let (said, mut line) = if self.d.pastes.is_empty() && !self.d.bang && !self.d.text.starts_with(BANG) {
            (Said { text: core::mem::take(&mut self.d.text), ..Said::default() }, String::new())
        } else {
            self.both(sid, left)
        };
        let out = &said.text;
        // 没有文件的，在内存里也整行记着：列出来的时候要写多久以前。
        let (kept, whole) = (upto(out, entry_bytes()), !line.is_empty() || self.path.is_none());
        if line.is_empty() {
            line = entry(sid, kept, "");
        }
        self.set(Draft::default());
        // 翻之前的草稿也算清掉的一份。发出一句话了，这几份才不要（同旧版），连粘贴块一起放掉；命令不算。
        let draft = core::mem::take(&mut self.draft);
        self.keep(draft);
        if said.bang || !command {
            self.cleared.retain(|d| d.only);
        }
        self.load_history();
        if self.path.is_some() {
            self.late.extend_from_slice(&line.as_bytes()[1..]);
            self.save(false);
        }
        // 有块的、开头是 `!` 的，在内存里记的也是文件里的那一行。
        remember(&mut self.hist, if whole { line.trim_end() } else { kept }, hist_bytes());
        self.trim_history();
        self.back = 0;
        Some(said)
    }

    fn go(&mut self, at: usize) {
        (self.cur, self.cur_d, self.free) = (at, self.to_disp(at), false);
    }

    /// 一个编辑键；不是输入框管的键交回 `false`。`width` 是框里字的宽。
    pub fn key(&mut self, key: Key, mods: u8, width: u16) -> bool {
        let (plain, act) = (mods & (CTRL | ALT) == 0, keys::act(key, mods, 0));
        if (self.mark.is_some() || mods & SHIFT != 0 && !matches!(key, Key::Char(_))) && self.marked(act, key, mods) {
            return true;
        }
        // 行尾的算法只管到下一个键：End、上下移会重新定。
        let eol = core::mem::take(&mut self.eol);
        if let Some(act) = act {
            match act {
                opt::NEWLINE => self.insert("\n"),
                opt::DELETE_WORD => self.delete(self.word(true), self.cur),
                opt::STASH => self.swap_stash(),
                opt::TEXT_START => self.go(0),
                opt::TEXT_END => self.go(self.d.text.len()),
                opt::WORD_LEFT => self.go(self.word(true)),
                opt::WORD_RIGHT => self.go(self.word(false)),
                _ => return false,
            }
            return true;
        }
        match key {
            Key::Char(BANG) if plain && self.bangs && self.cur == 0 && self.shout() => {}
            Key::Back if self.d.bang && self.is_empty() => self.turn(false),
            Key::Char('h') if mods & CTRL != 0 => self.delete(self.before(self.cur), self.cur),
            Key::Back => self.delete(self.before(self.cur), self.cur),
            Key::Del => self.delete(self.cur, self.after(self.cur)),
            Key::Left => self.go(self.before(self.cur)),
            Key::Right => self.go(self.after(self.cur)),
            Key::Home | Key::End => {
                self.eol = eol;
                self.layout(width);
                let r = self.row();
                let (a, b) = self.rows[r];
                self.go(self.to_text((if key == Key::Home { a } else { b }) as usize));
                self.eol = key == Key::End && self.rows.get(r + 1).is_some_and(|n| n.0 == b);
            }
            Key::Up | Key::Down => {
                self.eol = eol;
                if !self.vertical(key == Key::Down, width) && !crate::EDITS_FILE {
                    self.browse(key == Key::Up);
                }
            }
            Key::Char(c) if plain && !text::barred(c) && !is_atom(c) => self.insert(c.encode_utf8(&mut [0; 4])),
            _ => return false,
        }
        true
    }

    /// 没有边框、没有占位的一块（配置程序的窗）：照 `width` 列折行，露 `height` 行，一行一行交给 `row`；交回光标在第几列、第几行。
    #[allow(dead_code)] // 主程序不用
    pub fn show(&mut self, width: u16, height: usize, row: &mut dyn FnMut(&str)) -> (u16, u16) {
        self.layout(width);
        let r = self.row();
        self.scroll = self.scroll.clamp((r + 1).saturating_sub(height), r).min(self.rows.len().saturating_sub(height));
        let tab = " ".repeat(opt::TAB.get() as usize);
        self.rows.iter().skip(self.scroll).take(height).for_each(|&(a, b)| row(&self.disp[a as usize..b as usize].replace(TAB_CHAR, &tab)));
        let col = text::width(&self.disp[self.rows[r].0 as usize..self.cur_d]).min(width as usize);
        (col as u16, (r - self.scroll) as u16)
    }

    /// 第 `vr` 行的字接到 `line` 后面，选着的字（`sel`，见 [`Input::sel_d`]）和正文里选中的一样反色；交回占几列。
    fn put_row(&self, vr: usize, width: usize, sel: (usize, usize), line: &mut Line) -> usize {
        // 行尾的空白可以超出框宽，画的时候不要。
        let (a, mut b) = (self.rows[vr].0 as usize, self.rows[vr].1 as usize);
        if text::width(&self.disp[a..b]) > width {
            b = a + self.disp[a..b].trim_end().len();
        }
        let (mut from, lead) = (a, line.text.len());
        for &(ca, cb) in &self.chips {
            let (ca, cb) = ((ca as usize).clamp(from, b), (cb as usize).clamp(from, b));
            line.push(&self.disp[from..ca], theme::TEXT);
            line.push(&self.disp[ca..cb], Sty { bg: Bg::Chip, ..Sty::of(Role::Chip).with(BOLD) });
            from = cb;
        }
        line.push(&self.disp[from..b], theme::TEXT);
        if sel.0 < sel.1 {
            invert(line, lead, (a, b), sel);
        }
        text::width(&self.disp[a..b])
    }

    /// [`Input::below`] 画的字有多宽，连缩进的两列、提示符和一个空格是 `w` 列。
    const LEAD: u16 = 4;

    /// 那时一共折成几行。
    #[cold]
    pub fn rows(&mut self, w: u16) -> u16 {
        self.layout(w.saturating_sub(Self::LEAD + 1).max(1));
        self.rows.len().max(1) as u16
    }

    /// 接在 shell 的提示符下面画的，没有边框：从第 `y` 行起，至多 `most` 行，没有字时空着一行。交回画了几行、光标该停的格子。
    #[cold]
    #[inline(never)]
    pub fn below(&mut self, scr: &mut Screen, w: u16, (y, most): (u16, u16), line: &mut Line) -> (u16, (u16, u16)) {
        let shown = self.rows(w).min(most) as usize;
        // 选字的代码和这里不挨着放，没有选的不叫它：shell 里答着的时候不多载入一片。
        let (r, width, sel) = (self.row(), self.laid as usize, if self.mark.is_some() { self.sel_d() } else { (0, 0) });
        self.scroll = self.scroll.clamp((r + 1).saturating_sub(shown), r).min(self.rows.len() - shown);
        for i in 0..shown {
            geo::clear(line);
            if !self.is_empty() {
                geo::pad(line, 2, theme::TEXT);
                line.mark(if self.scroll + i > 0 { ' ' } else { opt::ICON_PROMPT.char() }, Sty::of(Role::Level).with(BOLD));
                self.put_row(self.scroll + i, width, sel, line);
            }
            scr.line(y + i as u16, line);
        }
        let col = text::width(&self.disp[self.rows[r].0 as usize..self.cur_d]).min(width);
        (shown as u16, (Self::LEAD + col as u16, y + (r - self.scroll) as u16))
    }

    /// 整个框（连边框）有几行高：至多 `room` 行，字至少有一行。
    pub fn height(&mut self, g: &Geo, room: u16) -> u16 {
        self.layout(g.text_w);
        let most = (opt::MAX_ROWS.get() as usize).min(room.saturating_sub(2) as usize).max(1);
        self.rows.len().clamp(1, most) as u16 + 2
    }

    /// 从第 `y` 行起画，交回光标该停的格子；滚轮把它滚到外面去了的是 `None`。`home` 是空会话（占位写打开命令列表的提示），`name` 是会话的名字。
    pub fn draw(&mut self, scr: &mut Screen, g: &Geo, (y, height): (u16, u16), line: &mut Line, home: bool, name: Option<&str>) -> Option<(u16, u16)> {
        let shown = height as usize - 2;
        let (r, sel) = (self.row(), if self.mark.is_some() { self.sel_d() } else { (0, 0) });
        if !self.free {
            self.scroll = self.scroll.clamp((r + 1).saturating_sub(shown), r);
        }
        self.scroll = self.scroll.min(self.rows.len() - shown);
        // 要运行的命令：边框和提示符换一种颜色（同旧版）。
        let border = if self.d.bang { Sty::of(Role::Chip).with(BOLD) } else { Sty::of(Role::Border) };
        let width = g.text_w as usize;
        for (i, edge) in [("╭", "╮"), ("╰", "╯")].iter().enumerate() {
            geo::clear(line);
            geo::pad(line, g.box_x as usize, theme::TEXT);
            line.push(edge.0, border);
            geo::rep(line, "─", (g.box_w as usize).saturating_sub(2), border);
            line.push(edge.1, border);
            if i == 0 && (self.rescue || self.editing.is_some() || !self.agent.is_empty() || name.is_some()) {
                tag(g, self.editing.is_some(), self.rescue, &self.agent, name, border, line);
            }
            scr.line(y + if i == 0 { 0 } else { shown as u16 + 1 }, line);
        }
        for i in 0..shown {
            let vr = self.scroll + i;
            geo::clear(line);
            geo::pad(line, g.box_x as usize, theme::TEXT);
            line.push("│", border);
            geo::pad(line, (g.text_x - g.box_x - 3) as usize, theme::TEXT);
            let prompt = if self.stash.is_some() { opt::ICON_STASH } else { opt::ICON_PROMPT };
            if self.d.bang {
                line.push(if vr > 0 { "  " } else { "! " }, border);
            } else {
                line.mark(if vr > 0 || self.left { ' ' } else { prompt.char() }, Sty::of(Role::Level).with(BOLD));
            }
            let mut used = 0;
            if self.is_empty() && (self.d.bang || !self.bare) {
                let mut tip = String::from(" ");
                keys::told(if self.d.bang { tx::BANG_TIP.get() } else if home { opt::HOME_TIP.text(tx::TIPS.at(0).get()) } else { nth_tip(self.tip) }, width - 1, &mut tip);
                used = text::width(&tip);
                line.push(&tip, theme::DIM);
            } else if vr < self.rows.len() {
                used = self.put_row(vr, width, sel, line);
            }
            let mark = text::width(tx::STASHED.get());
            if vr == 0 && self.stash.is_some() && used + 1 + mark <= width {
                geo::pad(line, width - used - mark, theme::TEXT);
                line.push(tx::STASHED.get(), theme::DIM);
            } else {
                // 框只有一列宽时一个宽字也比它宽。
                geo::pad(line, width.saturating_sub(used), theme::TEXT);
            }
            geo::pad(line, g.pad_r as usize, theme::TEXT);
            line.push("│", border);
            scr.line(y + 1 + i as u16, line);
        }
        let col = text::width(&self.disp[self.rows[r].0 as usize..self.cur_d]).min(width);
        let down = r.checked_sub(self.scroll).filter(|&k| k < shown)?;
        Some((g.text_x + col as u16, y + 1 + down as u16))
    }
}

#[cfg(test)]
#[path = "input_order_tests.rs"]
mod order_tests;

#[cfg(test)]
mod tests {
    use super::super::term::SHIFT;
    use super::*;
    use crate::base::disk;

    /// 等输入历史读好、收进来。
    fn read(i: &mut Input) {
        i.load_history();
        while i.coming.is_some() {
            i.land();
        }
    }

    /// 硬盘停着：历史在 `path` 的输入框，还在读。[`go_on`] 是读到了。
    fn stuck(path: &std::path::Path) -> Input {
        Input { path: Some(path.into()), loaded: true, coming: Some(Arc::default()), ..Input::default() }
    }

    fn go_on(i: &mut Input) -> bool {
        *i.coming.as_ref().unwrap().lock().unwrap() = Some(read_history(i.path.as_ref().unwrap(), hist_bytes(), entry_bytes()));
        i.land()
    }

    /// 历史在 `path` 的输入框，读好了的。
    fn at(path: &std::path::Path) -> Input {
        let mut i = Input { path: Some(path.into()), ..Input::default() };
        read(&mut i);
        i
    }

    fn quoted(s: &str) -> String {
        let mut out = Vec::new();
        json::esc(s, &mut out);
        String::from_utf8(out).unwrap()
    }

    /// 文件里每一条的 `text`。
    fn texts(path: &std::path::Path) -> Vec<String> {
        let read = |l: &str| {
            let mut s = String::new();
            json::get(l, &["text"]).unwrap().unescape_into(&mut s);
            s
        };
        std::fs::read_to_string(path).unwrap().lines().map(read).collect()
    }

    fn typed(s: &str) -> Input {
        let mut i = Input::default();
        i.insert(s);
        i
    }

    #[test]
    fn edits_by_word_and_by_character() {
        let mut i = typed("你好 world 结尾😀");
        assert!(i.key(Key::Back, 0, 40));
        assert_eq!(i.text(), "你好 world 结尾");
        i.key(Key::Char('w'), CTRL, 40);
        assert_eq!(i.text(), "你好 world ");
        i.key(Key::Back, ALT, 40);
        assert_eq!(i.text(), "你好 ");
        i.key(Key::Char('a'), CTRL, 40);
        i.key(Key::Del, 0, 40);
        assert_eq!(i.text(), "好 ");
        i.key(Key::Right, CTRL, 40);
        i.key(Key::Char('x'), 0, 40);
        assert_eq!(i.text(), "好x ");
        i.key(Key::Left, 0, 40);
        i.key(Key::Left, 0, 40);
        i.key(Key::Enter, SHIFT, 40);
        assert_eq!(i.text(), "\n好x ");
        assert!(!i.key(Key::Char('c'), CTRL, 40));
    }

    /// 应急模式：上边框右边写明，别的一格不差；放不下的照平常画。输入历史不读也不写，这一次说过的照样翻得出来。
    #[test]
    fn rescue_mode_is_on_the_border_and_reads_no_history() {
        let _back = opt::Back;
        let path = fsx::test_dir("input-rescue").join("history.jsonl");
        std::fs::write(&path, "{\"text\":\"早先的一句\"}\n").unwrap();
        let mut i = Input { path: Some(path.clone()), ..Input::default() };
        let top = |i: &mut Input, w: u16, name: Option<&str>| {
            let (g, mut scr) = (Geo::of(w, 12), Screen::default());
            scr.reset(w, 12);
            let h = i.height(&g, 12);
            i.draw(&mut scr, &g, (0, h), &mut Line::new(), false, name);
            let raw = String::from_utf8(scr.pending().to_vec()).unwrap();
            let mut buf = String::new();
            raw.split("╮").next().map(|l| text::one_line(&l[l.find('╭').unwrap()..], &mut buf).to_owned()).unwrap()
        };
        let plain: Vec<String> = (4..80).map(|w| top(&mut i, w, None)).collect();
        // 会话的名字也写在那里，长的截短，窗口再窄也不把边框撑宽。
        for name in ["甲", "一个很长很长的名字，三十六列里放不下它，结尾是表情😀"] {
            for (w, plain) in (4..80).zip(&plain) {
                let now = top(&mut i, w, Some(name));
                assert_eq!(text::width(&now), text::width(plain), "{w} 列：{now:?} {plain:?}");
                assert!(w < 16 || now.ends_with(if name == "甲" { "─ 甲 " } else { "… " }), "{w} 列：{now:?}");
            }
        }
        assert!(top(&mut i, 79, Some("一个很长很长的名字，三十六列里放不下它，结尾是表情😀")).ends_with("─ 一个很长很长的名字，三十六列里放不… "));
        opt::NAME_WIDTH.set(6);
        assert!(top(&mut i, 79, Some("一二三四")).ends_with("─ 一二… "));
        i.rescue();
        for (w, plain) in (4..80).zip(plain) {
            let now = top(&mut i, w, Some("应急模式里不写名字"));
            assert_eq!(text::width(&now), text::width(&plain), "{w} 列：{now:?} {plain:?}");
            if w >= 16 {
                assert!(now.starts_with("╭──") && now.ends_with("─ 应急模式 "), "{w} 列：{now:?}");
            }
        }
        // 正在编辑上一句的写在左边；两样都放不下的只写它，它也放不下的只写应急模式。
        i.editing = Some(Default::default());
        for w in 4..80 {
            let now = top(&mut i, w, None);
            let (mine, rescue) = (now.starts_with("╭─ 编辑上一条 · Esc 取消 "), now.ends_with("─ 应急模式 ") || now.ends_with(" 应急模式 "));
            assert_eq!(text::width(&now), Geo::of(w, 12).box_w as usize - 1, "{w} 列：{now:?}");
            assert!(w < 50 || mine && rescue, "{w} 列：{now:?}");
            assert!(w < 34 || mine, "{w} 列：{now:?}");
        }
        // 右边是会话的名字的，也先顾它。
        i.rescue = false;
        for w in 4..80 {
            let now = top(&mut i, w, Some("一二三四"));
            let (mine, name) = (now.starts_with("╭─ 编辑上一条 · Esc 取消 "), now.ends_with(" 一二… "));
            assert_eq!(text::width(&now), Geo::of(w, 12).box_w as usize - 1, "{w} 列：{now:?}");
            assert!((w < 50 || name) && (w < 34 || mine), "{w} 列：{now:?}");
        }
        (i.editing, i.rescue) = (None, true);
        i.load_history();
        i.insert("这次的一句😀");
        assert_eq!(i.take().unwrap().text, "这次的一句😀");
        disk::wait();
        i.key(Key::Up, 0, 40);
        assert_eq!((i.text(), i.hist.len()), ("这次的一句😀", 1));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"text\":\"早先的一句\"}\n");
    }

    /// 按词移动和删除：空白、字、标点各算一类，连着的同一类是一个词；组合符号跟着前面的字，粘贴块一个算一个。
    #[test]
    fn a_word_ends_at_punctuation_as_well_as_at_spaces() {
        // 竖线是往左走时停的地方，往右走时停的地方。
        for (left, right) in [
            ("|中文|，|测试|，|第三段|。", "中文|，|测试|，|第三段|。|"),
            ("|帮我看一下这个函数", "帮我看一下这个函数|"),
            ("|cargo |test  |--|lib", "cargo| test|  --|lib|"),
            ("|看 |src|/|head|/|a_b|.|rs|:|12", "看| src|/|head|/|a_b|.|rs|:|12|"),
            ("|一二 |abc|，|三|😀", "一二| abc|，|三|😀|"),
            ("|第一行\n\n  |第二行  ", "第一行|\n\n  第二行|  |"),
            ("|cafe\u{301} |1\u{fe0f}\u{20e3}|👩\u{200d}🚀👍🏽🇯🇵|字", "cafe\u{301}| 1\u{fe0f}\u{20e3}|👩\u{200d}🚀👍🏽🇯🇵|字|"),
            ("", ""),
            ("|  ", "  |"),
        ] {
            let walk = |key, from| {
                let mut i = typed(&left.replace('|', ""));
                i.go(if from { i.text().len() } else { 0 });
                let mut stops = Vec::new();
                loop {
                    let was = i.cur;
                    i.key(key, CTRL, 40);
                    if i.cur == was {
                        break;
                    }
                    stops.push(i.cur);
                }
                stops.sort();
                stops.iter().rev().for_each(|&at| i.d.text.insert(at, '|'));
                i.d.text
            };
            assert_eq!((walk(Key::Left, true).as_str(), walk(Key::Right, false).as_str()), (left, right));
            let (mut i, mut kept) = (typed(&left.replace('|', "")), left.to_string());
            while let Some(at) = kept.rfind('|') {
                kept.truncate(at);
                i.key(Key::Char('w'), CTRL, 40);
                assert_eq!(i.text(), kept.replace('|', ""));
            }
            assert!(i.is_empty());
        }
        // 块挨着标点、挨着别的块，都单独算；删的时候整个删。
        let mut i = typed("看，");
        i.paste("一行😀\n".repeat(12));
        i.paste("两行😀\n".repeat(13));
        i.insert("。好");
        let mut seen = Vec::new();
        (0..6).for_each(|_| (i.key(Key::Left, CTRL, 40), seen.push(i.seen())).1);
        let (a, b) = ("[已粘贴 12 行]", "[已粘贴 13 行]");
        assert_eq!(seen, [format!("看，{a}{b}。|好"), format!("看，{a}{b}|。好"), format!("看，{a}|{b}。好"), format!("看，|{a}{b}。好"), format!("看|，{a}{b}。好"), format!("|看，{a}{b}。好")]);
        (0..3).for_each(|_| _ = i.key(Key::Right, CTRL, 40));
        i.key(Key::Char('w'), CTRL, 40);
        assert_eq!(i.seen(), format!("看，|{b}。好"));
    }

    /// 编辑用的几个按键换成别的：新的管用，旧的不再做那件事。
    #[test]
    fn editing_keys_follow_the_config() {
        let _back = opt::Back;
        for (key, val) in [("newline", "ctrl+n"), ("text_start", "alt+a"), ("text_end", "alt+e"), ("word_left", "alt+b"), ("word_right", "alt+f"), ("delete_word", "ctrl+x"), ("stash", "ctrl+t")] {
            opt::item(&format!("keys.{key}"), val).unwrap();
        }
        let mut i = typed("你好 world 结尾😀");
        let end = i.cur;
        let at = |i: &mut Input, key, mods| {
            i.key(key, mods, 40);
            i.cur
        };
        assert_eq!(at(&mut i, Key::Char('b'), ALT), end - "😀".len());
        assert_eq!(at(&mut i, Key::Char('b'), ALT), "你好 world ".len());
        assert_eq!(at(&mut i, Key::Char('a'), ALT), 0);
        assert_eq!(at(&mut i, Key::Char('f'), ALT), "你好".len());
        assert_eq!(at(&mut i, Key::Char('e'), ALT), end);
        // 旧的：Ctrl+← 只移一个字，Ctrl+Backspace 只删一个字，别的不动。
        assert_eq!(at(&mut i, Key::Left, CTRL), end - "😀".len());
        assert_eq!(at(&mut i, Key::Right, CTRL), end);
        for key in ['a', 'w', 's', 'j'] {
            assert!(!i.key(Key::Char(key), CTRL, 40));
        }
        assert!(!i.key(Key::Enter, SHIFT, 40));
        i.key(Key::Back, CTRL, 40);
        assert_eq!(i.text(), "你好 world 结尾");
        i.key(Key::Char('x'), CTRL, 40);
        i.key(Key::Char('n'), CTRL, 40);
        assert_eq!(i.text(), "你好 world \n");
        i.key(Key::Char('t'), CTRL, 40);
        assert_eq!((i.text(), i.stash.is_some()), ("", true));
    }

    #[test]
    fn moves_between_wrapped_rows() {
        // 6 列宽：「一二三」「四五六」「七」
        let mut i = typed("一二三四五六七");
        i.layout(6);
        assert_eq!(i.rows.len(), 3);
        assert!(i.vertical(false, 6));
        assert_eq!(i.cur, "一二三四".len());
        i.key(Key::Home, 0, 6);
        assert_eq!(i.cur, "一二三".len());
        assert!(i.vertical(false, 6));
        assert_eq!(i.cur, 0);
        assert!(!i.vertical(false, 6));
        i.key(Key::Char('e'), CTRL, 6);
        assert_eq!(i.cur, i.text().len());
        i.key(Key::Char('a'), CTRL, 6);
        assert_eq!(i.cur, 0);
    }

    /// 输入历史：读文件只读末尾 32 kB；内存里一共不过 32 kB（每条连同它的 `String` 头算），超了丢最早的；
    /// 单条超过上限的不留在内存里、也不挤掉别的，写进文件的照样截到 64 KiB。
    #[test]
    fn history_is_bounded_in_bytes() {
        const CAP: usize = 32 << 10;
        let held = |i: &Input| i.hist.iter().map(|h| h.len() + size_of::<String>()).sum::<usize>();
        let dir = fsx::test_dir("input-hist");
        let path = dir.join("history.jsonl");
        // 一条 70 kB 结尾是中文的、一条 200 kB 的、再加 3000 条短的：文件 3 MB 多
        let mut file = Vec::new();
        let rec = |t: &str, out: &mut Vec<u8>| {
            out.extend_from_slice(b"{\"text\":");
            json::esc(t, out);
            out.extend_from_slice(b"}\n");
        };
        rec(&"大".repeat(70_000), &mut file);
        rec(&"x".repeat(200_000), &mut file);
        for n in 0..3000 {
            rec(&(n.to_string() + &"字".repeat(300) + "😀"), &mut file);
        }
        rec("最后一条😀", &mut file);
        std::fs::write(&path, &file).unwrap();
        assert!(file.len() > 3 << 20);
        let mut i = at(&path);
        assert!(held(&i) <= CAP, "{}", held(&i));
        assert_eq!(i.hist.last().unwrap(), "最后一条😀");
        assert!(i.hist.iter().any(|h| h.starts_with("2999字")));
        // 末尾 32 kB 以外的没有读
        assert!(!i.hist.iter().any(|h| h.starts_with("2900字") || h.starts_with('x') || h.starts_with('大')));
        // 送出去的一条 100 kB 的话：整条交出去；文件里截到 64 kB，截在字的边界上；内存里不留它，原来的也都还在
        let before = i.hist.len();
        let long = "a".to_string() + &"中".repeat(40_000);
        i.insert(&long);
        let sent = i.take().unwrap().text;
        assert_eq!(sent, long);
        disk::wait();
        let saved = std::fs::read(&path).unwrap();
        let last = saved[..saved.len() - 1].rsplit(|&b| b == b'\n').next().unwrap();
        let mut back = String::new();
        assert!(json::get(std::str::from_utf8(last).unwrap(), &["text"]).unwrap().unescape_into(&mut back));
        assert!(back.len() <= entry_bytes() && back.len() > entry_bytes() - 3 && long.starts_with(&back), "{}", back.len());
        assert_eq!((i.hist.len(), i.hist.last().unwrap().as_str()), (before, "最后一条😀"));
        // 一直发 5 kB 的：内存里一直封在上限以内，最新的在
        for n in 0..40 {
            i.insert(&(n.to_string() + &"字".repeat(1700)));
            i.take();
            assert!(held(&i) <= CAP, "{}", held(&i));
        }
        assert!(i.hist.last().unwrap().starts_with("39字"));
    }

    /// 历史还在读就发出两句，或者读好了才发：这两句都在，各一份。文件末尾本来是写到一半的，这时还有别的程序在写同一个文件：都写好以后
    /// 重新打开，除了那半截，一句不多，一句不少。还没读好就退出的，说过的也写进去了。
    #[test]
    fn words_sent_before_the_history_is_read_are_in_it_once() {
        let path = fsx::test_dir("input-early").join("history.jsonl");
        let (a, b, c, d) = ("头一句，结尾是中文", "说到 {\"text\":\"的第二句😀", "别的窗口的一句😀", "别的窗口又一句");
        for (held, all) in [(true, ["早先的一句", c, d, a, b]), (false, ["早先的一句", a, c, b, d])] {
            std::fs::write(&path, "{\"text\":\"早先的一句\"}\n{\"text\":\"写到一").unwrap();
            let mut i = if held { stuck(&path) } else { Input { path: Some(path.clone()), ..Input::default() } };
            for (say, other) in [(a, c), (b, d)] {
                i.insert(say);
                i.take();
                if !held {
                    read(&mut i);
                }
                disk::wait();
                let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
                std::io::Write::write_all(&mut f, format!("{{\"text\":\"{other}\"}}\n").as_bytes()).unwrap();
            }
            if held {
                assert_eq!(i.hist, [a, b], "还在读：只有自己说的");
                go_on(&mut i);
            }
            read(&mut i);
            assert_eq!(i.hist, if held { all.to_vec() } else { vec!["早先的一句", a, b] }, "说的时候还在读 {held}");
            disk::wait();
            assert_eq!(at(&path).hist, all, "说的时候还在读 {held}");
        }
        let mut i = stuck(&path);
        i.insert("说完就退出😀");
        i.take();
        (0..2).for_each(|_| i.save(true));
        disk::wait();
        assert_eq!(at(&path).hist.iter().skip(4).collect::<Vec<_>>(), [d, "说完就退出😀"]);
    }

    /// 提示符、暂存时的提示符、轮着显示的几句和首页的那一句都照配置换；只有一句的时候清空了也还是它。
    #[test]
    fn the_prompt_and_the_hints_follow_the_config() {
        let _back = opt::Back;
        let g = Geo::of(60, 20);
        let look = |i: &mut Input, home| {
            let mut scr = Screen::default();
            scr.reset(60, 20);
            let h = i.height(&g, 10);
            i.draw(&mut scr, &g, (0, h), &mut Line::new(), home, None);
            let raw = String::from_utf8(scr.pending().to_vec()).unwrap();
            let row = raw.split("\x1b[2;").nth(1).unwrap().to_string();
            row.split('\x1b').map(|s| s.split_once(['m', 'H']).map_or("", |x| x.1)).collect::<String>()
        };
        let mut i = Input::new();
        assert!(look(&mut i, true).starts_with(" │❯  / 打开命令列表 "), "{:?}", look(&mut i, true));
        assert_eq!(opt::config(&[("icon.prompt", ">"), ("icon.stash", "S"), ("tui.home_tip", "首页，{keys.quit} 退出😀"), ("tui.tips", "只有一句 {keys.stash}，结尾是中文")]), []);
        assert!(look(&mut i, true).starts_with(" │>  首页，Ctrl+D 退出😀 "), "{:?}", look(&mut i, true));
        for _ in 0..3 {
            assert!(look(&mut i, false).starts_with(" │>  只有一句 Ctrl+S，结尾是中文 "), "{:?}", look(&mut i, false));
            i.insert("字");
            i.key(Key::Back, 0, 40);
        }
        i.insert("存起来的");
        i.key(Key::Char('s'), CTRL, 40);
        assert!(look(&mut i, false).starts_with(" │S  只有一句"), "{:?}", look(&mut i, false));
        // 换一句时不会还是原来那一句；配置里少了几句，原来的第几句也取得到。
        assert_eq!(opt::config(&[("tui.tips", "甲|乙|丙")]), []);
        for _ in 0..30 {
            let was = nth_tip(i.tip);
            i.insert("字");
            i.key(Key::Back, 0, 40);
            assert_ne!(nth_tip(i.tip), was);
        }
        i.tip = 5;
        assert!(look(&mut i, false).contains("  丙 "));
        assert_eq!(opt::config(&[("tui.tips", "甲|乙")]), []);
        assert!(look(&mut i, false).contains("  乙 "));
        // Windows Terminal 里一句都不写，配置里写了的、首页的也不写。
        i.bare = true;
        for home in [true, false] {
            let row = look(&mut i, home);
            let icon = opt::ICON_STASH.char();
            assert!(row.starts_with(&format!(" │{icon} ")) && row.trim_matches([' ', '│', icon]).ends_with(tx::STASHED.get()), "{row:?}");
        }
    }

    /// 输入框的几项改了都看得见：最多几行高（窗口矮的时候让着别的行）、粘贴折不折、制表符换成几格、历史留多少。
    #[test]
    fn the_settings_of_the_box_take_effect() {
        let _back = opt::Back;
        let g = Geo::of(80, 40);
        let mut i = typed(&"行\n".repeat(30));
        assert_eq!((i.height(&g, 40), i.height(&g, 7), i.height(&g, 0)), (10, 7, 3));
        opt::MAX_ROWS.set(50);
        assert_eq!((i.height(&g, 40), i.height(&g, 20)), (33, 20));
        opt::MAX_ROWS.set(1);
        assert_eq!(i.height(&g, 40), 3);

        opt::TAB.set(2);
        i = typed("");
        i.paste("甲\t乙\n二".into());
        assert_eq!(i.text(), "甲  乙\n二");
        opt::FOLD_LINES.set(1);
        i.paste("三\n四".into());
        opt::FOLD_LINES.set(1000);
        opt::FOLD_CHARS.set(2000);
        i.paste("行\n".repeat(999));
        opt::FOLD_CHARS.set(2);
        i.paste("四个字😀".into());
        i.layout(40);
        assert!(i.disp.starts_with("甲  乙\n二[已粘贴 2 行]行\n行\n") && i.disp.ends_with("行\n[已粘贴 1 行]"), "{}", i.disp);
        opt::FOLD_CHARS.set(800);

        // 写进文件的截到 1 kB，截在字的边界上；内存里一共不过 1 kB，0 是不留、文件也不读。
        let path = fsx::test_dir("input-opt").join("history.jsonl");
        opt::ENTRY_KB.set(1);
        i = typed(&"中".repeat(1000));
        i.path = Some(path.clone());
        i.take();
        read(&mut i);
        disk::wait();
        assert_eq!(texts(&path), ["中".repeat(341)]);
        for n in 0..90 {
            i.insert(&format!("第{n}句，结尾是表情😀"));
            i.take();
        }
        let held = |i: &Input| (i.hist.len(), i.hist.last().cloned().unwrap_or_default());
        assert_eq!(held(&i), (91, "第89句，结尾是表情😀".into()));
        disk::wait();
        for (kb, want) in [(1, 18), (0, 0), (32, 91)] {
            opt::HISTORY_KB.set(kb);
            i = at(&path);
            assert_eq!(held(&i), (want, if kb > 0 { "第89句，结尾是表情😀".into() } else { String::new() }), "{kb} kB");
        }
        // 一条能有 1 MB 时，读历史照样跳得过它。
        opt::ENTRY_KB.set(1024);
        i.insert(&"长".repeat(340_000));
        i.take();
        disk::wait();
        i = at(&path);
        assert_eq!(i.hist.last().unwrap(), "第89句，结尾是表情😀");
    }

    /// 图标字体用的私用区字（U+E000 起）是普通的字，不会被当成粘贴块；从外面来的、和粘贴块记号撞上的字不收。
    #[test]
    fn private_use_characters_are_not_taken_for_pasted_blocks() {
        let body = "行\n".repeat(12);
        let mut i = typed("看：");
        i.paste(body.clone());
        i.key(Key::Char('\u{e000}'), 0, 40);
        i.insert("\u{e0a0}结尾");
        i.paste("\u{e001}短的😀".into());
        i.layout(40);
        assert_eq!(i.disp, "看：[已粘贴 12 行]\u{e000}\u{e0a0}结尾\u{e001}短的😀");
        assert_eq!(i.take().unwrap().text, format!("看：{body}\u{e000}\u{e0a0}结尾\u{e001}短的😀"));
        let mut j = typed("");
        j.key(Key::Char(char::from_u32(ATOM).unwrap()), 0, 40);
        j.paste("前".to_string() + &char::from_u32(ATOM + 1).unwrap().to_string() + "后");
        assert_eq!(j.text(), "前后");
    }

    #[test]
    fn end_stays_at_the_end_of_a_wrapped_row() {
        // 6 列宽：「一二三」「四五六」「七」；连按 End 停在这一行的末尾，不往下走
        let mut i = typed("一二三四五六七");
        i.key(Key::Char('a'), CTRL, 6);
        for _ in 0..4 {
            i.key(Key::End, 0, 6);
            i.layout(6);
            assert_eq!((i.cur, i.row()), ("一二三".len(), 0));
        }
        // 光标画在这一行的末尾
        let g = Geo { text_w: 6, ..Geo::of(40, 20) };
        let mut scr = Screen::default();
        scr.reset(80, 20);
        let (x, y) = i.draw(&mut scr, &g, (5, 4), &mut Line::new(), false, None).unwrap();
        assert_eq!((x, y), (g.text_x + 6, 6));
        // 从行尾往下走到下一行的行尾，再 End 不动；Home 回这一行的开头
        i.key(Key::Down, 0, 6);
        i.layout(6);
        assert_eq!((i.cur, i.row()), ("一二三四五六".len(), 1));
        i.key(Key::End, 0, 6);
        assert_eq!(i.cur, "一二三四五六".len());
        i.key(Key::Home, 0, 6);
        assert_eq!(i.cur, "一二三".len());
        // 行尾打字接在这一行后面
        i.key(Key::End, 0, 6);
        i.key(Key::Char('x'), 0, 6);
        assert_eq!(i.text(), "一二三四五六x七");
        // 英文折在空格上：空格挂在行末，End 停在它后面、还在这一行
        let mut j = typed("hello wonderful world");
        j.key(Key::Char('a'), CTRL, 12);
        j.key(Key::End, 0, 12);
        j.key(Key::End, 0, 12);
        j.layout(12);
        assert_eq!((j.cur, j.row()), ("hello ".len(), 0));
    }

    #[test]
    fn stash_swaps_and_clear_can_be_taken_back() {
        let mut i = typed("草稿😀");
        i.key(Key::Char('s'), CTRL, 40);
        assert!(i.is_empty() && i.stash.is_some());
        i.insert("第二段");
        i.key(Key::Char('s'), CTRL, 40);
        assert_eq!(i.text(), "草稿😀");
        assert_eq!(i.stash.as_ref().unwrap().text, "第二段");
        assert!(i.clear());
        i.key(Key::Char('s'), CTRL, 40);
        assert_eq!(i.text(), "第二段");
        assert!(i.stash.is_none());
        assert!(i.clear() && !i.clear());
        // 空框里按 ↑ 先取回清掉的
        i.loaded = true;
        i.key(Key::Up, 0, 40);
        assert_eq!(i.text(), "第二段");
    }

    #[test]
    fn a_message_put_back_goes_before_what_is_being_typed() {
        let mut i = Input::default();
        i.put_back("没送出去的话，结尾是中文", &[], "");
        assert_eq!((i.text(), i.cur), ("没送出去的话，结尾是中文", 36));
        // 框里有字：退回来的排在前面、隔一个空行，光标还在人正在打的地方。
        let mut i = typed("草稿😀");
        i.key(Key::Left, 0, 40);
        i.put_back("第一句\n第二句，结尾是中文", &[], "");
        assert_eq!(i.text(), "第一句\n第二句，结尾是中文\n\n草稿😀");
        i.insert("加");
        assert_eq!(i.text(), "第一句\n第二句，结尾是中文\n\n草稿加😀");
    }

    /// 退回来的话里贴的几段收成和当初一样的块，再发出去还是同样的几段；记的位置对不上的（日志被改过）当平常的字。
    #[test]
    fn a_message_put_back_has_its_pastes_folded_again() {
        let (a, b) = ("行\n".repeat(11), "二😀\n".repeat(12));
        let mut i = typed("看：");
        i.paste(a.clone());
        i.insert("和");
        i.paste(b.clone());
        i.insert("，结尾是中文");
        i.loaded = true;
        let (parts, want) = (i.said().pasted, i.d.text.clone());
        let sent = i.take().unwrap().text;
        assert_eq!(parts.iter().map(|p| &sent[p.0..p.1]).collect::<Vec<_>>(), [&a, &b]);
        let mut j = Input { loaded: true, ..Input::default() };
        j.put_back(&sent, &parts, "");
        assert_eq!((j.text(), &j.d.pastes, j.cur), (want.as_str(), &vec![a.clone(), b.clone()], want.len()));
        assert_eq!((j.said().pasted, j.take().unwrap().text), (parts.clone(), sent.clone()));
        // 框里已经有一个块：各是各的。
        let mut j = typed("");
        j.paste("原来的\n".repeat(11));
        j.put_back(&sent, &parts, "");
        j.layout(60);
        assert_eq!(j.disp, "看：[已粘贴 11 行]和[已粘贴 12 行]，结尾是中文\n\n[已粘贴 11 行]");
        assert_eq!(j.take().unwrap().text, format!("{sent}\n\n{}", "原来的\n".repeat(11)));
        for odd in [(1, 9, 0), (9, 6, 0), (6, 9999, 1), (usize::MAX, usize::MAX, 2)] {
            let mut j = Input::default();
            j.put_back("看：贴的😀", &[odd], "");
            assert_eq!((j.text(), j.d.pastes.len()), ("看：贴的😀", 0), "{odd:?}");
        }
    }

    /// `/undo` 放回来的整段选着：打字、粘贴、删除换掉它（空框里按 ↑ 找得回来），发送照常，别的键只是接着改。
    #[test]
    fn words_taken_back_are_replaced_by_typing_and_kept_by_moving() {
        let put = || {
            let mut i = Input { loaded: true, ..Input::default() };
            i.put_back("放回来的，结尾是中文😀", &[], "");
            i.pick();
            i
        };
        for (keys, want) in [
            (&[Key::Char('/'), Key::Char('u')][..], "/u"),
            (&[Key::Back], ""),
            (&[Key::Del], ""),
            (&[Key::Char('x'), Key::Back, Key::Up], "放回来的，结尾是中文😀"),
            (&[Key::Left, Key::Char('x')], "x放回来的，结尾是中文😀"),
            (&[Key::Right, Key::Char('x')], "放回来的，结尾是中文😀x"),
            (&[Key::Esc, Key::Back], "放回来的，结尾是中文"),
            (&[Key::Home, Key::Del], "回来的，结尾是中文😀"),
        ] {
            let mut i = put();
            keys.iter().for_each(|&k| assert!(i.key(k, 0, 40)));
            assert_eq!((i.text(), i.sel()), (want, None), "{want}");
        }
        let mut i = put();
        i.paste("贴的😀".into());
        assert_eq!(i.text(), "贴的😀");
        let mut i = put();
        i.key(Key::Char('j'), CTRL, 40);
        assert_eq!(i.text(), "\n");
        assert_eq!(put().take().unwrap().text, "放回来的，结尾是中文😀");
        // 空的没有什么可选。
        let mut i = Input::default();
        i.pick();
        assert!(i.sel().is_none() && i.chosen().is_none());
    }

    #[test]
    fn what_comes_from_outside_is_washed_before_it_enters_the_box() {
        // 粘贴：转义序列、控制字符不要，制表符换成四个空格（照旧版），换行留着
        let mut i = typed("看");
        i.paste("\x1b[31m红\x07\t字\u{9b}2J\r\n第二行\x1b]52;c;aGk=\x07\r第三行\t\t结尾是中文😀".into());
        assert_eq!(i.text(), "看红    字\n第二行\n第三行        结尾是中文😀");
        // 打字打进来的 C1 控制字符（不括起来的粘贴、kitty 协议报的码）不进框
        let mut j = typed("表情😀");
        assert!(!j.key(Key::Char('\u{9b}'), 0, 40) && !j.key(Key::Char('\u{85}'), 0, 40) && !j.key(Key::Char('\u{202e}'), 0, 40));
        // 只有改字的先后的那几个、没有控制字符的粘贴
        let mut b = typed("");
        b.paste("前\u{202e}后😀".into());
        assert_eq!(b.text(), "前后😀");
        assert_eq!(j.text(), "表情😀");
        // 退回来的话、输入历史、补全换进来的
        j.put_back("退\x1b[1m回\u{9d}0;t\u{9c}的", &[], "");
        j.replace(&format!("{}历史\x1b[2K", j.text()));
        assert_eq!(j.text(), "退回的\n\n表情😀历史");
        let mut k = typed("长的");
        k.paste("\x1b[31m行\n".repeat(11));
        assert_eq!(k.d.pastes[0], "行\n".repeat(11));
    }

    /// 末尾的换行不算多出一行：刚好十行的不收，多一行才收；中间的空行照算。发出去的一个换行都不少。
    #[test]
    fn newlines_at_the_end_are_not_counted() {
        for (body, want) in [
            ("行\n".repeat(10), None),
            ("行\n".repeat(10) + "\n\n\n", None),
            ("行\n".repeat(9) + "尾😀", None),
            ("\n".repeat(200), None),
            ("行\n".repeat(11), Some(11)),
            ("行\n".repeat(10) + "尾😀", Some(11)),
            ("\n\n行\n\n".repeat(5) + "\n\n", Some(19)),
            ("行\n".repeat(200), Some(200)),
        ] {
            let mut i = typed("");
            i.paste(body.clone());
            i.layout(40);
            assert_eq!(i.disp, want.map_or(body.clone(), |n| format!("[已粘贴 {n} 行]")));
            i.insert("。");
            assert_eq!(i.take().unwrap().text, body + "。");
        }
    }

    #[test]
    fn long_paste_folds_into_a_chip_and_unfolds_on_send() {
        let body = "行\n".repeat(11);
        let mut i = typed("看：");
        i.paste(body.clone());
        i.paste("短的😀".into());
        i.layout(40);
        assert_eq!(i.disp, "看：[已粘贴 11 行]短的😀");
        assert_eq!(i.chips, [(6, 24)]);
        // 粘贴块当一个字删
        let mut j = typed("");
        j.paste(body.clone());
        j.key(Key::Back, 0, 40);
        assert!(j.is_empty());
        i.loaded = true;
        let dir = fsx::test_dir("input");
        i.path = Some(dir.join("state/history.jsonl"));
        let sent = i.take().unwrap().text;
        assert_eq!(sent, format!("看：{body}短的😀"));
        assert!(i.is_empty());
        disk::wait();
        let saved = std::fs::read_to_string(i.path.as_ref().unwrap()).unwrap();
        assert!(saved.contains(",\"text\":\"看：[已粘贴 11 行]短的😀\",\"blocks\":[{\"start\":6,\"end\":24,\"text\":\"行\\n"), "{saved}");
        let mut k = Input { path: i.path.clone(), ..Input::new() };
        k.key(Key::Up, 0, 40);
        assert!(k.is_empty());
        read(&mut k);
        assert_eq!(k.said().text, sent);
        k.key(Key::Down, 0, 40);
        assert!(k.is_empty());
    }

    /// 盘停着、历史还没读到就按 ↑：手里有的先翻，更早的读到了接着翻，按了几下翻几条；这时打了字、按了 ↓ 的不翻，打的字还在。
    #[test]
    fn up_before_the_history_is_read_goes_on_when_it_is() {
        let path = fsx::test_dir("input-owed").join("history.jsonl");
        std::fs::write(&path, "{\"text\":\"一，结尾是中文\"}\n{\"text\":\"二😀\"}\n{\"text\":\"三\"}\n").unwrap();
        let mut i = Input::default();
        for (after, then, want) in [(None, None, "一，结尾是中文"), (Some(Key::Char('字')), Some("刚说的字"), "刚说的字"), (Some(Key::Down), Some(""), "")] {
            i = stuck(&path);
            i.insert("刚说的");
            i.take();
            i.key(Key::Up, 0, 40);
            assert_eq!(i.text(), "刚说的", "自己说的不用等");
            (0..3).for_each(|_| assert!(i.key(Key::Up, 0, 40)));
            if let Some(k) = after {
                i.key(k, 0, 40);
            }
            assert!(!i.land() && i.text() == then.unwrap_or("刚说的"), "{}", i.text());
            assert_eq!((go_on(&mut i), i.text(), i.owed), (after.is_none(), want, 0));
            disk::wait();
            std::fs::write(&path, "{\"text\":\"一，结尾是中文\"}\n{\"text\":\"二😀\"}\n{\"text\":\"三\"}\n").unwrap();
        }
        // 没翻的，读到以后照样翻得到。
        i.key(Key::Up, 0, 40);
        i.key(Key::Up, 0, 40);
        assert_eq!(i.text(), "三");
    }

    /// 框里打着字按 ↑：只翻以它开头的，和它一样的跳过，没有就不动；↓ 原路回到打的字。改过翻到的一条再按 ↑，照改成的字翻。
    #[test]
    fn up_with_words_in_the_box_finds_what_begins_with_them() {
        let mut i = Input { loaded: true, hist: ["/loop 把测试写完", "随便说一句", "/loop", "/loop 5m 写文档😀", "再说一句"].map(String::from).into(), ..Input::default() };
        i.insert("清掉的草稿");
        i.clear();
        i.insert("/loop");
        let walk = |i: &mut Input, key, want: &[&str]| {
            for w in want {
                i.key(key, 0, 40);
                assert_eq!(i.text(), *w);
            }
        };
        walk(&mut i, Key::Up, &["/loop 5m 写文档😀", "/loop 把测试写完", "/loop 把测试写完"]);
        walk(&mut i, Key::Down, &["/loop 5m 写文档😀", "/loop", "/loop"]);
        // 只看不改的键不算打字：接着翻的还是原来那几条。
        walk(&mut i, Key::Up, &["/loop 5m 写文档😀"]);
        i.key(Key::Left, 0, 40);
        walk(&mut i, Key::Up, &["/loop 把测试写完"]);
        i.key(Key::Back, 0, 40);
        walk(&mut i, Key::Up, &["/loop 把测试写完"]);
        walk(&mut i, Key::Down, &["/loop 把测试写", "/loop"]);
        i.clear();
        // 空着按 ↑：全都翻。
        walk(&mut i, Key::Up, &["/loop", "/loop 把测试写", "清掉的草稿", "再说一句"]);
        i.clear();
        i.insert("没有这样开头的");
        walk(&mut i, Key::Up, &["没有这样开头的"]);
        // 清掉的也照开头找。
        i.replace("/loop 把");
        walk(&mut i, Key::Up, &["/loop 把测试写", "/loop 把测试写完"]);
        walk(&mut i, Key::Down, &["/loop 把测试写", "/loop 把"]);
        // 历史里的一条接着写，没有以它开头的：不动，写的都在，↓ 回得去。
        i.replace("");
        i.cleared.clear();
        walk(&mut i, Key::Up, &["再说一句"]);
        i.insert("😀");
        walk(&mut i, Key::Up, &["再说一句😀", "再说一句😀"]);
        i.insert("！");
        walk(&mut i, Key::Down, &["", ""]);
        walk(&mut i, Key::Up, &["再说一句😀！", "再说一句"]);
    }

    /// 有粘贴块的一条也照开头找；从列表里选的不照框里的字筛。
    #[test]
    fn words_in_the_box_find_a_pasted_entry_and_do_not_hide_one_from_the_list() {
        let mut i = Input { loaded: true, ..Input::default() };
        i.insert("看这段：");
        i.paste("报错的一行😀\n".repeat(12));
        let sent = i.take().unwrap().text;
        i.insert("别的😀");
        i.take();
        i.insert("看");
        i.key(Key::Up, 0, 40);
        assert_eq!(i.said().text, sent);
        i.key(Key::Down, 0, 40);
        assert_eq!(i.text(), "看");
        i.recall(1);
        assert_eq!(i.text(), "别的😀");
        i.key(Key::Down, 0, 40);
        assert_eq!(i.text(), "看");
        i.recall(2);
        assert_eq!(i.said().text, sent);
    }

    /// 鼠标在框里：点哪放哪，宽字指着右半边的放在它后面；拖着选字，块整个选；双击选一串；复制的是原文。打字换掉选着的，删只删它，←、→ 走到它的那一头。
    #[test]
    fn the_mouse_puts_the_cursor_and_picks_words() {
        let g = |x, y| ((x, y), (10, 2));
        let mut i = typed("ab中文😀 cd，é");
        let mut at = |x, y| {
            let (p, s) = g(x, y);
            i.point(p, s, false);
            i.seen()
        };
        assert_eq!([at(0, 0), at(2, 0), at(3, 0), at(4, 0), at(-9, 0)], ["|ab中文😀 cd，é", "ab|中文😀 cd，é", "ab中|文😀 cd，é", "ab中|文😀 cd，é", "|ab中文😀 cd，é"]);
        // 两行（十列一折）：头一行「ab中文😀 」，第二行「cd，é」。
        assert_eq!([at(3, 1), at(4, 1), at(99, 1), at(99, 9)], ["ab中文😀 cd，|é", "ab中文😀 cd，|é", "ab中文😀 cd，é|", "ab中文😀 cd，é|"]);
        let drag = |i: &mut Input, from: (i32, i32), to: &[(i32, i32)]| {
            i.point(from, (10, 2), false);
            assert!(i.chosen().is_none());
            to.iter().for_each(|&p| _ = i.point(p, (10, 2), true));
            i.chosen()
        };
        assert_eq!(drag(&mut i, (2, 0), &[(4, 0), (1, 1)]).unwrap(), "中文😀 c");
        assert_eq!(drag(&mut i, (1, 1), &[(4, 0)]).unwrap(), "文😀 c");
        i.key(Key::Char('新'), 0, 10);
        assert_eq!(i.seen(), "ab中新|d，é");
        for (x, want) in [(0, "ab中新d"), (7, "，"), (9, "é")] {
            i.point((x, 0), (20, 1), false);
            i.pick_word();
            assert_eq!(i.chosen().as_deref(), Some(want), "{x}");
        }
        // 和标准库认的一样。
        for c in "aZ09_éßжλあアー々〇中한ａ０，。、！？「」（）…—·～￥〜・×÷€★→😀❤🎉".chars() {
            assert_eq!(wordy(c), c.is_alphanumeric() || c == '_', "{c}");
        }
        // 点在末尾的没有词。
        i.point((99, 0), (20, 1), false);
        i.pick_word();
        assert!(i.chosen().is_none());
        // 块整个选，复制的是原文；删掉它，别的字留着。
        let mut i = typed("看");
        i.paste("一行😀\n".repeat(12));
        i.insert("好");
        i.point((5, 0), (40, 1), false);
        i.point((99, 0), (40, 1), true);
        assert_eq!(i.chosen().unwrap(), "一行😀\n".repeat(12) + "好");
        // 选着的反色，别的照旧。
        let mut line = Line::new();
        i.layout(40);
        i.put_row(0, 40, i.sel_d(), &mut line);
        let starts = [0].into_iter().chain(line.spans.iter().map(|s| s.0 as usize));
        let on: String = starts.zip(&line.spans).filter(|(_, s)| s.1.attr & REVERSE != 0).map(|(from, s)| &line.text[from..s.0 as usize]).collect();
        assert_eq!((line.text.as_str(), on.as_str()), ("看[已粘贴 12 行]好", "[已粘贴 12 行]好"));
        i.point((14, 0), (40, 1), false);
        i.point((0, 0), (40, 1), true);
        assert_eq!(i.chosen().unwrap(), "看".to_owned() + &"一行😀\n".repeat(12));
        i.point((99, 0), (40, 1), false);
        i.point((5, 0), (40, 1), true);
        i.key(Key::Back, 0, 40);
        assert_eq!((i.seen(), i.cleared.len()), ("看|".into(), 0));
        for (key, want) in [(Key::Left, "一|二三😀"), (Key::Right, "一二三|😀"), (Key::Esc, "一二三|😀"), (Key::Home, "|一二三😀"), (Key::Del, "一|😀")] {
            let mut i = typed("一二三😀");
            i.point((2, 0), (40, 1), false);
            i.point((6, 0), (40, 1), true);
            assert_eq!(i.chosen().unwrap(), "二三");
            assert!(i.key(key, 0, 40));
            assert_eq!((i.seen().as_str(), i.sel()), (want, None));
        }
    }

    /// 框里字多的时候，移动光标、选字不重新折行：排好的留着，光标在哪照粘贴块的长短换算，和从头数的一样。
    #[test]
    fn moving_the_cursor_does_not_wrap_the_words_again() {
        let mut i = typed("看 \n ");
        for (paste, after) in [("一行😀\n".repeat(12), "中间 words "), ("又一行\n".repeat(13), "é末尾😀")] {
            i.paste(paste);
            i.insert(after);
        }
        i.layout(12);
        let all = i.d.text.clone();
        for at in all.char_indices().map(|c| c.0).chain([all.len()]) {
            i.go(at);
            let (mut shown, mut chips) = (String::new(), Vec::new());
            Draft { text: all[..at].into(), pastes: i.d.pastes.clone(), ..Draft::default() }.unfold(&mut shown, &mut chips);
            assert_eq!((i.laid, i.cur_d, i.to_text(shown.len())), (12, shown.len(), at));
            assert!(chips.iter().all(|&(a, b)| (a..b).all(|d| i.to_text(d as usize) == i.to_text(a as usize))));
        }
        // 双击从光标那一行看起，上一行末尾的空白连着算。
        i.go(all.find(" \n").unwrap() + 2);
        i.pick_word();
        assert_eq!(i.chosen().unwrap(), " \n ");
    }

    /// 按着 Shift 移动光标是选字，来回走跟着变，走回原处就没有选着的；Shift+↑、↓ 不归输入框（换思考强度）。配置里连 Shift 一起写的照它配的办。
    #[test]
    fn shift_picks_words_with_the_keys() {
        let _back = opt::Back;
        let press = |i: &mut Input, all: &[(Key, u8)]| all.iter().for_each(|&(k, m)| assert!(i.key(k, m, 10)));
        let words = "一二 abc，三😀";
        for (all, want) in [
            (&[(Key::Left, SHIFT)][..], Some("😀")),
            (&[(Key::Left, SHIFT), (Key::Left, SHIFT), (Key::Right, SHIFT)], Some("😀")),
            (&[(Key::Left, SHIFT), (Key::Right, SHIFT)], None),
            (&[(Key::Left, SHIFT), (Key::Left, 0)], None),
            (&[(Key::Left, SHIFT | CTRL)], Some("😀")),
            (&[(Key::Left, SHIFT | CTRL); 4], Some("abc，三😀")),
            (&[(Key::Left, SHIFT | CTRL); 5], Some(words)),
            (&[(Key::Left, SHIFT | CTRL), (Key::Left, SHIFT | CTRL), (Key::Right, SHIFT | CTRL)], Some("😀")),
            (&[(Key::Char('a'), CTRL), (Key::Right, SHIFT | CTRL)], Some("一二")),
            (&[(Key::Char('a'), CTRL), (Key::Right, SHIFT), (Key::End, SHIFT)], Some("一二 abc，")),
            (&[(Key::Home, SHIFT)], Some("三😀")),
        ] {
            let mut i = typed(words);
            press(&mut i, all);
            assert_eq!(i.chosen().as_deref(), want, "{want:?}");
        }
        let mut i = typed(words);
        press(&mut i, &[(Key::Left, SHIFT), (Key::Left, SHIFT), (Key::Char('四'), 0)]);
        assert_eq!(i.seen(), "一二 abc，四|");
        // Shift 打出来的大写字母不是选字。
        press(&mut i, &[(Key::Char('A'), SHIFT)]);
        assert_eq!((i.seen().as_str(), i.sel()), ("一二 abc，四A|", None));
        opt::item("keys.word_left", "shift+left").unwrap();
        press(&mut i, &[(Key::Left, SHIFT)]);
        assert_eq!((i.seen().as_str(), i.sel()), ("一二 abc，|四A", None));
    }

    /// 滚轮只滚字，光标滚到外面就不画；打字、动光标又回到光标那里。拖出上下边的，字一行一行跟着滚。
    #[test]
    fn the_wheel_scrolls_the_box_and_typing_comes_back() {
        let (g, mut scr) = (Geo::of(40, 24), Screen::default());
        scr.reset(40, 24);
        let mut i = typed(&(0..9).map(|k| format!("第{k}行😀\n")).collect::<String>());
        let mut draw = |i: &mut Input| {
            i.layout(g.text_w);
            (i.draw(&mut scr, &g, (0, 6), &mut Line::new(), false, None).map(|p| p.1), i.scroll)
        };
        assert_eq!(draw(&mut i), (Some(4), 6));
        i.roll(-1);
        assert_eq!(draw(&mut i), (None, 5));
        i.roll(-99);
        assert_eq!(draw(&mut i), (None, 0));
        i.roll(99);
        assert_eq!(draw(&mut i), (Some(4), 6));
        i.roll(-3);
        assert_eq!(draw(&mut i), (None, 3));
        i.key(Key::Left, 0, g.text_w);
        assert_eq!(draw(&mut i), (Some(4), 5));
        i.point((0, 0), (g.text_w, 4), false);
        (0..3).for_each(|_| _ = i.point((0, -1), (g.text_w, 4), true));
        assert_eq!((draw(&mut i), i.chosen().unwrap()), ((Some(1), 2), "第2行😀\n第3行😀\n第4行😀\n".into()));
        (0..9).for_each(|_| _ = i.point((99, 4), (g.text_w, 4), true));
        assert_eq!((draw(&mut i), i.chosen().unwrap()), ((Some(4), 6), "第5行😀\n第6行😀\n第7行😀\n第8行😀\n".into()));
    }

    /// 交给外部编辑器的是块上的字；写回来照先后还找得到的接回原来的块，删掉的不要，自己照着写一个多出来的是平常的字。
    #[test]
    fn what_the_editor_wrote_gets_its_blocks_back() {
        let (one, two) = ("第一段😀\n".repeat(12), "第二段\n".repeat(13));
        let mut i = Input::default();
        i.insert("看：");
        i.paste(one.clone());
        i.insert("和\n");
        i.paste(two.clone());
        assert_eq!(i.written(), "看：[已粘贴 12 行]和\n[已粘贴 13 行]");
        i.rewritten("先读\n[已粘贴 12 行]，再读 [已粘贴 13 行]。[已粘贴 12 行]😀");
        assert_eq!(i.said().text, format!("先读\n{one}，再读 {two}。[已粘贴 12 行]😀"));
        i.rewritten("\u{1b}[31m只要[已粘贴 13 行]\u{7}😀");
        assert_eq!(i.said().text, format!("只要{two}😀"));
        i.rewritten("");
        assert!(i.is_empty() && i.written().is_empty());
    }

    /// 历史还没读到就按 ↑：读到了照打的字找，找不到的不动。
    #[test]
    fn up_with_words_in_the_box_waits_for_the_history_too() {
        let path = fsx::test_dir("input-prefix").join("history.jsonl");
        std::fs::write(&path, "{\"text\":\"看看目录😀\"}\n{\"text\":\"写文档\"}\n").unwrap();
        for (said, want) in [("看看", "看看目录😀"), ("没有这样开头的", "没有这样开头的")] {
            let mut i = stuck(&path);
            i.insert(said);
            i.key(Key::Up, 0, 40);
            assert_eq!((i.text(), i.owed), (said, 1));
            go_on(&mut i);
            assert_eq!((i.text(), i.owed), (want, 0));
        }
    }

    /// 能运行命令的（主界面的）输入框里打字，`<` 是退格。
    fn go(i: &mut Input, keys: &str) {
        i.bangs = true;
        keys.chars().for_each(|c| _ = i.key(if c == '<' { Key::Back } else { Key::Char(c) }, 0, 40));
    }

    /// 最前面打的 `!` 不留在框里，框里的成了要运行的命令；空着按退格变回来。以 `/` 开头的是路径，不是命令列表里的命令。
    /// 粘贴的、配置程序里的不算。
    #[test]
    fn an_exclamation_mark_typed_in_front_makes_it_a_command_to_run() {
        let mut i = Input::default();
        go(&mut i, "!");
        assert_eq!((i.bang(), i.text()), (true, ""));
        go(&mut i, "!/bin/ls 中文😀");
        assert_eq!((i.bang(), i.text(), i.slash()), (true, "/bin/ls 中文😀", None));
        let said = i.take().unwrap();
        assert_eq!((&*said.text, said.bang, i.bang(), i.text()), ("/bin/ls 中文😀", true, false, ""));
        go(&mut i, "!l<");
        assert!(i.bang() && i.is_empty());
        go(&mut i, "<");
        assert!(!i.bang());
        go(&mut i, "a!b");
        i.key(Key::Home, 0, 40);
        go(&mut i, "!");
        assert_eq!((i.bang(), i.text(), i.cur), (true, "a!b", 0));
        i.clear();
        assert!(!i.bang());
        i.paste("!粘贴的😀".into());
        assert_eq!((i.bang(), i.text()), (false, "!粘贴的😀"));
        i.key(Key::Home, 0, 40);
        go(&mut i, "!");
        assert_eq!((i.bang(), i.text()), (false, "!!粘贴的😀"));
        let mut i = Input::default();
        i.key(Key::Char('!'), 0, 40);
        assert_eq!((i.bang(), i.text()), (false, "!"));
    }

    /// 发出去的命令在输入历史里前面有 `!`，翻出来、重开以后翻出来都还是命令；粘贴的话以 `!` 开头的还是话。命令里粘贴的块还是块。
    #[test]
    fn a_command_is_still_a_command_in_the_history_and_words_are_still_words() {
        let path = fsx::test_dir("input-bang").join("history.jsonl");
        let mut i = at(&path);
        let body = "一行😀\n".repeat(12);
        go(&mut i, "!ls 目录😀");
        i.take();
        i.paste("!这是一句话😀".into());
        i.take();
        go(&mut i, "!cat ");
        i.paste(body.clone());
        let said = i.take().unwrap();
        assert_eq!((said.text, said.bang, said.pasted), (format!("cat {body}"), true, vec![(4, 4 + body.len(), 0)]));
        i.paste(format!("!看{body}"));
        i.insert("尾");
        i.take();
        disk::wait();
        assert_eq!(texts(&path), ["!ls 目录😀", "!这是一句话😀", "!cat [已粘贴 12 行]", "[已粘贴 12 行]尾"]);
        assert_eq!(std::fs::read_to_string(&path).unwrap().matches("\"words\":true").count(), 1);
        for mut j in [i, at(&path)] {
            assert_eq!(j.hist.iter().map(|h| shown(h).replace(CHIP, "")).collect::<Vec<_>>(), ["!ls 目录😀", "!这是一句话😀", "!cat [已粘贴 12 行]", "[已粘贴 12 行]尾"]);
            for (seen, bang) in [("[已粘贴 12 行]尾|", false), ("cat [已粘贴 12 行]|", true), ("!这是一句话😀|", false), ("ls 目录😀|", true)] {
                j.key(Key::Up, 0, 40);
                assert_eq!((&*j.seen(), j.bang()), (seen, bang));
            }
            for _ in 0..4 {
                j.key(Key::Down, 0, 40);
            }
            assert!(j.is_empty() && !j.bang());
            // 照框里的字找：打了 `!` 的只翻命令，没有打的不翻出命令来。
            go(&mut j, "!l");
            j.key(Key::Up, 0, 40);
            assert_eq!((&*j.seen(), j.bang()), ("ls 目录😀|", true));
            j.key(Key::Up, 0, 40);
            assert_eq!(j.text(), "ls 目录😀");
            j.key(Key::Down, 0, 40);
            assert_eq!((j.text(), j.bang()), ("l", true));
            go(&mut j, "<");
            j.key(Key::Up, 0, 40);
            assert_eq!((&*j.seen(), j.bang()), ("cat [已粘贴 12 行]|", true));
            j.clear();
            go(&mut j, "l");
            j.key(Key::Up, 0, 40);
            assert_eq!((j.text(), j.bang()), ("l", false));
        }
    }

    /// 暂存、清空再翻回来的还是命令；退回来的话接在前面，原来的命令补回 `!`。
    #[test]
    fn a_command_put_aside_or_joined_with_words_is_not_lost() {
        let mut i = Input { loaded: true, ..Input::default() };
        go(&mut i, "!ls 😀");
        i.key(Key::Char('s'), CTRL, 40);
        assert_eq!((i.bang(), i.text()), (false, ""));
        i.key(Key::Char('s'), CTRL, 40);
        assert_eq!((i.bang(), i.text()), (true, "ls 😀"));
        i.clear();
        i.key(Key::Up, 0, 40);
        assert_eq!((i.bang(), i.text()), (true, "ls 😀"));
        i.turn(false);
        i.put_back("前一句", &[], "");
        assert_eq!((i.bang(), i.seen()), (false, "前一句\n\n!ls 😀|".into()));
        i.replace("");
        i.turn(true);
        i.insert("pwd");
        i.turn(true);
        i.put_back("ls", &[], "");
        assert_eq!((i.bang(), i.seen()), (true, "ls\n\n!pwd|".into()));
    }

    /// 命令的框：边框、提示符换了颜色，提示符是 `!`；空着的时候说打什么，在 Windows Terminal 里也说。
    #[test]
    fn the_box_shows_that_a_command_is_being_typed() {
        let g = Geo::of(60, 24);
        let mut i = Input { bare: true, ..Input::default() };
        let draw = |i: &mut Input| {
            let mut scr = Screen::default();
            scr.reset(60, 24);
            i.layout(g.text_w);
            i.draw(&mut scr, &g, (0, 3), &mut Line::new(), false, None);
            String::from_utf8(scr.pending()).unwrap()
        };
        let plain = draw(&mut i);
        go(&mut i, "!");
        let bang = draw(&mut i);
        assert!(!plain.contains("输入要运行的命令") && bang.contains("│! ") && bang.contains("输入要运行的命令"), "{bang}");
        let sty = |s: &str| s[..s.find('╭').unwrap()].rsplit('\x1b').next().unwrap().to_string();
        assert_ne!(sty(&plain), sty(&bang));
        go(&mut i, "ls 目录😀");
        let bang = draw(&mut i);
        assert!(bang.contains("ls 目录😀") && !bang.contains('❯'), "{bang}");
    }

    /// `!` 和字之间空一格：除了提示符，每一行的字、光标都和平常的在同一列；空着的、折行的、几行的、滚过的都是。
    #[test]
    fn the_text_of_a_command_starts_where_other_text_does() {
        let g = Geo::of(40, 24);
        let draw = |bang: bool, text: &str, up: usize| {
            let (mut i, mut scr, mut buf) = (typed(text), Screen::default(), String::new());
            i.d.bang = bang;
            (0..up).for_each(|_| _ = i.key(Key::Up, 0, g.text_w));
            scr.reset(40, 24);
            let h = i.height(&g, 12);
            let at = i.draw(&mut scr, &g, (0, h), &mut Line::new(), false, None).unwrap();
            let raw = String::from_utf8(scr.pending().to_vec()).unwrap();
            (raw.split('│').map(|l| text::one_line(l, &mut buf).to_owned()).filter(|l| !l.is_empty()).collect::<Vec<_>>(), at)
        };
        let long = "echo 很长的一行，折成好几行😀 ".repeat(9);
        for (text, up) in [("ls 目录😀", 0), (&*long, 0), (&*long, 2), ("第一行\n第二行中文\n😀", 1), ("第一行\n\n第三行", 2)] {
            let ((plain, a), (bang, b)) = (draw(false, text, up), draw(true, text, up));
            assert!(plain.len() >= text.lines().count(), "{plain:?}");
            assert_eq!((plain.iter().map(|l| l.replace('❯', "!")).collect::<Vec<_>>(), a), (bang, b), "{text}");
        }
        let (empty, at) = draw(true, "", 0);
        assert!(empty.iter().any(|l| l.contains("!  输入要运行的命令")), "{empty:?}");
        assert_eq!(at, (g.text_x, 1));
    }

    /// 框里有粘贴块时按 ↑ 翻输入历史、再按 ↓ 回来：粘贴块原样回来，发出去还是全文。
    #[test]
    fn a_pasted_block_survives_browsing_history() {
        let body = "第一行\n".repeat(12) + "结尾是中文😀";
        let mut i = typed("看：");
        i.paste(body.clone());
        i.insert("后😀");
        i.loaded = true;
        i.hist.push("以前的一句".into());
        // `/undo` 放回来的不照它筛。
        i.pick();
        i.key(Key::Up, 0, 40);
        assert_eq!(i.text(), "以前的一句");
        i.key(Key::Down, 0, 40);
        i.layout(40);
        assert_eq!(i.disp, "看：[已粘贴 13 行]后😀");
        assert_eq!(i.take().unwrap().text, format!("看：{body}后😀"));
    }

    /// 贴过长的字、图片的，翻回来还是块，重开以后也是，发出去和原来的一样；删掉的不记。文件里是旧版的写法，多记在哪个会话里说的，图片多记几格。
    #[test]
    fn what_was_pasted_is_a_block_again_in_the_history() {
        let path = fsx::test_dir("input-blocks").join("history.jsonl");
        let body = "第一行\n".repeat(12) + "结尾是\"中文\"😀";
        let image = r#"{"name":"图片 2","path":"/数据/ab12","blob":"ab12","type":"image/png","width":3,"height":2,"size":900}"#;
        let mut i = at(&path);
        i.insert("看：");
        i.paste("不要的\n".repeat(20));
        i.key(Key::Back, 0, 40);
        i.paste(body.clone());
        i.insert("和");
        let c = i.d.add("[图片 2]", image).unwrap();
        i.insert(c.encode_utf8(&mut [0; 4]));
        i.insert("😀");
        let parts = |s: Said| (s.text, s.pasted, s.images);
        let sent = parts(i.take().unwrap());
        assert_eq!(sent, (format!("看：{body}和[图片 2]😀"), vec![(6, 6 + body.len(), 0)], image.to_string()));
        disk::wait();
        let saved = std::fs::read_to_string(&path).unwrap();
        let want = format!(r#","session":"s😀","text":"看：[已粘贴 13 行]和[图片 2]😀","blocks":[{{"start":6,"end":24,"text":{}}},{{"start":27,"end":37,"text":"[图片 2]","image":true,"name":"图片 2","path":"/数据/ab12","blob":"ab12","type":"image/png","width":3,"height":2,"size":900}}]}}"#, quoted(&body));
        assert!(saved.starts_with("{\"at\":1") && saved.trim_end().ends_with(&want), "{saved}\n{want}");
        for mut j in [i, at(&path)] {
            j.key(Key::Up, 0, 40);
            assert_eq!(j.seen(), "看：[已粘贴 13 行]和[图片 2]😀|");
            assert_eq!(parts(j.take().unwrap()), sent);
        }
    }

    /// 文件的块：算一个字，复制、发送是它的路径，编辑器里留着字样就还是它，历史（文件里同旧版的写法）、撤回里也是；名字太长的截掉中间。
    #[test]
    fn a_file_is_a_block_wherever_it_goes() {
        let path = fsx::test_dir("input-file").join("history.jsonl");
        let (one, dir) = ("'/甲/a b]😀.md'", "/甲/很长很长很长的名字-2026-12-29-最后一稿😀.目录");
        let mut i = at(&path);
        i.insert("看");
        i.hold("/甲/x", false);
        i.insert("和");
        i.fill(vec![(named(one, false), one.into()), (named(dir, true), dir.into())]);
        let seen = "看[a b]😀.md] [很长很长很长…稿😀.目录/]和|";
        assert_eq!((i.seen().as_str(), i.has_image()), (seen, false));
        i.pick();
        let said = format!("看{one} {dir}和");
        assert_eq!(i.chosen().unwrap(), said);
        i.key(Key::End, 0, 80);
        let written = i.written();
        assert_eq!(written, seen.trim_end_matches('|'));
        i.rewritten(&written);
        let parts = |s: Said| (s.text, s.pasted, s.images);
        let was = i.said();
        // 发出去的路径和旁边的字之间有空白。
        assert_eq!(was.text, format!("看 {one} {dir} 和"));
        assert_eq!(was.pasted, [(4, 4 + one.len(), acp::FILE), (5 + one.len(), 5 + one.len() + dir.len(), acp::FOLDER)]);
        let mut j = Input::default();
        j.put_back(&was.text, &was.pasted, "");
        assert_eq!((j.seen().as_str(), parts(j.said())), ("看 [a b]😀.md] [很长很长很长…稿😀.目录/] 和|", parts(i.take().unwrap())));
        disk::wait();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(r#""text":"'/甲/a b]😀.md'","path":"/甲/a b]😀.md"}"#), "{saved}");
        for mut k in [i, at(&path)] {
            k.key(Key::Up, 0, 80);
            assert_eq!((k.seen().as_str(), shown(k.hist.last().unwrap()).replace(CHIP, "")), (seen, written.clone()));
            for _ in 0..3 {
                k.key(Key::Back, 0, 80);
            }
            assert_eq!((k.seen().as_str(), parts(k.said()).0), ("看[a b]😀.md]|", format!("看 {one}")));
        }
        // 一块接一块，前后没有字、有换行的不多加；在命令里的是 shell 的一个词，照平常的字显示。
        for (bang, sent) in [(false, "/甲/a$(x).md '/甲/it is' 尾\n/甲/a$(x).md\n"), (true, "'/甲/a$(x).md' '/甲/it is'尾\n'/甲/a$(x).md'\n")] {
            let mut i = Input::default();
            i.turn(bang);
            for path in ["/甲/a$(x).md", "'/甲/it is'", "尾\n", "/甲/a$(x).md", "\n"] {
                if path.contains('/') {
                    i.hold(path, false);
                    i.fill(vec![(named(path, false), path.into())]);
                } else {
                    i.insert(path);
                }
            }
            let said = i.said();
            assert_eq!((said.text.as_str(), said.pasted.len()), (sent, if bang { 0 } else { 3 }));
        }
    }

    /// 只看字就知道不是文件的，不去问硬盘：平常的字、代码、有一行不像的、太长的。
    #[test]
    fn words_that_cannot_be_files_are_told_by_their_looks() {
        for (s, want) in [
            ("/a b", true), ("~/a", true), ("file:///a%20b", true), ("'/a b' \"/c\"\n", true), ("\n /a\r\n\r\n/b", true), ("/help", true),
            ("", false), ("\n\n", false), ("a/b", false), ("./a", false), ("// 注释\n/a", false), ("/a\nfn b()", false), ("~a", false), ("/a\tb", false), ("/a\u{1b}[0m", false), ("“/a”", false), ("/", false), ("/ ", false),
        ] {
            assert_eq!(like_files(s), want, "{s:?}");
        }
        assert!(like_files(&"/很长的路径/a\n".repeat(9000)) && !like_files(&"/很长的路径/a\n".repeat(20_000)));
    }

    /// 框里打的字就占满一条的，只记开头，不留块；送出去的是整条。
    #[test]
    fn a_message_as_long_as_an_entry_keeps_no_blocks() {
        let _back = opt::Back;
        opt::ENTRY_KB.set(1);
        let path = fsx::test_dir("input-full").join("history.jsonl");
        let mut i = at(&path);
        let (typed, body) = ("长😀".repeat(200), "报错\n".repeat(30));
        i.insert(&typed);
        i.paste(body.clone());
        assert_eq!(i.take().unwrap().text, typed.clone() + &body);
        disk::wait();
        let kept = "长😀".repeat(146);
        assert!(!std::fs::read_to_string(&path).unwrap().contains("blocks"));
        for mut j in [i, at(&path)] {
            j.key(Key::Up, 0, 40);
            assert_eq!(j.seen(), kept.clone() + "|");
        }
    }

    /// 旧版写的读得出来：文件还是块，图片只有路径，当成一个文件；以前写的没有块的也是。位置不对的那一块不要，字留着。
    #[test]
    fn the_history_the_old_one_wrote_is_read() {
        let path = fsx::test_dir("input-theirs").join("history.jsonl");
        let line = |blocks: &str| format!(r#"{{"at":1700000000000,"text":"看[已粘贴 2 行]、[图片 1]和a b.md😀","blocks":[{blocks}],"words":true}}"#) + "\n";
        let (fold, img, file) = (r#"{"start":3,"end":20,"text":"甲\n乙"}"#, r#"{"start":23,"end":33,"text":"[图片 1]","path":"/w/图.png","image":true}"#, r#"{"start":36,"end":42,"text":"/w/a b.md","path":"/w/a b.md"}"#);
        for (blocks, seen, said) in [
            ([fold, img, file].join(","), "看[已粘贴 2 行]、[图.png]和[a b.md]😀|", "看甲\n乙、 /w/图.png 和 '/w/a b.md' 😀"),
            ([img, fold].join(","), "看[已粘贴 2 行]、[图.png]和a b.md😀|", "看[已粘贴 2 行]、 /w/图.png 和a b.md😀"),
            (r#"{"start":5,"end":20,"text":"甲"},{"start":3,"end":2,"text":"乙"},{"start":3,"end":999,"text":"丙"},{"text":"丁"},7"#.into(), "看[已粘贴 2 行]、[图片 1]和a b.md😀|", "看[已粘贴 2 行]、[图片 1]和a b.md😀"),
        ] {
            std::fs::write(&path, "{\"text\":\"以前的一句😀\"}\n".to_owned() + &line(&blocks)).unwrap();
            let mut i = at(&path);
            i.key(Key::Up, 0, 40);
            assert_eq!((i.seen().as_str(), i.said().text.as_str()), (seen, said), "{blocks}");
            i.key(Key::Up, 0, 40);
            assert_eq!(i.text(), "以前的一句😀");
        }
    }

    /// 随便贴、删、打字，随便多长：内存里的和从文件里读回来的一样，一条里框里的字和贴的字一共不超过 `entry_bytes`。
    #[test]
    fn what_is_read_back_is_what_was_remembered() {
        let _back = opt::Back;
        (opt::HISTORY_KB.set(4096), opt::ENTRY_KB.set(4));
        let path = fsx::test_dir("input-round").join("history.jsonl");
        let mut i = at(&path);
        let mut seed = 5u64;
        let mut rnd = move |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        for _ in 0..300 {
            for n in 0..1 + rnd(8) {
                match rnd(6) {
                    0 => i.paste("一\t行\"\\\u{1b}[31m😀\r\n".repeat(1 + rnd(40))),
                    1 => i.paste("长".repeat(rnd(4000))),
                    2 => {
                        let c = i.d.add(&format!("[图片 {n}]"), &format!(r#"{{"name":"图片 {n}","path":"/w/\"{n}\".png","size":9}}"#)).unwrap();
                        i.insert(c.encode_utf8(&mut [0; 4]));
                    }
                    3 => _ = i.key(Key::Back, 0, 40),
                    4 => _ = i.key(Key::Left, 0, 40),
                    _ => i.insert("说 \"blocks\":[{\"start\":0,\"image\":true,\"name\":，结尾是中文"),
                }
            }
            i.take();
        }
        disk::wait();
        assert!(i.hist.len() > 200 && i.hist.iter().any(|h| h.starts_with(LINE)));
        assert_eq!(at(&path).hist, i.hist);
        for h in i.hist.iter().filter(|h| h.starts_with(LINE)) {
            let mut kept = String::new();
            json::get(&h[1..], &["blocks"]).unwrap().each(&mut |b| {
                if b.child("image").is_none() {
                    b.child("text").unwrap().unescape_into(&mut kept);
                }
            });
            assert!(recall(h).text.len() + kept.len() <= 4096, "{h}");
        }
    }

    /// 历史文件最后一条比一次读的 32 kB 还长：跳过它，之前的照样翻得到（送出去的一条至多 64 kB，最长的也跳得过去）。
    #[test]
    fn a_long_last_entry_does_not_hide_the_history_before_it() {
        let dir = fsx::test_dir("input-hist-long-last");
        let path = dir.join("history.jsonl");
        for (last, n) in [("长".repeat(14_000), 3), ("中".repeat(entry_bytes() / 3), 3), ("a".repeat(hist_bytes() - 10), 400)] {
            let mut file = Vec::new();
            let mut rec = |t: &str| {
                file.extend_from_slice(b"{\"text\":");
                json::esc(t, &mut file);
                file.extend_from_slice(b"}\n");
            };
            for k in 0..n {
                rec(&format!("第{k}句，结尾是中文"));
            }
            rec("倒数第二句，结尾是表情😀");
            rec(&last);
            std::fs::write(&path, &file).unwrap();
            let i = at(&path);
            assert_eq!(i.hist.last().map(String::as_str), Some("倒数第二句，结尾是表情😀"), "最后一条 {} 字节", last.len());
            assert!(i.hist.len() > 2 && i.hist.iter().all(|h| h.len() < 100), "{}", i.hist.len());
        }
    }

    /// 草稿清掉、`/undo` 放回原话、误按一个字换掉它、再清掉：三份都翻得回来，再往上是输入历史，原路翻得下去；粘贴块还是块。
    /// 翻到的那一份清掉也不多出一份，来回按不会丢；第四份才挤掉最早的。
    #[test]
    fn everything_cleared_is_found_again_before_the_history() {
        const O: &str = "原话，结尾是中文";
        let mut i = typed("草稿：");
        i.paste("第一行\n".repeat(12) + "结尾是表情😀");
        let a = i.text().to_owned();
        (i.loaded, i.hist) = (true, vec!["更早的一句".into(), "/undo".into()]);
        i.clear();
        i.put_back(O, &[], "");
        i.pick();
        i.key(Key::Char('x'), 0, 40);
        let walk = |i: &mut Input, key, want: &[&str]| {
            for w in want {
                i.key(key, 0, 40);
                assert_eq!((i.said().pasted.len(), i.text(), i.recalled), ((*w == a) as usize, *w, true));
            }
        };
        walk(&mut i, Key::Up, &[O, &a, "/undo", "更早的一句", "更早的一句"]);
        walk(&mut i, Key::Down, &["/undo", &a, O, "x", "x"]);
        i.clear();
        walk(&mut i, Key::Up, &["x", O, &a, "/undo"]);
        walk(&mut i, Key::Down, &[&a, O, "x", "", ""]);
        walk(&mut i, Key::Up, &["x", O]);
        for _ in 0..3 {
            assert!(i.clear());
            walk(&mut i, Key::Up, &[O, "x", &a, "/undo"]);
            walk(&mut i, Key::Down, &[&a, "x", O]);
        }
        walk(&mut i, Key::Down, &[""]);
        i.insert("没发的😀");
        i.pick();
        walk(&mut i, Key::Up, &[O, "x", &a, "/undo"]);
        i.clear();
        walk(&mut i, Key::Up, &["/undo", "没发的😀", O, "/undo"]);
        assert_eq!(i.take().map(|s| s.text).as_deref(), Some("/undo"));
        // 这一次执行的是清掉的那一份：它不再占位置。
        walk(&mut i, Key::Up, &["/undo"]);
        assert_eq!(i.take().map(|s| s.text).as_deref(), Some("/undo"));
        walk(&mut i, Key::Up, &["没发的😀", O, "/undo", "/undo", "/undo", "更早的一句"]);
    }

    /// 留几份是配置项：多出来的挤掉最早的。
    #[test]
    fn as_many_cleared_drafts_are_kept_as_the_config_says() {
        let _back = opt::Back;
        for n in [2, 3, 5] {
            opt::CLEARED.set(n);
            let mut i = Input { loaded: true, ..Input::default() };
            for k in 0..8 {
                i.insert(&format!("第{k}份😀"));
                i.clear();
            }
            for k in (8 - n..8).rev() {
                i.key(Key::Up, 0, 40);
                assert_eq!(i.text(), format!("第{k}份😀"));
            }
            i.key(Key::Up, 0, 40);
            assert_eq!(i.text(), format!("第{}份😀", 8 - n), "再往上没有了");
        }
        // 清一次最多收起两份：框里的，和翻之前没发的。最小的一档也放得下，更小的不收。
        assert_eq!(opt::config(&[("tui.cleared_drafts", "2")]), []);
        let mut i = Input { loaded: true, hist: vec!["没发的😀，旧的一句".into()], ..Input::default() };
        i.insert("没发的😀");
        i.key(Key::Up, 0, 40);
        i.clear();
        for want in ["没发的😀，旧的一句", "没发的😀"] {
            i.key(Key::Up, 0, 40);
            assert_eq!(i.text(), want);
        }
        assert_eq!(opt::config(&[("tui.cleared_drafts", "1")]).len(), 1);
    }

    /// 清掉的草稿，执行命令以后还取得回来；发出一句话就不要了。
    #[test]
    fn a_command_does_not_forget_what_was_cleared_and_a_message_does() {
        for (sent, back) in [("/copy", "草稿，结尾是中文😀"), ("一句话", "一句话")] {
            let mut i = typed("草稿，结尾是中文😀");
            i.loaded = true;
            assert!(i.clear());
            i.insert(sent);
            assert_eq!(i.take().map(|s| s.text).as_deref(), Some(sent));
            i.key(Key::Up, 0, 40);
            assert_eq!(i.text(), back);
        }
    }

    /// 翻到一条历史直接发出去：翻之前的草稿不要了（照旧版），连粘贴块一起放掉；按 ↓ 不会把它翻回来。
    #[test]
    fn sending_a_history_entry_lets_go_of_the_draft() {
        let body = "第一行\n".repeat(12) + "结尾是中文😀";
        let mut i = typed("看：");
        i.paste(body);
        i.loaded = true;
        i.hist.push("以前的一句，结尾是表情😀".into());
        i.pick();
        i.key(Key::Up, 0, 40);
        assert_eq!(i.take().unwrap().text, "以前的一句，结尾是表情😀");
        assert!(i.draft.text.is_empty() && i.draft.pastes.is_empty(), "草稿还留着 {:?}", i.draft.text);
        i.key(Key::Down, 0, 40);
        assert_eq!(i.text(), "");
    }

    /// 长的粘贴没有要洗的：原文那一块直接移进粘贴块，不拷；要洗的一趟洗成刚好够大的一块。
    #[test]
    fn a_long_paste_is_moved_in_not_copied() {
        // 不多占的：多占的会收一收，收的时候 musl 换一块地方，glibc 不换。
        let body = String::from(("第一行\n".repeat(12) + "结尾是中文😀").into_boxed_str());
        let at = body.as_ptr();
        let mut i = typed("看：");
        i.paste(body);
        assert_eq!(i.d.pastes[0].as_ptr(), at);
        i.paste("\t字\r\n".repeat(12) + "😀");
        assert_eq!(i.d.pastes[1], "    字\n".repeat(12) + "😀");
        assert_eq!(i.d.pastes[1].capacity(), i.d.pastes[1].len());
    }

    /// 历史里放不下的一块记成空的，字里还有它：删别的字不能把它的位置让出去，不然发走的话里会有认不出的字，再贴一块会占了它的位置。
    #[test]
    fn a_block_that_history_could_not_keep_holds_its_place() {
        let (big, second) = ("第一块😀\n".repeat(8192), "第二块😀\n".repeat(20));
        let mut i = typed("看：");
        i.loaded = true;
        i.paste(big);
        i.paste(second);
        i.insert(" 完x");
        let left = entry_bytes() - i.d.text.len();
        let line = i.both("s", left).1;
        i.take();
        for more in [false, true] {
            i.bring(line.trim_end().into());
            assert_eq!((i.d.pastes.len(), i.d.pastes[1].len()), (2, 0));
            i.key(Key::Back, 0, 40);
            assert_eq!(i.d.pastes.len(), 2);
            let new = "新贴的😀\n".repeat(20);
            if more {
                i.paste(new);
            }
            let sent = i.take().unwrap().text;
            assert_eq!((sent.matches("新贴的").count(), sent.contains(is_atom)), (20 * more as usize, false));
        }
    }

    /// 贴进来又删掉的，原文当场放掉；还在字里的、清掉还找得回来的不动。
    #[test]
    fn a_paste_that_was_deleted_is_let_go_at_once() {
        let (big, kept) = ("这一行😀\n".repeat(8192), "留下😀\n".repeat(20));
        let mut i = typed("前");
        for _ in 0..3 {
            i.paste(big.clone());
            i.key(Key::Back, 0, 40);
            assert_eq!((i.text(), i.d.pastes.capacity() < 9, i.d.pastes.len()), ("前", true, 0));
        }
        // 删前面的一块，后面那一块照旧认得；再贴一块，不会占错位置。
        i.paste(big.clone());
        i.paste(kept.clone());
        i.key(Key::Left, 0, 40);
        i.key(Key::Back, 0, 40);
        assert_eq!((i.d.pastes[0].capacity(), &i.d.pastes[1]), (0, &kept));
        i.key(Key::End, 0, 40);
        i.paste(big.clone());
        assert_eq!(i.take().unwrap().text, ["前", &kept, &big].concat());
        // 两块都删光，空位也收掉。
        i.paste(big.clone());
        i.paste(big.clone());
        i.key(Key::Left, 0, 40);
        i.key(Key::Back, 0, 40);
        i.key(Key::Del, 0, 40);
        assert_eq!((i.text(), i.d.pastes.len()), ("", 0));
        // 外部编辑器里删掉的；没删的还是那一块。
        i.paste(big.clone());
        i.paste(kept.clone());
        let written = i.written();
        i.rewritten(&["改过：", &written[written.rfind('[').unwrap()..]].concat());
        assert_eq!((i.d.pastes[0].capacity(), &i.d.pastes[1]), (0, &kept));
        assert_eq!(i.take().unwrap().text, ["改过：", &kept].concat());
        // 清掉的找得回来，块也在。
        i.paste(big.clone());
        i.loaded = true;
        i.clear();
        i.key(Key::Up, 0, 40);
        assert_eq!(i.take().unwrap().text, big);
    }

    /// 很长的一段发走、安静下来以后，排它用的两块还回去；框里还有字的照常。
    #[test]
    fn a_long_text_leaves_no_room_behind_once_it_is_quiet() {
        let big = "多行文本😀\n".repeat(4096);
        let mut i = typed("");
        i.rewritten(&big);
        i.layout(60);
        i.rest();
        assert_eq!((i.disp == big, i.rows.len()), (true, 4097));
        assert_eq!(i.take().unwrap().text, big);
        i.layout(60);
        assert!(i.disp.capacity() >= big.len() && i.rows.capacity() > 4096, "没有占着，这个测试看不出什么");
        i.rest();
        assert!(i.disp.capacity() < 64 && i.rows.capacity() < 8, "还占着 {} 和 {}", i.disp.capacity(), i.rows.capacity());
        i.insert("接着说😀");
        i.layout(60);
        assert_eq!((i.disp.as_str(), i.rows.len()), ("接着说😀", 1));
    }
}
