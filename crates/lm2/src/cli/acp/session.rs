//! 一个 ACP 会话：一条会话线程（一个会话一条线程）拥有它（日志、`meta.json`、锁、连供应商要的），照先后办主线程
//! 交来的事（[`Job`]）：回开会话的请求（载入的先重放）、说一句（跑一个回合，回合交出的事当场报给编辑器）、斜杠命令、换模型和
//! 思考程度（`choose.rs`）。
//! 它办完的请求由它自己回，回合里要问人的由它自己问、在它上面等。主线程只记每个会话在不在忙、怎么取消（[`State`]）。
//!
//! 不另存对话：要的字都在日志里（第四节第 3 条）；花了多少也照日志算（核心的 `price::bill`，SU-3），不另记账。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub(super) mod answers;
mod choose;
mod cost;
#[cfg(target_os = "android")]
pub(super) mod facts;
#[cfg(target_os = "android")]
pub(super) mod jobs;
#[cfg(target_os = "android")]
pub(super) mod looping;
#[cfg(target_os = "android")]
pub(super) mod peers;
mod timer;
// 会话里换预设（帮手一百一十四）。
#[cfg(target_os = "android")]
pub(super) mod preset;
mod slash;
mod woke;
#[cfg(target_os = "android")]
pub(super) mod woken;

pub use woke::wake_on;

use lm2_core::attach::{self, Source};
use lm2_core::setup::Paths;
use lm2_core::store::{self, Session};
use lm2_core::turn::{self, Cancel, Conn, End, Limits, compact};
use lm2_core::{prompt, record};
use lm2_ui::json::Value;

use super::compaction::Compactions;
use super::handle::Kept;
use super::pages::{Want, paged};
use super::rpc::{self, Rpc, obj, put};
use super::said::{Picture, Slash};
use super::wire::Wire;
use crate::cli::ask::steps::Human;
use crate::cli::words::Words;

/// 几个会话共用的：标准输出、界面的字、步骤的标题，编辑器握手时声明的：显示提示（`notice`）、显示压缩（`compaction_update`）。
pub struct Ctx {
    pub rpc: Rpc,
    pub words: Words,
    pub human: Human,
    pub notices: AtomicBool,
    pub compaction: AtomicBool,
    /// 用量明细写字要的终端界面的字（`usage.rs`，只在 Android 上；编进程序的读不懂的是 `None`，不报明细）。
    #[cfg(target_os = "android")]
    pub usage: Option<Arc<lm2_ui::remote::usage::Words>>,
}

/// 主线程和会话线程都看的：在不在忙（有一句在答）、在答的是哪个请求（`$/cancel_request` 照它认）、这一句怎么取消。
#[derive(Default)]
pub struct State {
    pub busy: bool,
    pub prompt: Option<Value>,
    pub cancel: Option<Cancel>,
    /// 最近一次请求带上了日志的前几行：之后落盘的回报才叫醒她开一轮（[`Job::Woke`]）。
    pub heard: u64,
    /// 正在歇下（LM-24，`handle.rs`）：这时落盘的回报不开一轮，记在 `missed`，叫起来以后再交（[`Job::Woke`]）。
    pub resting: bool,
    pub missed: Option<u64>,
    /// 在跑的这一轮是回报叫醒的（`session/woke.rs`），不是编辑器说的一句。
    pub woken: bool,
    /// 这一轮在跑时编辑器说的一句排在它后面（CT-9j，同全屏）：那一句的取消。`prompt` 是那一句的请求；叫醒的那一轮跑完，它
    /// 换成 `cancel`、会话照旧在忙，接着答这一句。
    pub queued: Option<Cancel>,
    /// 定时器到点、会话闲着时拼环境块要的（CT-14，`session/timer.rs`）。
    pub seen: timer::Seen,
    /// 全部停下（`session/jobs.rs` 的 `stop_all`，只在 Android 上）：日志的前几行里落的回报不叫醒她；停着的时候是 `u64::MAX`。
    #[cfg(target_os = "android")]
    pub hushed: u64,
    /// 等收件目录的线程（`session/peers.rs`，只在 Android 上；没有的，说一句时顺带收）。
    #[cfg(target_os = "android")]
    pub listener: Option<lm2_core::peers::Listener>,
}

/// 开会话的是哪一种请求。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum How {
    New,
    Load,
    Resume,
}

/// 交给会话线程的事，照先后办。每一样都带着要回的那个请求的编号。
pub enum Job {
    /// 开好了：回 `session/new`、`session/load`（先重放；带了 `replay` 的只重放最近一段，PG-1）、`session/resume`。
    Opened(Value, How, Option<Want>),
    /// 已经开在这条连接上的又载入一次（`replay` 的重放一遍，带了 `replay` 的只重放最近一段）、接上一次：照样回。
    Again(Value, bool, Option<Want>),
    /// 取一段、列你说的话（PG-1，`pages.rs`）：还没建每轮起点小表的（歇下又叫起来的、没带 `replay` 打开的）先建好再回；
    /// 末一格是「列你说的话」。
    Pages(Value, Value, bool),
    /// 说一句（附的图）。
    Prompt(Value, String, Vec<Picture>),
    /// 斜杠命令（`/compact` 带着对摘要的要求）。
    Slash(Value, Slash, Option<String>),
    /// 换模型（`session/set_config_option` 的 `model`）。
    SetModel(Value, String),
    /// 换思考程度（`session/set_config_option` 的 `effort`）。
    SetEffort(Value, String),
    /// 后台命令、子代理的回报、定时醒来的那一句（CT-14）落了盘、会叫醒她（日志的第几行，从 1 数）：闲着、还没带上的开一轮。
    Woke(u64),
    /// 经通道交进来一问（CT-1）：闲着的当场办（[`Owner::serve_door`]）。
    Door,
    /// 歇下以后照日志重开好了（LM-24）：不回请求、不重放，照开会话时那样把 MCP 服务备上（带 `replay` 载入过的另重建小表，PG-1）。
    Rewoken,
    /// 换预设（`session/preset.rs`，只在 Android 上）：换成哪个、要不要记成默认、要不要先问。
    #[cfg(target_os = "android")]
    Preset(Value, Box<lm2_core::presets::Chosen>, bool, bool),
    /// 撤回到这一轮（`None` 是最后一轮，`undo.rs`，只在 Android 上）。
    #[cfg(target_os = "android")]
    Undo(Value, Option<u64>),
    /// 恢复最近一次撤回（`undo.rs`，只在 Android 上）。
    #[cfg(target_os = "android")]
    Restore(Value),
    /// 改名、去掉标题（`rename.rs`，只在 Android 上）。
    #[cfg(target_os = "android")]
    Rename(Value, Option<String>),
}

/// 会话线程拿着的。
pub struct Owner {
    pub id: String,
    pub session: Session,
    pub conn: Conn,
    pub paths: Paths,
    pub cwd: PathBuf,
    pub ctx: Arc<Ctx>,
    pub state: Arc<Mutex<State>>,
    /// 现在用的模型的引用（`供应商/模型`）。
    pub model: String,
    /// 上一次报给编辑器的账：一样的不再报。
    pub billed: Option<Value>,
    /// 编辑器带来的 MCP 服务没接上的那几条话：开好会话以后报成 `notice`（编辑器声明了的）。
    pub notices: Vec<String>,
    /// 最近一次是带 `replay` 载入的（PG-1）：现场更新带轮号，歇下又叫起来时照它重建每轮起点小表。
    pub paged: bool,
    /// 用量明细的账（`usage.rs`，只在 Android 上）。
    #[cfg(target_os = "android")]
    pub book: Option<std::cell::RefCell<lm2_ui::remote::usage::Book>>,
    /// 下一条 `usage_update` 带的这一轮的明细。
    #[cfg(target_os = "android")]
    pub turn: Option<Value>,
    /// 连供应商要的照哪一代模型目录备的（`session/facts.rs`，只在 Android 上）。
    #[cfg(target_os = "android")]
    pub facts: facts::Held,
    /// 会叫醒她、还没被哪一轮带上的回报（`session/woken.rs`，只在 Android 上）：落盘的那一刻由任务表的回调直接记上，不经会话
    /// 线程排队（叫醒的一轮开始时，排在它后面还没办的几条也要算进叫醒它的，2026-12-05 帮手八十六）。
    #[cfg(target_os = "android")]
    pub reports: Arc<Mutex<Vec<woken::Told>>>,
}

/// 锁着看 [`State`]（拿着锁的一方不会在锁里出错退出，中毒了照样用）。
pub fn state(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Owner {
    /// 一件件办，主线程放下发的一头（关掉、退出、歇下）就收尾退出：写 `meta.json`，锁跟着会话放掉。交回歇下要留的那一份
    /// （[`Kept`]）。
    pub fn run(mut self, inbox: &lm2_core::mpsc::Receiver<Job>) -> Kept {
        while let Ok(job) = inbox.recv() {
            #[cfg(target_os = "android")]
            self.before(&job);
            match job {
                Job::Opened(request, how, want) => self.opened(&request, how, want),
                Job::Again(request, again, want) => self.again(&request, again, want),
                Job::Pages(request, params, spoken) => self.pages(&request, &params, spoken),
                Job::Prompt(request, text, images) => self.prompt(&request, &text, images),
                Job::Slash(request, slash, asked) => self.slash(&request, slash, asked.as_deref()),
                Job::SetModel(request, reference) => self.set_model(&request, &reference),
                Job::SetEffort(request, level) => self.set_effort(&request, &level),
                Job::Woke(seq) => self.woke(seq),
                Job::Rewoken => self.rewoken(),
                Job::Door => {}
                #[cfg(target_os = "android")]
                Job::Preset(request, to, default, ask) => self.preset(&request, *to, default, ask),
                #[cfg(target_os = "android")]
                Job::Undo(request, turn) => self.undo(&request, turn),
                #[cfg(target_os = "android")]
                Job::Restore(request) => self.restore(&request),
                #[cfg(target_os = "android")]
                Job::Rename(request, title) => self.rename(&request, title),
            }
            // 经通道排着的调用（CT-1）：闲着时办掉（后台命令里发起的）。
            self.serve_door();
            self.note_seen();
        }
        // 订着等这个会话空下来的各回一封「关了」（`session/peers.rs`，只在 Android 上）。
        #[cfg(target_os = "android")]
        self.peers_closed();
        let _ = self.session.save_meta();
        Kept {
            billed: self.billed.take(),
            carried: self.conn.carried(),
            paged: self.paged,
            #[cfg(target_os = "android")]
            book: self.book.take().map(Box::new),
        }
    }

    /// 闲着时办掉经通道排着的调用（CT-1，`lm2_core::turn::inner`）。命令那一头被杀时内层跟着停下。每一次照原生的一步报给编辑器
    /// （CT-5，[`super::wire::Idle`]）。
    fn serve_door(&mut self) {
        if self.session.door().is_some() {
            let ctx = Arc::clone(&self.ctx);
            let mut idle = super::wire::Idle {
                rpc: &ctx.rpc,
                session: &self.id,
                cwd: &self.cwd,
                human: &ctx.human,
                line: self.session.len(),
                steps: Vec::new(),
            };
            lm2_core::turn::inner::serve(
                &mut self.session,
                &self.conn,
                &self.cwd,
                &|| false,
                &mut |e| idle.event(e),
            );
        }
    }

    fn rpc(&self) -> &Rpc {
        &self.ctx.rpc
    }

    fn words(&self) -> &Words {
        &self.ctx.words
    }

    /// 开好了：照配置和编辑器带来的读 MCP 服务（没有缓存的在后台起一次、列工具，第一句话时工具就在：同旧程序在开会话时
    /// 起），载入的先重放，回请求（带配置项，新建的带会话编号），再告诉编辑器认哪几条斜杠命令、没接上的 MCP 服务。
    fn opened(&mut self, request: &Value, how: How, want: Option<Want>) {
        self.conn.refresh_mcp();
        let history = self.first_replay(how, want);
        let mut result = obj([("configOptions", self.config_options())]);
        if how == How::New {
            put(&mut result, "sessionId", self.id.as_str().into());
        }
        if let Some(history) = history {
            put(&mut result, "_meta", paged(history));
        }
        #[cfg(target_os = "android")]
        self.preset_shown(&mut result);
        self.rpc().result(request, result);
        self.commands_shown();
        let notices = std::mem::take(&mut self.notices);
        if self.ctx.notices.load(Ordering::SeqCst) {
            for line in &notices {
                super::servers::notice(self.rpc(), &self.id, "warning", line);
            }
        }
        // 开好就报一次这时的账（重开的会话应用照它画累计、上下文），开着循环的补发一条它这时的样子。重放过的，都发出去以后把
        // 读日志、做报文空出来的还给系统（AD-96，`lm2-macmem` 的 `purge`）。
        #[cfg(target_os = "android")]
        {
            self.usage();
            self.loop_shown();
            if how != How::New {
                lm2_macmem::purge();
            }
        }
    }

    /// 已经开在这条连接上的再载入一次（编辑器重画一个对话时会这样）：照日志重放一遍就回；接上的直接回。Android 上另补报一次命令
    /// （帮手一百零四：应用没在这条连接上收到过这个会话的命令时，比如核心自己叫醒、应用内存里没有的会话，载入以后就有），再补发
    /// 循环的样子。
    fn again(&mut self, request: &Value, replayed: bool, want: Option<Want>) {
        let history = self.replay_again(replayed, want);
        let mut result = obj([("configOptions", self.config_options())]);
        if let Some(history) = history {
            put(&mut result, "_meta", paged(history));
        }
        #[cfg(target_os = "android")]
        self.preset_shown(&mut result);
        self.rpc().result(request, result);
        #[cfg(target_os = "android")]
        {
            self.commands_shown();
            self.loop_shown();
            if replayed {
                lm2_macmem::purge();
            }
        }
    }

    /// 这一句答完了：不忙了，再回请求（先放开，编辑器收到回答马上说下一句也不会碰上「还在忙」）。
    fn finish(&self, request: &Value, answer: Result<Value, (i64, String, Option<Value>)>) {
        {
            let mut s = state(&self.state);
            s.busy = false;
            s.prompt = None;
            s.cancel = None;
        }
        match answer {
            Ok(result) => self.rpc().result(request, result),
            Err((code, message, data)) => self.rpc().error(request, code, &message, data),
        }
    }

    /// 这一句的取消（主线程交事之前放好的）。
    fn cancel(&self) -> Cancel {
        state(&self.state).cancel.clone().unwrap_or_default()
    }

    /// 说一句：附的图先存好（有一张附不上的整句不发），跑一个回合，回停下的原因；接着报这时上下文的用量。
    fn prompt(&mut self, request: &Value, text: &str, images: Vec<Picture>) {
        let cancel = self.cancel();
        let blobs = self.paths.data.join("blobs");
        let attachments = store::root(&self.paths.data)
            .join(&self.id)
            .join("attachments");
        let mut stored = Vec::with_capacity(images.len());
        for p in &images {
            match attach::store(&blobs, &attachments, &p.name, Source::Held(&p.bytes), true) {
                Ok(image) => stored.push(image),
                Err(e) => {
                    let message = self.words().say("unsent", &[("reason", e.code())]);
                    return self.finish(request, Err((rpc::INTERNAL, message, None)));
                }
            }
        }
        drop(images);
        // 开一个回合的这一句前面带变了的几块（头一句四块都带，同发行版每个回合开始查一遍）。
        let mut context = {
            let name = self.model.split_once('/').map_or("", |(_, name)| name);
            prompt::facts(
                self.session.log(),
                &prompt::Identity {
                    cwd: &self.cwd,
                    session: &self.id,
                    provider: &self.conn.provider_shown,
                    model: name,
                    effort: self.conn.effort(),
                    paths: &self.paths,
                    model_after: false,
                    preset: self.conn.preset(),
                    venue: self.conn.venue(),
                    mcp: None,
                },
            )
        };
        // 没开着时、两句之间别的会话发来的话（M-21）：排在这一句前面进日志（ACP 不起等收件目录的线程）。
        #[cfg(not(target_os = "android"))]
        lm2_core::peers::receive_held(&self.session, &mut context);
        #[cfg(target_os = "android")]
        if state(&self.state).listener.is_none() {
            lm2_core::peers::receive_held(&self.session, &mut context);
        }
        let user = record::user_with(text, context.as_deref(), None, &stored);
        // 人敲 `/loop` 开的：这一轮的那一句是当场交的那一次（`session/looping.rs`，只在 Android 上）。
        #[cfg(target_os = "android")]
        let user = self.loop_line(context.as_deref()).unwrap_or(user);
        let ctx = Arc::clone(&self.ctx);
        let line = std::cell::Cell::new(self.session.len());
        #[cfg(target_os = "android")]
        let before = line.get();
        let told = std::cell::RefCell::new(Vec::new());
        #[cfg(target_os = "android")]
        let prep = super::live::Shared::default();
        let mut wire = Wire {
            rpc: &ctx.rpc,
            session: &self.id,
            cwd: &self.cwd,
            human: &ctx.human,
            steps: Vec::new(),
            line: &line,
            compactions: Compactions::new(&ctx.rpc, &self.id, &ctx.words, &ctx.compaction),
            told: &told,
            #[cfg(target_os = "android")]
            book: (self.book.as_ref(), &self.model),
            #[cfg(target_os = "android")]
            live: (&prep, ctx.usage.as_deref()),
        };
        #[cfg(target_os = "android")]
        if let Some(book) = &self.book {
            book.borrow_mut().start();
        }
        self.session.mark_busy(true);
        let outcome = turn::run(
            &mut self.session,
            &self.conn,
            &self.cwd,
            Some(&user),
            &Limits::default(),
            &cancel,
            &mut |e| wire.event(e),
        );
        #[cfg(target_os = "android")]
        super::live::settle(&prep, &ctx.rpc, &self.id);
        self.session.mark_busy(false);
        #[cfg(target_os = "android")]
        let turn = (self.book.as_ref()).and_then(|b| b.borrow_mut().finish(Some(&outcome)));
        #[cfg(target_os = "android")]
        let opened = lm2_ui::remote::undo::opened_at(self.session.log(), before);
        state(&self.state).heard = line.get() as u64;
        wire.compactions.finish(cancel.is_cancelled(), None);
        if self.session.meta.preview.is_empty() {
            self.session.meta.preview = store::preview(text);
        }
        self.session.meta.turns += 1;
        let _ = self.session.save_meta();
        let stop = match outcome.end {
            _ if cancel.is_cancelled() => "cancelled",
            End::Interrupted | End::TimedOut => "cancelled",
            End::MaxSteps => "max_turn_requests",
            End::Completed => "end_turn",
            End::Failed => {
                let failed = Err(self.failed(outcome.failure.as_ref()));
                #[cfg(target_os = "android")]
                let failed = super::undo::tag(failed, opened);
                self.finish(request, failed);
                // 出错的一轮也报：重试时花掉的照样算进累计（只在 Android 上，`usage.rs`）。
                #[cfg(target_os = "android")]
                self.turn_usage(turn);
                return;
            }
        };
        let done = Ok(obj([("stopReason", stop.into())]));
        #[cfg(target_os = "android")]
        let done = super::undo::tag(done, opened);
        self.finish(request, done);
        #[cfg(not(target_os = "android"))]
        self.usage();
        #[cfg(target_os = "android")]
        self.turn_usage(turn);
    }

    /// 报这时上下文里装了多少、窗口多大（`usage_update`），花的钱算得出的带上。窗口不知道的不报（规范要两个数都在；Android 上
    /// 照报，`size` 给 0，`usage.rs`）；和上一次报的一样的不再报。
    ///
    /// 花了多少照核心那一份账（SU-3，`price::bill::session`）：同底栏、`session_usage`，每一笔照那一次请求的模型的价，压缩的
    /// 摘要请求、断了重来的那一次、子代理都算；这一格怎么写见 [`cost::field`]。
    pub(super) fn usage(&mut self) {
        #[cfg(not(target_os = "android"))]
        let Some(size) = self.conn.window else {
            return;
        };
        #[cfg(target_os = "android")]
        let size = super::usage::size(self.conn.window);
        let used = compact::used(&self.session, &self.conn).unwrap_or(0);
        let mut update = obj([
            ("sessionUpdate", "usage_update".into()),
            ("used", used.into()),
            ("size", size.into()),
        ]);
        let bill = lm2_core::price::bill::session(&self.session, &self.conn);
        let mine = self.conn.price.as_ref().map(|p| p.currency.as_str());
        if let Some(cost) = cost::field(&bill, mine) {
            put(&mut update, "cost", cost);
        }
        #[cfg(target_os = "android")]
        if let Some(book) = &self.book {
            super::usage::meta(&mut update, &book.borrow(), self.turn.take());
        }
        if self.billed.as_ref() != Some(&update) {
            self.rpc().update(&self.id, update.clone());
            self.billed = Some(update);
        }
    }
}
