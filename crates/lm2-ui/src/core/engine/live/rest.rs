//! 换走时留不留在后台（[`Live::kept`]），报完了的子代理歇下、再叫起来（2026-11-28 帮手七十五，审计第一批第 3 条）。
//!
//! 原来报完了的子代理一直开着，直到父会话停下：每派一个就多留一条会话线程、锁和日志的描述符、一份连供应商要的（连同池子里
//! 一条空着的连接）。macOS 默认只能开 256 个描述符，派到六七十个就开不了文件了。现在它报完了、闲着、没人看着时，会话线程自己
//! 登记歇下（`session/rest.rs`）、收尾退出，那几样跟着放掉；叫起来要的几样记在 [`Asleep`] 里（几百字节）。父会话给它留言、
//! 人切进去看它、在里面说话时照日志叫起来（[`Live::wake_kid`]）：会话线程、锁、日志、连供应商要的重新备，照日志重建不出来的
//! 那几样（`lm2_core::turn::Carried`、账、上一个回合的模型）原样换回去，接着发的请求和一直醒着的一样。

use lm2_core::mpsc;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;

use lm2_core::setup::{Model, Paths};
use lm2_core::turn::{Carried, Conn};

use super::super::children::{Kids, Role};
use super::super::meter::Tally;
use super::{Kin, Live};
use crate::core::Deliver;

/// 歇下的子代理叫起来要的。
pub(in crate::core::engine) struct Asleep {
    /// 歇下的那条会话线程收完尾（日志落盘、写 `meta.json`、放开锁）时放下的那一头：收完尾才叫得起来。线程本身歇下时已经放手
    /// （`session/rest.rs`），退出时自己拆掉栈：一直留着句柄的话，没 join 的线程的栈要等叫起来或者父会话停下才拆（TS-1）。
    pub thread: Option<mpsc::Receiver<()>>,
    pub role: Arc<Role>,
    pub paths: Paths,
    /// 它这时用的模型、会话自己定的思考强度（`/effort`，没定的跟着配置）、工作目录。
    pub model: Model,
    pub effort: Option<String>,
    pub cwd: PathBuf,
    pub tally: Tally,
    /// 上一个回合开始时的模型（`env.rs` 的 `turned`）、照的是第几份配置（`config_seen`）。
    pub turned: Option<String>,
    pub config_seen: u64,
    pub carried: Carried,
}

impl Asleep {
    /// 不再叫它了（父会话停下、停它）：等歇下的那条线程收完尾。
    pub fn settle(self) {
        wait_gone(self.thread);
    }
}

/// 等歇下的那条会话线程收完尾（放下 `gone` 的那一头），最多 [`CLOSE_WAIT`]，同 [`wait_out`]；它的句柄歇下时已经放手，不再 join。
fn wait_gone(gone: Option<mpsc::Receiver<()>>) {
    if let Some(gone) = gone
        && gone.recv_timeout(CLOSE_WAIT).is_err()
    {}
}

/// 引擎线程上等会话线程收尾最多多久（同界面退出时等引擎线程的 [`crate::core::CLOSING`]，2026-11-28 审计清单第一节 F1）。
const CLOSE_WAIT: std::time::Duration = crate::core::CLOSING;

/// 等会话线程收尾退出（`thread` 是它和它退出时放下的那一头），最多 [`CLOSE_WAIT`]：卡在不看取消的地方（拿着锁阻塞地写管道、
/// 建连接）的到点不等，放手不管它（它拿着的会话、日志、连接都是它自己的，办完了自己放掉、退出，系统收它的线程）。
pub(super) fn wait_out(thread: Option<(JoinHandle<()>, mpsc::Receiver<()>)>) {
    let Some((thread, gone)) = thread else {
        return;
    };
    match gone.recv_timeout(CLOSE_WAIT) {
        Err(mpsc::RecvTimeoutError::Timeout) => drop(thread),
        _ => if thread.join().is_err() {},
    }
}

impl super::Ctx {
    /// 上一个回合开始时的模型（歇下时记着，叫起来换回去）。
    pub fn turned(&self) -> &std::sync::Mutex<Option<String>> {
        &self.turned
    }
}

impl Live {
    /// 换走时要留在后台（[`Live::busy`]，或者改的名字还没写完 `meta.json`）：关它就得在引擎线程上等那一次写盘（磁盘卡住时最多等
    /// 收尾的期限）。交给别的窗口了的会话线程已经收尾，不算。
    pub fn kept(&self) -> bool {
        self.busy() || {
            let shared = self.ctx.shared();
            shared.titles > 0 && !shared.released
        }
    }

    /// 歇下（子代理的会话线程自己调，`session/rest.rs`）：引擎这一头拿着的放掉（交事的通道、共用的那一份），交回会话线程
    /// （它接着就收尾退出）。
    pub fn let_go(mut self) -> Option<(JoinHandle<()>, mpsc::Receiver<()>)> {
        self.thread.take()
    }

    /// 叫起歇下的子代理 `id`（`deliver` 是它往界面交的那一头，`kids` 是它所在的这一张）：等那条线程收完尾，照日志重开它的会话、
    /// 照派它时的做法备连供应商要的，起新的会话线程，换回记着的那几样。
    pub fn wake_kid(
        asleep: Asleep,
        deliver: &Deliver,
        kids: &Kids,
        id: &str,
    ) -> Result<Live, String> {
        let Asleep {
            thread,
            role,
            paths,
            model,
            effort,
            cwd,
            tally,
            turned,
            config_seen,
            carried,
        } = asleep;
        // 到期限还没收完尾的（盘卡住）这一回叫不起来：锁还在它手里。
        wait_gone(thread);
        let session = lm2_core::store::reopen_child(&paths.data, id)
            .map_err(|_| format!("subagent session {id} not reopened"))?;
        let mut conn = Conn::new(&paths, &model)?;
        if effort.is_some() {
            conn.set_effort(effort);
        }
        if session.meta.preset != lm2_core::presets::Chosen::Full {
            conn.set_preset(session.meta.preset.clone());
        }
        if session.meta.fork.is_none() {
            lm2_core::agents::as_child(&mut conn, session.meta.depth);
        }
        conn.carry_on(carried);
        let kin = Kin {
            kids: Arc::clone(kids),
            role: Some(role),
        };
        let live = Live::start(deliver, (paths, model, conn, cwd), session, kin)?;
        {
            let mut shared = live.ctx.shared();
            shared.tally = tally;
            shared.config_seen = config_seen;
        }
        *live
            .ctx
            .turned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = turned;
        Ok(live)
    }
}
