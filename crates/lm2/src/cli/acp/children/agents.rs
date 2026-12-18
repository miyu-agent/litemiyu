//! 子代理给手机应用（2026-12-04 帮手六十，约定「核心经 ACP 补的几样（五续）」第十五节）：终端的子代理状态行写它在想、在说、在调
//! 哪件工具（`lm2-ui jobs/activity.rs`），切进去能看它的对话；终端的界面和子会话在同一个进程里，直接拿着子会话推来的事。ACP 的
//! 子代理跑在 `lm2_core::agents::runner` 上：派它的那一头（`children.rs` 的 `follow`）在 Android 上带一个 [`Watcher`]，子代理每一轮
//! 的开始、回合交出的事、结束都交到这里（[`Watch`]），照终端的那一份记它在做什么（[`Track`]），要变的时候发列表的通知（第十一节
//! 那一条）；应用正看着的，另把它的对话照主会话现场的样子推（`agents/view.rs`）。
//!
//! 一个主会话一个 [`Watcher`]（换了模型重备派子代理的那一头时照旧用这一个）；每个子代理一格，各自一把锁（看一个的时候不挡别的）。
//! 子代理再派的（孙辈，编号 `j2.1` 这样的）也交到同一个上来（2026-12-06 帮手九十八，约定第十一节「孙辈」）：每一格另记着它自己的
//! 任务表、开着的日志（父会话的列表照它们连孙辈一起列，`session/jobs/nest.rs`），它派出去、它的任务结束时发列表的通知。
//! 只有 Android 的程序编它。怎么记、字怎么写在 [`lm2_ui::remote::agents`]（本机的单元测试守着）；这里是薄壳，由模拟器上的走查守着。

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use lm2_core::agents::runner::{Kid, Watch};
use lm2_core::jobs::{Jobs, Notice, What};
use lm2_core::store::Log;
use lm2_core::turn::Event;
use lm2_ui::json::Value;
use lm2_ui::remote::agents::{Looks, Track};

use super::super::rpc::{obj, put};
use super::super::session::{Ctx, jobs};

mod talk;
mod view;

pub use talk::{INTERRUPT, SAY, talk};
pub use view::{Seen, UNVIEW, VIEW, request};

/// 约定的版本：`agentCapabilities._meta.litemiyu.agents`（2：能往子代理说话、打断它这一轮，`talk.rs`，列表里每个子代理带 `talkable`）。
const VERSION: u64 = 2;

/// 握手的能力里加上 `_meta.litemiyu.agents`（已经有 `_meta.litemiyu` 的接在里面）。
pub fn declared(capabilities: &mut Value) {
    if capabilities["_meta"]["litemiyu"].is_null() {
        put(capabilities, "_meta", obj([("litemiyu", obj([]))]));
    }
    put(
        &mut capabilities["_meta"]["litemiyu"],
        "agents",
        VERSION.into(),
    );
}

/// 一个子代理：它在做什么、应用在不在看它（看着的推它的对话，`view.rs`）。
#[derive(Default)]
struct Kid1 {
    track: Track,
    view: Option<view::View>,
    /// 它自己的任务表、开着的日志（一轮开始时记下；歇下了就没了）。
    jobs: Weak<Jobs>,
    log: Weak<Log>,
}

type Slot = Arc<Mutex<Kid1>>;

/// 一个主会话派的子代理们（连孙辈）。
pub struct Watcher {
    ctx: Arc<Ctx>,
    parent: String,
    /// 子代理的工作目录（同主会话的；读写的文件照它补全）。
    cwd: PathBuf,
    looks: Looks,
    kids: Mutex<Vec<(String, Slot)>>,
}

/// 每个主会话的那一个（会话歇下、关掉以后留着：它派的子代理可能还在跑；一个只有几格）。
static WATCHERS: Mutex<Vec<Arc<Watcher>>> = Mutex::new(Vec::new());

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 主会话 `parent` 的那一个：没有的新记一个（`children.rs` 的 `follow` 备派子代理的那一头时）。
pub fn watcher(ctx: &Arc<Ctx>, parent: &str, cwd: &std::path::Path) -> Arc<Watcher> {
    let mut all = locked(&WATCHERS);
    if let Some(w) = all.iter().find(|w| w.parent == parent) {
        return Arc::clone(w);
    }
    let w = Arc::new(Watcher {
        ctx: Arc::clone(ctx),
        parent: parent.to_owned(),
        cwd: cwd.to_path_buf(),
        looks: Looks::load(ctx.words.code()),
        kids: Mutex::new(Vec::new()),
    });
    all.push(Arc::clone(&w));
    w
}

/// 主会话 `parent` 的那一个（派过子代理的）。
fn of(parent: &str) -> Option<Arc<Watcher>> {
    locked(&WATCHERS)
        .iter()
        .find(|w| w.parent == parent)
        .cloned()
}

/// 列表里在跑的子代理 `job` 多的几格和状态行那一列的字（`jobs.rs` 的列表照它写）；这一次运行里没见过它跑的是 `None`。
pub fn doing(parent: &str, job: &str) -> Option<(Value, String)> {
    let w = of(parent)?;
    let slot = w.find(job)?;
    let words = w.ctx.usage.as_deref()?;
    let kid = locked(&slot);
    Some(kid.track.shown(words, &w.looks))
}

/// 主会话 `parent` 这一串里的子代理 `job` 醒着时它自己的任务表（它派的后台命令、子代理记在这里）。
pub fn table(parent: &str, job: &str) -> Option<Arc<Jobs>> {
    let slot = of(parent)?.find(job)?;
    let kid = locked(&slot);
    kid.jobs.upgrade()
}

/// 同上，它开着的日志。
pub fn log_of(parent: &str, job: &str) -> Option<Arc<Log>> {
    let slot = of(parent)?.find(job)?;
    let kid = locked(&slot);
    kid.log.upgrade()
}

impl Watcher {
    /// 子代理 `job` 那一格。
    fn find(&self, job: &str) -> Option<Slot> {
        let kids = locked(&self.kids);
        kids.iter()
            .find(|(j, _)| j == job)
            .map(|(_, s)| Arc::clone(s))
    }

    /// 子代理 `job` 那一格，没有的新记一格。
    fn slot(&self, job: &str) -> Slot {
        let mut kids = locked(&self.kids);
        if let Some((_, s)) = kids.iter().find(|(j, _)| j == job) {
            return Arc::clone(s);
        }
        let s = Slot::default();
        kids.push((job.to_owned(), Arc::clone(&s)));
        s
    }

    /// 状态行要变：在跑的发一条列表的通知（放开这一格的锁以后发：列表要回来读它）。
    fn changed(&self, job: &str) {
        jobs::touched(&self.parent, job);
    }
}

impl Watch for Watcher {
    fn began(&self, kid: &Kid<'_>) {
        let slot = self.slot(kid.job);
        let changed = {
            let mut one = locked(&slot);
            one.jobs = Arc::downgrade(kid.jobs);
            one.log = Arc::downgrade(kid.log);
            let changed = one.track.began(&self.looks);
            if let Some(mut view) = one.view.take() {
                view.began(&self.ctx, kid);
                one.view = Some(view);
            }
            changed
        };
        if changed {
            self.changed(kid.job);
        }
    }

    fn event(&self, kid: &Kid<'_>, e: &Event<'_>) {
        let slot = self.slot(kid.job);
        let changed = {
            let mut one = locked(&slot);
            let changed = one.track.event(e, &self.looks);
            if let Some(mut view) = one.view.take() {
                view.event(&self.ctx, kid, e);
                one.view = Some(view);
            }
            changed
        };
        if changed {
            self.changed(kid.job);
        }
        // 它派出去了一个（孙辈）、给报完了的孙辈发了话：父会话的列表跟着报。
        if let Some(started) = jobs::started(e) {
            jobs::nested(&self.parent, (kid.session, kid.log), started);
        }
    }

    fn ended(&self, kid: &Kid<'_>) {
        let slot = self.slot(kid.job);
        let changed = {
            let mut one = locked(&slot);
            let changed = one.track.ended(&self.looks);
            if let Some(mut view) = one.view.take() {
                view.ended(&self.ctx, kid);
                one.view = Some(view);
            }
            changed
        };
        if changed {
            self.changed(kid.job);
        }
    }

    fn rested(&self, kid: &Kid<'_>) {
        // 人说话叫起来的那一轮完了、回到报完了（`lm2_core::agents::runner::control`）：发一条列表的通知（它已经不在跑了，
        // `changed` 照 `touched` 只发在跑的，这里照孙辈结束时那样不看在不在跑）。
        jobs::nested_changed(&self.parent, kid.job);
    }

    fn noticed(&self, _job: &str, notice: &Notice) {
        // 孙辈结束了（后台命令退出、子代理交回报告、被停……）：父会话的列表跟着报；监视的一批行、留言不报（同会话自己的）。
        if matches!(notice.what, What::Ended { .. } | What::Agent { .. }) {
            jobs::nested_changed(&self.parent, &notice.job);
        }
    }
}
