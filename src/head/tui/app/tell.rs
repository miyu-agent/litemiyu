//! 告诉终端 AI 在做什么：OSC 7501，公开的终端协议（<https://www.superlogical.com/rex/docs/build/program-status>，0.4，2026-10-10）。属于 head 层。
//!
//! 问过、答了认得的才报（见 `term.rs` 的 `ASK`）；不认识哪一种终端。变了才写，和画面的那一帧一起写出去。不带会话的标题、报错：里面可能有私人的内容，
//! 终端会拿去发通知。
//!
//! 怎样接着现在的会话也告诉它，它重新打开以后照着运行：OSC 7577（<https://www.superlogical.com/rex/docs/build/program-resume>，0.6，2026-12-01）。
//! 给了令牌（[`env::token`]）的终端认得，不用问。令牌不写出去，只用来算每一句末尾的校验。

use super::herdr::typed;
use super::{App, Core, SessionId, StopReason, fmt, term};
use crate::base::ev;
use crate::head::env;

/// 报的是哪一种：[`WORDS`] 里的第几个，[`term::KNOWS`] 里的第几位。
pub(super) const IDLE: u8 = 0;
const WORKING: u8 = 1;
const DONE: u8 = 2;
const ERROR: u8 = 3;
/// 终端上没有我们报的。
const NONE: u8 = 4;

pub(super) struct Tell {
    /// 眼前的是哪个会话：换了就是重新开始，没有做完的。
    on: SessionId,
    /// 最后一个结束的回合怎样了。
    last: u8,
    /// 终端上现在写着哪一种。
    told: u8,
    /// 恢复命令里的程序，头一次报时记下：升级以后再找，找到的是新的一份，认不出是自己。
    prog: Option<Option<String>>,
    /// 终端上写着接着哪个会话，没有是空的。
    way: String,
    /// 终端给别的程序用过，照规范再报一遍。
    again: bool,
}

/// 看着 `sid` 时退出，以后接着的是哪个会话；没有能接着的是空的。头一句在等读记忆的是 `None`，读好了有了会话再报：现在报一次没有会话的，恢复命令就要等
/// 它的命令跑完。
#[cold]
#[inline(never)]
pub(super) fn resumable(core: &Core, sid: SessionId) -> Option<String> {
    let on = core.boss(sid);
    let kept = core.resumable(on);
    (kept.is_some() || !core.opening(on)).then(#[cold] || kept.map_or_else(String::new, #[cold] |k| k.0))
}

/// 恢复命令里的程序：人打的名字；不能用的写绝对路径，照人写的那一条，没有写路径的才是程序现在的位置。写不进协议的是 `None`。
#[cold]
#[inline(never)]
fn program() -> Option<String> {
    typed().or_else(#[cold] || {
        let first = std::path::PathBuf::from(std::env::args_os().next()?);
        let at = if first.as_os_str().as_encoded_bytes().contains(&b'/') { std::env::current_dir().ok()?.join(first) } else { std::env::current_exe().ok()? };
        at.is_file().then_some(at)?.into_os_string().into_string().ok().filter(#[cold] |p| !p.chars().any(char::is_control))
    })
}

/// 进程 `pid` 在 `time`（秒）说：重新打开时运行 `argv`；空的是不用再打开了。太长的当成空的：终端可能收不全，那样旧的一条会留着。
/// 没有带加密的程序算不出校验，是 `None`。
#[cold]
#[inline(never)]
fn way(pid: u32, time: u64, argv: &[&str], token: &str) -> Option<Vec<u8>> {
    let mut body = Vec::from(b"pid=");
    let mut n = String::new();
    fmt::num(pid as u64, &mut n);
    n.push_str(":time=");
    fmt::num(time, &mut n);
    body.extend_from_slice(n.as_bytes());
    body.extend_from_slice(if argv.is_empty() { b":clear=1" } else { b":argv=" });
    for (i, arg) in argv.iter().enumerate() {
        if i > 0 {
            body.push(b',');
        }
        fmt::base64(arg.as_bytes(), &mut body);
    }
    // 连开头、收尾、校验一共不过 2048 个字节。
    if body.len() > 2048 - 7 - 5 - 64 - 2 {
        return way(pid, time, &[], token);
    }
    // 先接上令牌算，再换成算出来的。
    let end = body.len();
    body.push(b':');
    body.extend_from_slice(token.as_bytes());
    let mac = crate::net::digest(&body)?;
    body.truncate(end);
    let mut out = Vec::from(b"\x1b]7577;");
    out.extend_from_slice(&body);
    out.extend_from_slice(b":mac=");
    for b in mac {
        out.extend([b >> 4, b & 15].map(#[cold] |x| x + if x < 10 { b'0' } else { b'a' - 10 }));
    }
    out.extend_from_slice(b"\x1b\\");
    Some(out)
}

impl Tell {
    pub(super) fn new(on: SessionId) -> Tell {
        Tell { on, last: IDLE, told: NONE, prog: None, way: String::new(), again: false }
    }

    /// 一个回合结束了。
    pub(super) fn ended(&mut self, stop: StopReason, failed: bool) {
        self.last = if failed { ERROR } else if stop == StopReason::Cancelled { IDLE } else { DONE };
    }

    /// 终端给别的程序用过，写着的不作数了。
    pub(super) fn forget(&mut self) {
        (self.told, self.again) = (NONE, true);
    }

    /// 接着会话 `sid`（空的是没有能接着的）的那一句；终端上已经这样写着的是 `None`。
    #[cold]
    fn resume(&mut self, sid: String) -> Option<Vec<u8>> {
        let again = core::mem::take(&mut self.again) && !sid.is_empty();
        if sid == self.way && !again {
            return None;
        }
        let prog = self.prog.get_or_insert_with(program).as_deref()?;
        let argv = [prog, "-s", &sid];
        let out = way(std::process::id(), fmt::now_ms() / 1000, if sid.is_empty() { &[] } else { &argv }, env::token());
        self.way = sid;
        out
    }
}

/// 终端认得的里面该报哪一种：不认得「做完了」「出错了」的报空闲，别的不认得就什么都不报。
#[cold]
fn known(state: u8, knows: u32) -> u8 {
    let has = #[cold] |s: u8| knows >> s & 1 > 0;
    if has(state) { state } else if state > WORKING && has(IDLE) { IDLE } else { NONE }
}

/// 写给终端的一句。
#[cold]
fn words(state: u8) -> String {
    const AT: [u8; 6] = [0, 4, 11, 15, 20, 25];
    let word = &"idleworkingdoneerrorclear"[AT[state as usize] as usize..AT[state as usize + 1] as usize];
    let mut out = String::new();
    fmt::put(&mut out, &["\x1b]7501;state=", word, concat!(":app=", own!(), "\x1b\\")]);
    out
}

impl App {
    /// 办完一批事件看一次（终端认得其中一样才走到）：和终端上写着的不一样，就放进下一帧。终端借出去了的不写，还回来再补：别的程序可能写到一半，插进去会弄坏它的画面。
    #[cold]
    #[inline(never)]
    pub(super) fn tell_state(&mut self) {
        if self.child.is_some() || self.quit {
            return;
        }
        if core::mem::replace(&mut self.tell.on, self.view.sid) != self.view.sid {
            self.tell.last = IDLE;
        }
        if term::knows() > 0 {
            let now = known(if self.core.active() { WORKING } else { self.tell.last }, term::knows());
            if core::mem::replace(&mut self.tell.told, now) != now {
                self.scr.put(words(now).as_bytes());
                self.dirty = true;
            }
        }
        if !env::token().is_empty()
            && let Some(out) = resumable(&self.core, self.view.sid).and_then(#[cold] |sid| self.tell.resume(sid))
        {
            self.scr.put(&out);
            self.dirty = true;
        }
    }

    /// 终端要还回去了（退出、挂起）：报过的状态撤掉。怎样接着会话只有人退出时才撤：收到信号的是终端关了、要关机，正是以后要用它的时候。
    #[cold]
    #[inline(never)]
    pub(super) fn untell(&mut self) {
        if core::mem::replace(&mut self.tell.told, NONE) != NONE {
            term::write_all(term::CLEAR);
        }
        if self.quit && ev::stopping() == 0 && !self.tell.way.is_empty() {
            self.tell.resume(String::new()).iter().for_each(#[cold] |out| term::write_all(out));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_the_terminal_knows_is_told() {
        for (state, all, old, bare) in [(IDLE, "idle", "idle", "clear"), (WORKING, "working", "working", "working"), (DONE, "done", "idle", "clear"), (ERROR, "error", "idle", "clear")] {
            for (knows, want) in [(0b1111, all), (0b0011, old), (0b0010, bare), (0, "clear")] {
                assert_eq!(words(known(state, knows)), format!("\x1b]7501;state={want}:app=mi\x1b\\"), "{state} {knows:b}");
            }
        }
        assert!(words(NONE).as_bytes().starts_with(&term::CLEAR[..term::CLEAR.len() - 2]));
    }

    /// 规范里的例子（「Valid reports」），一个字节都不差。
    #[test]
    fn the_way_back_is_written_like_the_published_examples() {
        let long = "长".repeat(600);
        let argv: [&[&str]; 4] = [&["nvim", "-S", "/home/user/.local/state/nvim/sessions/8f2c1d.vim"], &[], &["resume-wrap", "ssh", "devbox"], &["mi", "-s", &long]];
        let clear = "clear=1:mac=c30603369f98fef581a4098be889175b0c74f0641e49f8b25f4326cb38f97c93";
        let want = [
            (74877, "argv=bnZpbQ==,LVM=,L2hvbWUvdXNlci8ubG9jYWwvc3RhdGUvbnZpbS9zZXNzaW9ucy84ZjJjMWQudmlt:mac=9dbb99bfb856749a87563839d7ce9062818d78cf25909db93f309e0cd3b1909b"),
            (74877, clear),
            (90412, "argv=cmVzdW1lLXdyYXA=,c3No,ZGV2Ym94:mac=e76149d0ba54a83570ffab0583867dacdfa23928ba9d18604f0badea88b62b65"),
            // 太长的撤掉原来的。
            (74877, clear),
        ];
        for (argv, (pid, body)) in argv.iter().zip(want) {
            let got = way(pid, 1795543200, argv, "dummy-token-replace-me");
            assert_eq!(String::from_utf8(got.unwrap()).unwrap(), format!("\x1b]7577;pid={pid}:time=1795543200:{body}\x1b\\"));
        }
        // 不长不短正好放得下的照报。
        let len = |n: usize| way(1, 1795543200, &["mi", &"a".repeat(n)], "dummy-token-replace-me").unwrap();
        let most = (1000..1600).rev().find(|&n| !len(n).windows(7).any(|w| w == b"clear=1")).unwrap();
        assert!((2045..=2048).contains(&len(most).len()), "{}", len(most).len());
    }

    /// 变了才报；终端给别的程序用过的再报一遍，没有能接着的不为这个报。
    #[test]
    fn the_way_back_is_told_when_it_changes() {
        let mut t = Tell::new(SessionId(0));
        let mut told = |sid: &str, again: bool| {
            if again {
                t.forget();
            }
            t.resume(sid.into()).map(|b| b.windows(7).any(|w| w == b"clear=1"))
        };
        for (sid, again, want) in [("", false, None), ("", true, None), ("甲", false, Some(false)), ("甲", false, None), ("甲", true, Some(false)), ("乙", false, Some(false)), ("", true, Some(true)), ("", false, None)] {
            assert_eq!(told(sid, again), want, "{sid} {again}");
        }
    }

    #[test]
    fn how_the_last_turn_ended_is_what_is_told() {
        let mut t = Tell::new(SessionId(0));
        for (stop, failed, want) in [(StopReason::EndTurn, false, DONE), (StopReason::EndTurn, true, ERROR), (StopReason::Cancelled, false, IDLE), (StopReason::MaxRequests, false, DONE)] {
            t.ended(stop, failed);
            assert_eq!(t.last, want);
        }
    }
}
