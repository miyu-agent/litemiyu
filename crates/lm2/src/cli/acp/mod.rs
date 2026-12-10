//! `litemiyu acp`（阶段 3，ACP 甲：LiteMiyu 当 agent）：照 Agent Client Protocol（v1）和编辑器对话。编辑器把这个程序当子进程起，
//! 双方在标准输入、标准输出上用 JSON-RPC 2.0 对话，一行一条。规范在 <https://agentclientprotocol.com>。协议的每一条消息、字段、
//! 次序照 litemiyu `02f0b081` 的 `cli/acp/`（`docs/线-ACP.md` 的 AC-1 到 AC-5 上）；底下换成新主干：每个 ACP 会话一条会话线程
//! （`session.rs`），回合用 `lm2_core::turn::run_gated` 跑，要人确认、要人答的经 `turn::Gate` 转给编辑器（`wire.rs`）。
//!
//! 主线程读标准输入（另一条线程读、交过来）、分发；会话线程办完的请求自己回。标准输出上只有协议的行，给人看的话印在标准错误上
//! （编辑器收进它的日志）。
//!
//! 编辑器带来的 MCP 服务照旧程序的 AC-5 中接（`servers.rs`）。比旧程序多的（规范 v1，schema 1.32.0）：`$/cancel_request` 取消
//! 在答的那一句（同 `session/cancel`）；编辑器声明了的，压缩报成 `compaction_update`（`compaction.rs`）、没接上的 MCP 服务报成
//! `notice`；取消时还开着的表单发 `$/cancel_request`。思考程度做成会话配置项（`category: thought_level`），`session/delete`
//! 删磁盘上的会话（`delete.rs`）。客户端要的话，载入长会话时只重放最近几轮，更早的一段段取（PG-1，`pages.rs`）。

mod children;
mod compaction;
mod delete;
mod forms;
mod handle;
mod hello;
mod options;
mod pages;
mod replay;
mod rest;
mod rpc;
mod said;
mod servers;
mod session;
mod unready;
mod wire;

use handle::{Awake, Handle, Kept, Life};

use lm2_core::mpsc;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lm2_core::setup::{self, Model, Paths};
use lm2_core::store::{self, OpenError, Session};
use lm2_core::turn::{Cancel, Conn};
use lm2_ui::json::Value;

use rpc::{Event, Rpc, obj};
use session::{Ctx, How, Job, Owner, State, state};

use super::ask::steps::Human;
use super::words::Words;

/// 会话线程的栈：发请求（TLS、流式读）、跑工具都在它上面（同全屏的会话线程；比 2 MB 小得多，碰不上透明大页）。
const STACK: usize = 512 * 1024;

/// 收尾时等一个会话停下最多多久（同 `ask`）。
const CLOSING: Duration = Duration::from_secs(30);

/// 同时最多醒着几个会话（LM-24，2026-11-28 帮手八十九）：再开一个时，多出来的里面最久没用、闲着的歇下（`handle.rs`）。编辑器开一整天
/// 开了几百个对话，线程、描述符、连接、MCP 服务也只有这么几份；不靠定时器，空闲时不多醒一次。
const AWAKE: usize = 8;

/// 办 `litemiyu acp`。
pub fn acp(words: &Words) -> ExitCode {
    // 要连网：macOS 上先在后台读钥匙串（KC-1，`lm2-core/src/setup/tls/keychain.rs`）。
    lm2_core::setup::keychain_prefetch();
    let (tx, rx) = mpsc::channel();
    rpc::read_stdin(tx);
    let mut server = Server {
        ctx: Arc::new(Ctx {
            rpc: Rpc::new(),
            words: Words::load(words.code()),
            human: Human::load(words.code()),
            forms: AtomicBool::new(false),
            notices: AtomicBool::new(false),
            compaction: AtomicBool::new(false),
        }),
        ready: false,
        sessions: Vec::new(),
        uses: 0,
    };
    while let Ok(Event::Line(line)) = rx.recv() {
        server.line(&line);
    }
    server.ctx.rpc.drop_all();
    // 几个会话共用一个期限（2026-11-27 帮手四十七）：原来一个会话一个 `CLOSING`，连着等。
    let until = std::time::Instant::now() + CLOSING;
    for handle in std::mem::take(&mut server.sessions) {
        handle.close_by(&server.ctx.rpc, until);
    }
    // 后台命令跟着程序走：退出前整组停掉。
    lm2_core::tools::stop_jobs();
    ExitCode::SUCCESS
}

/// 连着一个编辑器的这一次运行。
struct Server {
    ctx: Arc<Ctx>,
    /// 握过手了。
    ready: bool,
    sessions: Vec<Handle>,
    /// 交过几次事（[`Handle::used`] 照它记）。
    uses: u64,
}

impl Server {
    fn rpc(&self) -> &Rpc {
        &self.ctx.rpc
    }

    fn words(&self) -> &Words {
        &self.ctx.words
    }

    /// 读到的一行：请求、通知，或者编辑器对我们的请求的回答。
    fn line(&mut self, line: &str) {
        if line.trim().is_empty() {
            return;
        }
        let Ok(message) = lm2_ui::json::from_str::<Value>(line) else {
            return self
                .rpc()
                .error(&Value::Null, rpc::PARSE, "Parse error", None);
        };
        let id = message.as_object().and_then(|m| m.get("id")).cloned();
        let method = message["method"].as_str().map(str::to_owned);
        let params = &message["params"];
        match (method, id) {
            (Some(method), Some(id)) => self.request(&method, &id, params),
            (Some(method), None) => self.notified(&method, params),
            (None, Some(id)) if message.is_object() => self.rpc().answered(&id, message.clone()),
            _ => self
                .rpc()
                .error(&Value::Null, rpc::INVALID_REQUEST, "Invalid request", None),
        }
    }

    /// 编辑器的一个请求。
    fn request(&mut self, method: &str, id: &Value, params: &Value) {
        if !self.ready && method != "initialize" {
            let message = self.words().get("acp.before_init");
            return self.rpc().error(id, rpc::INVALID_REQUEST, message, None);
        }
        match method {
            "initialize" => {
                self.ready = true;
                let client = &params["clientCapabilities"];
                let has = |flag: &AtomicBool, value: &Value| {
                    flag.store(!value.is_null(), Ordering::SeqCst);
                };
                has(&self.ctx.forms, &client["elicitation"]["form"]);
                has(&self.ctx.notices, &client["session"]["notices"]);
                has(&self.ctx.compaction, &client["session"]["compaction"]);
                self.rpc().result(id, hello::hello());
            }
            "session/new" => self.open(id, params, How::New),
            "session/load" => self.open(id, params, How::Load),
            "session/resume" => self.open(id, params, How::Resume),
            "session/close" => self.close_session(id, params),
            "session/delete" => self.delete(id, params),
            "session/list" => self.list(id, params),
            "session/set_config_option" => self.set_option(id, params),
            "session/prompt" => self.prompt(id, params),
            pages::HISTORY => self.pages(id, params, false),
            pages::SPOKEN => self.pages(id, params, true),
            _ => self
                .rpc()
                .error(id, rpc::NO_METHOD, "Method not found", None),
        }
    }

    /// 编辑器的一条通知：认 `session/cancel` 和取消在答的那一句的 `$/cancel_request`（规范：通知没有回答，认不得的不理；
    /// `$/cancel_request` 说的不是在答的 `session/prompt` 的也不理，别的请求都是当场回的）。在答的那一句打断（照旧回
    /// `cancelled`），问着编辑器的不要了（先收表单、再取消，见 [`Rpc::stop_session`]）。
    fn notified(&mut self, method: &str, params: &Value) {
        let at = match method {
            "session/cancel" => self.find(params),
            "$/cancel_request" => self
                .sessions
                .iter()
                .position(|s| state(&s.state).prompt.as_ref() == Some(&params["requestId"])),
            _ => None,
        };
        let Some(at) = at else {
            return;
        };
        let handle = &self.sessions[at];
        let cancel = state(&handle.state).cancel.clone();
        self.ctx.rpc.stop_session(&handle.id, cancel.as_ref());
    }

    /// 参数里 `sessionId` 说的是第几个会话。
    fn find(&self, params: &Value) -> Option<usize> {
        let id = params["sessionId"].as_str()?;
        self.sessions.iter().position(|s| s.id == id)
    }

    /// 回「没有这个会话」，带 `data.sessionId`。
    fn not_found(&self, id: &Value, params: &Value) {
        let data = obj([("sessionId", params["sessionId"].clone())]);
        let message = self.words().get("acp.no_session");
        self.rpc().error(id, rpc::NOT_FOUND, message, Some(data));
    }

    /// `session/new`、`session/load`、`session/resume`：看工作目录对不对、有没有能用的模型，开会话（新建的、磁盘上的），起它的
    /// 会话线程，由它回。已经开在这条连接上的不重新打开：载入的照日志重放一遍、接上的直接回（正答到一半的照「还在忙」回）。
    fn open(&mut self, id: &Value, params: &Value, how: How) {
        // 载入时只重放最近一段（PG-1）：`_meta.litemiyu.replay` 写得不对的已经回了参数不对。
        let Ok(want) = self.wanted(id, params, how) else {
            return;
        };
        if how != How::New
            && let Some(at) = self.find(params)
        {
            if state(&self.sessions[at].state).busy {
                let message = self.words().get("acp.busy");
                return self.rpc().error(id, rpc::INVALID_REQUEST, message, None);
            }
            if let Some(jobs) = self.wake(at, id, params)
                && jobs
                    .send(Job::Again(id.clone(), how == How::Load, want))
                    .is_err()
            {
                self.not_found(id, params);
            }
            return;
        }
        let cwd = match self.workspace(params) {
            Ok(cwd) => cwd,
            Err(message) => return self.rpc().error(id, rpc::INVALID_PARAMS, &message, None),
        };
        let handed = servers::handed(self.words(), &params["mcpServers"]);
        let opened = match how {
            How::New => self.create(&cwd),
            _ => self.reopen(params["sessionId"].as_str().unwrap_or_default()),
        };
        let (paths, model, mut conn, session) = match opened {
            Ok(opened) => opened,
            Err(Unopened::Missing) => return self.not_found(id, params),
            Err(Unopened::Other(message)) => {
                return self.rpc().error(id, rpc::INTERNAL, &message, None);
            }
        };
        conn.hand_mcp(handed.0.clone());
        let notices = handed.1;
        let state = Arc::new(Mutex::new(State::default()));
        let woke = (Arc::clone(&state), None);
        let owner = (paths, model, conn, session, cwd.clone(), notices);
        match self.start(owner, woke, Job::Opened(id.clone(), how, want)) {
            Ok((session_id, awake)) => {
                self.uses += 1;
                self.sessions.push(Handle {
                    id: session_id,
                    state,
                    cwd,
                    handed: handed.0,
                    used: self.uses,
                    life: Life::Awake(awake),
                });
                self.settle(self.sessions.len() - 1);
            }
            Err(message) => self.rpc().error(id, rpc::INTERNAL, &message, None),
        }
    }

    /// 新建：配置里拿不到能用的模型的说清怎么办。
    fn create(&self, cwd: &Path) -> Result<Opened, Unopened> {
        let other = |e: String| Unopened::Other(self.why(&e));
        let paths = Paths::from_env().map_err(other)?;
        let model = self.default_model(&paths)?;
        let mut conn = Conn::new(&paths, &model).map_err(other)?;
        let mut session = store::create(&paths.data, &store::session_id(), cwd, &conn.reference)
            .map_err(|e| other(format!("session not created on disk: {e}")))?;
        // 照配置里的默认预设（同发行版，阶段 3 P7）。
        crate::cli::preset::pin_default(&paths, &mut conn, &mut session)
            .map_err(|e| other(format!("session not created on disk: {e}")))?;
        // 后台命令照常放得到后台（阶段 3 P2）；叫醒她的回报开一轮（`session/woke.rs`）。
        session.attach_jobs(Some(paths.config_file()));
        Ok((paths, model, conn, session))
    }

    /// 打开磁盘上的会话 `wanted`（拿锁）：沿用它记着的模型（换过的照日志里最后一条），配置里已经没有了的照配置的。编号不像编号
    /// 的（编辑器交来的字要拼进路径）当没有。
    fn reopen(&self, wanted: &str) -> Result<Opened, Unopened> {
        if !hello::looks_like_id(wanted) {
            return Err(Unopened::Missing);
        }
        let other = |e: String| Unopened::Other(self.why(&e));
        let paths = Paths::from_env().map_err(other)?;
        let session = match store::open(&paths.data, wanted) {
            Ok(s) => s,
            Err(OpenError::Missing) => return Err(Unopened::Missing),
            Err(OpenError::Taken | OpenError::ParentTaken(_)) => {
                return Err(Unopened::Other(self.words().get("acp.taken").to_owned()));
            }
            Err(OpenError::Broken { line, .. }) => {
                return Err(other(format!("session log broken at line {line}")));
            }
            Err(OpenError::Io(e)) => return Err(other(format!("session log not opened: {e}"))),
        };
        let marked = |kind: &str| {
            let line = session.log().setting(kind)?;
            let mut buf = Vec::new();
            session.read(line, &mut buf).ok()?;
            lm2_core::record::Record::parse(&buf, true).ok()
        };
        let reference = marked("model").map_or_else(|| session.meta.model.clone(), |r| r.model);
        let model = match setup::model(&paths, Some(&reference)) {
            Ok(kept) => kept,
            Err(_) => self.default_model(&paths)?,
        };
        let mut conn = Conn::new(&paths, &model).map_err(other)?;
        if let Some(rec) = marked("effort") {
            conn.set_effort(rec.effort);
        }
        // 预设照开会话时记下的那一张（阶段 3 P7）。
        if session.meta.preset != lm2_core::presets::Chosen::Full {
            conn.set_preset(session.meta.preset.clone());
        }
        // 照编号打开的子代理的会话（阶段 3 P1）：普通的照子代理备。
        if !session.meta.parent.is_empty() && session.meta.fork.is_none() {
            lm2_core::agents::as_child(&mut conn, session.meta.depth);
        }
        let mut session = session;
        session.attach_jobs(Some(paths.config_file()));
        Ok((paths, model, conn, session))
    }

    /// 起会话线程，先交给它 `first`（开会话的请求，或者歇下以后重开好了）。`state` 是这个会话的（新开的是新的一份），`kept` 是歇下时
    /// 留的那一份（新开的没有）。交回会话的编号和醒着的那几样。
    fn start(
        &self,
        (paths, model, conn, session, cwd, notices): (
            Paths,
            Model,
            Conn,
            Session,
            PathBuf,
            Vec<String>,
        ),
        (state, kept): (Arc<Mutex<State>>, Option<Kept>),
        first: Job,
    ) -> Result<(String, Awake), String> {
        let id = session.meta.id.clone();
        let mut session = session;
        // 派子代理（阶段 3 P1）、发话（P3）。
        children::equip(&mut session, &self.ctx, (&paths, &model, &cwd));
        let kept = kept.unwrap_or_default();
        conn.carry_on(kept.carried);
        let owner = Owner {
            id: id.clone(),
            session,
            conn,
            paths,
            cwd,
            ctx: Arc::clone(&self.ctx),
            state,
            model: model.label(),
            spent: kept.spent,
            billed: kept.billed,
            notices,
            paged: kept.paged,
        };
        let (jobs, inbox) = mpsc::channel();
        let table = session::wake_on(&owner.session, &jobs);
        let (ends, ended) = mpsc::channel::<Kept>();
        let thread = std::thread::Builder::new()
            .name("acp-session".into())
            .stack_size(STACK)
            .spawn(move || {
                let kept = owner.run(&inbox);
                let _ = ends.send(kept);
            })
            .map_err(|e| format!("session thread: {e}"))?;
        let _ = jobs.send(first);
        Ok((
            id,
            Awake {
                jobs,
                table,
                ended,
                thread: Some(thread),
            },
        ))
    }

    /// `session/close`：停下这个会话在做的事（在答的那一句回 `cancelled`），放掉它占的东西（会话线程、锁）；磁盘上的会话还在，
    /// 之后可以再载入。关过的、没有的也回成功（规范：关闭是幂等的）。
    fn close_session(&mut self, id: &Value, params: &Value) {
        if let Some(at) = self.find(params) {
            let handle = self.sessions.remove(at);
            handle.close(&self.ctx.rpc);
        }
        self.rpc().result(id, obj([]));
    }

    /// `session/list`：一页交完，从来不发翻页的记号，带着记号来的照参数不对回。
    fn list(&self, id: &Value, params: &Value) {
        if !params["cursor"].is_null() {
            let message = self.words().get("acp.bad_cursor");
            return self.rpc().error(id, rpc::INVALID_PARAMS, message, None);
        }
        let listed = Paths::from_env().and_then(|p| options::list(&p, params["cwd"].as_str()));
        match listed {
            Ok(result) => self.rpc().result(id, result),
            Err(message) => self
                .rpc()
                .error(id, rpc::INTERNAL, &self.why(&message), None),
        }
    }

    /// `session/set_config_option`：「模型」「思考程度」两项，交给会话线程照它换（排在在答的那一句后面）。
    fn set_option(&mut self, id: &Value, params: &Value) {
        let Some(at) = self.find(params) else {
            return self.not_found(id, params);
        };
        let value = params["value"].as_str().unwrap_or_default().to_owned();
        let job = match params["configId"].as_str() {
            Some("model") => Job::SetModel(id.clone(), value),
            Some("effort") => Job::SetEffort(id.clone(), value),
            _ => {
                let message = self.words().get("acp.bad_option");
                return self.rpc().error(id, rpc::INVALID_PARAMS, message, None);
            }
        };
        if let Some(jobs) = self.wake(at, id, params)
            && jobs.send(job).is_err()
        {
            self.not_found(id, params);
        }
    }

    /// `session/prompt`：把话交给会话线程，这一轮结束了由它回。斜杠命令（`/compact`、`/clear`）不当成话发给模型。
    fn prompt(&mut self, id: &Value, params: &Value) {
        let Some(at) = self.find(params) else {
            return self.not_found(id, params);
        };
        let Some((text, images)) = said::said(&params["prompt"]) else {
            let message = self.words().get("acp.bad_image");
            return self.rpc().error(id, rpc::INVALID_PARAMS, message, None);
        };
        if text.trim().is_empty() && images.is_empty() {
            let message = self.words().get("acp.empty_prompt");
            return self.rpc().error(id, rpc::INVALID_PARAMS, message, None);
        }
        if state(&self.sessions[at].state).busy {
            let message = self.words().get("acp.busy");
            return self.rpc().error(id, rpc::INVALID_REQUEST, message, None);
        }
        // 歇下了的先叫起来（LM-24）。
        let Some(jobs) = self.wake(at, id, params) else {
            return;
        };
        let handle = &self.sessions[at];
        {
            let mut s = state(&handle.state);
            if s.busy {
                drop(s);
                let message = self.words().get("acp.busy");
                return self.rpc().error(id, rpc::INVALID_REQUEST, message, None);
            }
            s.busy = true;
            s.prompt = Some(id.clone());
            s.cancel = Some(Cancel::new());
        }
        let job = match said::slash(&text).filter(|_| images.is_empty()) {
            Some((slash, asked)) => Job::Slash(id.clone(), slash, asked),
            None => Job::Prompt(id.clone(), text, images),
        };
        if jobs.send(job).is_err() {
            state(&handle.state).busy = false;
            self.not_found(id, params);
        }
    }

    /// `session/new`、`session/load` 写的工作目录：得是绝对路径、在。交回解开链接的写法。
    fn workspace(&self, params: &Value) -> Result<PathBuf, String> {
        let written = params["cwd"].as_str().unwrap_or("");
        let path = Path::new(written);
        if !path.is_absolute() {
            return Err(self.words().get("acp.relative_cwd").to_owned());
        }
        path.canonicalize().map_err(|error| {
            let reason = self.why(&error.to_string());
            self.words().say("acp.bad_cwd", &[("reason", &reason)])
        })
    }
}

/// 开会话要的四样。
type Opened = (Paths, Model, Conn, Session);

/// 开不成：没有这个会话，别的（给编辑器看的那一句）。
enum Unopened {
    Missing,
    Other(String),
}
