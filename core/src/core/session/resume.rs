//! 有计划地停下、重开以后接着做。
//!
//! 程序退出时，在跑的回合照打断那样停下，结束行记 `restarted`，不是人要停的，也不是出了错。下次打开这个会话、把它显示出来，这一轮自己接着做，
//! 不用人再说一句。被 `kill -9`、断电的停在一半，没有这一行，不自己接着做：没有走完是因为什么说不准。子代理的也不：派它的会话已经知道它没有做完，
//! 接着做了也没有人收报告，等人在里面说话，或者派它的又给它发消息。
//!
//! 接着做以前先记一行 [`RESUME`]：再一次停在一半的（一接着做就崩），下次打开就不再自己发请求，不会反复花钱。旧版不认识这一行，跳过它。

use crate::base::split::lean;
use super::{Core, K_KICK, Said, SessionId, Sink, St, Words, hush, meter, refresh};
use crate::base::ev::Loop;
use crate::core::acp::StopReason;
use crate::core::log::{self, Log};
use crate::core::prompt;

/// 从这里起接着做上一轮。
pub const RESUME: &str = "{\"k\":\"resume\"";

/// 日志的最后一轮是有计划地停下的：以后有没有接着做过。别的都是 `None`，后来撤回过的也是。
#[cold]
#[inline(never)]
pub fn halted(log: &Log, io: &mut [u8]) -> Option<bool> {
    let e = log.entries();
    let end = e.iter().rposition(#[cold] |e| e.kind != log::OTHER)?;
    if (e[end].kind, e[end].n) != (log::END, prompt::RESTARTED) {
        return None;
    }
    let mut on = false;
    for i in end + 1..e.len() {
        // 只给人看的、早几轮合好了的，和这一轮无关；图写成的文字是这一轮里的，回答还没有来。
        if e[i].early() || matches!(e[i].n, log::NOTE | log::RESUME | log::DESCRIBED) {
            on |= e[i].n == log::RESUME;
            continue;
        }
        let mut kind = Vec::new();
        log.value(i, "k", io, &mut kind);
        match &kind[..] {
            // 回合当中换的，记在结束行后面；`loop` 是循环停了，也越过它。
            b"\"model\"" | b"\"effort\"" | b"\"preset\"" | b"\"loop\"" => {}
            _ => return None,
        }
    }
    Some(on)
}

impl Core {
    /// 程序要退出了，人正看着 `here`：每个会话里在跑的回合、后台命令都有计划地停下。挂着的定时跟着程序一起没了，下次说话时告诉模型（见
    /// [`Core::missed`]）。
    ///
    /// 眼前的记成最后看着的（[`Core::touch`]）：`--continue` 接着的就是它，和退出时写出来的那条命令是同一个，哪怕别的会话在后台说完得更晚。接不上的
    /// （没有说过话）不记。停下了一轮的几个各写一次 `meta.json`，里面记着没有做完，别的不写。
    #[lean]
    pub fn halt(&mut self, here: SessionId, lp: &mut Loop) {
        for i in 0..self.sessions.len() {
            self.halt_one(i, lp, &mut hush);
        }
        if self.resumable(here).is_some() {
            self.touch(here);
        }
    }

    /// 会话 `i` 有计划地停下。后台命令停掉；排着还没送出去的话、回报先进日志，下次一起交给模型；信留在它自己的文件里，下次打开时照样收得到。
    /// 日志还没扫完的不动，它什么都还没做；压缩的那一行写到一半的也不动，后面接不上别的，下次打开时照突然没了的办。交回有没有停下一轮。
    ///
    /// 没有停下一轮的，后台命令的回报写下以后马上撤掉：重开时 `recall_jobs` 照它们再给一遍，跟着下一次请求走；撤回、接着做、认一轮从哪里到哪里的
    /// 都不看它们。旧版直接写在上一轮的后面，那样撤回要先撤掉这几行，有一轮停在一半的也不再接着做。
    #[lean]
    pub(super) fn halt_one(&mut self, i: usize, lp: &mut Loop, sink: Sink) -> bool {
        if matches!(self.sessions[i].st, St::Load(_) | St::Copy(_)) {
            return false;
        }
        while let Some(k) = self.jobs.iter().position(#[cold] |j| j.session as usize == i) {
            self.jobs[k].leave(&mut self.io);
            self.close_job(k, lp);
        }
        // 人自己运行的命令正在跑的，照打断的停下：AI 还没有轮到，没有要接着做的。
        let own = self.banging(SessionId(i as u32)).is_some();
        let s = &mut self.sessions[i];
        let (stop, mut round) = (s.cancel || own, false);
        // 按过停的，那条命令也还没有停：照样由 [`Core::cut`] 停下它。
        s.cancel &= !own;
        let why = if stop { "interrupted" } else { "restarted" };
        // 还在读记忆，要写下的话一句都没有：这一轮没有开成。
        if matches!(s.st, St::Read(_)) && !s.roused() && s.pending.iter().all(#[cold] |p| p.bang) {
            s.pending.clear();
            self.unopened(i, lp, sink);
        }
        let s = &mut self.sessions[i];
        if !s.idle() || !s.pending.is_empty() || s.log.halfway(&mut self.io) {
            // 人按了停、还没有轮到（两下按键在同一批里到）就退出的，照他说的停，以后不自己接着做；叫停 `/compact`、后面还排着话的也是。
            let said = if stop { [prompt::CANCELLED_RUNNING, prompt::CANCELLED_BEFORE] } else { [prompt::word::CUT_RUNNING, prompt::word::CUT_BEFORE].map(prompt::word) };
            if !stop {
                // 说好这一轮结束再换的预设：它没有结束，下次打开还要接着做，不换。
                self.later.retain(#[cold] |x| x.0.0 as usize != i);
            }
            self.cut(i, said, lp, sink);
            // 还没有轮到的命令不当成话交给模型：输入历史里有。
            let mut said = Said::default();
            for p in core::mem::take(&mut self.sessions[i].pending) {
                if !p.bang {
                    said.add(p);
                }
            }
            if !said.text.is_empty() {
                self.push_user(i, &said.text, &said.tail());
            }
            // `/compact` 停在一半的，不是一轮。接着做的那一次还没有等到一个字的，也没有做完。
            round = self.sessions[i].log.halfway(&mut self.io) || halted(&self.sessions[i].log, &mut self.io) == Some(true);
        }
        // 做完了、还没有交出去的报告也写下来，不然下次打开时只剩「没有做完」。
        self.read_in(i, None);
        let s = &mut self.sessions[i];
        let notes = core::mem::take(&mut s.notes);
        if !notes.is_empty() {
            // 日志不能写了的，下面几行也写不成。
            let _ = refresh(s, &mut self.io);
        }
        let from = s.log.len();
        for n in &notes {
            if let Words::Here(text) = &n.words
                && (round || !n.kept && n.job().is_some())
            {
                s.jot(&mut self.pen, text, &n.tail);
            }
        }
        if !round && s.log.len() > from {
            let _ = s.log.withdraw(from, &mut self.pen, &mut meter());
        }
        self.unwake(i, round);
        self.sign_due(i);
        let s = &mut self.sessions[i];
        if round {
            // 子代理的不自己接着做：派它的已经知道它没有做完。它的 `meta.json` 没有什么要改的，没有目录的会话不写它；套接字的文件关会话时还要照目录
            // 去删，所以放回来。
            let dir = if s.sub { core::mem::take(&mut s.dir) } else { Default::default() };
            self.finish_turn(i, why, None, StopReason::Cancelled, lp, sink);
            let s = &mut self.sessions[i];
            if s.sub {
                s.dir = dir;
            }
        }
        round
    }

    /// 上一次有计划地停下的那一轮接着做，不添别的话。交回有没有。
    #[cold]
    #[inline(never)]
    pub fn carry_on(&mut self, sid: SessionId, lp: &mut Loop) -> bool {
        let s = &mut self.sessions[sid.0 as usize];
        if !matches!(s.st, St::Idle) || s.sub || halted(&s.log, &mut self.io) != Some(false) {
            return false;
        }
        if s.log.append(&mut self.pen, &mut meter(), &mut #[cold] |o| log::whole(o, RESUME)).is_err() {
            return false;
        }
        s.log.mark(log::RESUME);
        s.st = St::Start;
        lp.timer(0, K_KICK | sid.0);
        true
    }
}
