//! 主线程这一头记着的一个会话（从 `mod.rs` 挪出来）。
//!
//! 醒着的（[`Life::Awake`]）有一条会话线程，拿着日志、锁、`meta.json`、连供应商要的、编辑器带来的 MCP 服务；闲着的可以歇下
//! （[`Life::Asleep`]，LM-24，2026-11-28 帮手八十九）：会话线程收尾退出，那几样都放掉，只留叫起来要的一小份（[`Kept`]）和编辑器
//! 开会话时给的工作目录、MCP 服务。编辑器再对它说话时照日志重开（同 `session/load`，不重放），接着用。什么时候歇下见 `mod.rs` 的
//! `settle`。

use lm2_core::mpsc;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use lm2_core::mcp::McpServer;
use lm2_core::turn::Carried;
use lm2_ui::json::Value;

use super::CLOSING;
use super::rpc::Rpc;
use super::session::{Job, State, state};

/// 主线程这一头记着的一个会话。
pub(super) struct Handle {
    pub id: String,
    pub state: Arc<Mutex<State>>,
    /// 编辑器开会话时给的工作目录、带来的 MCP 服务：歇下以后叫起来照它们备。
    pub cwd: PathBuf,
    pub handed: Vec<McpServer>,
    /// 主线程最近一次交事给它是第几次：歇下的先挑最久没用的。
    pub used: u64,
    pub life: Life,
}

/// 醒着、歇下了。
pub(super) enum Life {
    Awake(Awake),
    Asleep(Kept),
}

/// 醒着的会话：交事的口子、它的后台任务表、会话线程。
pub(super) struct Awake {
    pub jobs: mpsc::Sender<Job>,
    /// 这个会话的后台任务表：会叫醒她的回报交给会话线程（[`super::session::wake_on`]）。
    pub table: Option<Arc<lm2_core::jobs::Jobs>>,
    /// 这个会话的定时醒来（CT-14，`session/timer.rs`）：挂着的不歇下，关会话、歇下时取消。
    pub timer: Arc<lm2_core::agents::wakeup::Timer>,
    /// 会话线程退出时交回歇下要留的那一份，然后断开。
    pub ended: mpsc::Receiver<Kept>,
    pub thread: Option<JoinHandle<()>>,
}

/// 歇下的会话留着的、照日志重建不出来的：上一次报给编辑器的账，`Conn` 里那两样（帮手七十五的 [`Carried`]：交过哪几份
/// 子目录的项目说明，上一次主请求的形状），是不是带 `replay` 载入的。
#[derive(Default)]
pub(super) struct Kept {
    pub billed: Option<Value>,
    pub carried: Carried,
    /// 最近一次是带 `replay` 载入的（PG-1）：叫起来以后照日志重建每轮起点小表。
    pub paged: bool,
    /// 用量明细的账（只在 Android 上；放在堆上，歇着的会话占的地方不因它变大）。
    #[cfg(target_os = "android")]
    pub book: Option<Box<std::cell::RefCell<lm2_ui::remote::usage::Book>>>,
}

impl Handle {
    /// 醒着的交事的口子；歇下了的是 `None`。
    pub fn jobs(&self) -> Option<&mpsc::Sender<Job>> {
        match &self.life {
            Life::Awake(awake) => Some(&awake.jobs),
            Life::Asleep(_) => None,
        }
    }

    /// 醒着。
    pub fn awake(&self) -> bool {
        matches!(self.life, Life::Awake(_))
    }

    /// 闲着、歇得下：醒着，没有在答的一句（也就没有等着的确认、问题），没有在跑的后台命令、子代理，也没有报完了还留着的子代理（歇下
    /// 会停掉它们，以后就给它们留不了言）。
    pub fn idle(&self) -> bool {
        let Life::Awake(awake) = &self.life else {
            return false;
        };
        if state(&self.state).busy {
            return false;
        }
        // 另一句看：定时器到点时拿着它自己的锁再看会话的（`session/timer.rs`），这里不能两把一起拿。
        if awake.timer.pending() {
            return false;
        }
        // 开着循环、挂着定时触发的不歇（同终端子会话，`session/looping.rs`）。
        #[cfg(target_os = "android")]
        if super::session::looping::active(&self.id) {
            return false;
        }
        awake.table.as_ref().is_none_or(|table| {
            table.running() == 0 && !table.list().iter().any(|job| job.what == "agent")
        })
    }

    /// 歇下（[`Handle::idle`] 的才调）：会话线程收尾退出（写 `meta.json`、放开锁），留下 [`Kept`]。这期间落盘的回报不再开
    /// 一轮，记下来，叫起来以后再开（[`State::missed`]）。
    pub fn rest(&mut self, rpc: &Rpc) {
        state(&self.state).resting = true;
        #[cfg(target_os = "android")]
        self.unlisten();
        let life = std::mem::replace(&mut self.life, Life::Asleep(Kept::default()));
        if let Life::Awake(awake) = life {
            self.life = Life::Asleep(stop(
                awake,
                &self.id,
                rpc,
                std::time::Instant::now() + CLOSING,
            ));
        }
    }

    /// 停下：在答的那一句取消，等会话线程写完日志、`meta.json` 退出，最多等 `CLOSING`。
    pub fn close(self, rpc: &Rpc) {
        self.close_by(rpc, std::time::Instant::now() + CLOSING);
    }

    /// 同 [`Handle::close`]，最多等到 `until`（2026-11-27 帮手四十七：程序退出时几个会话共用一个期限，原来一个会话一个 30 秒）。
    /// 歇下了的没有要停的。
    pub fn close_by(self, rpc: &Rpc, until: std::time::Instant) {
        #[cfg(target_os = "android")]
        {
            self.unlisten();
            // 定时器停下，关的时候不再到点（`session/looping.rs`）。
            super::session::looping::closed(&self.id);
        }
        // 先拿出来再取消：取消时会话线程要拿这把锁收尾，拿着锁取消会卡住。
        let cancels = state(&self.state).cancels(false);
        for cancel in cancels {
            cancel.cancel();
        }
        match self.life {
            Life::Awake(awake) => drop(stop(awake, &self.id, rpc, until)),
            Life::Asleep(_) => {}
        }
    }
}

impl Handle {
    /// 等收件目录的线程停掉（`session/peers.rs`，只在 Android 上）：它拿着交事的口子，不停的话会话线程等不到「没人再交了」。
    /// 先从锁里拿出来再放（放的时候要等它退出，它可能正等着这把锁）。
    #[cfg(target_os = "android")]
    fn unlisten(&self) {
        let listener = state(&self.state).listener.take();
        drop(listener);
    }
}

/// 停下会话线程：回报不再交给它、放下交事的口子，等它退出（最多等到 `until`），交回它留的那一份（没等到的是
/// 空的）。
fn stop(mut awake: Awake, id: &str, rpc: &Rpc, until: std::time::Instant) -> Kept {
    // 每轮起点小表跟着放（PG-1）：歇下期间别的窗口可能开着它、往里写，叫起来以后照日志重建。
    rpc.set_pages(id, None);
    awake.timer.cancel();
    if let Some(table) = &awake.table {
        table.forget_notice();
    }
    drop(awake.jobs);
    let left = until.saturating_duration_since(std::time::Instant::now());
    let (kept, ended) = match awake.ended.recv_timeout(left) {
        Ok(kept) => {
            let gone = awake.ended.recv_timeout(left);
            (
                kept,
                matches!(gone, Err(mpsc::RecvTimeoutError::Disconnected)),
            )
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => (Kept::default(), true),
        Err(mpsc::RecvTimeoutError::Timeout) => (Kept::default(), false),
    };
    if ended && let Some(thread) = awake.thread.take() {
        let _ = thread.join();
    }
    kept
}
