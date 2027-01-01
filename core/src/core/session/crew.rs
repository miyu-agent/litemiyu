//! 子代理给人看的一面：开着的几个排成一棵树，每个在做什么、用了多少；人停下其中一个；人正看着的不放开。
//!
//! 每次要画的时候照会话现在的样子算出一串来，画完就扔，不另留一份。算不出来、要当时记下的只有两样：一共用了多少 token（[`Kid`] 的 `tokens`），正在跑的命令写的是
//! 什么（[`Run`](super::Run) 的 `said`，命令完了就没了）。

use super::kids::{Halt, Kid};
use super::{Core, SessionId, St, hush};
use crate::base::ev::Loop;
use crate::base::split::lean;
use crate::base::{fmt, json};
use crate::core::log;

/// 一个子代理这时在做什么。
#[derive(Clone, Copy, PartialEq)]
#[cfg_attr(any(test, feature = "testing"), derive(Debug))]
pub enum Doing {
    /// 自己没有在说话：等自己起的命令、自己派的。
    Nothing,
    Thinking,
    Replying,
    /// 在叫一件工具，见 [`Mate::tool`]。
    Calling,
    /// 人打断、撤回了它这一轮。
    Interrupted,
    /// 从这里起的几样，界面照先后取字。同时在做的满了，还没有轮到它；在等派它的回话；给自己定了时间。
    Queued,
    Waiting,
    Scheduled,
    /// 做完了，人还在看它。
    Done,
    Failed,
    Stopped,
}

/// 列出来的一行：一个会话，正在做什么。
pub struct Mate<'a> {
    pub sid: SessionId,
    /// 主会话的是空的，下面几格也是。
    pub title: &'a str,
    /// 带着派它的会话的对话（`--fork`）。
    pub fork: bool,
    /// 第几层：主会话是 0，它派的是 1。
    pub depth: u32,
    /// 收着的：它派的还有几个没有做完。
    pub folded: usize,
    pub doing: Doing,
    /// 在叫的工具的名字，和命令的开头（参数还在收的、不是命令的是空的）。
    pub tool: &'a str,
    pub said: &'a str,
    /// 它、它起的命令、它派的在做事。
    pub busy: bool,
    pub tokens: u64,
    /// 做了多久；停在那里等着的没有。
    pub ms: Option<u64>,
    /// 做完了，只因为 [`Core::picking`] 还列着。
    pub over: bool,
}

/// 正在跑的命令只留开头这么多个字节：一行至多写这么宽。
const SAID: usize = 240;

/// 把参数 `args` 里的命令的开头写进 `said`。
#[cold]
#[inline(never)]
pub(super) fn brief(args: &str, said: &mut Box<str>) {
    let raw = json::get(args, &["command"]).and_then(#[cold] |v| v.as_str_raw()).unwrap_or_default();
    let mut out = String::new();
    json::unescape(&raw[..json::whole(&raw.as_bytes()[..raw.len().min(SAID)])], &mut out);
    *said = out.into();
}

/// 上一轮是怎么结束的，见 [`log::Entry::n`]；一轮都没有的是 0。
#[cold]
fn ended(s: &super::Session) -> u16 {
    s.log.entries()[s.log.own()..].iter().rfind(#[cold] |e| e.kind == log::END).map_or(0, #[cold] |e| e.n)
}

/// 会话 `s` 正在说话、在叫哪一件工具；歇着的、还在打开的是 `None`。
#[cold]
#[inline(never)]
fn act(s: &super::Session) -> Option<(Doing, &str)> {
    let call = match &s.st {
        St::Idle | St::Load(_) | St::Copy(_) => return None,
        St::Req(r) => r.reply.calls.last(),
        St::Tool(run) => run.calls.get(run.cur),
        _ => None,
    };
    if let Some(c) = call.filter(#[cold] |c| !c.name.is_empty()) {
        return Some((Doing::Calling, &c.name));
    }
    Some((if matches!(&s.st, St::Req(r) if r.rec.ink.any) { Doing::Replying } else { Doing::Thinking }, ""))
}

impl Core {
    /// 开着子代理没有。
    pub fn leads(&self) -> bool {
        !self.kids.is_empty()
    }

    /// 会话 `s` 还在，没有收走。
    #[cold]
    pub fn seated(&self, s: SessionId) -> bool {
        self.sessions.get(s.0 as usize).is_some_and(#[cold] |s| s.id != super::NOBODY)
    }

    /// 会话 `s` 是派出来的，还开着。
    #[cold]
    pub fn led(&self, s: SessionId) -> bool {
        self.kids.iter().any(#[cold] |k| k.at == s.0)
    }

    /// 派出会话 `s` 的、再往上派的，一直到不是谁派的那一个。
    #[cold]
    pub fn boss(&self, s: SessionId) -> SessionId {
        let mut at = s.0;
        while let Some(k) = self.kids.iter().find(|k| k.at == at) {
            at = k.parent;
        }
        SessionId(at)
    }

    /// `at` 就是会话 `low`，或者是派出它的那几层里的一个。
    #[cold]
    pub(super) fn over(&self, at: u32, mut low: u32) -> bool {
        while low != at {
            let Some(k) = self.kids.iter().find(|k| k.at == low) else { return false };
            low = k.parent;
        }
        true
    }

    /// 人正看着会话 `now`，要换过去的是 `next`：它们、派出它们的几层做完了也不放开。人离开了的，该放开的当场放开。
    #[inline(always)]
    pub fn hold(&mut self, now: SessionId, next: SessionId, lp: &mut Loop) {
        self.held = [now.0, next.0];
        if self.leads() || self.sessions.get(now.0 as usize).is_some_and(|s| s.unseen > 0) {
            self.settled_on(now, lp);
        }
    }

    /// [`Core::hold`] 里难得有事的一半。写在外面：没有子代理、没有没看过的会话，不载入这一片。
    #[cold]
    #[inline(never)]
    fn settled_on(&mut self, now: SessionId, lp: &mut Loop) {
        self.seen_now(now.0 as usize);
        if self.leads() {
            self.mind(lp, &mut hush);
        }
    }

    /// 人正在 `seen` 那时列着的几行里选：从现在起做完的先留着，由 [`Core::shed`] 一个一个收走；不在选了的是 `None`，留着的都收走。收着的那几个
    /// 人看不见，不留。
    #[cold]
    #[inline(never)]
    pub fn picking(&mut self, seen: Option<SessionId>, lp: &mut Loop) {
        let seen = seen.map_or(u32::MAX, #[cold] |s| s.0);
        if core::mem::replace(&mut self.picking, seen) != seen {
            for k in 0..self.kids.len() {
                self.kids[k].kept &= self.over(self.kids[k].parent, seen);
            }
            self.mind(lp, &mut hush);
        }
    }

    /// 留着的 `s` 不用再留。
    #[cold]
    pub fn shed(&mut self, s: SessionId, lp: &mut Loop) {
        self.kids.iter_mut().filter(#[cold] |k| k.at == s.0).for_each(#[cold] |k| k.kept = false);
        self.mind(lp, &mut hush);
    }

    /// 人正看着的 `seen` 所在的那一棵，头一个是主会话，往下照树走，先派的在前：没有做完的，和 `seen` 往上的各辈。只往 `seen` 那一路里面走，别的
    /// 收着（[`Mate::folded`]）。
    #[cold]
    #[inline(never)]
    pub fn crew(&self, seen: SessionId) -> Vec<Mate<'_>> {
        let boss = self.boss(seen);
        let mut all = vec![Mate { sid: boss, title: "", fork: false, depth: 0, folded: 0, doing: Doing::Nothing, tool: "", said: "", busy: self.busy(boss), tokens: 0, ms: None, over: false }];
        self.branch(boss.0, seen.0, 1, &mut all);
        all
    }

    #[cold]
    #[inline(never)]
    fn branch<'a>(&'a self, up: u32, seen: u32, depth: u32, all: &mut Vec<Mate<'a>>) {
        for k in &self.kids {
            let open = self.over(k.at, seen);
            let over = !k.works_for(up as usize) && !open;
            if k.parent != up || over && !k.kept {
                continue;
            }
            let folded = if open { 0 } else { self.kids.iter().filter(#[cold] |x| x.works_for(k.at as usize)).count() };
            let (doing, busy, tool, said) = self.doing(k);
            let ms = match k.owed {
                true => (busy || doing == Doing::Queued).then(#[cold] || fmt::mono_ms() - k.t0),
                false => (k.hail == 0).then_some(k.t0),
            };
            all.push(Mate { sid: SessionId(k.at), title: self.name(SessionId(k.at)).unwrap_or(&k.title), fork: self.sessions[k.at as usize].log.forked(), depth, folded, doing, tool, said, busy, tokens: k.tokens, ms, over });
            if open {
                self.branch(k.at, seen, depth + 1, all);
            }
        }
    }

    /// `x` 在做什么，它（它起的命令、它派的）有没有在做事，在叫的工具、命令的开头。
    #[cold]
    #[inline(never)]
    pub(super) fn doing(&self, x: &Kid) -> (Doing, bool, &str, &str) {
        let at = x.at as usize;
        let s = &self.sessions[at];
        if let Some((doing, tool)) = act(s) {
            return (doing, true, tool, if let St::Tool(run) = &s.st { &run.said } else { "" });
        }
        // 只有歇着的才去找：在做事的一秒要看很多遍，头一件事没做完的日志里没有这一行，每次都要找到头。
        let how = #[cold] || ended(s);
        let told = s.roused();
        let (doing, busy) = match &s.st {
            St::Idle if x.halt != Halt::No => (Doing::Stopped, false),
            St::Idle if told && !x.go && self.room() == 0 => (Doing::Queued, false),
            // 有话要它办，马上就开始。
            St::Idle if told || x.hail > 0 => (Doing::Thinking, true),
            St::Idle if !x.owed && (how() > 1 || s.log.out().lost()) => (Doing::Failed, false),
            St::Idle if !x.owed => (Doing::Done, false),
            St::Idle if self.dozes(x) => (if x.rests { Doing::Waiting } else if s.wake.is_some() { Doing::Scheduled } else { Doing::Nothing }, false),
            St::Idle if self.jobs.iter().any(#[cold] |j| j.session == x.at) || self.kids.iter().any(#[cold] |y| y.works_for(at)) => (Doing::Nothing, true),
            // 说完了，派它的会话正在收回答，一会儿才写得进报告。
            St::Idle if x.due && how() != 1 => (Doing::Done, false),
            // 人打断的，或者撤回了的：要人接着说。
            St::Idle => (Doing::Interrupted, false),
            _ => (Doing::Thinking, true),
        };
        (doing, busy, "", "")
    }

    /// 会话 `s` 自己正在做什么：在叫工具的，后面是工具的名字和说明（命令的说明；人自己运行的写那条命令，参数还在收的是空的）。歇着的、还在打开的是 `None`，
    /// 它起的命令、派的子代理另外看。
    #[lean]
    pub fn acting(&self, s: SessionId) -> Option<(Doing, &str, &str)> {
        let s = &self.sessions[s.0 as usize];
        let (doing, tool) = act(s)?;
        let St::Tool(run) = &s.st else { return Some((doing, tool, "")) };
        if let Some((cmd, _)) = &run.bang {
            return Some((Doing::Calling, "shell", cmd));
        }
        Some((doing, tool, run.sh.as_ref().map_or("", #[cold] |sh| &sh.title)))
    }

    /// 会话 `s` 的上一轮是出错停下的，或者没有写进日志。
    #[cold]
    pub fn ended_badly(&self, s: SessionId) -> bool {
        let s = &self.sessions[s.0 as usize];
        ended(s) > 1 || s.log.out().lost()
    }

    /// 人停下子代理 `s`，它派的跟着停，照停下的报告；已经做完的、停过的不管。
    #[cold]
    pub fn halt_mate(&mut self, s: SessionId, lp: &mut Loop) {
        let on = #[cold] |k: &Kid| k.at == s.0 && k.works_for(k.parent as usize) && k.halt == Halt::No;
        if let Some(k) = self.kids.iter().position(on) {
            self.halt_kid(k, Halt::User, lp);
        }
    }
}

/// 界面的测试用的假子代理：只占着一行，不真的做事。
#[cfg(any(test, feature = "testing"))]
impl Core {
    /// 会话 `up` 派出一个叫 `title` 的，已经做了 `ms` 毫秒、用了 `tokens`，看着像是刚开始想。
    pub fn enlist(&mut self, up: SessionId, title: &str, ms: u64, tokens: u64) -> SessionId {
        let cwd = self.sessions[up.0 as usize].cwd.clone();
        let sid = self.new_session(&cwd).unwrap();
        let s = &mut self.sessions[sid.0 as usize];
        (s.sub, s.opened) = (true, false);
        let n = self.kids.len() as u32 + 1;
        // 刚开机的机器，开机还没有那么久：算到开机为止。
        self.kids.push(Kid { t0: fmt::mono_ms().saturating_sub(ms), tokens, told: 0, owed: true, hail: 1, go: true, ..Kid::new(up.0, sid.0, n, title) });
        sid
    }

    /// 从现在起，各个已经做了 `ms(第几个)` 毫秒：对着屏幕上的几秒比以前重定一次，机器慢也不差。
    pub fn aged(&mut self, ms: impl Fn(usize) -> u64) {
        self.kids.iter_mut().enumerate().for_each(|(i, k)| k.t0 = fmt::mono_ms() - ms(i));
    }

    /// 现在有哪几个。
    pub fn enlisted(&self) -> Vec<SessionId> {
        self.kids.iter().map(|k| SessionId(k.at)).collect()
    }

    /// 其中停下了、还没有放开的。
    pub fn halted_ones(&self) -> Vec<SessionId> {
        self.kids.iter().filter(|k| k.halt != Halt::No).map(|k| SessionId(k.at)).collect()
    }

    /// 它停下来等派它的回话。
    pub fn pauses(&mut self, s: SessionId) {
        self.kids.iter_mut().filter(|k| k.at == s.0).for_each(|k| (k.rests, k.hail) = (true, 0));
    }

    /// 它做完了，报告已经写进派它的会话。
    pub fn finishes(&mut self, s: SessionId, lp: &mut Loop) {
        let k = self.kids.iter().position(|k| k.at == s.0).unwrap();
        let kept = self.over(self.kids[k].parent, self.picking);
        let kid = &mut self.kids[k];
        (kid.owed, kid.hail, kid.go, kid.kept, kid.t0) = (false, 0, false, kept, fmt::mono_ms() - kid.t0);
        self.mind(lp, &mut hush);
    }

    /// 它没有了，不报告。
    pub fn vanish(&mut self, s: SessionId, lp: &mut Loop) {
        self.doom(s, lp);
        self.mind(lp, &mut hush);
    }

    /// 同上，核心下一次办事的时候才收走。
    pub fn doom(&mut self, s: SessionId, lp: &mut Loop) {
        if let Some(k) = self.kids.iter().position(|k| k.at == s.0) {
            self.halt_kid(k, Halt::Gone, lp);
        }
    }
}
