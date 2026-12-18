//! 正在说话的会话，引擎线程这一头拿着的（[`Live`]）：开会话、说的话当场落盘、打断、全停、退回排着的话；和会话线程共用的那几样
//! （[`Ctx`]、[`Shared`]）。
//!
//! 序号：日志的第几行（从 1 数）。界面照它认你说的话（`message.user` 的序号）、排着的话被哪一次请求听到了（请求带上日志的前
//! 几行）、撤掉哪一轮（开这一轮的那句话的序号就是这一轮的编号）。

use lm2_core::mpsc;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, atomic::AtomicBool, atomic::Ordering};
use std::thread::JoinHandle;

use super::children::{Kids, Role, UiSpawner};
use super::meter::Tally;
pub(super) use super::now::{Now, pinned_now, tell_model};
use super::session::Owner;
use super::{Deliver, Update, push};
use crate::core::Limits;
pub(crate) use brake::Brake;
pub(super) use env::reconfigured;
pub(super) use job::{Edited, Job};
pub(super) use jobs::first_due;
#[cfg(any(target_os = "android", test))]
pub(crate) use jobs::stop_running;
use lm2_core::setup::{self, Paths, Unready};
use lm2_core::store::{self, Log, OpenError};
use lm2_core::turn::Conn;
pub(super) use rest::Asleep;
pub(super) use shared::Shared;

mod brake;
#[cfg(test)]
mod close_tests;
mod env;
mod gone;
mod job;
mod jobs;
mod queue;
mod rest;
mod said;
mod shared;

/// 会话线程的栈：发请求（TLS、流式读）、跑工具都在它上面，比引擎线程要的多；给的比 2 MB 小得多，碰不上透明大页（门禁第 5 条）。
const STACK: usize = 512 * 1024;

/// 会话线程和引擎线程共用的。
pub(super) struct Ctx {
    pub log: Arc<Log>,
    pub deliver: Deliver,
    shared: Mutex<Shared>,
    /// 第一句话前面的环境说明要的几样。
    paths: Paths,
    /// 工作目录：shell 集成里人 `cd` 过的换掉（[`Ctx::workspace`]），所以在锁后面。
    cwd: Mutex<PathBuf>,
    pub id: String,
    /// 这个会话的后台任务表（阶段 3 P2，`live/jobs.rs`）：测试里造的没有。
    pub jobs: Option<Arc<lm2_core::jobs::Jobs>>,
    /// 是子代理的会话（阶段 3 P1）：人在里面说的话包一层 `<user-message>`；派出来的另带往哪儿报（`children.rs`）。
    pub kid: bool,
    pub role: Option<Arc<Role>>,
    /// 这个进程里上一个回合开始时用的模型、思考强度（`live/env.rs` 的 [`Ctx::facts`]）：还没开过的没有。
    turned: Mutex<Option<String>>,
    /// 还没开会话时 `/effort` 选的那一档（开会话时交给会话线程，`choose.rs` 的 `hand_pending_effort`）：头一句前面照发行版先写开会话
    /// 时的模型那一行，那几块后面再接一行换成的这一档（`live/env.rs`）。交过就没了。
    pub first_effort: Mutex<Option<(Option<String>, String)>>,
    /// 这个会话认 `/loop`（阶段 3 P6：主会话、工具里有 `schedule_wakeup`）。
    pub loops: bool,
    /// 会话的预设（阶段 3 P7；2026-11-30 起会话当中能换，会话线程换了改它）：回合开始带的几块、派子代理照它（无功能的什么都不带）。
    pub(super) preset: Mutex<lm2_core::presets::Chosen>,
    /// 普通子代理的场所说明（[`lm2_core::turn::Conn::venue`]）：回合开始带的几块里有它（SY-1）；主会话、fork 的是 `None`。
    pub(super) venue: Option<String>,
}

/// 起会话线程时另交的（阶段 3 P1）：这个窗口里的子会话放在哪，是子会话的它的那几样。
pub(super) struct Kin {
    pub kids: Kids,
    pub role: Option<Arc<Role>>,
}

impl Ctx {
    pub fn shared(&self) -> MutexGuard<'_, Shared> {
        // 拿着锁的一方不会在锁里出错退出，中毒了照样接着用。
        self.shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// 交会话的账（开好了、每次请求说完、一轮结束）。
    pub fn report_meter(&self) {
        let meter = Box::new(self.shared().tally.meter());
        if !(self.deliver)(Update::Meter {
            session: self.id.clone(),
            meter,
        }) {}
    }

    /// 数据目录在哪（换模型时照它备连供应商要的）。
    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    /// 这时用的模型。
    pub fn now(&self) -> Now {
        self.shared().now.clone()
    }

    /// 数据目录、会话的附件目录（附的图存在这里，阶段 2 块四）。
    pub fn places(&self) -> (PathBuf, PathBuf) {
        (
            self.paths.data.join("blobs"),
            store::root(&self.paths.data)
                .join(&self.id)
                .join("attachments"),
        )
    }
}

/// 正在说话的会话（连同这个窗口里留在后台接着跑的，T10）。
pub(super) struct Live {
    ctx: Arc<Ctx>,
    jobs: mpsc::Sender<Job>,
    /// 会话线程和它办完 `run`、会话那几样都放掉以后才放下的那一头（引擎线程等它收尾有期限，`rest::wait_out`）。
    thread: Option<(JoinHandle<()>, mpsc::Receiver<()>)>,
    /// 留在后台的不往界面交（界面看着的是别的会话）；切回来补发过再打开。
    muted: Arc<AtomicBool>,
    /// 正在进行、还没落盘的那一次请求的推送（BG-1，`open/flight.rs`）。
    flight: Arc<super::open::Flight>,
    /// 等收件目录的线程（阶段 3 P3，主会话才有）和它叫醒会话线程的通道（关会话时先放掉）。
    listener: Option<lm2_core::peers::Listener>,
    pub(super) wake: Arc<Mutex<Option<mpsc::Sender<Job>>>>,
}

/// 配置里拿不到能用的模型：原因。
pub(super) const NO_MODEL: &str = "no chat model configured (models.chat)";

fn unready(why: Unready) -> String {
    match why {
        Unready::NoModel => NO_MODEL.to_owned(),
        Unready::Config(reason) | Unready::Unknown(reason) => reason,
    }
}

/// 旧会话开不成的原因：会话那一头的（没有、别的窗口开着、坏了一行、一时读不了），别的（配置、连供应商要的）。
pub(super) enum Unopened {
    Store(OpenError),
    Other(String),
}

impl Live {
    /// 开一个新会话：读配置、备好连供应商要的（不联网）、建会话目录，起会话线程；交「开好了」、限额、用的模型。
    pub fn open(
        deliver: &Deliver,
        kids: &Kids,
        preset: &lm2_core::presets::Chosen,
        wanted: Option<&str>,
    ) -> Result<Live, String> {
        let paths = Paths::from_env()?;
        let model = setup::model(&paths, wanted).map_err(unready)?;
        let mut conn = Conn::new(&paths, &model)?;
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        let id = store::session_id();
        // 应急模式（阶段 3 的 P14）什么都不写盘：会话只在内存里，关了就没了。
        let mut session = match lm2_core::rescue::on() {
            true => store::create_memory(&id, &cwd, &conn.reference),
            false => store::create(&paths.data, &id, &cwd, &conn.reference)
                .map_err(|e| format!("session not created on disk: {e}"))?,
        };
        // 预设（阶段 3 P7）：开会话时定下，记进 `meta.json`，以后不换。
        if *preset != lm2_core::presets::Chosen::Full {
            conn.set_preset(preset.clone());
            session.meta.preset = preset.clone();
            session
                .save_meta()
                .map_err(|e| format!("session not created on disk: {e}"))?;
        }
        let kin = Kin {
            kids: Arc::clone(kids),
            role: None,
        };
        let live = Live::start(deliver, (paths, model, conn, cwd), session, kin)?;
        let _ = deliver(Update::Ready(id));
        pinned_now(deliver, preset);
        let _ = deliver(Update::Loops(live.ctx.loops));
        live.tell_model_to(deliver);
        live.ctx.report_meter();
        Ok(live)
    }

    /// 接着开旧会话 `id`（T7）：拿锁、载入日志的位置（同 `ask -s`：沿用它记着的模型，配置里没有了的照配置的；工作目录照这个
    /// 进程的），起会话线程。界面那一头的（「打开了」、补发）由引擎线程交，这里一样都不交。
    pub fn resume(deliver: &Deliver, id: &str, kids: &Kids) -> Result<Live, Unopened> {
        let paths = Paths::from_env().map_err(Unopened::Other)?;
        let session = store::open(&paths.data, id).map_err(Unopened::Store)?;
        // 上一次关窗口时循环还开着（阶段 3 P6）：记一条停了，补发时写一行（子会话没有循环）。
        if session.meta.parent.is_empty() {
            super::looping::left_running(session.log());
        }
        // 换过模型、思考强度的照日志里最后一条还原（阶段 2 块四）；没有的照 `meta.json` 记着的模型。
        let marked = |kind: &str| {
            let line = session.log().setting(kind)?;
            let mut buf = Vec::new();
            session.read(line, &mut buf).ok()?;
            lm2_core::record::Record::parse(&buf, true).ok()
        };
        let reference = marked("model")
            .map(|rec| rec.model)
            .unwrap_or_else(|| session.meta.model.clone());
        let (model, replaced) = gone::kept_or_default(&paths, &session, &reference)?;
        let mut conn = Conn::new(&paths, &model).map_err(Unopened::Other)?;
        if let Some(rec) = marked("effort") {
            conn.set_effort(rec.effort);
        }
        // 预设照开会话时记下的那一张（阶段 3 P7，配置里后来改了、删了的照旧）；照编号重开的子代理照普通的、fork 的备好（`-s`，CT-3）。
        if session.meta.preset != lm2_core::presets::Chosen::Full {
            conn.set_preset(session.meta.preset.clone());
        }
        lm2_core::agents::as_kid(&mut conn, &session.meta);
        let kin = Kin {
            kids: Arc::clone(kids),
            role: Role::reopened(&session.meta),
        };
        // 在会话自己的目录里办（同发行版；shell 集成另交 `Workspace`），没记的照现在的目录。
        let cwd = match session.meta.cwd.as_str() {
            "" => std::env::current_dir().map_err(|e| Unopened::Other(e.to_string()))?,
            kept => std::path::PathBuf::from(kept),
        };
        let live = Live::start(deliver, (paths, model, conn, cwd), session, kin);
        live.inspect(|l| l.ctx.shared().replaced = replaced)
            .map_err(Unopened::Other)
    }

    /// 起会话线程：推送经一道闸交给界面（留在后台的关上，[`Live::mute`]）。派子代理的那一头照这个会话备好交进去（阶段 3 P1）。
    pub(super) fn start(
        deliver: &Deliver,
        (paths, model, conn, cwd): (Paths, setup::Model, Conn, PathBuf),
        mut session: store::Session,
        kin: Kin,
    ) -> Result<Live, String> {
        let table = session.attach_jobs(Some(paths.config_file()));
        let muted = Arc::new(AtomicBool::new(false));
        let flight = super::open::Flight::new();
        let gated = super::open::gated(deliver, &muted, &flight, session.meta.id.clone());
        // 只在内存里的会话（应急模式）派不了子代理（工具里也没有 `subagent`），不收别处来的话。
        let memory = session.in_memory();
        let kid = !session.meta.parent.is_empty();
        let loops = !kid && conn.offers(lm2_core::schedule::NAME);
        let limits = Limits {
            window: conn.window,
            compaction_line: lm2_core::turn::compact::line(&conn),
        };
        let ctx = Arc::new(Ctx {
            log: Arc::clone(session.log()),
            deliver: gated,
            shared: Mutex::new(Shared {
                title: session.meta.title.clone(),
                tally: Tally::new(&conn.label, conn.price.clone(), conn.window),
                now: Now {
                    provider: model.provider.clone(),
                    model: model.name.clone(),
                    reference: model.reference(),
                    limits,
                    effort: conn.session_effort().map(str::to_owned),
                    held: conn.effort().map(str::to_owned),
                    shown: model.provider_shown().to_owned(),
                    sees: conn.sees,
                },
                config_seen: env::config_now(),
                ..Shared::default()
            }),
            paths,
            cwd: Mutex::new(cwd),
            id: session.meta.id.clone(),
            jobs: Some(Arc::clone(&table)),
            kid,
            role: kin.role,
            turned: Mutex::new(None),
            first_effort: Mutex::new(None),
            loops,
            preset: Mutex::new(session.meta.preset.clone()),
            venue: conn.venue().map(str::to_owned),
        });
        // 派子代理照派的那一刻父会话在用的模型（`Shared::model`，同旧程序）。
        if let Some(parent) = (!memory)
            .then(|| lm2_core::agents::Parent::of(&session, &ctx.paths, &model, &ctx.cwd()))
            .flatten()
        {
            let spawner = UiSpawner::new(parent, Arc::clone(&ctx.deliver), Arc::clone(&kin.kids))
                .following(Arc::downgrade(&ctx));
            session.set_agents(Arc::new(spawner));
        }
        let (jobs, inbox) = mpsc::channel();
        jobs::hook(&ctx, &table, jobs.clone());
        // 发话、订「空了告诉我」（阶段 3 P3）；主会话另起等收件目录的线程。
        let wake = Arc::new(Mutex::new(Some(jobs.clone())));
        let upstream = ctx
            .role
            .as_ref()
            .and_then(|r| r.upstream.as_ref())
            .map(|u| (Arc::clone(&u.jobs), u.job.clone()));
        let desk = super::peers::desk_for(&ctx, upstream, Arc::clone(&wake));
        let listener = (!kid && !memory)
            .then(|| {
                let holder = (Arc::clone(&muted), session.dir().join("inbox"));
                super::peers::listen(&ctx, &desk, session.dir(), Arc::clone(&wake), holder)
            })
            .flatten();
        session.set_desk(desk);
        // 定时触发（阶段 3 P6）：主会话；子代理也有（CT-4c，2026-12-14 项目主人定：普通的、fork 的都给 `schedule_wakeup`，到点
        // 自己开下一轮），人在子会话里照旧不能 `/loop`（`loops`）。
        if loops || (kid && conn.offers(lm2_core::schedule::NAME)) {
            session.set_wakeups(Arc::new(super::looping::Wakeups {
                ctx: Arc::downgrade(&ctx),
                wake: Arc::clone(&wake),
            }));
        }
        let (ended, gone) = mpsc::channel::<()>();
        let owner = Owner::new(session, conn, Arc::clone(&ctx))
            .with_model(model)
            .with_wake(Arc::clone(&wake));
        let thread = std::thread::Builder::new()
            .name("session".into())
            .stack_size(STACK)
            .spawn(move || {
                owner.run(&inbox);
                drop(ended);
            })
            .map_err(|e| format!("session thread: {e}"))?;
        Ok(Live {
            ctx,
            jobs,
            thread: Some((thread, gone)),
            muted,
            flight,
            listener,
            wake,
        })
    }

    /// 会话线程和引擎线程共用的那一份。
    pub fn ctx(&self) -> &Arc<Ctx> {
        &self.ctx
    }

    /// 换上打开时照日志算的账（补发读到的回答一笔笔加的），交给界面。
    pub fn set_tally(&self, tally: Tally) {
        self.ctx.shared().tally = tally;
    }

    /// 这个会话的账；`fresh` 的是一份同价格、同窗口的空账（打开时照日志重算用）。
    pub fn tally(&self, fresh: bool) -> Tally {
        let tally = self.ctx.shared().tally.clone();
        if fresh { tally.emptied() } else { tally }
    }

    /// 人起的标题；没起的是空的。
    pub fn title(&self) -> String {
        self.ctx.shared().title.clone()
    }

    /// 经 `deliver` 交限额、用的模型（开好了、切回来补发以前：那时会话的闸还关着）。
    pub fn tell_model_to(&self, deliver: &Deliver) {
        tell_model(deliver, &self.ctx.now());
    }

    /// 这时用的模型（`/effort` 列档位照它）。
    pub fn reference(&self) -> String {
        self.ctx.now().reference
    }

    /// 这时的模型看得了图。
    pub fn sees(&self) -> bool {
        self.ctx.now().sees
    }

    /// 图存在哪：blob 的目录、这个会话的附件目录。
    pub fn places(&self) -> (PathBuf, PathBuf) {
        self.ctx.places()
    }

    /// 会话编号。
    pub fn id(&self) -> &str {
        &self.ctx.id
    }

    /// 日志：读回、补发照它读。
    pub fn log(&self) -> &Arc<Log> {
        &self.ctx.log
    }

    /// 关上、打开往界面交的闸（留在后台的关上）。
    pub fn mute(&self, on: bool) {
        self.muted.store(on, Ordering::SeqCst);
    }

    /// 补发完打开闸：补交刚落盘的尾行与进行中的请求推送，再开闸（BG-1）。
    pub fn open_gate(&self, deliver: &Deliver, read: usize) {
        self.flight
            .open_gate(deliver, &self.muted, &self.ctx.log, read, &self.ctx.id);
    }

    /// 正在进行、还没落盘的那一次请求的推送（切进子会话时补交，CT-9e，`viewing.rs`）。
    pub fn flight(&self) -> Arc<super::open::Flight> {
        Arc::clone(&self.flight)
    }

    /// 在忙：一轮在跑，或者有排着、还没开轮的话、还没跑的 `!` 命令。换走时在忙的留在后台接着跑（T10），闲着的关掉。
    pub fn busy(&self) -> bool {
        let shared = self.ctx.shared();
        // 交给别的窗口了的（阶段 3 P5）：会话线程已经收尾，不算在忙。
        !shared.released
            && (shared.cancel.is_some()
                || !shared.unheard.is_empty()
                || !shared.wakers.is_empty()
                || shared.deferred > 0
                || shared.switching > 0
                || self.ctx.jobs.as_ref().is_some_and(|j| j.running() > 0)
                || shared.looping.active())
    }

    /// 这个会话的「还有事在运行」（SA-1b，`activity.rs` 看着它）：测试里造的、没有任务表的没有。
    pub fn busy_mark(&self) -> Option<Arc<lm2_core::store::Busy>> {
        self.ctx.jobs.as_ref()?.busy()
    }

    /// 交给会话线程；它不在了（写日志出了大错退出了）的没处交。
    pub fn hand(&self, job: Job) {
        if self.jobs.send(job).is_err() {}
    }

    /// 有一轮在跑。
    pub fn running(&self) -> bool {
        self.ctx.shared().cancel.is_some()
    }

    /// 说一句话、交一条 `!` 命令。说的话当场落盘（回答进行中的也是：插的话，T12），叫会话线程看看要不要开一轮；前面有
    /// `!` 命令还没跑的交给会话线程照先后落。写不进去的交回原因。
    pub fn say(&self, job: Job) -> Result<(), String> {
        match job {
            Job::Say(text, images, pasted) => {
                if self.ctx.shared().deferred > 0 {
                    self.hand(Job::Say(text, images, pasted));
                    return Ok(());
                }
                match self.ctx.say_here(&text, &images, &pasted)? {
                    Some(_) => self.hand(Job::Wake),
                    None => self.hand(Job::Say(text, images, pasted)),
                }
            }
            Job::Shell(text) => {
                self.ctx.shared().deferred += 1;
                self.hand(Job::Shell(text));
            }
            other => self.hand(other),
        }
        Ok(())
    }

    /// 交一件要写日志的事（重做、清空、压缩）：办完以前说的话交给会话线程照先后落盘（同 `!` 命令）。
    pub fn hand_held(&self, job: Job) {
        self.ctx.shared().deferred += 1;
        self.hand(job);
    }

    /// 起标题（`/rename`）：交给会话线程写进 `meta.json`，写完以前记一件（[`Shared::titles`]）。
    pub fn rename(&self, title: String) {
        self.ctx.shared().titles += 1;
        if self.jobs.send(Job::Title(title)).is_err() {
            self.ctx.shared().titles -= 1;
        }
    }

    /// 停下：这一轮打断，等会话线程写完日志、`meta.json` 退出（最多等收尾的期限，`rest::wait_out`）。
    pub fn close(mut self) {
        let mut shared = self.ctx.shared();
        shared.closing = true;
        super::looping::close(&mut shared);
        // 有计划地停下（关窗口、退出）：主会话在跑的那一轮照「重启了」收，下次打开接着做（同发行版，阶段 3 P5）；子代理的照旧
        // 打断（父会话停下时它记一条 `aborted`）。
        shared.halt(!self.ctx.kid);
        drop(shared);
        // 后台任务表那一头、等收件目录的线程也拿着交给会话线程的通道：先放掉，会话线程才收得到「没人再交了」、收尾退出。
        if let Some(table) = &self.ctx.jobs {
            table.forget_notice();
        }
        drop(self.listener.take());
        *self
            .wake
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        let (jobs, _) = mpsc::channel();
        drop(std::mem::replace(&mut self.jobs, jobs));
        rest::wait_out(self.thread.take());
    }
}
