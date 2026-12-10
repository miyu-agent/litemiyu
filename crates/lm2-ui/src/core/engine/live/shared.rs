//! 会话线程和引擎线程都要改的那一份（从 `live.rs` 挪出来：那一份超了 500 行）。

use lm2_core::turn::Cancel;

use super::super::meter::Tally;
use super::Now;

/// 两条线程都要改的，放在锁后面。
#[derive(Default)]
pub(in crate::core::engine) struct Shared {
    /// 在跑的这一轮的取消：打断、全停照它停（正在跑的命令整组杀掉）。
    pub cancel: Option<Cancel>,
    /// 交给会话线程、还没写完 `meta.json` 的改名（`/rename 名字`）有几件：有的会话换走时留在后台写完（`Live::kept`），
    /// 磁盘卡住时紧接着的 `/new` 不在引擎线程上等它写盘。
    pub titles: usize,
    /// 落了盘、还没被哪一次请求带上的话的序号，照先后。
    pub unheard: Vec<u64>,
    /// 一轮中途被这一次请求带上了、这一次还一个字没回的话的序号（WD-1）：这时还退得回（撤掉在路上的请求，不带它重发，
    /// `live/queue.rs`）。头一段内容到了、一轮结束了清掉。开这一轮的那几句不在里面。
    pub sent: Vec<u64>,
    /// 落了盘、会叫醒她、还没被哪一次请求带上的回报（后台任务表写下的，阶段 3 P2）：不能退回，`/stop` 清掉。
    pub wakers: Vec<u64>,
    /// 交给会话线程、还没落盘的 `!` 命令有几条：有的时候接着说的话也交给会话线程落，先后不乱。
    pub deferred: usize,
    /// 交给会话线程、还没办完的换模型、换思考程度（`/model`、`/effort`）有几件：这时闲着说的话也交给会话线程，排在它们后面落，
    /// 前面带的几块照换过的写（同发行版）。一轮在跑时插的话照旧当场落（插的话不带那几块）。
    pub switching: usize,
    /// 闲着说、落盘时查过开回合的那几块的最近一句的序号：会话线程开这一轮时不再查（`session.rs` 的 `opening`）。
    pub faced: u64,
    /// 第一句话（没起标题的会话照它写 `meta.json` 的标题）。
    pub first: Option<String>,
    /// 在停下（`/new`、退出）：不再开新的一轮。
    pub closing: bool,
    /// 人起的标题（`meta.json` 的 `title`）：切回来时照它交。
    pub title: String,
    /// 会话的账（`meter.rs`）。
    pub tally: Tally,
    /// 这时用的模型。
    pub now: Now,
    /// 会话线程在等人确认、答题的那一次调用（阶段 3，`asking.rs`）。
    pub waiting: Option<super::super::asking::Waiting>,
    /// 这个会话的循环和挂着的到点继续（阶段 3 P6，`looping.rs`）。
    pub looping: super::super::looping::LoopRun,
    /// 有一次撤回还能恢复（会话线程记的）：到点的循环这一次先搁着。
    pub undoable: bool,
    /// 别的窗口请这个会话放手、这边答应了（阶段 3 P5，`handover.rs`）：会话线程收尾退出、放开锁。
    pub released: bool,
    /// 这一轮用的模型（会话线程开轮时记下，派子代理照它）：还没开过轮的没有（照开会话时的）。
    pub model: Option<lm2_core::setup::Model>,
    /// 会话照的是第几份配置（`live/env.rs` 的 [`super::env::config_now`]）。
    pub config_seen: u64,
    /// 撤掉重发（`lm2_core` 的 `turn/supersede.rs`）：一轮在跑时你又说了一句，在路上的请求还一个字没回的撤掉、带上它重发。
    pub supersede: lm2_core::turn::Supersede,
    /// 重开时记着的模型没了、退回了默认（`live/gone.rs`）：原来的那个，补发完交一次「已切换为默认」。
    pub replaced: Option<String>,
}

impl Shared {
    /// 叫停在跑的这一轮（`restart` 的照「重启了」收，交给别的窗口、关窗口时）。
    pub fn halt(&self, restart: bool) {
        match (&self.cancel, restart) {
            (Some(cancel), true) => cancel.restart(),
            (Some(cancel), false) => cancel.cancel(),
            (None, _) => {}
        }
    }
}
