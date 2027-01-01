//! 会话外面的程序给关着的会话发信（`mi tool send_message`）：另起一份本程序，在后台打开它、做完它的事再退出。属于 head 层。
//!
//! 会话自己起的命令不走这里：发信的会话在哪个进程里，就在哪个进程的后台打开（见 `core/session/mail.rs` 的 `welcome`）。两边只有一条连接：
//! 后台的先说打开得怎样，命令把信放好以后断开。没有听到断开以前后台的不退出，不然它看不到信，已经走了。

use super::{env, line};
use crate::base::ev::{self, Event, Loop};
use crate::base::split::{self, lean};
use crate::base::{door, fmt, sys};
use crate::core::Core;

/// 发信的那一头，见 [`super::tool`] 的 `open`。
const FRONT: u32 = 0x1000_0001;

/// 后台的那一份。
#[lean]
pub fn run(id: &str) -> ! {
    let mut core = Core::open(&mut env::host, &mut line::item);
    // 它的 AI 再给别的关着的会话发信，也在这里打开。
    (core.keeps, core.hosts) = (true, true);
    let mut lp = Loop::new();
    #[cfg(any(target_os = "macos", target_os = "android"))]
    super::heap::mind(&mut lp);
    let quits = [sys::SIGINT, sys::SIGTERM, sys::SIGHUP];
    if !lp.signals(&[sys::SIGCHLD]) || !lp.signals(&quits) {
        line::leave(1, &[]);
    }
    let sid = match core.welcome(id, &mut lp) {
        Ok(sid) => sid,
        Err(why) => {
            sys::send(sys::STDIN, fmt::fill("{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"why\":\"@\"}}\n", &[fmt::Arg::S(why)]).as_bytes());
            line::leave(1, &[]);
        }
    };
    // 打开好了、打不开，都由核心来答。
    core.answer_to(sid, sys::STDIN, &mut lp);
    lp.set(sys::STDIN, FRONT, ev::READ);
    let (mut events, mut front, mut told, mut stop) = (Vec::<Event>::new(), true, false, false);
    while !stop {
        if !told && core.welcomed(sid) {
            told = true;
            split::settled();
        }
        if told && !front && !core.astir(true, &mut lp) && core.retire(&mut lp) {
            break;
        }
        events.clear();
        lp.wait(&mut events);
        for &e in &events {
            if e.token == FRONT {
                front = false;
                lp.del(sys::STDIN);
                door::step_aside();
            } else if quits.iter().any(#[cold] |&s| e.token == ev::SIGNAL | s as u32) {
                stop = true;
            } else {
                core.on_unseen(e, &mut lp);
                // 日志读不了的，不会再好。
                if !told && !core.seated(sid) {
                    line::leave(1, &[]);
                }
            }
        }
    }
    core.set_down(&mut lp);
    drop(core);
    line::leave(0, &[])
}

#[cfg(test)]
#[path = "wake_tests.rs"]
mod tests;
