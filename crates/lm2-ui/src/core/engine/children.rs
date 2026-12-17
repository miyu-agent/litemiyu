//! 子代理在全屏界面这一头（阶段 3 P1，旧程序 `core/engine/children.rs`、`view.rs`，Miyu 蓝图 `tui.md`「后台命令、子代理和侧边栏」
//! 「切进子会话」）：一个子代理一个 [`Live`]，各一条会话线程（第四节第 1 条），和主会话一样跑回合、问人确认；它推的照它的编号
//! 交给界面（[`Update::Child`]：子代理状态行、确认的抽屉、它的账），人切进去看着的那一个另交一份（[`Update::ViewPush`]：接着出字）。
//!
//! - 派（[`UiSpawner`]）：照父会话备好子会话（`lm2_core::agents::prepare`），登记进父会话的任务表，起它的会话线程，交「派出去了」
//!   和交代那一句（「从主会话收到消息」），叫它开第一轮。
//! - 回报：子会话一轮结束照 [`Role`] 里的 `Duty` 看该不该报（[`Role::report_up`]），交给父会话的任务表，父会话那一头
//!   照后台命令的回报叫醒她。
//! - 停：父会话的任务表停它（人停、她停、撤销、会话停下）时从这里拿走、停下它的会话线程（[`close`]）。
//! - 切进去（[`super::Engine::view`]）：从它的日志边读边交（[`Update::Viewed`]，fork 的只读它自己的那一段），读完交限额和
//!   「钟回到现在」，之后它推的另交一份给界面。退回主会话就不再另交。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use lm2_core::agents::{self, Duty, NotSpawned, Order, Parent, Spawn, Spawned, Upstream};
use lm2_core::jobs::AgentLink;

use super::live::{Asleep, Kin, Live};
use super::{Deliver, Push, Update};
use crate::core::JobStart;

/// 这个窗口里跑着的子会话（连它们一层层派的，最多到 `lm2_core::agents::DEPTH` 层），引擎线程和派它们的会话线程共用。
pub(super) type Kids = Arc<Mutex<Vec<Kid>>>;

/// 一个子会话：编号、它的会话、人是不是正切进去看着它、它往界面交的那一头。
///
/// 报完了、闲着、没人看着的歇下（2026-11-28 审计第一批第 3 条）：会话线程退出，锁、日志、连接都放掉，`live` 空着，叫起来要的
/// 几样记在 `asleep`（`session/rest.rs`）。父会话给它留言、人切进去看它、在里面说话时照日志叫起来（[`Kid::awake`]）。
pub(super) struct Kid {
    pub id: String,
    pub live: Option<Live>,
    pub asleep: Option<Box<Asleep>>,
    pub viewed: Arc<AtomicBool>,
    pub deliver: Deliver,
}

impl Kid {
    /// 醒着的会话；歇下了的当场照日志叫起来（`kids` 是它所在的这一张）。叫不起来的（盘上的会话读不了了）没有。
    pub fn awake(&mut self, kids: &Kids) -> Option<&Live> {
        if self.live.is_none()
            && let Some(asleep) = self.asleep.take()
        {
            self.live = Live::wake_kid(*asleep, &self.deliver, kids, &self.id).ok();
        }
        self.live.as_ref()
    }
}

/// 子会话在会话线程这一头要的：往哪儿报（照编号重开的没有）、一轮最多请求几次、欠着的回报、它在哪一张里（报完了歇下时照它
/// 登记，照编号重开的没有）。
pub(super) struct Role {
    pub upstream: Option<Upstream>,
    pub steps: Option<u32>,
    pub duty: Mutex<Duty>,
    pub kids: Weak<Mutex<Vec<Kid>>>,
    /// 它这一刻在做什么（XM-1）：父会话的 `jobs`、`send_message` 照它写。
    pub pulse: Arc<lm2_core::jobs::Pulse>,
}

impl Role {
    /// 照编号重开的子会话（`-s`）：不往上报，一轮的请求次数照旧有上限。
    pub fn reopened(meta: &lm2_core::store::Meta) -> Option<Arc<Role>> {
        agents::steps_of(meta).map(|steps| {
            Arc::new(Role {
                upstream: None,
                steps: Some(steps),
                duty: Mutex::new(Duty::default()),
                kids: Weak::new(),
                pulse: Arc::default(),
            })
        })
    }

    /// 回合交出的一件事：记它这一刻在做什么，这一轮说完一次的记下最后说的话。
    pub fn heard(&self, e: &lm2_core::turn::Event<'_>) {
        self.pulse.event(e);
        if let lm2_core::turn::Event::Replied { reply, .. } = e {
            self.duty().replied(&reply.text);
        }
    }

    /// 子代理的会话一轮结束了（阶段 3 P1，`session.rs`）：该向上报的交给父会话的任务表（等它自己派的都报完了才报，`waiting`
    /// 是还在跑的几个）；不欠回报的那一轮（人切进去说话开的）跑完了不报，父会话的任务表照歇着算、告诉界面（SA-1a）。照编号重开
    /// 的不报。`scheduled` 是这一轮结束时还定着下一次醒来（CT-4c）。
    pub fn report_up(&self, end: lm2_core::turn::End, waiting: usize, scheduled: bool) {
        self.pulse.ended();
        let mut duty = self.duty();
        duty.ended(end);
        let Some(upstream) = &self.upstream else {
            return;
        };
        // 这一轮给父会话留了言、还没等到回复的照「等回复」报（CT-3）。
        if upstream.jobs.agent_asked(&upstream.job) {
            duty.asked();
        }
        // 这一轮结束时还定着下一次醒来的照「定时」报（CT-4c）。
        if scheduled {
            duty.scheduled();
        }
        let report = duty.take(waiting);
        let rested = report.is_none() && !duty.owes() && waiting == 0;
        drop(duty);
        match report {
            Some(report) => upstream.jobs.agent_reported(&upstream.job, &report),
            None if rested => upstream.jobs.agent_rested(&upstream.job),
            None => {}
        }
    }

    /// 闲下来了（CT-21 甲法）：压着的那一份在跑的都没了（`waiting` 是 0）就补交。
    pub fn flush(&self, waiting: usize) {
        let Some(upstream) = &self.upstream else {
            return;
        };
        let mut duty = self.duty();
        if !duty.held() || waiting > 0 {
            return;
        }
        let report = duty.take(0);
        drop(duty);
        if let Some(report) = report {
            upstream.jobs.agent_reported(&upstream.job, &report);
        }
    }

    pub fn duty(&self) -> MutexGuard<'_, Duty> {
        self.duty
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

pub(super) fn locked(kids: &Kids) -> MutexGuard<'_, Vec<Kid>> {
    kids.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 照一个会话派子代理：父会话的几样、它往界面交的那一头（关在它的闸后面）、子会话们放在哪。
pub(super) struct UiSpawner {
    parent: Parent,
    deliver: Deliver,
    kids: Kids,
    /// 父会话共用的那一份：派的那一刻它在用的模型照它（`Shared::model`）。
    ctx: std::sync::Weak<super::live::Ctx>,
}

impl UiSpawner {
    pub fn new(parent: Parent, deliver: Deliver, kids: Kids) -> UiSpawner {
        UiSpawner {
            parent,
            deliver,
            kids,
            ctx: std::sync::Weak::new(),
        }
    }

    /// 派的那一刻照 `ctx` 那个会话在用的模型（2026-11-28 帮手七十七报：原来照开会话时的，`/model` 换过以后照旧派在旧模型上）。
    pub fn following(mut self, ctx: std::sync::Weak<super::live::Ctx>) -> UiSpawner {
        self.ctx = ctx;
        self
    }
}

impl Spawn for UiSpawner {
    fn spawn(&self, order: &Order<'_>, call: &str) -> Result<Spawned, NotSpawned> {
        let mut parent = self.parent.clone();
        if let Some(model) = self
            .ctx
            .upgrade()
            .and_then(|ctx| ctx.shared().model.clone())
        {
            parent.model = model;
        }
        // 预设照派的那一刻父会话的（2026-11-30：会话当中能换了）。
        if let Some(ctx) = self.ctx.upgrade() {
            parent.preset = ctx.preset();
        }
        let prepared = agents::prepare(&parent, order, call)?;
        let id = prepared.session.meta.id.clone();
        let job = prepared.job.clone();
        let viewed = Arc::new(AtomicBool::new(false));
        let deliver = wrap(Arc::clone(&self.deliver), id.clone(), Arc::clone(&viewed));
        let role = Arc::new(Role {
            upstream: Some(Upstream {
                jobs: Arc::clone(&self.parent.jobs),
                job: job.clone(),
            }),
            steps: Some(prepared.steps),
            duty: Mutex::new(Duty::default()),
            kids: Arc::downgrade(&self.kids),
            pulse: Arc::default(),
        });
        let pulse = Arc::clone(&role.pulse);
        let (first, text) = (prepared.first, prepared.text.clone());
        let parts = (
            parent.paths.clone(),
            prepared.model,
            prepared.conn,
            prepared.cwd,
        );
        let kin = Kin {
            kids: Arc::clone(&self.kids),
            role: Some(role),
        };
        let live =
            Live::start(&deliver, parts, prepared.session, kin).map_err(|_| NotSpawned::Failed)?;
        let (kids, child) = (Arc::clone(&self.kids), id.clone());
        let (heard, kid, parent) = (
            Arc::clone(&self.kids),
            id.clone(),
            self.parent.session.clone(),
        );
        let (looked, seen, data) = (
            Arc::clone(&self.kids),
            id.clone(),
            self.parent.paths.data.clone(),
        );
        self.parent.jobs.add_agent(
            &job,
            order.description,
            call,
            AgentLink {
                session: id.clone(),
                log: Box::new(move || log_of(&looked, &seen, &data)),
                stop: Box::new(move || close(&kids, &child)),
                // 歇下了的叫起来再交（叫起来要的锁是这一张的，和它歇下的那一下错开）。
                tell: Box::new(move |text| {
                    locked(&heard)
                        .iter_mut()
                        .find(|k| k.id == kid)
                        .and_then(|k| k.awake(&heard))
                        .is_some_and(|live| live.tell_from(&parent, text))
                }),
                pulse,
            },
        );
        // 「派出去了」先交（子代理状态行照它认这个子会话推来的），再交代那一句、开它的第一轮。
        push(
            &self.deliver,
            Push::JobStarted(JobStart {
                call_id: call.to_owned(),
                job: job.clone(),
                agent: true,
                title: order.description.to_owned(),
                session: Some(id.clone()),
                fork: order.fork,
                at: None,
            }),
        );
        let mut kids = locked(&self.kids);
        kids.push(Kid {
            id: id.clone(),
            live: Some(live),
            asleep: None,
            viewed,
            deliver,
        });
        if let Some(live) = kids.last().and_then(|k| k.live.as_ref()) {
            live.told(first, &self.parent.session, &text);
        }
        drop(kids);
        Ok(Spawned { job, session: id })
    }

    fn forked(&self) -> bool {
        self.parent.forked
    }
}

fn push(deliver: &Deliver, one: Push) {
    if !deliver(Update::Push(one)) {}
}

/// 子会话往界面交的：推送照它的编号交（[`Update::Child`]），人正看着它的另交一份（[`Update::ViewPush`]）；它的账不当主会话的账
/// 交（界面照推来的用量、金额另记）。别的原样交。
///
/// 一段段的字（[`Push::Delta`]）只交工具调用的参数那一块的（子代理状态行照参数写它在调什么，`jobs/activity.rs`）：想的、说的字
/// 没人看着时界面不用，交过去只是白白叫醒界面线程（帮手三十四，2026-11-26：子代理流式时界面线程占全部样本的 19%）。人正看着的
/// 那一份照旧整份交。
fn wrap(parent: Deliver, session: String, viewed: Arc<AtomicBool>) -> Deliver {
    // 最近一块工具调用是这一次请求的第几块（`u64::MAX` 是没有）：参数的字照它认。
    let call = AtomicU64::new(u64::MAX);
    Arc::new(move |update| match update {
        // 子会话自己的闸给推送带上了它的编号（`open.rs` 的 `gated`）：照它的编号另交，同不带的。
        Update::Push(one) | Update::PushOf { push: one, .. } => {
            let shown = viewed.load(Ordering::SeqCst).then(|| one.clone());
            let needed = match &one {
                Push::BlockStart { index, block } => {
                    if matches!(block, crate::core::Block::ToolCall(_)) {
                        call.store(*index, Ordering::Relaxed);
                    }
                    true
                }
                Push::Delta { index, .. } => *index == call.load(Ordering::Relaxed),
                _ => true,
            };
            let ok = !needed
                || parent(Update::Child {
                    session: session.clone(),
                    push: one,
                });
            match shown {
                Some(one) => parent(Update::ViewPush {
                    session: session.clone(),
                    push: one,
                }),
                None => ok,
            }
        }
        Update::Meter { .. } => true,
        other => parent(other),
    })
}

/// 停下子会话 `id`：从这里拿走，这一轮打断、它派的一起停，等会话线程收尾退出（放开锁）；歇下了的等那条线程收完尾。不在这里的
/// 不管。
pub(super) fn close(kids: &Kids, id: &str) {
    let kid = {
        let mut kids = locked(kids);
        kids.iter()
            .position(|k| k.id == id)
            .map(|at| kids.remove(at))
    };
    match kid.map(|k| (k.live, k.asleep)) {
        Some((Some(live), _)) => live.close(),
        Some((None, Some(asleep))) => asleep.settle(),
        _ => {}
    }
}

/// 人在子代理状态行里停一个（`x`）：先照主会话的任务表停；它不认得的（子代理自己派的，TR-1：一层层往下的都可能）照这个窗口
/// 里醒着的各个子会话的任务表找，找到哪一张照哪一张停（连同它派的一起停，同主会话那一张）。都不认得的照「不认得」回。
/// 歇下了的子会话下面没有在跑的（歇下要求它派的都报完了），不用叫起来找。
pub(super) fn stop_job(main: Option<&Live>, kids: &Kids, job: &str) -> Option<Update> {
    let refused = |reason: &str| {
        Some(Update::StopRefused {
            reason: reason.to_owned(),
        })
    };
    let first = match main {
        Some(live) => live.stop_job(job),
        None => return refused("unknown_job"),
    };
    if !matches!(&first, Some(Update::StopRefused { reason }) if reason == "unknown_job") {
        return first;
    }
    // 不拿着这一张锁停：停子代理会回头来锁它（[`close`]）。
    let tables: Vec<Arc<lm2_core::jobs::Jobs>> = locked(kids)
        .iter()
        .filter_map(|kid| kid.live.as_ref().and_then(|live| live.ctx().jobs.clone()))
        .collect();
    for table in tables {
        match table.stop(job, false) {
            Ok(()) => return None,
            Err(lm2_core::jobs::JobError::Ended) => return refused("job_ended"),
            Err(lm2_core::jobs::JobError::Unknown) => {}
        }
    }
    first
}

/// 子会话 `id` 的日志（[`AgentLink`] 的 `log`）：醒着的照它开着的那一份；歇下了的照数据目录 `data` 里盘上的现读一份。
fn log_of(kids: &Kids, id: &str, data: &std::path::Path) -> Option<Arc<lm2_core::store::Log>> {
    let open = locked(kids)
        .iter()
        .find(|k| k.id == id)
        .and_then(|k| k.live.as_ref())
        .map(|live| Arc::clone(live.log()));
    open.or_else(|| lm2_core::store::peek(data, id).ok().map(Arc::new))
}

impl Live {
    /// 父会话给它留了一句言（`send_message` 写它的编号）：写进日志，同交代那一句一样交、开一轮。写不进去的交回假。
    pub fn tell_from(&self, from: &str, text: &str) -> bool {
        let line = lm2_core::record::user_from(text, None, from, None);
        match self.ctx().log.append(&line) {
            Ok(at) => {
                self.told(at as u64 + 1, from, text);
                true
            }
            Err(_) => false,
        }
    }

    /// 父会话写好的交代（第 `seq` 行，`from` 是父会话）：交「从主会话收到消息」，记进还没被听到的、欠一份回报，叫会话线程开一轮。
    pub fn told(&self, seq: u64, from: &str, text: &str) {
        push(
            &self.ctx().deliver,
            Push::Foreign {
                seq,
                from: from.to_owned(),
                text: text.to_owned(),
            },
        );
        if let Some(role) = &self.ctx().role {
            role.duty().from_parent();
            role.pulse.told(seq);
        }
        self.ctx().shared().unheard.push(seq);
        self.hand(super::live::Job::Wake);
    }
}
