//! 留在后台的会话，别的窗口要打开它：停下来，让给那边。请的那一头见 [`crate::core::door::beg`]。
//!
//! 那边从会话的门连上来说一句，等着。这边照退出时那样停下在跑的一轮、后台命令、它派的子代理（见 [`super::resume`]），关上会话；写盘线程写完最后
//! 几行、放开了日志的锁才答，所以答到了就打得开，不用反复去试。这边的请求断开在前，那边接着做在后：同一轮不会两边一起问。
//!
//! 人正看着的不让，见 [`Core::hold`]；从来没有说过看着哪个的（只问一句的、ACP）没有在后台的，一个都不让。

use crate::base::split::lean;
use super::mail::{K_DOOR, landed};
use super::{Core, SessionId, St, hush};
use std::io::Error;
use std::sync::Arc;
use crate::base::ev::Loop;
use crate::base::split::settled;
use crate::base::{disk, sys};
use crate::core::tools::{Arg::N, fill, wakeup::Pace};

impl Core {
    /// 会话 `i` 只能留在这里：人正看着它、看着它派的，正要换过去；它自己是派出来的，派它的还在等它；没有哪个是在后台的（来了信才打开的总是，见 [`Core::welcome`]）。
    /// 说完就退出的那种运行，等着别的会话做完才走的，自己的那个也算在后台。
    #[lean]
    pub(super) fn stays(&self, i: usize) -> bool {
        let (i, [now, next]) = (i as u32, self.held);
        let s = &self.sessions[i as usize];
        now == u32::MAX && !s.called && (s.stays == 0 || !self.hosting()) || self.led(SessionId(i)) || self.over(i, now) || self.over(i, next)
    }

    /// 有来了信才在这里打开的会话，见 [`Core::welcome`]：程序要等它们都做完才走。
    #[cold]
    pub(super) fn hosting(&self) -> bool {
        self.sessions.iter().any(#[cold] |s| s.called)
    }

    /// 来了信才打开的会话 `i`、说完就退出的那种运行自己的那个，在后台，也没有事了：别处要打开它，当场就能让出去，不叫那边等到程序退出。人在窗口里打开过的
    /// 不算：只有要接过去接着看的（见 [`Core::stays`]）才让。
    #[lean]
    pub(super) fn spare(&self, i: usize) -> bool {
        let s = &self.sessions[i];
        (s.called || s.stays > 0 && self.hosting()) && !self.stays(i) && !self.engaged(i, true)
    }

    /// 会话 `i` 的门上有等着要它的，让出去。日志正写到一行的中间（压缩的那一行）、还没有读完的，过一会儿再来。没有让成的断开，那边会再问一次。
    #[lean]
    pub(super) fn give(&mut self, i: usize, lp: &mut Loop) {
        let at = i as u32;
        let Some(k) = self.callers.iter().position(#[cold] |c| c.want && c.session == at) else { return };
        let fd = sys::raw(&self.callers[k].line);
        // 那边说完了就只等着：又有动静，是等不及走了（这边刚才停着，`Ctrl+Z`）。会话不停，连接由 [`Core::heard`] 收走。
        if sys::ready(fd, false, 0) > 0 {
            return;
        }
        for j in 0..self.sessions.len() {
            if self.over(at, j as u32) && matches!(self.sessions[j].st, St::Load(_) | St::Copy(_)) {
                return lp.timer(10, K_DOOR | at);
            }
        }
        lp.del(fd);
        let line = self.callers.swap_remove(k).line;
        // 等的时候人又看着它了。
        if self.stays(i) {
            return;
        }
        let (held, [jobs, kids]) = self.close(i, lp);
        let Ok(held) = held else { return };
        let said = fill("{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"jobs\":%,\"agents\":%}}\n", &[N(jobs), N(kids)]);
        landed(held, true, line, said);
    }

    /// 会话 `i` 照退出时那样停下、关上，连同它派的。交回它的日志，和停掉了几个后台命令、几个子代理。
    #[lean]
    fn close(&mut self, i: usize, lp: &mut Loop) -> (Result<Option<Arc<disk::Out>>, Error>, [u64; 2]) {
        let at = i as u32;
        let (jobs, mut kids) = (self.standing(SessionId(at)).0, 0);
        for x in &self.kids {
            kids += x.works_for(i) as u64;
        }
        for j in 0..self.sessions.len() {
            if self.over(at, j as u32) {
                self.halt_one(j, lp, &mut hush);
                let s = &mut self.sessions[j];
                // 人打开过的子代理也放开：留在这里的话，那边的 AI 不能再给它发话。
                (s.st, s.opened) = (St::Idle, false);
            }
        }
        // 都停好了，它派的几个先放开。
        self.orphan(at, lp);
        let id = self.sessions[i].id.clone();
        let held = self.release(&id, lp);
        settled();
        (held, [jobs as u64, kids])
    }

    /// 人在 shell 的提示符后面离开了会话 `s`，没有人再等它：停下、关上。交回停掉了几个后台命令、几个子代理，和挂着的那个定时（是不是循环）。
    #[lean]
    pub fn depart(&mut self, s: SessionId, lp: &mut Loop) -> ([u64; 2], Option<bool>) {
        let w = self.sessions[s.0 as usize].wake.as_ref().map(#[cold] |w| w.pace != Pace::Once);
        (self.close(s.0 as usize, lp).1, w)
    }
}
