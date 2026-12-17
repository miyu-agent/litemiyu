//! 跑子会话的那一头（`ask`、ACP 用，阶段 3 P1；全屏界面的子会话走界面自己的会话线程）：一个子代理一条线程，拥有子会话，
//! 跑父会话交来的那一句开的回合，它自己的后台命令、子代理报回来叫醒它的接着跑；每一轮结束照 [`Duty`] 看该不该向上报。
//! 停（父会话的任务表停它、会话停下）：这一轮打断，它派的一起停，线程退出、放开锁。
//!
//! 报完了、闲着的歇下（2026-11-28 帮手七十五，审计第一批第 3 条：原来一直开着到父会话停下，每个留一条线程、锁和日志的描述符、
//! 一份连供应商要的）：线程收尾退出，那几样放掉，只记着叫起来要的（[`Resting`]）。父会话给它留言时照日志叫起来：重开会话、照派
//! 它时的做法备连供应商要的、换回照日志重建不出来的那一样（`turn::Carried`），起新的线程接着跑。歇下和留言在同一把锁
//! （[`Handle`] 的 `life`）里错开。

use crate::mpsc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::{Duty, NotSpawned, Order, Parent, Prepared, Spawn, Spawned, Upstream, prepare};
use crate::jobs::AgentLink;
use crate::store::{Log, Session};
use crate::turn::{self, Cancel, Carried, Conn, Limits};

/// 子会话线程的栈：发请求、跑工具都在它上面（同全屏界面的会话线程）。
const STACK: usize = 512 * 1024;

/// 照一个会话派子代理、跑在这个进程里的线程上（[`Spawn`]）。
pub struct Spawner {
    parent: Parent,
}

impl Spawner {
    pub fn new(parent: Parent) -> Spawner {
        Spawner { parent }
    }
}

/// 交给子会话线程的。
enum Msg {
    /// 日志里有了要听的（回报、父会话的留言）：看一眼。
    Wake,
    /// 停下：这一轮打断，退出。
    Stop,
}

/// 一个子代理一直不变的几样：数据在哪、模型、往哪儿报、一轮最多请求几次、工作目录、它和父会话的编号。
struct Kin {
    paths: crate::setup::Paths,
    model: crate::setup::Model,
    upstream: Upstream,
    steps: u32,
    cwd: std::path::PathBuf,
    id: String,
    parent: String,
}

/// 醒着（它开着的日志）、歇下了（叫起来要的）、叫不起来了。
enum Life {
    Awake(Arc<Log>),
    Asleep(Box<Resting>),
    Gone,
}

/// 歇下的子代理叫起来要的：欠着的回报的样子、会话自己定的思考强度、照日志重建不出来的那两样。
struct Resting {
    duty: Duty,
    effort: Option<String>,
    carried: Carried,
}

/// 停一个子会话要的：叫它停的口子、在跑的这一轮的取消、停没停、它的线程、醒没醒。
#[derive(Clone)]
struct Handle {
    tx: Arc<Mutex<mpsc::Sender<Msg>>>,
    cancel: Arc<Mutex<Option<Cancel>>>,
    stopped: Arc<AtomicBool>,
    thread: Arc<Mutex<Option<Thread>>>,
    /// 父会话留的言落在日志的第几行（从 1 数），还没被哪一次请求带上。
    told: Arc<Mutex<Vec<u64>>>,
    /// 它这一刻在做什么（XM-1，父会话的 `jobs` 照它写）。
    pulse: Arc<crate::jobs::Pulse>,
    life: Arc<Mutex<Life>>,
    kin: Arc<Kin>,
    /// 它定的下一次醒来（CT-4c，[`super::wakeup`]）：醒着的那条线程开的时候备好，停它时当场取消。
    timer: Arc<Mutex<Option<Arc<super::wakeup::Timer>>>>,
}

/// 子会话的那条线程（TS-2）：句柄（歇下时它自己放手，退出时栈就拆掉；没歇下的还在）、它收完尾（[`run`] 交回，会话、日志、
/// 连接都放掉以后）时放下的那一头、它的编号（停它的是不是它自己的线程）。
struct Thread {
    handle: Option<std::thread::JoinHandle<()>>,
    gone: mpsc::Receiver<()>,
    id: std::thread::ThreadId,
}

impl Thread {
    /// 起一条子会话线程：`body` 跑完放下 `gone` 的那一头。
    fn spawn(body: impl FnOnce() + Send + 'static) -> std::io::Result<Thread> {
        let (ended, gone) = mpsc::channel::<()>();
        let handle = std::thread::Builder::new()
            .name("subagent".into())
            .stack_size(STACK)
            .spawn(move || {
                body();
                drop(ended);
            })?;
        let id = handle.thread().id();
        Ok(Thread {
            handle: Some(handle),
            gone,
            id,
        })
    }

    /// 等它收完尾（没有期限，同原来的 `join`）；句柄还在的（没歇下）再 join 一次。
    fn wait(self) {
        let _ = self.gone.recv();
        if let Some(handle) = self.handle {
            let _ = handle.join();
        }
    }
}

impl Handle {
    /// 停下：这一轮打断，等线程退出（停它的就是它自己的线程的不等）。歇下了的等那条线程收完尾。
    fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        // 定着的下一次一起取消（CT-4c）：停了以后不再醒来、不再发请求。
        if let Some(timer) = locked(&self.timer).take() {
            timer.cancel();
        }
        if let Some(c) = locked(&self.cancel).as_ref() {
            c.cancel();
        }
        let _ = locked(&self.tx).send(Msg::Stop);
        let thread = locked(&self.thread).take();
        if let Some(t) = thread
            && t.id != std::thread::current().id()
        {
            t.wait();
        }
    }

    /// 父会话给它留言（`send_message`）：写进它的日志、叫它看一眼；歇下了的先叫起来。停了的、叫不起来的交回假。
    fn tell(&self, text: &str) -> bool {
        if self.stopped.load(Ordering::SeqCst) {
            return false;
        }
        let line = crate::record::user_from(text, None, &self.kin.parent, None);
        let mut life = locked(&self.life);
        match std::mem::replace(&mut *life, Life::Gone) {
            Life::Awake(log) => {
                let told = match log.append(&line) {
                    Ok(at) => {
                        locked(&self.told).push(at as u64 + 1);
                        self.pulse.told(at as u64 + 1);
                        locked(&self.tx).send(Msg::Wake).is_ok()
                    }
                    Err(_) => false,
                };
                *life = Life::Awake(log);
                told
            }
            Life::Asleep(resting) => match self.wake(*resting, &line) {
                Some(log) => {
                    *life = Life::Awake(log);
                    true
                }
                None => false,
            },
            Life::Gone => false,
        }
    }

    /// 叫起歇下的（拿着 `life` 的锁）：等那条线程收完尾、照日志重开、写进留言 `line`，起新的线程。交回它开着的日志。
    fn wake(&self, resting: Resting, line: &[u8]) -> Option<Arc<Log>> {
        if let Some(old) = locked(&self.thread).take() {
            old.wait();
        }
        let kin = &self.kin;
        let session = crate::store::reopen_child(&kin.paths.data, &kin.id).ok()?;
        let mut conn = Conn::new(&kin.paths, &kin.model).ok()?;
        if resting.effort.is_some() {
            conn.set_effort(resting.effort);
        }
        if session.meta.preset != crate::presets::Chosen::Full {
            conn.set_preset(session.meta.preset.clone());
        }
        super::as_kid(&mut conn, &session.meta);
        conn.carry_on(resting.carried);
        let at = session.log().append(line).ok()?;
        locked(&self.told).push(at as u64 + 1);
        self.pulse.told(at as u64 + 1);
        let log = Arc::clone(session.log());
        let (tx, rx) = mpsc::channel();
        *locked(&self.tx) = tx;
        let handle = self.clone();
        let duty = resting.duty;
        let thread =
            Thread::spawn(move || run(handle, (session, conn), (None, duty, String::new()), &rx))
                .ok()?;
        *locked(&self.thread) = Some(thread);
        Some(log)
    }

    /// 它的日志：醒着的是开着的那一份，歇下了的照盘上现读一份。
    fn log(&self) -> Option<Arc<Log>> {
        if let Life::Awake(log) = &*locked(&self.life) {
            return Some(Arc::clone(log));
        }
        crate::store::peek(&self.kin.paths.data, &self.kin.id)
            .ok()
            .map(Arc::new)
    }
}

impl Spawn for Spawner {
    fn spawn(&self, order: &Order<'_>, call: &str) -> Result<Spawned, NotSpawned> {
        let prepared = prepare(&self.parent, order, call)?;
        let session_id = prepared.session.meta.id.clone();
        let job = prepared.job.clone();
        let (tx, rx) = mpsc::channel();
        let handle = Handle {
            tx: Arc::new(Mutex::new(tx)),
            cancel: Arc::default(),
            stopped: Arc::new(AtomicBool::new(false)),
            thread: Arc::default(),
            told: Arc::default(),
            pulse: Arc::default(),
            life: Arc::new(Mutex::new(Life::Awake(Arc::clone(prepared.session.log())))),
            timer: Arc::default(),
            kin: Arc::new(Kin {
                paths: self.parent.paths.clone(),
                model: prepared.model.clone(),
                upstream: Upstream {
                    jobs: Arc::clone(&self.parent.jobs),
                    job: job.clone(),
                },
                steps: prepared.steps,
                cwd: prepared.cwd.clone(),
                id: session_id.clone(),
                parent: self.parent.session.clone(),
            }),
        };
        let (stopper, teller, looker) = (handle.clone(), handle.clone(), handle.clone());
        self.parent.jobs.add_agent(
            &job,
            order.description,
            call,
            AgentLink {
                session: session_id.clone(),
                log: Box::new(move || looker.log()),
                stop: Box::new(move || stopper.stop()),
                tell: Box::new(move |text| teller.tell(text)),
                pulse: Arc::clone(&handle.pulse),
            },
        );
        let Prepared {
            session,
            conn,
            first,
            text,
            ..
        } = prepared;
        handle.pulse.told(first);
        let runner = handle.clone();
        let thread = Thread::spawn(move || {
            run(
                runner,
                (session, conn),
                (Some(first), Duty::default(), text),
                &rx,
            );
        })
        .map_err(|_| NotSpawned::Failed)?;
        *locked(&handle.thread) = Some(thread);
        Ok(Spawned {
            job,
            session: session_id,
        })
    }

    fn forked(&self) -> bool {
        self.parent.forked
    }
}

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 报完了、什么都没在跑、没派过子代理（歇下时任务表跟着关，它们就叫不着了）、没有要叫醒它的、没定着下一次醒来（CT-4c）。
fn restful(
    duty: &Duty,
    jobs: &crate::jobs::Jobs,
    woke: &Mutex<Vec<u64>>,
    timer: &super::wakeup::Timer,
) -> bool {
    !duty.owes()
        && jobs.running() == 0
        && !jobs.has_agents()
        && locked(woke).is_empty()
        && !timer.pending()
}

/// 子会话线程：`first` 是交代那一句（叫起来的没有：留言记在 `told` 里），`duty` 是欠着的回报的样子，`text` 是交代的字（列表里
/// 的开头照它写）。报完了、闲着的歇下（[`Resting`]）。
fn run(
    handle: Handle,
    (mut session, conn): (Session, Conn),
    (first, mut duty, text): (Option<u64>, Duty, String),
    inbox: &mpsc::Receiver<Msg>,
) {
    let kin = Arc::clone(&handle.kin);
    let jobs = session.attach_jobs(Some(kin.paths.config_file()));
    // 它的后台命令、子代理报回来：会叫醒它的记下，叫它看一眼。
    let woke: Arc<Mutex<Vec<u64>>> = Arc::default();
    {
        let woke = Arc::clone(&woke);
        let tx = locked(&handle.tx).clone();
        jobs.on_notice(Arc::new(move |n| {
            if n.wakes {
                locked(&woke).push(n.seq);
            }
            let _ = tx.send(Msg::Wake);
        }));
    }
    // 自己的通道（CT-1，`crate::door`）：它起的命令只连得到它，允许的命令照它自己的工具（裁过的）。交进来一问时叫醒它
    // （不算数的发送端：不拖住收尾）。
    let knock = locked(&handle.tx).downgrade();
    session.open_door(Arc::new(move || {
        let _ = knock.send(Msg::Wake);
    }));
    if let Some(parent) = Parent::of(&session, &kin.paths, &kin.model, &kin.cwd) {
        session.set_agents(Arc::new(Spawner::new(parent)));
    }
    // 给父会话留言（`send_message` 写 `parent`，阶段 3 P1）。
    let desk = crate::peers::desk::Desk::logged(
        Arc::clone(session.log()),
        kin.paths.data.clone(),
        session.meta.id.clone(),
        Some((Arc::clone(&kin.upstream.jobs), kin.upstream.job.clone())),
    );
    session.set_desk(Arc::new(desk));
    // 定时醒来（CT-4c）：到点那一句落了盘，同后台命令的回报记进会叫醒它的、叫它看一眼（不算数的发送端：不拖住收尾）。
    let timer = {
        let woke = Arc::clone(&woke);
        let knock = locked(&handle.tx).downgrade();
        super::wakeup::Timer::new(
            Arc::clone(session.log()),
            Box::new(move |seq| {
                locked(&woke).push(seq);
                let _ = knock.send(Msg::Wake);
            }),
        )
    };
    session.set_wakeups(Arc::new(super::wakeup::Port(Arc::clone(&timer))));
    *locked(&handle.timer) = Some(Arc::clone(&timer));
    if handle.stopped.load(Ordering::SeqCst) {
        timer.cancel();
    }
    if first.is_some() {
        duty.from_parent();
    }
    let mut due: Vec<u64> = first.into_iter().collect();
    loop {
        if handle.stopped.load(Ordering::SeqCst) {
            break;
        }
        // 经通道排着的调用（后台命令里发起的）：闲着时办掉。
        crate::turn::inner::serve(
            &mut session,
            &conn,
            &kin.cwd,
            &|| handle.stopped.load(Ordering::SeqCst),
            &mut |_| {},
        );
        due.extend(locked(&woke).drain(..));
        let told: Vec<u64> = locked(&handle.told).drain(..).collect();
        if !told.is_empty() {
            duty.from_parent();
            due.extend(told);
        }
        if due.is_empty() {
            // 压着的那一份（CT-21 甲法）：在跑的都没了、也没有叫醒它的（结束时不叫醒的命令），补交最后那一轮的回答。
            if duty.held()
                && jobs.agents_running() + jobs.commands_running() + locked(&woke).len() == 0
                && let Some(report) = duty.take(0)
            {
                kin.upstream.jobs.agent_reported(&kin.upstream.job, &report);
            }
            // 该歇下的在 `life` 的锁里再看一眼：没有留言、没有交来的就歇下。
            if restful(&duty, &jobs, &woke, &timer) {
                let mut life = locked(&handle.life);
                let quiet =
                    locked(&handle.told).is_empty() && !handle.stopped.load(Ordering::SeqCst);
                match inbox.try_recv() {
                    Err(mpsc::TryRecvError::Empty) if quiet => {
                        *life = Life::Asleep(Box::new(Resting {
                            duty: std::mem::take(&mut duty),
                            effort: conn.session_effort().map(str::to_owned),
                            carried: conn.carried(),
                        }));
                        // 自己的句柄放手（TS-2）：退出时栈就拆掉；叫起来、停它时照收完尾放下的那一头等（[`Thread::wait`]）。
                        if let Some(t) = locked(&handle.thread).as_mut()
                            && t.id == std::thread::current().id()
                        {
                            t.handle = None;
                        }
                        break;
                    }
                    Ok(Msg::Stop) | Err(mpsc::TryRecvError::Disconnected) => break,
                    _ => continue,
                }
            }
            match inbox.recv() {
                Ok(Msg::Wake) => continue,
                Ok(Msg::Stop) | Err(_) => break,
            }
        }
        due.clear();
        let cancel = Cancel::new();
        *locked(&handle.cancel) = Some(cancel.clone());
        if handle.stopped.load(Ordering::SeqCst) {
            break;
        }
        duty.started();
        session.mark_busy(true);
        let limits = Limits {
            max_steps: Some(kin.steps),
            timeout: None,
        };
        let outcome = turn::run(
            &mut session,
            &conn,
            &kin.cwd,
            None,
            &limits,
            &cancel,
            &mut |e| {
                // 父会话的 `jobs` 照它写这一刻在做什么（XM-1）。
                handle.pulse.event(&e);
                match e {
                    turn::Event::Replied { reply, .. } => duty.replied(&reply.text),
                    turn::Event::Request { seen, .. } => {
                        locked(&woke).retain(|&s| s > seen);
                        let mut told = locked(&handle.told);
                        if told.iter().any(|&s| s <= seen) {
                            duty.from_parent();
                        }
                        told.retain(|&s| s > seen);
                    }
                    _ => {}
                }
            },
        );
        *locked(&handle.cancel) = None;
        handle.pulse.ended();
        session.mark_busy(false);
        session.meta.turns += 1;
        if session.meta.preview.is_empty() {
            session.meta.preview = crate::store::preview(&text);
        }
        let _ = session.save_meta();
        duty.ended(outcome.end);
        // 这一轮给父会话留了言、还没等到回复的照「等回复」报（CT-3）。
        if kin.upstream.jobs.agent_asked(&kin.upstream.job) {
            duty.asked();
        }
        // 这一轮结束时还定着下一次醒来的照「定时」报（CT-4c）。
        if timer.pending() {
            duty.scheduled();
        }
        // 还在跑的子代理，加上已经交来、还没进过这一轮请求的回报（叫醒它的记号还在 `woke` 里）：下一层比它先说完、回报在这一轮
        // 结束以前到的，要接着答一轮看过它再报。原来只数还在跑的，这时报上去的是派出去以后那句话，真正的结果丢了（CI-4）。
        // 在等模型回答时排着的经通道来的调用先办掉（CT-3）：后台跑的 `tool agent` 这时才派得出去，派出去了才算在跑的子代理（下一
        // 行）。不先办的话，放在后台派了子代理、接着说完这一轮的子代理，会先把派出去以后那句话报上去。
        crate::turn::inner::serve(
            &mut session,
            &conn,
            &kin.cwd,
            &|| handle.stopped.load(Ordering::SeqCst),
            &mut |_| {},
        );
        // 自己放到后台的命令还在跑的也等（CT-21 甲法）：命令结束叫醒它、它看过结果再答的那一轮才是交上去的报告。
        let waiting = jobs.agents_running() + jobs.commands_running() + locked(&woke).len();
        if let Some(report) = duty.take(waiting) {
            kin.upstream.jobs.agent_reported(&kin.upstream.job, &report);
        }
    }
    // 停下、歇下：定着的下一次取消（歇下的没定着），句柄里那一份放掉（它拿着日志：歇下的要把日志放掉），它派的、它的后台命令
    // 一起停（各记一条，不叫醒），写 `meta.json`。
    timer.cancel();
    {
        let mut kept = locked(&handle.timer);
        if kept.as_ref().is_some_and(|t| Arc::ptr_eq(t, &timer)) {
            *kept = None;
        }
    }
    drop(timer);
    jobs.forget_notice();
    jobs.close();
    let _ = session.save_meta();
}
