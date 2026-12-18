//! 切进去看子代理的对话（约定第十五节二，`_litemiyu/session/agents/view`、`unview`）。照终端（`lm2-ui core/engine/viewing.rs`）：
//! 读它开着的那份日志（不拿锁；做完了、以前的运行里派的照盘上的只读地读），照 `session/load` 的重放报一遍（`sessionId` 是子会话
//! 的编号），之后它推来的另报。终端读完了才开始另交，切进去那一刻正在流的那一段不补；这里拿着它那一格的锁读（它的线程交来的
//! 事等着），再补上那一段（`Track::streaming`），不缺也不重。
//!
//! 之后它的回合交来的事照主会话现场（`wire.rs` 的 `Wire`、`live.rs`）的同一套函数报；你说的话、回报、压缩、一轮收尾的用量不是
//! 回合流出来的，每次请求发出去、一轮结束时照重放接着读日志报（[`Replayer`] 的 `streamed` 是假的：回答、结果不再报一遍）。

use std::cell::RefCell;
use std::sync::Arc;

use lm2_core::agents::runner::Kid;
use lm2_core::jobs::Jobs;
use lm2_core::store::Log;
use lm2_core::turn::Event;
use lm2_ui::json::Value;
use lm2_ui::remote::live::Live;
use lm2_ui::remote::usage::Book;

use super::super::super::live::notify;
use super::super::super::replay::resume::Replayer;
use super::super::super::rpc::{self, obj, put};
use super::super::super::session::Ctx;
use super::super::super::wire::{call_id, chunk, kind, tool_call, tool_done};
use super::{locked, watcher};
use crate::cli::ask::steps::Step;

/// 方法名。
pub const VIEW: &str = "_litemiyu/session/agents/view";
pub const UNVIEW: &str = "_litemiyu/session/agents/unview";

/// 读的线程的栈。
const STACK: usize = 256 * 1024;

/// 应用正看着的一个子代理：读到哪了、它的账、这一轮「准备……」和重试的那一份、这一次请求报过的步。
pub struct View {
    rep: Replayer,
    log: Arc<Log>,
    book: Option<RefCell<Book>>,
    live: Live,
    /// 这一次请求的回答写在日志的第几行（报一步的编号照它起）。
    line: usize,
    /// 开了、还没做完的步：报给应用的编号、工具名、参数原文。
    steps: Vec<(String, String, String)>,
    /// 报过 `tool_call` 的步（再报同一步照 `tool_call_update`）。
    told: Vec<String>,
}

impl View {
    /// 接着读日志新写的几行（回答、结果只记账）。
    fn sync(&mut self) {
        let len = self.log.len();
        self.rep
            .read(&self.log, len, (true, false), self.book.as_ref());
    }

    /// 一轮开始了：交代、留言、回报照重放报。日志换成它这时开着的那一份（看的时候它歇着的，读的是盘上的）。
    pub fn began(&mut self, _ctx: &Ctx, kid: &Kid<'_>) {
        self.log = Arc::clone(kid.log);
        self.sync();
    }

    /// 一轮结束了：准备了却没成正式一步的收掉、重试过没再出字的报放弃了，再接着读（结果、收尾的用量）。
    pub fn ended(&mut self, ctx: &Ctx, kid: &Kid<'_>) {
        for update in self.live.prep.settle() {
            ctx.rpc.update(kid.session, update);
        }
        if let Some(params) = self.live.retrying.end() {
            notify(&ctx.rpc, kid.session, params);
        }
        self.steps.clear();
        self.sync();
    }

    /// 回合交来的一件事（同 `wire.rs` 的 `Wire::event`、`live.rs` 的 `event`，报给子会话的编号）。
    pub fn event(&mut self, ctx: &Ctx, kid: &Kid<'_>, e: &Event<'_>) {
        let (rpc, sid) = (&ctx.rpc, kid.session);
        if matches!(e, Event::Reasoning(_) | Event::Text(_) | Event::Call { .. })
            && let Some(params) = self.live.retrying.spoke()
        {
            notify(rpc, sid, params);
        }
        match e {
            Event::Request { seen, .. } => {
                self.sync();
                self.line = usize::try_from(*seen).unwrap_or(usize::MAX);
                for update in self.live.prep.request() {
                    rpc.update(sid, update);
                }
            }
            Event::Reasoning(t) => rpc.update(sid, chunk("agent_thought_chunk", t)),
            Event::Text(t) => rpc.update(sid, chunk("agent_message_chunk", t)),
            Event::Call { index, name } => {
                let Some(words) = ctx.usage.as_deref() else {
                    return;
                };
                let shown = Step::new(&ctx.human, "", name, "").title;
                let title = lm2_ui::remote::live::preparing(words, &shown);
                let (id, update) =
                    self.live
                        .prep
                        .call(self.line, (*index, name), (title, kind(name)));
                rpc.update(sid, update);
                self.told.push(id);
            }
            Event::Replied { reply, .. } => {
                let calls: Vec<String> = (reply.calls.iter())
                    .map(|c| call_id(self.line, &c.id))
                    .collect();
                for update in self.live.prep.replied(&calls) {
                    rpc.update(sid, update);
                }
            }
            Event::Retry {
                attempt,
                limit,
                failure,
                ..
            } => {
                for update in self.live.prep.settle() {
                    rpc.update(sid, update);
                }
                if let Some(words) = ctx.usage.as_deref() {
                    let wait = lm2_core::turn::retry_wait_ms(failure, *attempt);
                    let params =
                        (self.live.retrying).retry(words, (*attempt, *limit), failure, wait);
                    notify(rpc, sid, params);
                }
            }
            Event::Step { id, name, args } => {
                let (id, prepared) = self.live.prep.take(call_id(self.line, id));
                let mut update = tool_call(&ctx.human, kid.cwd, (&id, name, args));
                if prepared {
                    lm2_ui::remote::live::prepared(&mut update);
                }
                match self.told.contains(&id) {
                    true => put(&mut update, "sessionUpdate", "tool_call_update".into()),
                    false => self.told.push(id.clone()),
                }
                rpc.update(sid, update);
                self.steps
                    .push((id, (*name).to_owned(), (*args).to_owned()));
            }
            Event::StepDone {
                id,
                ok,
                output,
                said,
            } => {
                let id = self.live.prep.alias(call_id(self.line, id));
                let step = match self.steps.iter().position(|s| s.0 == id) {
                    Some(at) => Some(self.steps.remove(at)),
                    // 切进去时已经开了的步（重放报过它的 `tool_call`）。
                    None => (self.rep.open_call(&id))
                        .map(|(n, a)| (id.clone(), n.to_owned(), a.to_owned())),
                };
                let Some((id, name, args)) = step else {
                    return;
                };
                let summary = said.and_then(|s| ctx.human.summary(s)).unwrap_or_default();
                let text = if output.is_empty() { &summary } else { output };
                rpc.update(sid, tool_done(kid.cwd, (&id, &name, &args), *ok, text));
            }
            _ => {}
        }
    }
}

/// 列表里认出来的这个子代理：它的子会话、是不是 fork、名字（`jobs.rs` 照日志读的）、列表里它结束的原因（在跑的没有）。
pub struct Seen {
    pub session: Option<String>,
    pub fork: bool,
    pub title: String,
    pub reason: Option<String>,
}

/// `view`、`unview`（`jobs.rs` 认好了会话、编号、是子代理）：看的另起线程读完再回，不看了当场回。
pub fn request(
    ctx: &Arc<Ctx>,
    method: &str,
    (id, parent, job): (&Value, &str, &str),
    (jobs, seen): (&Arc<Jobs>, Seen),
) {
    let w = watcher(ctx, parent, std::path::Path::new("."));
    if method == UNVIEW {
        if let Some(slot) = w.find(job) {
            locked(&slot).view = None;
        }
        let out = obj([("job", job.into()), ("viewing", false.into())]);
        return ctx.rpc.result(id, out);
    }
    let link = jobs.agent_link(job);
    let session = link.as_ref().map(|l| l.session.clone()).or(seen.session);
    let Some(session) = session else {
        return gone(ctx, id, "", "no such session");
    };
    let open = link.and_then(|l| (l.log)());
    let (ctx2, request, job) = (Arc::clone(ctx), id.clone(), job.to_owned());
    let spawned = std::thread::Builder::new()
        .name("acp-view".into())
        .stack_size(STACK)
        .spawn(move || {
            let peeked = || {
                let paths = lm2_core::setup::Paths::from_env()?;
                lm2_core::store::peek(&paths.data, &session)
                    .map(Arc::new)
                    .map_err(|e| e.to_string())
            };
            let (log, live) = match open {
                Some(log) => (log, true),
                None => match peeked() {
                    Ok(log) => (log, false),
                    Err(why) => return gone(&ctx2, &request, &session, &why),
                },
            };
            let running = start(
                &ctx2,
                &w,
                (&job, &session, seen.reason.as_deref()),
                (log, live),
            );
            let words = ctx2.usage.as_deref();
            let tag =
                words.map_or_else(String::new, |w| lm2_ui::remote::agents::tag(w, &seen.title));
            let out = obj([
                ("job", job.as_str().into()),
                ("session", session.as_str().into()),
                ("fork", seen.fork.into()),
                ("running", running.into()),
                ("tag", tag.into()),
            ]);
            ctx2.rpc.result(&request, out);
        });
    if let Err(e) = spawned {
        let data = obj([("reason", "internal".into())]);
        ctx.rpc.error(id, rpc::INTERNAL, &e.to_string(), Some(data));
    }
}

/// 拿着它那一格的锁，照重放报到这一刻，在跑的补上正在流的那一段；还会长的（这一次运行里派的）记下在看。交回它这一轮在不在跑。
fn start(
    ctx: &Arc<Ctx>,
    w: &super::Watcher,
    (job, session, reason): (&str, &str, Option<&str>),
    (log, live): (Arc<Log>, bool),
) -> bool {
    let slot = w.slot(job);
    let mut one = locked(&slot);
    let busy = live && one.track.busy();
    let data = lm2_core::setup::Paths::from_env()
        .map(|p| p.data)
        .unwrap_or_default();
    let mut rep = Replayer::new(ctx, session, (&w.cwd, &data), None, log.base());
    // 被停下的：它停下时收摊写的回报照它的原因写（同父会话的列表，AD-72）。
    rep.stopped(reason);
    let book = (ctx.usage.as_ref())
        .map(|words| RefCell::new(Book::new(Arc::clone(words), None, (None, None))));
    rep.read(&log, log.len(), (true, true), book.as_ref());
    if busy {
        let (thought, text) = one.track.streaming();
        if !thought.is_empty() {
            ctx.rpc
                .update(session, chunk("agent_thought_chunk", thought));
        }
        if !text.is_empty() {
            ctx.rpc.update(session, chunk("agent_message_chunk", text));
        }
    } else {
        rep.finish(true, book.as_ref());
    }
    one.view = live.then(|| View {
        told: rep.open_ids().map(str::to_owned).collect(),
        line: usize::try_from(one.track.seen()).unwrap_or(usize::MAX),
        rep,
        log,
        book,
        live: Live::default(),
        steps: Vec::new(),
    });
    busy
}

/// 子会话读不了（被删了）：`-32002`，`data` 带上原因和编号。
fn gone(ctx: &Ctx, id: &Value, session: &str, why: &str) {
    let mut data = obj([("reason", "session_gone".into())]);
    if !session.is_empty() {
        put(&mut data, "session", session.into());
    }
    ctx.rpc.error(id, rpc::NOT_FOUND, why, Some(data));
}
