//! 会话之间的消息，会话这一头：开门、听敲门的、收信进日志，回答自己起的命令（见 [`crate::core::door`]）。
//!
//! 信只在发请求以前写进日志（和别处交进来的话走同一条路，见 [`super::Note`]）：会话空闲就为它开一个回合，正忙的跟着下一次请求走。
//! 两个会话互相说话不会没完没了：每封信写着自己是第几手，读到信的会话再发就是下一手，到了 `message.hops` 就不再发，两边各记一行给人看；
//! 人说一句话，从头算起。

use crate::base::split::lean;
use std::io::ErrorKind;
use std::sync::Arc;

use super::kids::Halt;
use super::presets::worn;
use super::{Core, Note, Session, SessionId, Sink, St, Words, hush, kick, meter, words};
use crate::base::door::Sent;
use crate::base::ev::{self, Event, Loop};
use crate::base::{disk, fmt, rpc, sys};
use crate::core::acp::{ELSEWHERE, Update};
use crate::core::door::{self, Door, Letter};
use crate::core::jobs::number;
use crate::core::log::{self, Log, More};
use crate::core::meta::Live;
use crate::core::{opt, prompt, watch};
use crate::core::tools::{Arg::{N, S}, fill, join};

/// 会话的套接字上有人来连，或者连着的一条说话了。
pub(super) const K_DOOR: u32 = 11 << 24;

/// 一句话最长多少字节。
const LINE: usize = 4096;

/// 这一轮来回里已经记过「暂停了」，放在转手次数的最高一位：次数重新算的时候它跟着没了。
const SAID: u32 = 1 << 31;

/// 连着的一条，还没有说完一句，或者说完了等着答。
pub(super) struct Caller {
    pub(super) line: sys::Pipe,
    pid: i32,
    /// 连的是哪个会话。
    pub(super) session: u32,
    got: rpc::Lines,
    /// 等着打开这个会话，见 [`Core::give`]。
    pub(super) want: bool,
    /// 等读到哪一封信的那个回合结束，见 [`Core::answered`]。
    mail: Option<Mail>,
    /// 等着这个会话打开好，见 [`Core::greet`]。
    opens: Option<SessionId>,
}

struct Mail {
    /// 信的文件名。
    name: String,
    /// 读到了的，写在日志的第几行，那时的重建次数（见 [`Log::rev`]）。
    row: Option<(usize, u32)>,
}

#[cfg(test)]
impl Caller {
    /// 测试用：进程 `pid` 连着会话 `session` 的一条。
    pub fn by(line: sys::Pipe, pid: u32, session: u32) -> Caller {
        Caller { line, pid: pid as i32, session, got: rpc::Lines::new(LINE), want: false, mail: None, opens: None }
    }

    /// 测试用：等着的是哪一封，读到了没有。
    pub fn held(&self) -> Option<(&str, bool)> {
        self.mail.as_ref().map(|m| (&*m.name, m.row.is_some()))
    }
}

impl Session {
    /// 会话间的消息到此为止：记一行给人看，这一轮来回里只记一次。
    #[cold]
    fn pause(&mut self) -> bool {
        let first = self.hops & SAID == 0;
        self.hops = opt::MESSAGE_HOPS.get() | SAID;
        first
    }

    /// 去看收件目录里有没有新的信，`bind`、`done`、交回的见 [`Door::look`]。
    #[cold]
    pub(super) fn look(&mut self, bind: bool, done: Option<(Letter, bool)>) -> u32 {
        let out = self.log.out();
        self.door.get_or_insert_with(#[cold] || Door::new(&self.dir)).look(out, bind, done)
    }

    /// 套接字不再有人听。
    #[cold]
    fn deafen(&mut self) {
        if self.ear > 0 {
            sys::close(core::mem::take(&mut self.ear));
        }
    }
}

impl Drop for Session {
    /// 关门：把套接字的文件删掉。日志的锁放开以前删，不会删到别的程序刚开的那一个。没有写过日志的，没有门。
    #[lean]
    fn drop(&mut self) {
        self.deafen();
        if self.log.len() > 0 && !self.dir.as_os_str().is_empty() {
            door::settle(&self.dir, self.log.out(), None);
            if !self.sub {
                watch::tell(&self.dir, if super::resume::halted(&self.log, &mut [0; 256]) == Some(false) { Live::Halted } else { Live::Closed }, self.unseen, None);
            }
        }
    }
}

impl Core {
    /// 就要退出了，不再等事件：锁写完最后几行才放开，套接字先没有人听，来打开会话的看得出要等一等（见 [`crate::core::door::open`]）。
    #[cold]
    pub fn leaving(&mut self) {
        self.sessions.iter_mut().for_each(Session::deafen);
    }

    /// 会话 `i` 是打开的已有的一个：开门，看不在的时候有没有信来。新的会话在建日志的时候就开了门（见 [`disk::Out::ear`]）。子代理的当场先看一遍：
    /// 没有轮到的任务要排在人说的话前面，见 [`Core::shelve`]。
    #[cold]
    #[inline(never)]
    pub(super) fn open_door(&mut self, i: usize) {
        let s = &mut self.sessions[i];
        if s.sub {
            s.door.insert(Door::new(&s.dir)).work(&s.log.out(), None);
        }
        s.look(true, None);
    }

    /// 子代理的会话 `i` 单独打开、日志读完了：退出的时候还排着没有轮到的任务在它的收件目录里，照停在一半的一轮写进日志，不自己开始做（同已经开始做的，
    /// 见 [`super::resume`]），人说了话才接着做。派它的又给它发了话才打开的不经过这里，照常做。
    #[cold]
    #[inline(never)]
    pub(super) fn shelve(&mut self, i: usize, lp: &mut Loop) {
        if !self.sessions[i].sub || !matches!(self.sessions[i].st, St::Idle) {
            return;
        }
        self.visit(i, lp);
        if self.kids.iter().any(#[cold] |k| k.at as usize == i) {
            return;
        }
        let from = self.sessions[i].log.len();
        for n in core::mem::take(&mut self.sessions[i].notes) {
            match n.words {
                Words::Letter(_) if n.quiet => self.receive(i, 0, n, &mut hush),
                _ => self.sessions[i].notes.push(n),
            }
        }
        let s = &mut self.sessions[i];
        s.st = St::Idle;
        if s.log.len() > from {
            let _ = s.log.append(&mut self.pen, &mut meter(), &mut #[cold] |o| log::end(o, "aborted", None));
        }
    }

    /// 收件目录看过了一遍：到了的信、绑好的套接字，取来。
    #[cold]
    #[inline(never)]
    pub(super) fn visit(&mut self, i: usize, lp: &mut Loop) {
        let s = &mut self.sessions[i];
        let (ear, letters, looked, short) = s.door.as_ref().map(#[cold] |d| d.take()).unwrap_or_default();
        if ear > 0 {
            lp.set(ear, K_DOOR | i as u32, ev::READ);
            s.ear = ear;
        }
        // 描述符用完了，有的没有看成：一秒以后再看，见 [`Core::knocked`]。
        if short {
            lp.timer(1000, K_DOOR | i as u32);
        }
        // 子代理：里面有没有派它的会话说的。
        let boss = if s.sub { s.origin() } else { None };
        let boss = boss.map(|o| fill(",\"from\":\"@\"", &[S(&o.parent)]));
        // 看到信以前就停下了的：不照它做，信留着。单独打开的，打开以前就在的也是，见 [`Core::shelve`]。
        let kid = self.kids.iter().find(#[cold] |k| k.at as usize == i);
        let (halted, alone) = (kid.is_some_and(#[cold] |k| k.halt != Halt::No), boss.is_some() && kid.is_none());
        let s = &mut self.sessions[i];
        let (mut paused, mut told) = (false, false);
        for mut l in letters {
            if l.hops == 0 {
                // 对方到了上限。从人上一次说话以后没有收过信的，不在这一轮来回里。
                paused |= s.hops > 0 && s.pause();
                continue;
            }
            // 说完一句就退出的那种运行里不为它开回合：信还在，下次打开时再答。
            let tail = core::mem::take(&mut l.tail);
            // 没有写进日志又放回来的，已经算过了。
            let (theirs, old) = (boss.as_ref().is_some_and(|b| tail.starts_with(&**b)), alone && l.old);
            told |= !l.quiet && theirs && !halted && !old;
            let quiet = l.quiet || s.single.is_some() || old || theirs && halted;
            s.notes.push(Note { words: Words::Letter(Box::new(l)), tail, quiet, kept: true });
        }
        if s.roused() {
            kick(lp, i, 0);
        }
        if paused {
            self.adopt(i, Core::PAUSED);
        }
        if boss.is_some() {
            self.owe(i, told, if short { None } else { Some(looked) });
        }
        if !self.callers.is_empty() {
            self.greeted(i, "", lp);
        }
    }

    /// 会话 `i` 的门上有动静：有人来连，或者连着的说话了。来连的全接下来，连着的都听一遍；连上什么都不说就断开的是敲门。
    #[lean]
    pub(super) fn knocked(&mut self, i: usize, lp: &mut Loop) {
        let most = opt::CONNECTIONS.get() as usize;
        let (mut knocked, mut out, mut k) = (self.sessions[i].door.as_ref().is_some_and(#[cold] |d| d.again()), false, 0);
        while self.sessions[i].ear > 0 && self.callers.len() - self.staying() < most {
            match sys::accept(self.sessions[i].ear) {
                Ok((line, pid)) => self.callers.push(Caller { line, pid, session: i as u32, got: rpc::Lines::new(LINE), want: false, mail: None, opens: None }),
                Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::ConnectionAborted) => {}
                Err(e) => {
                    out = e.kind() != ErrorKind::WouldBlock;
                    break;
                }
            }
        }
        while k < self.callers.len() {
            // 断开了的，后面的往前补。答的时候别的也可能一起拿走了，这一遍漏看的不要紧：里面还有没读的，事件循环马上再叫；多看一遍的什么都读不到。
            k += (self.callers[k].session as usize != i || self.heard(k, lp, &mut knocked)) as usize;
        }
        if knocked {
            self.sessions[i].look(false, None);
        }
        // 描述符用完了这一类：一秒以后再接，不然它一直可读，循环停不下来。
        if out {
            lp.timer(1000, K_DOOR | i as u32);
        }
        // 满了的先不接，排在系统里；空出了位子，哪个会话的都接着接。
        let full = self.callers.len() - self.staying() >= most;
        for (j, s) in self.sessions.iter().enumerate() {
            if s.ear > 0 {
                lp.set(s.ear, K_DOOR | j as u32, if full || out && j == i { 0 } else { ev::READ });
            }
        }
        self.give(i, lp);
    }

    /// 连着的里面有几条在等一封信。它们一等就是一个回合，另外算：和别的一起算，等的人一多，会话自己的命令就连不上来。
    #[cold]
    fn staying(&self) -> usize {
        self.callers.iter().filter(#[cold] |c| c.mail.is_some()).count()
    }

    /// 等着信的，会话 `i` 有消息的告诉它们：读到信的回合刚结束，说 `end` 那一行和说了话的最后一条回答在日志文件的哪里、多长，由那一头自己去读，再长也
    /// 不在这里排着；信排着却不会自己开回合了的（`/stop`）、日志没有写成的、停下了以后再接着做的，断开就是，那一头看信还在不在就知道。写盘线程写完那几行才说。
    ///
    /// 回合一结束就叫它，这时 `end` 是最后一行，下一回合还没有开：谁也等不到下一回合的回答。
    #[lean]
    pub(super) fn answered(&mut self, i: usize, lp: &mut Loop) {
        let (s, mut k) = (&self.sessions[i], 0);
        let e = s.log.entries();
        while let Some(c) = self.callers.get(k) {
            let row = match &c.mail {
                Some(m) if c.session as usize == i => match m.row {
                    Some(at) if matches!(s.st, St::Idle) => Some(at),
                    None if s.notes.iter().any(#[cold] |n| n.quiet && matches!(&n.words, Words::Letter(l) if l.name == m.name)) => None,
                    _ => {
                        k += 1;
                        continue;
                    }
                },
                _ => {
                    k += 1;
                    continue;
                }
            };
            let line = self.callers.swap_remove(k).line;
            lp.del(sys::raw(&line));
            let end = e.len().wrapping_sub(1);
            let row = row.filter(#[cold] |&(row, rev)| s.log.kept(rev) as usize > row && row < end && e[end].kind == log::END && e[end].n != prompt::RESTARTED);
            let said = row.map(#[cold] |(row, _)| {
                let at = #[cold] |i: usize| [N(e[i].off - s.log.out().before()), N(s.log.line_len(i) as u64)];
                let ([a, b], [c, d]) = (at(end), log::spoken(&e[row..]).map_or([N(0), N(0)], #[cold] |i| at(row + i)));
                fill("{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"end\":[%,%],\"assistant\":[%,%]}}\n", &[a, b, c, d])
            });
            landed(Some(s.log.out()), false, line, said.unwrap_or_default());
        }
    }

    /// 读连着的第 `k` 条现有的，说完了一句就答。交回它还连着没有；一句都没有说就断开的，记进 `knocked`。
    #[lean]
    fn heard(&mut self, k: usize, lp: &mut Loop, knocked: &mut bool) -> bool {
        let c = &mut self.callers[k];
        let (fd, i) = (sys::raw(&c.line), c.session);
        let (open, mut out) = (c.got.fill(fd), Vec::new());
        let line = c.got.line();
        // 等信的说过话了，断开是不等了。
        *knocked |= !open && line.is_none() && c.mail.is_none();
        let stay = match line {
            Some(line) => self.reply(k, line, &mut out, lp),
            None => open,
        };
        // 一句回答放得进空的缓冲。
        sys::send(fd, &out);
        if stay {
            lp.set(fd, K_DOOR | i, ev::READ);
        } else {
            lp.del(fd);
            // 照描述符找：答的时候可能停下了一个会话，等着它的几条已经拿走，`k` 不是原来那一条了。
            self.callers.retain(#[cold] |c| sys::raw(&c.line) != fd);
        }
        stay
    }

    /// 答第 `k` 条说的一句，写进 `out`。交回连接要不要留着：答完了的断开，要晚一点才答得出的留在 [`Core::callers`] 里。
    #[lean]
    fn reply(&mut self, k: usize, line: Result<String, i32>, out: &mut Vec<u8>, lp: &mut Loop) -> bool {
        let (i, pid, fd) = (self.callers[k].session as usize, self.callers[k].pid, sys::raw(&self.callers[k].line));
        match line.as_deref().map_err(#[cold] |code| *code).and_then(rpc::read) {
            // 听完了再办，见 [`Core::give`]。只有用这个库的程序会问，编号总是 1。请它让开的，没有事了的也这样当场放开：程序可能还要留着做别的会话。
            Ok(call) if matches!(&*call.method, "_yujian/leave" | "_yujian/handover") && self.spare(i) || &*call.method == "_yujian/handover" && !self.stays(i) => {
                self.callers[k].want = true;
                true
            }
            Ok(call) if &*call.method == "_yujian/wait" => {
                let most = opt::CONNECTIONS.get() as usize;
                let room = self.staying() < most;
                if room {
                    let mut name = String::new();
                    call.params.child("letter").map(#[cold] |v| v.unescape_into(&mut name));
                    self.callers[k].mail = Some(Mail { name, row: None });
                }
                rpc::reply(call.id, out);
                out.extend_from_slice(if room { "{}}\n".into() } else { fill("{\"full\":%}}\n", &[N(most as u64)]) }.as_bytes());
                room
            }
            // 交给了帮手的由它来答，这里的一份马上关掉。
            Ok(call) if &*call.method == "_yujian/aide" && self.inside(i, pid) => {
                let sent = self.assist(k);
                lp.lend(self.aide.as_ref().map(sys::raw), matches!(sent, Sent::All | Sent::Part).then_some(fd));
                match sent {
                    Sent::All => {}
                    Sent::Part | Sent::Full => rpc::fault(call.id, rpc::BUSY, "Helper program is busy", "", out),
                    Sent::Gone => rpc::fault(call.id, rpc::INTERNAL, "Helper program could not be started", "", out),
                }
                false
            }
            // 它的命令要给关着的会话发信。打开好了才答，读日志可能要等。
            Ok(call) if &*call.method == "_yujian/wake" && self.inside(i, pid) => {
                let mut to = String::new();
                call.params.child("to").map(#[cold] |v| v.unescape_into(&mut to));
                let said = match self.asked_in(&to, lp) {
                    Ok(Some(sid)) if self.welcomed(sid) => self.greeting(sid, ""),
                    Ok(Some(sid)) => {
                        self.callers[k].opens = Some(sid);
                        return true;
                    }
                    Ok(None) => "{}".into(),
                    Err(why) => fill("{\"why\":\"@\"}", &[S(why)]),
                };
                rpc::reply(call.id, out);
                out.extend_from_slice(said.as_bytes());
                out.extend_from_slice(b"}\n");
                false
            }
            Ok(call) => self.answer(i, self.inside(i, pid).then_some(pid), &call, out, lp),
            Err(code) => {
                rpc::fault("null", code, "invalid request", "", out);
                false
            }
        }
    }

    /// 答一句：一种方法一支。`own` 是问的那条命令的进程号，这个会话自己起的才有（见 [`Core::inside`]）；外面的不告诉它什么，命令自己照外面的办（见 [`crate::core::peers`]）。
    #[lean]
    pub(super) fn answer(&mut self, i: usize, own: Option<i32>, call: &rpc::Call, out: &mut Vec<u8>, lp: &mut Loop) -> bool {
        let (inside, pid) = (own.is_some(), own.unwrap_or(0));
        let leaves = matches!(&*call.method, "_yujian/leave" | "_yujian/handover") && self.leaves(i);
        let off = self.sessions[i].barred();
        let text = #[cold] |key| {
            let mut out = String::new();
            call.params.child(key).map(#[cold] |v| v.unescape_into(&mut out));
            out
        };
        // 说的是第几个子代理、后台命令；不是的是 0，编号从 1 起。
        let job = #[cold] |key| number(&text(key)).unwrap_or(0);
        let said = match &*call.method {
            _ if leaves => "true".into(),
            // 别的窗口要打开它：只能留在这里。
            "_yujian/handover" => "false".into(),
            "_yujian/tools" if inside => {
                let (chars, unread) = (opt::MESSAGE_CHARS.get() as u64, opt::MESSAGE_UNREAD.get() as u64);
                let s = &self.sessions[i];
                let cwd = s.cwd.to_string_lossy();
                fill("{\"off\":%,\"chars\":%,\"unread\":%,\"cwd\":\"@\",\"preset\":%}", &[N(off as u64), N(chars), N(unread), S(&cwd), S(worn(&s.rest, s.cut))])
            }
            "_yujian/tools" => "{}".into(),
            // 派一个子代理，任务已经在它的收件目录里：答它是第几个。
            "_yujian/agent" if inside => match self.fork(i, pid, call.params.child("fork").is_some()) {
                Err(why) => why.into(),
                // 只问带不带得了：还没有建它的目录。带到的那里以前压缩过的说一声。
                Ok(Some(f)) if call.params.child("id").is_none() => if self.folded(i, &f) { "{\"ok\":1,\"folded\":1}" } else { "{\"ok\":1}" }.into(),
                Ok(fork) => match self.spawn(i, &text("id"), &text("title"), &text("model"), &text("effort"), fork) {
                    Some(n) => fill("{\"job\":%}", &[N(n as u64)]),
                    None => self.refusal(i, &text("model"), &text("effort")),
                },
            },
            "_yujian/tiers" if inside => self.offers(i),
            // 给派它的会话的信没有发成。
            "_yujian/unsent" if inside => {
                self.unsent(i);
                "{}".into()
            }
            // 给子代理的信放好了：没有开着的打开，它自己收信。打不开的再问一遍为什么：刚才还打得开。
            "_yujian/sent" if inside => {
                if self.rouse(i, job("to"), lp) { "{\"ok\":true}".into() } else { fill("{\"ok\":false%}", &[S(&self.kin(i, &text("to")))]) }
            }
            "_yujian/stop" if inside => if self.call_off(i, job("id"), lp) { "{\"ok\":true}" } else { "{}" }.into(),
            // 照日志看不出现在怎样的几个；日志还有几行排着等写盘的说一声，那一头等一等再看（见 [`crate::core::peers::Me::own`]）。
            "_yujian/jobs" if inside => {
                let busy = self.sessions[i].log.out().busy(false);
                let mut more = join(&[if busy { ",\"busy\":1" } else { "" }, &rows(&self.sessions[i].log)]);
                fill("{\"now\":\"%\"%}", &[S(&self.now(i, &mut more)), S(&more)])
            }
            // 查用量：累计由那一头照日志加。日志还有几行排着的，同上。
            "_yujian/usage" if inside => {
                let (s, sid) = (&self.sessions[i], SessionId(i as u32));
                let (size, line) = (self.window(sid), self.fold_line(sid));
                let busy = join(&[if s.log.out().busy(false) { ",\"busy\":1" } else { "" }, &rows(&s.log)]);
                fill("{\"used\":%,\"window\":%,\"line\":%%}", &[N(self.used(i)), N(size), N(if line < u64::MAX { line } else { 0 }), S(&busy)])
            }
            // 下一封是第几手；到了上限是 0，那一头就知道不能发。`to` 是派它的会话、它派的子代理的，另说是哪个会话。
            "_yujian/send" if inside => {
                let who = self.kin(i, &text("to"));
                let s = &mut self.sessions[i];
                let hops = s.hops as u64 + 1;
                let over = s.hops & !SAID >= opt::MESSAGE_HOPS.get();
                if over && s.pause() {
                    self.adopt(i, Core::PAUSED);
                }
                fill("{\"hops\":%%}", &[N(if over { 0 } else { hops }), S(&who)])
            }
            _ => {
                rpc::fault(call.id, rpc::NO_METHOD, "method not found", "", out);
                return false;
            }
        };
        rpc::reply(call.id, out);
        out.extend_from_slice(said.as_bytes());
        out.extend_from_slice(b"}\n");
        false
    }

    /// 这里的会话要给关着的会话 `id` 发信：头不收的、配置里关掉的是 `None`。
    #[lean]
    fn asked_in(&mut self, id: &str, lp: &mut Loop) -> Result<Option<SessionId>, &'static str> {
        if !self.hosts || opt::MESSAGE_WAKE.get() == 0 {
            return Ok(None);
        }
        // 开着它的程序正要退出：不在这里等，别的会话全停着；那一头过一会儿再问。
        if door::leaving(&self.session_dir(id)) {
            return Err(ELSEWHERE);
        }
        self.welcome(id, lp).map(Some)
    }

    /// 有人给关着的会话 `id` 发信，在这里打开它：和人打开它、又去看别的会话一样，上一次有计划地停下的一轮接着做（见 [`Core::carry_on`]）。已经开着的交回
    /// 原来的。别的窗口随时可以把它接走。日志大的还要读一会儿（[`Core::welcomed`]），读完了由 [`Core::called`] 交出。
    #[lean]
    pub fn welcome(&mut self, id: &str, lp: &mut Loop) -> Result<SessionId, &'static str> {
        if let Some(i) = self.sessions.iter().position(#[cold] |s| s.id == id) {
            return Ok(SessionId(i as u32));
        }
        let sid = self.revive(id, lp)?;
        let s = &mut self.sessions[sid.0 as usize];
        (s.opened, s.called) = (true, true);
        self.shelve(sid.0 as usize, lp);
        self.publish(sid.0 as usize, false);
        if !self.loading(sid) {
            self.greet(sid.0 as usize, "", lp);
        }
        Ok(sid)
    }

    /// 刚照 [`Core::welcome`] 打开好的一个，一个只交一次。
    #[inline]
    pub fn called(&mut self) -> Option<SessionId> {
        self.called.pop()
    }

    /// 会话 `i` 的日志读完了；`why` 是读不成，因为什么。
    #[lean]
    pub(super) fn greet(&mut self, i: usize, why: &str, lp: &mut Loop) {
        let sid = SessionId(i as u32);
        if self.sessions[i].called && why.is_empty() {
            self.carry_on(sid, lp);
            if !self.called.contains(&sid) {
                self.called.push(sid);
            }
        }
        self.sessions[i].called &= why.is_empty();
        self.greeted(i, why, lp);
    }

    /// 同 [`Core::on_event`]，没有人看更新的头用。
    #[cold]
    pub fn on_unseen(&mut self, e: Event, lp: &mut Loop) {
        self.on_event(e, lp, &mut hush);
    }

    /// 照 [`Core::welcome`] 打开的 `sid` 收得了信了、打不开，都答给 `fd` 那一头，`fd` 留着；已经打开好了的当场就答。
    #[cold]
    pub fn answer_to(&mut self, sid: SessionId, fd: sys::Fd, lp: &mut Loop) {
        let Some(line) = sys::again(fd) else { return };
        self.callers.push(Caller { line, pid: 0, session: u32::MAX, got: rpc::Lines::new(0), want: false, mail: None, opens: Some(sid) });
        self.greeted(sid.0 as usize, "", lp);
    }

    /// 打开的会话 `s` 收得了信了：日志读完了，门也开了。
    #[cold]
    pub fn welcomed(&self, s: SessionId) -> bool {
        !self.loading(s) && self.sessions[s.0 as usize].door.as_ref().is_none_or(#[cold] |d| !d.behind())
    }

    /// 等着会话 `i` 打开的，打不开、收得了信了就告诉它们。
    #[lean]
    fn greeted(&mut self, i: usize, why: &str, lp: &mut Loop) {
        let sid = SessionId(i as u32);
        if why.is_empty() && !self.welcomed(sid) {
            return;
        }
        while let Some(k) = self.callers.iter().position(#[cold] |c| c.opens == Some(sid)) {
            let line = self.callers.swap_remove(k).line;
            lp.del(sys::raw(&line));
            let said = self.greeting(sid, why);
            sys::send(sys::raw(&line), fill("{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":%}\n", &[S(&said)]).as_bytes());
        }
    }

    /// 为了一封信打开的会话 `i` 读不成，因为 `why`：放开它，再答给等着的几个。先答的话，那一头听见了马上就投信、敲门，门还开着，它会以为送到了。
    #[cold]
    pub(super) fn turn_away(&mut self, i: usize, why: &str, lp: &mut Loop) {
        let sid = SessionId(i as u32);
        self.sessions[i].called = false;
        // 放开的时候，等着它的都要断开（[`Core::shut`]）：这几个先记在一个没有的编号上，还要答它们。
        self.callers.iter_mut().filter(#[cold] |c| c.opens == Some(sid)).for_each(#[cold] |c| c.opens = Some(SessionId(u32::MAX)));
        let id = self.sessions[i].id.clone();
        self.drop_unread(&id, lp);
        self.greeted(u32::MAX as usize, why, lp);
    }

    /// 会话 `sid` 打开得怎样，答给要给它发信的那一头：`why` 是打不开，`lack` 是打开了、但是发不了请求（空的是都好）。
    #[lean]
    pub(super) fn greeting(&self, sid: SessionId, why: &str) -> String {
        let lack = if why.is_empty() { self.unready(Some(sid)) } else { why.into() };
        // 那一头一次读完，长不过它的缓冲。
        let lack = &lack[..lack.floor_char_boundary(400)];
        fill(if why.is_empty() { "{\"lack\":\"@\"}" } else { "{\"why\":\"@\"}" }, &[S(lack)])
    }

    /// 照 [`Core::welcome`] 打开、没有人接过去的几个，还有没有要在这里做完的，等着回答的、还没有看的信也算；挂着的定时、循环 `timed` 时才算。
    #[lean]
    pub fn astir(&mut self, timed: bool, lp: &mut Loop) -> bool {
        (0..self.sessions.len()).any(#[cold] |i| self.sessions[i].called && (self.engaged(i, timed) || self.linger(SessionId(i as u32), lp)))
    }

    /// 会话 `i` 还有要在这里做完的，见 [`Core::astir`]；还在写的早几轮的摘要不算。
    #[lean]
    pub(super) fn engaged(&self, i: usize, timed: bool) -> bool {
        let s = &self.sessions[i];
        matches!(s.st, St::Load(_))
            || !s.idle()
            || s.roused()
            || timed && s.wake.is_some()
            || s.door.as_ref().is_some_and(#[cold] |d| d.behind())
            || self.works(SessionId(i as u32))
            || self.callers.iter().any(#[cold] |c| c.session == i as u32 && c.mail.is_some())
    }

    /// 它们都做完了，程序要退出：先不再听，再看一遍有没有信。有的接着听，交回假。信总是先放好再敲门的，所以没有一封会落在中间。
    #[lean]
    pub fn retire(&mut self, lp: &mut Loop) -> bool {
        let all: Vec<usize> = (0..self.sessions.len()).filter(#[cold] |&i| self.sessions[i].called).collect();
        if all.is_empty() {
            return true;
        }
        for &i in &all {
            let s = &mut self.sessions[i];
            if s.ear > 0 {
                lp.del(s.ear);
            }
            s.deafen();
            s.look(false, None);
        }
        disk::wait();
        all.iter().for_each(#[cold] |&i| self.visit(i, lp));
        let more = all.iter().any(#[cold] |&i| self.sessions[i].roused());
        if more {
            all.iter().for_each(#[cold] |&i| _ = self.sessions[i].look(true, None));
        }
        !more
    }

    /// 程序要退出，不等它们做完：照窗口退出时那样有计划地停下，下次打开接着做（见 [`Core::halt`]）。
    #[lean]
    pub fn set_down(&mut self, lp: &mut Loop) {
        for i in 0..self.sessions.len() as u32 {
            if (0..self.sessions.len() as u32).any(#[cold] |j| self.sessions[j as usize].called && self.over(j, i)) {
                self.halt_one(i as usize, lp, &mut hush);
            }
        }
    }

    /// 进程 `pid` 是会话 `i` 正在跑的命令，或者它起的。用 `setsid` 甩开了的不算，已经没了的也不算。
    #[cold]
    fn inside(&self, i: usize, pid: i32) -> bool {
        let sid = sys::sid(pid) as u32;
        let run = match &self.sessions[i].st {
            St::Tool(run) => run.sh.as_ref().is_some_and(#[cold] |sh| sh.pid() == sid),
            _ => false,
        };
        run || self.jobs.iter().any(#[cold] |j| j.session as usize == i && j.pid() == sid)
    }

    /// 会话 `i` 的门关上，连着的都断开；等着它打开的也断开，那一头照现在的样子送信。
    #[lean]
    pub(super) fn shut(&mut self, i: usize, lp: &mut Loop) {
        let s = &mut self.sessions[i];
        lp.timer_del(K_DOOR | i as u32);
        if s.ear > 0 {
            lp.del(s.ear);
        }
        self.callers.retain(#[cold] |c| {
            let keep = c.session as usize != i && c.opens != Some(SessionId(i as u32));
            if !keep {
                lp.del(sys::raw(&c.line));
            }
            keep
        });
    }

    /// 别处交进来的第 `k` 句 `n` 不在手里。子代理的报告见 [`Core::recite`]；是一封信的：写进日志，读到哪写到哪，不整份放在内存里。真的写进文件以后才删它（见 [`Door::look`]）。
    #[lean]
    pub(super) fn receive(&mut self, i: usize, k: usize, n: Note, sink: Sink) {
        // 排着要写的太多了：剩下的信留到下一次请求，不都攒在内存里。
        if k > 0 && disk::full() {
            return self.sessions[i].notes.push(n);
        }
        if let Words::Report(r) = &n.words {
            return self.recite(i, r, &n.tail, sink);
        }
        let Note { words: Words::Letter(mut l), tail, .. } = n else { return };
        let mut buf = [0; 4096];
        let mut read = #[cold] |all: usize, buf: &mut [u8]| {
            let n = l.part(all, buf);
            // 切在一个字中间的，下一次再读。
            let n = n - fmt::torn(&buf[..n]);
            if n > 0 {
                sink(SessionId(i as u32), &Update::UserMessageChunk { text: core::str::from_utf8(&buf[..n]).unwrap_or_default() });
            }
            n
        };
        let wrote = self.push_with(i, "", Some(&mut More { buf: &mut buf, have: 0, read: &mut read }), &tail);
        let s = &mut self.sessions[i];
        if wrote {
            s.hops = l.hops;
        }
        // 没有写成的也算读到了，在哪一行都对不上：回合一停就断开，那一头看到信还在。
        let at = if wrote { (s.log.len() - 1, s.log.rev()) } else { (usize::MAX, 0) };
        for m in self.callers.iter_mut().filter_map(#[cold] |c| c.mail.as_mut().filter(#[cold] |m| c.session as usize == i && m.name == l.name)) {
            m.row = Some(at);
        }
        l.tail = tail;
        s.look(false, Some((*l, wrote)));
    }
}

/// 写盘线程写完排着的，放开日志 `out`，再从连接 `line` 上说 `said`，断开；日志没有写成的不说，除非 `anyway`。
#[lean]
pub(super) fn landed(out: Option<Arc<disk::Out>>, anyway: bool, line: sys::Pipe, said: String) {
    disk::task(Box::new(#[cold] move || {
        let good = anyway || out.as_ref().is_none_or(#[cold] |o| !o.lost());
        drop(out);
        if good {
            sys::send(sys::raw(&line), said.as_bytes());
        }
    }));
}

/// 分叉以前有几行，见 [`Log::own`]：那一头只看它自己的日志，行号要从那里数起。不是分出来的不说。
#[cold]
fn rows(log: &Log) -> String {
    if log.own() > 0 { fill(",\"rows\":%", &[N(log.own() as u64)]) } else { String::new() }
}

/// 撤掉了、又没有再给过一遍就退出了的信：重开的时候再给一遍，跟着下一次请求走。
#[cold]
#[inline(never)]
pub(super) fn recall(s: &mut Session, io: &mut [u8]) {
    for i in s.log.own()..s.log.len() {
        let e = &s.log.entries()[i];
        // 撤掉的行在索引里都成了不算数的，那一位别的行也用：看行首。
        if e.kind != log::OTHER || e.flags & log::PEER == 0 || s.log.near(i, false).after("{\"k\":\"user\"").is_none() {
            continue;
        }
        let Some((text, tail)) = words(&s.log, i, io) else { continue };
        let again = (i + 1..s.log.len()).any(#[cold] |k| s.log.entries()[k].flags & log::PEER != 0 && words(&s.log, k, io).is_some_and(#[cold] |w| w.0 == text && w.1 == tail));
        if !again {
            s.notes.push(Note { words: Words::Here(text), tail, quiet: true, kept: true });
        }
    }
}
