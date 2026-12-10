//! 子代理这一刻在做什么（XM-1，2026-12-08 帮手一百六十六）：在等模型回答（等了多久）、在跑哪几件工具、父会话给它的留言还有几条
//! 没被哪一次请求带上。跑它的那一头（全屏界面的会话线程、`ask` 和 ACP 的 [`crate::agents::runner`]）照回合交出的事记，父会话的
//! `jobs`、`send_message` 照它写。只在内存里：子代理歇下、叫起来都是同一份（它跟着 [`super::AgentLink`]），程序退出就没了。
//!
//! 原来模型只看得到日志里的那一截：一次请求等了两分多钟才出第一个字，它看到的是「还在跑」、留言也没回音，以为子代理卡死了。

use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::turn::Event;

/// 一个子代理这一刻的样子（[`Pulse::now`]）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Now {
    /// 在等模型回答：从发出这一次请求到现在多久（出错再来的照头一次发出算）。
    pub asking: Option<Duration>,
    /// 在跑的工具（照开始的先后）。
    pub tools: Vec<String>,
    /// 父会话给它的留言（连派它时的交代）还有几条没被哪一次请求带上。
    pub unread: usize,
    /// 一轮在跑（发过这一轮的头一次请求，还没结束）。
    pub working: bool,
}

#[derive(Default)]
struct State {
    asked: Option<Instant>,
    /// 在跑的调用：编号、工具名。
    tools: Vec<(String, String)>,
    /// 留言落在日志的第几行（从 1 数），还没被带上。
    told: Vec<u64>,
    working: bool,
}

/// 记子代理这一刻在做什么（模块文档）。
#[derive(Default)]
pub struct Pulse(Mutex<State>);

impl Pulse {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// 父会话的一句话（交代、留言）落在日志第 `seq` 行。
    pub fn told(&self, seq: u64) {
        self.state().told.push(seq);
    }

    /// 回合交出的一件事。发请求的交回这一次带上了几条留言（会话那一头照它记欠一份回报）。
    pub fn event(&self, e: &Event<'_>) -> usize {
        let mut s = self.state();
        match e {
            Event::Request { seen, .. } => {
                s.working = true;
                // 出错再来的每一次都交一回：照头一次发出的算，说完了（`Replied`）才清。
                s.asked.get_or_insert_with(Instant::now);
                s.tools.clear();
                let before = s.told.len();
                s.told.retain(|&t| t > *seen);
                return before - s.told.len();
            }
            Event::Replied { .. } => s.asked = None,
            Event::Step { id, name, .. } => s.tools.push(((*id).to_owned(), (*name).to_owned())),
            Event::StepDone { id, .. } => s.tools.retain(|(c, _)| c != id),
            _ => {}
        }
        0
    }

    /// 这一轮结束了（打断、出错的也是）。
    pub fn ended(&self) {
        let mut s = self.state();
        s.working = false;
        s.asked = None;
        s.tools.clear();
    }

    pub fn now(&self) -> Now {
        let s = self.state();
        Now {
            asking: s.asked.map(|at| at.elapsed()),
            tools: s.tools.iter().map(|(_, name)| name.clone()).collect(),
            unread: s.told.len(),
            working: s.working,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 交代、两条留言；头一次请求只带上交代，等模型、跑工具、说完；下一次请求把两条留言一起带上。
    #[test]
    fn a_pulse_follows_requests_steps_and_messages() {
        let p = Pulse::default();
        p.told(1);
        assert_eq!(p.now().unread, 1);
        assert_eq!(
            p.event(&Event::Request {
                seen: 1,
                changed: false
            }),
            1
        );
        p.told(3);
        p.told(4);
        let now = p.now();
        assert!(now.asking.is_some() && now.working);
        assert_eq!(now.unread, 2);
        p.event(&Event::Step {
            id: "c1",
            name: "read",
            args: "{}",
        });
        p.event(&Event::Step {
            id: "c2",
            name: "shell",
            args: "{}",
        });
        p.event(&Event::StepDone {
            id: "c1",
            ok: true,
            output: String::new(),
            said: None,
        });
        assert_eq!(p.now().tools, ["shell"]);
        assert_eq!(
            p.event(&Event::Request {
                seen: 6,
                changed: false
            }),
            2
        );
        let now = p.now();
        assert_eq!((now.unread, now.tools.len()), (0, 0));
        p.ended();
        assert_eq!(p.now(), Now::default());
    }
}
