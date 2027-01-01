//! shell 的提示符后面敲的斜杠命令：照全屏界面的 [`App::command`] 办，列表接在提示符下面画，关上就擦掉，留下几行结果。属于 head 层。
//!
//! 借一个 [`App`]，只用它办事的那一半：输入框、正文、状态行都不画。会清屏的（[`App::key`]、[`App::resize`]、[`App::arrange`]）都不能走到。

use crate::base::split::{self, lean};

use super::super::geo;
use super::handover::halted;
use super::{App, Core, Decoder, Event, Input, Key, Kind, Loop, NOT_READ, Rect, Said, T_AGAIN, T_ERASE, T_FRAME, T_IDLE, T_TICK, T_TOAST, Term, View, ev, fmt, keys, menu, opt, sys, term, text, tx, words};
use crate::base::opt::index;
use crate::head::shell::{Heard, T_ESC, T_FRONT, T_KEYS, hear, keyed};

/// 列表开着，按键停了这么多毫秒，就放掉用不着的代码。
const REST_MS: u64 = 300;

/// 只能在全屏界面里用的命令。
const FULL: &str = "jump\ncolor\nicons\nexit\nconfig\n";

/// 办完了交回去的。
pub struct Done {
    pub core: Core,
    pub lp: Loop,
    pub term: Term,
    /// 说到哪里了，换过会话的是新的那一个。
    pub view: View,
    /// 要放回命令行的话。
    pub input: Input,
    /// 终端没了，或者那边不等了。
    pub gone: bool,
}

/// 办 `said`，`name` 是它写的命令（见 [`menu::asked`]）。`back` 是那边等着的管道，`stays` 是这个进程可以留在后台。
#[lean]
#[allow(clippy::too_many_arguments)]
pub fn obey(core: Core, lp: Loop, term: Term, view: View, said: &Said, name: Option<&str>, back: sys::Fd, stays: bool) -> Done {
    // 还没有画过的（后台的事的结果）接着由 shell 那边画。
    let (was, mut behind) = (view.sid, view.unseen());
    let mut app = App::new(core, lp, term, was, &std::env::current_dir().unwrap_or_default());
    // 命令的列表不弹。
    (app.view, app.input, app.hushed) = (view, Input::default(), true);
    app.shape();
    app.scr.below(app.geo.w);
    let before = app.set(name);
    match name {
        None | Some("") => app.say(tx::UNKNOWN_COMMAND.get(), false),
        // 循环要有进程留在后台等。
        Some(name) if index(FULL, b'\n', name).is_some() || name == "loop" && !stays => app.say(tx::FULL_SCREEN.get(), false),
        Some("loop" | "compact") if !said.images.is_empty() => app.say(tx::NO_IMAGES.get(), false),
        _ => app.command(&said.text.trim()[1..]),
    }
    let gone = if app.menu.as_ref().is_some_and(#[cold] |m| m.kind.shows()) {
        app.print();
        false
    } else {
        app.attend(back, &mut behind)
    };
    // 列表擦掉：收到信号停下的，终端还在。
    app.scr.end(0);
    app.scr.flush(Some((0, 0, true)));
    if !gone {
        app.name_it(name, &before);
        // 这里没有框可以翻：退不回命令行的，由 shell 那边写出来。
        if app.input.puts_by() {
            app.toast = None;
        }
        let told = app.tell(name.unwrap_or_default(), was);
        let seen = !behind && (told || app.core.busy(app.view.sid));
        app.view.under(&app.core, seen, !told);
    }
    let App { core, lp, term, view, input, .. } = app;
    Done { core, lp, term, view, input, gone }
}

impl App {
    /// 列表贴着左边，右边空一列（见 `shell.rs` 的 `draw`）；至多占窗口的一半，同旧版。
    #[lean]
    fn shape(&mut self) {
        let (w, h) = Term::size();
        let wide = w.saturating_sub(1).max(geo::MIN_W);
        self.geo = geo::Geo { w, h, box_w: wide, pad_r: 1, text_x: 4, text_w: wide.saturating_sub(6), ..geo::Geo::default() };
        self.input_y = (h / 2).max(8).min(h.saturating_sub(1));
    }

    /// 有列表开着，或者有要等的。列会话的不算，见 [`App::attend`]。人要的压缩，不用请模型写摘要的一会儿就好；要写的由 shell 那边接着画。
    #[cold]
    fn pending(&self) -> bool {
        self.menu.is_some() || self.next.is_some() || self.later.is_some() || self.exporting.is_some() || self.core.keeping() || self.core.erasing() || self.core.compacting(self.view.sid) && !self.busy()
    }

    /// 等命令办完，列表画在提示符下面。交回那边是不是没有了。这期间 AI 自己开了一轮的（后台命令结束了、到点了），记进 `behind`：接着由 shell 那边画。
    #[lean]
    fn attend(&mut self, back: sys::Fd, behind: &mut bool) -> bool {
        let (mut events, mut buf, mut dec, mut gone, mut quit) = (Vec::<Event>::new(), [0; 1024], Decoder::default(), false, false);
        self.lp.set(sys::STDIN, T_KEYS, ev::READ);
        self.lp.set(back, T_FRONT, ev::GONE);
        self.lp.timer(0, T_TICK);
        self.dirty = true;
        // 盘卡住的时候会话列不完：按过 `Ctrl+C` 的不等。
        while !gone && (self.pending() || !quit && self.look.is_some()) {
            if self.dirty {
                self.spread();
            }
            events.clear();
            self.lp.wait(&mut events);
            let (got, end) = keyed(&events, &mut dec, &mut buf, &mut self.lp);
            gone = end;
            got.into_iter().for_each(#[cold] |i| quit |= self.pressed(i));
            for &e in &events {
                match e.token {
                    T_KEYS | T_ESC | T_FRAME => {}
                    // 平常等安静下来才放；这里每 0.1 秒醒一次，等不到。
                    T_IDLE => {
                        split::settled();
                        split::rest();
                    }
                    T_ERASE => self.erase(),
                    T_AGAIN => self.retry(),
                    // 不在终端的会话里，改了大小没有信号来。
                    T_TICK => {
                        self.doubt();
                        self.dirty |= self.turning() || (self.geo.w, self.geo.h) != Term::size();
                        self.lp.timer(opt::TICK_MS.get() as u64, T_TICK);
                    }
                    T_TOAST if self.held || self.menu.is_none() => {}
                    T_TOAST => (self.toast, self.dirty) = (None, true),
                    t if t == T_FRONT || term::is_quit(t) => gone = true,
                    _ => *behind |= self.heard(e),
                }
            }
        }
        self.core.listen_in(false, &mut self.lp);
        self.lp.del(sys::STDIN);
        self.lp.del(back);
        [T_ESC, T_TICK, T_FRAME, T_ERASE, T_AGAIN, T_TOAST, T_IDLE].iter().for_each(#[cold] |&t| self.lp.timer_del(t));
        gone
    }

    /// 交回是不是 `Ctrl+C`。
    #[lean]
    fn pressed(&mut self, input: term::Input) -> bool {
        self.dirty = true;
        if core::mem::take(&mut self.held) {
            self.toast = None;
        }
        match input {
            term::Input::Key(key, mods) if matches!(keys::act(key, mods, 0), Some(opt::CLEAR)) => {
                // 正要换过去的会话放开，别的窗口才打得开。
                if self.next.take().is_some() {
                    self.core.hold(self.view.sid, self.view.sid, &mut self.lp);
                }
                (self.menu, self.later) = (None, None);
                return true;
            }
            // 看、编辑、新建预设都在配置程序里，要占满窗口。
            term::Input::Key(key @ Key::Char(' ' | 'a' | 'e'), 0) if self.menu.as_ref().is_some_and(#[cold] |m| m.kind == Kind::Presets && keys::act(key, 0, m.group()).is_none()) => {
                self.menu = None;
                self.say(tx::PRESET_ELSEWHERE.get(), false);
            }
            term::Input::Key(key, mods) => _ = self.menu_key(key, mods),
            term::Input::Paste(s) => _ = self.search(&s),
            _ => {}
        }
        false
    }

    /// 核心的一件事：[`App::on_core`] 里，列表和要等的几样用得着的那些。不叫它：平常走的那一份会多出两百多个字节。交回 AI 是不是自己开了一轮。
    #[lean]
    fn heard(&mut self, e: Event) -> bool {
        let (mut h, folds, idle) = (Heard::default(), self.core.compacting(self.view.sid), !self.busy());
        hear(&mut self.core, &mut self.lp, &mut self.view, e, &mut h);
        let woke = idle && !folds && self.busy();
        if let Some(said) = self.core.looked() {
            self.learned(&said);
        }
        if self.core.keeping() {
            self.kept();
        }
        if self.core.erasing() {
            self.erased();
        }
        self.exported();
        if !h.unread.is_empty() {
            self.say(&h.unread, false);
        }
        // 没有压成的，日志里没有结束的那一行可画。
        if let Some((sid, _, why)) = h.end.filter(#[cold] |x| self.core.loading(x.0) || folds && x.0 == self.view.sid && !x.2.is_empty()) {
            self.next = None;
            if why == NOT_READ { self.again(self.core.id(sid).into()) } else { self.say(&words::told(&why), false) }
        }
        self.view.sync_core(&self.core);
        self.turn();
        if self.look.is_some() {
            self.open_sessions();
        }
        self.follow();
        self.abreast();
        woke
    }

    /// `/model`、`/effort` 换的那一样现在是什么。
    #[cold]
    fn set(&self, name: Option<&str>) -> String {
        let [model, _, effort] = words::used(&self.core, self.view.sid);
        match name {
            Some("model") => model,
            Some("effort") if effort.is_empty() => tx::DEFAULT.get(),
            Some("effort") => effort,
            _ => "",
        }
        .into()
    }

    /// 换了的（原来是 `before`），把换成了什么写进那句提示：这里没有状态行，看不到。
    #[lean]
    fn name_it(&mut self, name: Option<&str>, before: &str) {
        let now = self.set(name);
        let what = if name == Some("model") { tx::WHAT_MODEL } else { tx::WHAT_EFFORT }.get();
        if now != before
            && let Some(t) = &mut self.toast
            && let Some(at) = fmt::find(t.text.as_bytes(), what.as_bytes())
        {
            t.text.insert_str(at + what.len(), &now);
            t.text.insert(at + what.len(), ' ');
        }
    }

    /// 画列表。
    #[lean]
    fn spread(&mut self) {
        if self.blank_yet() {
            return;
        }
        self.dirty = false;
        self.lp.timer(REST_MS, T_IDLE);
        if (self.geo.w, self.geo.h) != Term::size() {
            self.shape();
            self.scr.resized(self.geo.w);
        }
        self.menu.iter_mut().filter(#[cold] |m| m.kind == Kind::Presets).for_each(#[cold] |m| m.hint = tx::PRESET_SHELL_HINT);
        let n = self.listed(self.input_y);
        self.panel_at = Rect { x: 0, y: 0, w: self.geo.w, h: n };
        for row in 0..n {
            self.sheet(row, n);
            self.scr.line(row, &self.line);
        }
        self.scr.end(n);
        // 光标藏在最后一行的行首：改窗口大小的时候算得出上面有几行，见 [`Screen::resized`](super::Screen::resized)。
        self.scr.flush(Some((0, n.saturating_sub(1), false)));
    }

    /// `/help`、`/status`：整个框留在终端的历史里，下边框不写按键。
    #[lean]
    fn print(&mut self) {
        let n = self.listed(u16::MAX);
        self.panel_at = Rect { x: 0, y: 0, w: self.geo.w, h: n };
        for row in 0..n {
            self.sheet(row, n);
            if row + 1 == n {
                menu::edge(&self.geo, false, [""; 4], false, &mut self.line);
            }
            self.scr.line(0, &self.line);
            self.scr.settle();
        }
        self.menu = None;
        self.scr.leave(0);
    }

    /// 写 `name` 的结果：上面空一行，每行缩两格。原来的会话是 `was`，换走了的停下、关上。交回有没有写什么。
    #[lean]
    fn tell(&mut self, name: &str, was: super::SessionId) -> bool {
        let (mut said, now) = (Vec::new(), self.view.sid);
        if now != was {
            let ([jobs, kids], wake) = self.core.depart(was, &mut self.lp);
            // 删掉了会话的，后面那一句说得清。
            if name != "delete" {
                let mut line = String::new();
                if self.core.log(now).len() == 0 { line.push_str(tx::NEW_SESSION.get()) } else { tx::SWITCHED.put(&[fmt::Arg::S(self.core.title(now))], &mut line) }
                said.push(line);
            }
            let mut line = String::new();
            halted([jobs, kids], &mut line);
            if let Some(looped) = wake {
                let sep = if line.is_empty() { "" } else { words::sep() };
                fmt::put(&mut line, &[sep, if looped { tx::LOOP_STOPPED } else { tx::WAKEUP_STOPPED }.get()]);
            }
            said.push(line);
        }
        match self.toast.take() {
            Some(t) => said.push(t.text),
            None if name == "stop" => said.push(tx::STOPPED_ALL.get().into()),
            None => {}
        }
        let (mut out, mut cuts, mut buf) = (String::new(), Vec::new(), String::new());
        for s in said.iter().filter(#[cold] |s| !s.is_empty()) {
            // 直接写到终端：会话的名字、出错的原话先洗过。
            let s = text::one_line(s, &mut buf);
            text::wrap(s, self.geo.text_w as usize, &mut cuts);
            for &(a, b) in &cuts {
                let lead = if out.is_empty() { "\r\n  " } else { "  " };
                fmt::put(&mut out, &[lead, s[a as usize..b as usize].trim_ascii_end(), "\r\n"]);
            }
        }
        // 别的（开了的一轮、清空的那一行）由 shell 那边接着画，它自己空一行。
        let told = !out.is_empty();
        if told {
            out.push_str("\r\n");
            term::write_all(out.as_bytes());
        }
        told
    }
}
