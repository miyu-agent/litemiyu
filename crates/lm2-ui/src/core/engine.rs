//! 缝下面的那一侧（阶段 2 块一的后一半 1b）：引擎线程收界面的 [`Command`]，会话由一条会话线程
//! 拥有（第四节第 1 条），回合用 `lm2_core::turn::run` 跑，回合交出的事当场变成 [`Push`](super::Push) 交给界面。旧程序这里
//! 经旧内核的事件溯源转一道（`core/engine/`、`core/push/`），新主干没有这一层；每种命令怎么回、每种推送什么时候发、带什么照
//! 旧的行为。
//!
//! 分工：
//! - 这一条（引擎线程）：开会话（第一句话时才开：读配置、备好连供应商要的，`live.rs`）；说的话当场落盘、交「落了盘」
//!   （回答进行中插的话也是，界面照序号认它、点它撤回，T12）；打断、全停、退回排着的话当场办（取消要能马上停下正在跑的命令）。
//! - 会话线程（`session.rs`）：照先后跑回合、跑 `!` 命令（T26）、撤掉一轮（T13）；回合交出的事经 `relay.rs` 变成推送。
//!
//! 块二（会话的进出，T5～T10）：列会话、删会话（`listing.rs`）；打开旧会话、只读打开坏了一行的（`open.rs`）；读回界面放掉的段、
//! 列你说的话（`reading.rs`），都照日志读成推送（`replay.rs`）。一个进程几条会话线程：换走的会话在忙就留在后台接着跑（推送关在
//! 闸后面），闲着的关掉（T10）。
//!
//! 块三（会话里的操作，T14、T15、T23～T27）：撤回、恢复、重做、清空、压缩、改名交给会话线程（`session/undo.rs`、
//! `session/ops.rs`），导出（`export.rs`）、文件修改那一页要的那几步（`reading.rs`）在这条线程上照日志读。
//!
//! 块四（模型和用量，T16～T21）：说话带图、`/model`、`/effort`、换模型、记成默认、第一句话以后取模型目录（`choose.rs`、
//! `models.rs`）。块五的命令（配置界面、预设……）照旧回「还没有接上」（`later.rs`）。对话只存一份：在日志里；引擎线程、
//! 会话线程都不另存整段对话（第四节第 3 条，红线第 7、9 条）。阶段 3：模型问人（`asking.rs`）：会话线程跑回合时停下等，界面开抽屉，答的经这条线程交过去。

mod activity;
mod asking;
mod checkup;
mod children;
mod choose;
mod export;
mod handover;
mod later;
mod listing;
mod live;
mod looping;
mod meter;
mod models;
mod now;
mod open;
mod outputs;
mod peers;
mod presets;
mod reading;
mod relay;
mod replay;
mod session;
mod viewing;

use lm2_core::mpsc;
use std::sync::Arc;

use super::{Command, Deliver, Push, Update};
pub(crate) use live::Brake;
use live::{Job, Live};
use open::View;

/// 只读打开的会话要它办事时的原因码（界面照 `refusal_hints.session_read_only` 说）。
const READ_ONLY: &str = "session_read_only";
/// 引擎线程的栈：开会话时读配置、解证书库（`Conn::new`），别的只是收发命令。
const STACK: usize = 256 * 1024;

/// 起引擎线程，交回发命令的一头、它退出时断开的那一头（从不发东西：会话收完尾、线程退出时断开，界面退出时照它等）和打断落到
/// 哪的记号（界面线程照它当场打断，`live/brake.rs`）。起不来的照「起不来」报给界面。
pub fn spawn(
    deliver: Deliver,
    language: &str,
    preset: Option<String>,
) -> (mpsc::Sender<Command>, mpsc::Receiver<()>, Arc<Brake>) {
    let (commands, inbox) = mpsc::channel::<Command>();
    let (ends, ended) = mpsc::channel::<()>();
    let not_yet = crate::later::not_yet(language, "2");
    let language = language.to_owned();
    let told = deliver.clone();
    let brake = Arc::new(Brake::default());
    let aimed = Arc::clone(&brake);
    let started = std::thread::Builder::new()
        .name("engine".into())
        .stack_size(STACK)
        .spawn(move || {
            let activity = activity::Activity::new(deliver.clone());
            let mut engine = Engine {
                activity,
                deliver,
                not_yet,
                language,
                live: None,
                parked: Vec::new(),
                view: None,
                pending: Default::default(),
                catalog_tried: Default::default(),
                told_ignored: std::cell::RefCell::new(false),
                next_preset: preset,
                default_missing: false,
                kids: children::Kids::default(),
                viewing: None,
            };
            while let Ok(command) = inbox.recv() {
                engine.handle(command);
                engine.watch();
                aimed.aim(engine.aim());
            }
            aimed.aim(None);
            // 收尾照便宜的在前（2026-11-27 帮手四十七）：先叫停各个会话在跑的那一轮（只是放下记号，不等），再整组杀掉子进程
            // （MCP 服务、后台命令；子代理停下记 `aborted`），最后等会话线程把日志落盘、写 `meta.json`。内存紧的时候子进程
            // 早一刻没了，落盘那一步就少和它们抢内存。界面那头只等到总期限（`run.rs`）。
            engine.halt();
            lm2_core::tools::stop_jobs();
            engine.close();
            for parked in std::mem::take(&mut engine.parked) {
                parked.close();
            }
            drop(ends);
        });
    if let Err(e) = started {
        told(Update::Failed(format!("engine thread: {e}")));
    }
    (commands, ended, brake)
}

/// 引擎线程记着的。
struct Engine {
    deliver: Deliver,
    /// 「还没有接上（阶段 2）」。
    not_yet: String,
    /// 界面语言（导出的 Markdown 照它写）。
    language: String,
    /// 正在说话的会话：第一句话以前、`/new` 以后没有。
    live: Option<Live>,
    /// 这个窗口里换走时还在忙、留在后台接着跑的会话（T10）。
    parked: Vec<Live>,
    /// 只读打开的会话（日志中间坏了一行）：开着它时没有正在说话的。
    view: Option<View>,
    /// 还没开会话时 `/effort`、`/model` 选的（阶段 2 块四、PK-1）：开会话时照它。
    pending: choose::Pending,
    /// 这一个进程里取过模型目录了（`choose.rs` 的 `want_catalog`）。
    catalog_tried: choose::CatalogTry,
    /// 交过「已忽略」了（一次运行只交一次）。
    told_ignored: std::cell::RefCell<bool>,
    /// 下一个新会话用的预设的名字（阶段 3 P7：`/new <名字>`、`--preset`、`--bare`）；没给的照默认预设。
    next_preset: Option<String>,
    /// 开会话时默认预设写的名字现在没有（照全部功能开了）：第一句话以后连同别的被忽略的一起提示。
    default_missing: bool,
    /// 这个窗口里的子会话（阶段 3 P1，`children.rs`）和人切进去正看着的那一个（`viewing.rs`）。
    kids: children::Kids,
    viewing: Option<(String, Arc<lm2_core::store::Log>)>,
    /// 这个窗口里有没有事在运行（SA-1b，`activity.rs`）。
    activity: Arc<activity::Activity>,
}

impl Engine {
    /// 交给界面；界面不收了的是在退出，没处可报。
    fn report(&self, update: Update) {
        if !(self.deliver)(update) {}
    }

    fn refused(&self, reason: &str) {
        self.report(Update::Refused {
            reason: Some(reason.to_owned()),
            message: reason.to_owned(),
        });
    }

    /// 正在说话的会话，还没开的当场开（照 `/model` 先选了的，PK-1）；开不成交回原因。
    fn ensure(&mut self) -> Result<&Live, String> {
        if self.live.is_none() {
            let (preset, missing) = match lm2_core::setup::Paths::from_env() {
                Ok(paths) => presets::chosen_for(&paths, self.next_preset.as_deref()),
                Err(_) => (lm2_core::presets::Chosen::Full, false),
            };
            let wanted = self.pending.model.take();
            let opened = Live::open(&self.deliver, &self.kids, &preset, wanted.as_deref())
                .map_err(|why| self.no_model(why))?;
            self.default_missing |= missing;
            self.live = Some(opened);
            self.view = None;
            self.hand_pending_effort();
        }
        self.live
            .as_ref()
            .ok_or_else(|| "session stopped".to_owned())
    }

    fn handle(&mut self, command: Command) {
        if self.view.is_some() && self.read_only(&command) {
            return;
        }
        // 切进了子会话（阶段 3 P1）：说话、打断这些交给它。
        let Some(command) = self.for_kid(command) else {
            return;
        };
        match command {
            Command::Begin => {
                if let Err(message) = self.ensure() {
                    self.report(Update::Failed(message));
                }
            }
            Command::Send {
                text,
                images,
                pasted,
            } => self.say(text, images, pasted),
            Command::Shell { text } => self.send(Job::Shell(text)),
            Command::Stop => {
                if let Some(live) = &self.live {
                    // 先停掉循环和挂着的到点继续（阶段 3 P6，同旧程序 LM-44），再打断这一轮。
                    looping::stop(live.ctx());
                    live.stop();
                }
            }
            Command::Loop(words) => self.looping(&words),
            Command::Interrupt { send, carried } => {
                if let Some(live) = &self.live {
                    live.interrupt(send, carried);
                }
            }
            Command::Withdraw(seq) => match &self.live {
                Some(live) => {
                    if let Err(reason) = live.withdraw(seq) {
                        self.refused(reason);
                    }
                }
                None => self.refused("nothing_queued"),
            },
            Command::Revert => match &self.live {
                Some(live) if live.running() => self.refused("turn_running"),
                Some(live) => live.hand(Job::Revert),
                None => self.refused("nothing_to_revert"),
            },
            Command::Title(title) => {
                if let Some(live) = &self.live {
                    live.rename(title);
                }
            }
            Command::Unrevert => match &self.live {
                Some(live) => live.hand(Job::Unrevert),
                None => self.refused("nothing_to_unrevert"),
            },
            Command::Redo { text, .. } => match &self.live {
                Some(live) if live.running() => self.report(Update::Unsent {
                    reason: Some("turn_running".to_owned()),
                    message: "turn_running".to_owned(),
                }),
                Some(live) => live.hand_held(Job::Redo(text)),
                None => self.report(Update::Unsent {
                    reason: Some("not_redoable".to_owned()),
                    message: "not_redoable".to_owned(),
                }),
            },
            Command::Clear => match &self.live {
                Some(live) if live.running() => self.refused("turn_running"),
                Some(live) => live.hand_held(Job::Clear),
                None => self.refused("nothing_to_clear"),
            },
            Command::Compact(asked) => match &self.live {
                Some(live) if live.running() => self.refused("turn_running"),
                Some(live) => live.hand_held(Job::Compact(asked)),
                None => self.refused("nothing_to_compact"),
            },
            Command::Export(id, path) => self.export(&id, &path),
            Command::Changes {
                session,
                path,
                after,
                upto,
                texts,
            } => self.changes(session, path, (after, upto), texts),
            // 栅栏（shell 集成收尾前）：交给会话的事都在会话线程上办，栅栏跟着排在它们后面（会话线程办到它时回一声：交给它的
            // 都办完了，推送都交过了，接着开的一轮也跑完了）。没有会话的引擎线程当场回。
            Command::Barrier(done) => match &self.live {
                Some(live) => live.hand(Job::Barrier(done)),
                // 等的一头不等了的没处可回。
                None => if done.send(()).is_err() {},
            },
            // 开新会话：等第一句话再开。正在说话的换下去（在忙的留在后台接着跑）。
            Command::New { preset } => {
                self.next_preset = preset;
                self.reap();
                self.leave();
            }
            Command::Presets => self.presets(),
            Command::PresetDefault(name) => self.preset_default(name),
            Command::PresetDelete(name) => self.preset_delete(name),
            Command::PresetSwitch { name, default, how } => self.preset_switch(name, default, how),
            Command::Sessions => self.list(),
            Command::View(id) => self.view(id),
            Command::Open { id, view_broken } => self.open_old(id, view_broken),
            Command::Delete(id) => self.delete(&id),
            Command::ReadBack {
                session,
                piece,
                count,
                after,
                upto,
            } => self.read_back(session, (piece, count), (after, upto)),
            Command::ToolOutput {
                session,
                piece,
                call,
                nth,
                after,
                upto,
            } => self.tool_output(session, (piece, call, nth), (after, upto)),
            Command::Spoken {
                session,
                upto,
                texts,
            } => self.spoken(session, upto, texts),
            Command::Choices => self.choices(),
            Command::Efforts(reference) => self.efforts(reference),
            Command::Effort(level) => self.set_effort(level),
            Command::Configure(reference) => self.configure(reference),
            Command::ChatDefault(reference) => self.chat_default(&reference),
            Command::EffortDefault { reference, level } => self.effort_default(&reference, level),
            // 存下的供应商列表每次列 `/model` 时现读：不用另记。
            Command::ReloadLists => {}
            // 配置界面存了（同旧程序）：开着的会话下一轮照新配置解析模型，钉着的预设再比一次。
            Command::Reconfigure => {
                live::reconfigured();
                // 正在说话的会话当场换上（后台的、子代理的在各自下一轮开始时换）。
                if let Some(live) = &self.live {
                    live.hand_switch(Job::Reconfigure);
                }
                self.tell_preset();
            }
            // shell 集成：接着说的那一句在 shell 现在的目录里办（这个进程的目录，前台起它时就在那里）。没有会话的不办。
            Command::Workspace => {
                if let (Some(live), Ok(cwd)) = (&self.live, std::env::current_dir()) {
                    live.workspace(cwd);
                }
            }
            Command::Answer {
                session,
                call,
                answer,
                images,
            } => self.answer(&session, call, answer, images),
            // 后台面板（阶段 3 P2）：读一条的输出、人停一条。没有会话的读不到、没有可停的。
            Command::JobOutput(job) => {
                let text = self.live.as_ref().and_then(|live| live.job_output(&job));
                let cleared = self
                    .live
                    .as_ref()
                    .is_some_and(|live| live.job_cleared(&job));
                self.report(Update::JobOutput { job, text, cleared });
            }
            Command::StopJob(job) => {
                // 孙辈（TR-1）主会话的表里没有：照派它的那一张停（`children.rs`）。
                if let Some(refused) = children::stop_job(self.live.as_ref(), &self.kids, &job) {
                    self.report(refused);
                }
            }
            other => {
                if let Some(update) = later::answer(other, &self.not_yet) {
                    self.report(update);
                }
            }
        }
    }

    /// `/loop`（阶段 3 P6，同旧程序 `core/engine.rs` 的 `looping`）：还没开会话的，开循环先开会话，停的当场答「没有循环」；
    /// 这个会话不认循环的（无功能的预设）照「没有这个命令」答。回执照核心的字（`core/commands/loop-*`）。
    fn looping(&mut self, words: &str) {
        let Ok(asked) = lm2_core::schedule::parse(words) else {
            self.refused("bad_params");
            return;
        };
        let off = matches!(asked, lm2_core::schedule::Asked::Off);
        if self.live.is_none() && off {
            self.report(Update::Said(looping::receipt(&asked, false)));
            return;
        }
        let loops = match self.ensure() {
            Ok(live) => live.loops(),
            Err(message) => {
                self.report(Update::Failed(message));
                return;
            }
        };
        if !loops {
            self.refused("unknown_command");
            return;
        }
        let Some(live) = &self.live else {
            return;
        };
        let stopped = live.order_loop(&asked, &looping::typed(words));
        self.report(Update::Said(looping::receipt(&asked, stopped)));
    }

    /// 只读打开着会话时要会话办的：照 `session_read_only` 拒（说的话照「没发出去」，字退回框里），交回真；别的照常办。
    fn read_only(&self, command: &Command) -> bool {
        let unsent = matches!(
            command,
            Command::Send { .. } | Command::Shell { .. } | Command::Redo { .. }
        );
        let refused = matches!(
            command,
            Command::Revert
                | Command::Unrevert
                | Command::Title(_)
                | Command::Compact(_)
                | Command::Clear
                | Command::Withdraw(_)
                | Command::Loop(_)
        );
        if unsent {
            self.report(Update::Unsent {
                reason: Some(READ_ONLY.to_owned()),
                message: READ_ONLY.to_owned(),
            });
        } else if refused {
            self.refused(READ_ONLY);
        }
        unsent || refused
    }

    /// 说一句话、跑一条 `!` 命令：还没开会话的先开，开不成的照「没发出去」报，字回到输入框。
    fn send(&mut self, job: Job) {
        let deliver = self.deliver.clone();
        match self.ensure() {
            Ok(live) => {
                if let Err(message) = live.say(job) {
                    deliver(Update::Unsent {
                        reason: None,
                        message,
                    });
                }
            }
            Err(message) => {
                deliver(Update::Unsent {
                    reason: None,
                    message,
                });
            }
        }
    }

    /// 退出时先叫停正在说话的、留在后台的会话在跑的那一轮和不开一轮的那一次请求（同 [`Live::close`] 头一件：主会话照「重启了」
    /// 收、子代理照打断），不等会话线程：等的那一步在 [`Engine::close`]。
    fn halt(&self) {
        for live in self.live.iter().chain(&self.parked) {
            live.ctx().shared().halt(!live.ctx().kid);
        }
    }

    /// 停下正在说话的会话（退出、删掉它）：这一轮打断，会话线程写完日志、`meta.json` 再退。
    fn close(&mut self) {
        if let Some(live) = self.live.take() {
            live.close();
        }
    }

    /// 换走正在说话的会话（`/new`、打开别的）：在忙的关上闸、留在后台接着跑（T10），闲着的关掉。只读打开的放下。
    fn leave(&mut self) {
        self.view = None;
        self.unview();
        let Some(live) = self.live.take() else {
            return;
        };
        if live.kept() {
            live.mute(true);
            self.parked.push(live);
        } else {
            live.close();
        }
    }

    /// 留在后台的里面闲下来了的关掉（放开锁、线程退出）。交给别的窗口了的不再记「已完成」（`activity.rs`）。
    fn reap(&mut self) {
        let (idle, busy): (Vec<Live>, Vec<Live>) = std::mem::take(&mut self.parked)
            .into_iter()
            .partition(|l| !l.kept());
        self.parked = busy;
        for live in idle {
            if live.ctx().shared().released {
                self.activity.forget(live.id());
            }
            live.close();
        }
    }
}

/// 交一条推送；界面不收了的是在退出。
fn push(deliver: &Deliver, push: Push) {
    if !deliver(Update::Push(push)) {}
}

/// 测试用：照日志的几行（各带行号，从 0 数）读成推送，同读回、补发（`replay.rs`，读完不收尾）；`light` 的同列你说的话。
#[cfg(test)]
pub(crate) fn replay_lines<'a>(
    lines: impl IntoIterator<Item = (usize, &'a [u8])>,
    light: bool,
) -> Vec<Push> {
    let mut replay = replay::Replay::new(light);
    let mut out = Vec::new();
    for (i, line) in lines {
        let rec = lm2_core::record::Record::parse(line, light).expect("测试造的记录读得懂");
        replay.read(i, rec, &mut out);
    }
    replay.finish(false, &mut out);
    out
}
