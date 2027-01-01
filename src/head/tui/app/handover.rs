//! 要打开的会话留在别的窗口的后台：请那边放手，在这里接着做（同旧版）。属于 head 层；那一头见 `core/session/handover.rs`。
//!
//! 等回音的时候界面照常能用。又选了别的会话、说了话的就不等了：断开连接，那边看到了，会话还留在那里。人正看着的会话那边不放；那边停着
//! （`Ctrl+Z`）的没有回音，等够 `tui.handover_ms` 照旧说开在别的窗口里。

use crate::base::split::lean;
use std::path::Path;
use super::sessions::Later;
use super::{App, T_AGAIN, fmt, line, tx, words};
use crate::base::ev::{self, Loop};
use crate::base::sys;
use crate::core::acp::{ELSEWHERE, NOT_READ};
use crate::core::{Core, SessionId};

/// 没有人在听了，日志却还锁着（那边正在退出）：隔多少毫秒再试一次。
const AGAIN_MS: u64 = 50;

/// 请了别的窗口放手的会话。
pub(super) struct Asked {
    id: String,
    /// 等到什么时候（[`fmt::mono_ms`]）。
    until: u64,
    /// 等着回音的连接；没有的是没有人在听，过一会儿再试。
    pub line: Option<sys::Pipe>,
}

/// 从现在起至多等到什么时候。
#[lean]
fn until() -> u64 {
    fmt::mono_ms() + words::handover_ms()
}

/// 起来时接着 `id`（没有给的是最近的一个），见 [`line::resume`]。开在别的窗口里的，在这里等它放手：还没有界面，没有别的事可做。
/// 没有终端、显示不了的（`shown`）不去请：那边停下了，这里又接不过来。`own` 是 shell 里选过的几样、现在的目录，见 [`line::Args::picks`]。
/// `moved` 见 [`App::bring`]。
#[cold]
#[inline(never)]
pub(super) fn resume(core: &mut Core, id: Option<&str>, own: Option<(&str, &Path)>, shown: bool, lp: &mut Loop, moved: &mut Option<[u64; 2]>) -> Result<SessionId, &'static str> {
    let (until, mut last) = (if shown { until() } else { 0 }, None);
    // 请那边放手也要完整的编号。
    let id = id.map(#[cold] |id| core.which(id)).transpose()?;
    let id = id.as_deref();
    loop {
        let left = until.saturating_sub(fmt::mono_ms());
        let got = match own {
            Some((picks, cwd)) => core.rejoin((id.unwrap_or_default(), picks), cwd, lp),
            None => line::resume(core, id.or(last.as_deref()), lp),
        };
        match got {
            Err(ELSEWHERE) if left > 0 => {}
            got => return got,
        }
        // 请的是哪一个，以后就要哪一个：那边停下它的时候，最近更新的可能换成了别的。
        if id.or(last.as_deref()).is_none() {
            last = core.last();
        }
        let said = match id.or(last.as_deref()).map_or(Err(true), #[cold] |id| core.beg(id)) {
            Ok(line) if sys::ready(sys::raw(&line), false, left as i32) > 0 => Core::begged(&line),
            line => Err(line.is_err_and(#[cold] |again| again)),
        };
        match said {
            Ok(n) => *moved = Some(n),
            // 不看哪个描述符，只等一会儿。
            Err(true) => _ = sys::ready(-1, false, AGAIN_MS as i32),
            Err(false) => return Err(ELSEWHERE),
        }
    }
}

impl App {
    /// 给关着的会话发了信，它刚在这里打开（见 [`Core::called`]）：和人换过去、又换回来一样，在做的记着从什么时候开始，最近看过的先后也一样。看着的不动。
    #[lean]
    pub(super) fn called(&mut self, sid: SessionId) {
        if sid == self.view.sid || !self.core.seated(sid) {
            return;
        }
        self.began.retain(#[cold] |b| b.0 != sid);
        if self.core.works(sid) {
            self.began.push((sid, fmt::mono_ms()));
        }
        self.core.touch(sid);
        self.core.touch(self.view.sid);
    }

    /// 切到编号是 `id` 的会话。
    #[lean]
    pub(super) fn go(&mut self, id: &str) {
        if self.asking() {
            self.stay();
        }
        self.fetch(Asked { id: id.into(), until: until(), line: None }, None);
    }

    /// 打开 `a` 说的那一个；还开在别的窗口里、没有等够的，再请一次。`moved` 是那边刚放手，停掉了几个后台命令、几个子代理。
    #[lean]
    fn fetch(&mut self, mut a: Asked, moved: Option<[u64; 2]>) {
        match self.core.load_session(&a.id, &mut self.lp) {
            Ok(sid) => match moved {
                Some(n) => self.bring(sid, n),
                None => self.show(sid),
            },
            Err(NOT_READ) => self.again(a.id),
            Err(ELSEWHERE) if fmt::mono_ms() < a.until => match self.core.beg(&a.id) {
                Err(false) => self.say(&words::told(ELSEWHERE), false),
                line => {
                    a.line = line.ok();
                    self.expect(a);
                }
            },
            Err(e) => self.say(&words::told(e), false),
        }
    }

    /// 等着：有回音、等够了，或者该再试了，都走到 [`App::answered`]。
    #[lean]
    fn expect(&mut self, a: Asked) {
        self.unsend();
        // 正在读的那一个不换过去了，要的是这一个。
        if self.switching() {
            self.next = None;
            self.core.hold(self.view.sid, self.view.sid, &mut self.lp);
        }
        let mut ms = AGAIN_MS;
        if let Some(line) = &a.line {
            self.lp.set(sys::raw(line), T_AGAIN, ev::READ);
            ms = a.until.saturating_sub(fmt::mono_ms());
        }
        self.lp.timer(ms, T_AGAIN);
        self.later = Some(Box::new(Later::Asked(a)));
        self.wait();
    }

    /// 等着的那一个有动静了，见 [`App::expect`]。
    #[lean]
    pub(super) fn answered(&mut self) {
        let Some(Later::Asked(mut a)) = self.later.take().map(#[cold] |l| *l) else { return };
        let mut moved = None;
        if let Some(line) = a.line.take() {
            self.lp.del(sys::raw(&line));
            match if sys::ready(sys::raw(&line), false, 0) > 0 { Core::begged(&line) } else { Err(false) } {
                Ok(n) => moved = Some(n),
                Err(true) => return self.expect(a),
                Err(false) => return self.say(&words::told(ELSEWHERE), false),
            }
        }
        self.fetch(a, moved);
    }

    /// 换成显示从别的窗口移来的会话，说一声，停掉了几个后台命令、几个子代理也说。它自己还有别的要说（循环停了、换了模型）的，说那一句。
    #[lean]
    pub(super) fn bring(&mut self, sid: SessionId, [jobs, kids]: [u64; 2]) {
        (self.toast, self.held) = (None, false);
        // 编辑着原来那个会话的上一条的，先收掉，字留着：换过去的时候就不用说，不会盖掉下面这一句，停掉了几个别处看不到。
        self.input.editing = None;
        self.show(sid);
        if self.toast.is_some() {
            return;
        }
        let mut said = String::from(tx::TAKEN.get());
        if jobs + kids > 0 {
            said.push_str(tx::TAKEN_AND.get());
            halted([jobs, kids], &mut said);
        }
        self.say(&said, true);
    }
}

/// `2 个后台命令、1 个子代理已停止`；都没有的不写。
#[lean]
pub(super) fn halted(all: [u64; 2], out: &mut String) {
    let from = out.len();
    for (n, one) in all.into_iter().zip([tx::TAKEN_JOBS, tx::TAKEN_AGENTS]).filter(#[cold] |x| x.0 > 0) {
        if out.len() > from {
            out.push_str(tx::OR.get());
        }
        one.num(n, out);
    }
    if out.len() > from {
        out.push_str(tx::TAKEN_STOPPED.get());
    }
}
