//! 会话之间的消息在 ACP 上（2026-12-04 帮手六十五，约定「六续」第十七节，只在 Android 上）：同终端（`lm2-ui core/engine/peers.rs`），
//! 会话醒着（会话线程在）时起一条等收件目录的小线程（`lm2_core::peers::Listener`：阻塞在会话目录里的门铃上，30 秒兜底扫一次），
//! 读到的照终端落盘：别的会话发来的话包一层 `<session-message>`（`record::user_from`），「空了」「关了」的通知落 `peer_idle`。落盘
//! 和叫醒走后台任务的回报那一条路（[`lm2_core::jobs::Jobs::tell`]：落盘以后交给 `wake_on` 的回调，闲着的开一轮，在跑的下一次请求
//! 带上）。歇下、关掉时线程跟着停（`handle.rs`），信留在收件目录里，叫起来再收（终端「没打开的留着」）。

use std::path::Path;
use std::sync::{Arc, Mutex, Weak};

use lm2_core::jobs::{Jobs, Notice, What};
use lm2_core::peers::desk::{Desk, Note};
use lm2_core::peers::{Letter, Listener, letter, render};
use lm2_core::record;
use lm2_core::store::{Log, Session};
use lm2_ui::json::Value;
use lm2_ui::remote::live::{Cause, from_session};

use super::super::rpc::{obj, put};
use super::{Owner, State, state};

/// 约定的版本：`agentCapabilities._meta.litemiyu.peers`。
const VERSION: u64 = 1;

/// 别的会话发来的话交给回调时的任务编号（真的任务编号是 `j1` 这样的，不会撞上）。
pub const MESSAGE: &str = "";
/// 「空了」的通知交给回调时的任务编号。
pub const IDLE: &str = "idle";
/// 等的作废了多久（小时，同终端 `WATCH_HOURS`）。
const WATCH_HOURS: u64 = 24;

/// 握手的能力里加上 `_meta.litemiyu.peers`。
pub fn declared(capabilities: &mut Value) {
    if capabilities["_meta"]["litemiyu"].is_null() {
        put(capabilities, "_meta", obj([("litemiyu", obj([]))]));
    }
    put(
        &mut capabilities["_meta"]["litemiyu"],
        "peers",
        VERSION.into(),
    );
}

/// 会话发话、订「空了告诉我」的那一头（`children.rs` 开会话时备）：收得到别的会话的话（`hears`），通知照终端落盘，「空了」的叫醒。
pub fn desk(session: &Session, data: &Path) -> Desk {
    let log = Arc::downgrade(session.log());
    let jobs = session.jobs().map(Arc::downgrade);
    let note: Note = Box::new(move |peer, reason, status| {
        let text = render::idle(peer, reason, status, WATCH_HOURS);
        let line = record::peer_idle(&text, peer, reason, status);
        let notice = Notice {
            seq: 0,
            job: IDLE.to_owned(),
            wakes: reason == "idle",
            what: What::Message {
                text: status.unwrap_or_default().to_owned(),
                session: peer.to_owned(),
            },
        };
        hand(jobs.as_ref(), &log, &line, notice);
    });
    Desk::new(data.to_path_buf(), session.meta.id.clone(), None, note)
}

/// 落盘、叫醒：有任务表的经它（同后台命令的回报），没有的只落盘。
fn hand(jobs: Option<&Weak<Jobs>>, log: &Weak<Log>, line: &[u8], notice: Notice) {
    match jobs.and_then(Weak::upgrade) {
        Some(jobs) => jobs.tell(line, notice),
        None => {
            if let Some(log) = log.upgrade() {
                let _ = log.append(line);
            }
        }
    }
}

/// 起等收件目录的线程（`wake_on` 调，会话线程起来以前）：起不了的不起（信留着，下次再收）。子代理的会话、只在内存里的不起。
pub fn listen(owner: &Owner) -> Option<Listener> {
    let session = &owner.session;
    if session.in_memory() || !session.meta.parent.is_empty() {
        return None;
    }
    let desk = Arc::clone(session.desk()?);
    let jobs = session.jobs().map(Arc::downgrade);
    let log = Arc::downgrade(session.log());
    let shared = Arc::clone(&owner.state);
    Listener::start(
        session.dir(),
        Arc::new(move |one| arrived(&desk, (jobs.as_ref(), &log), &shared, one)),
    )
}

/// 收件目录里的一封（同终端 `peers.rs` 的 `arrived`）：办了的交回真（删掉），正在歇下的交回假（留着下次再收）。
fn arrived(
    desk: &Desk,
    (jobs, log): (Option<&Weak<Jobs>>, &Weak<Log>),
    shared: &Mutex<State>,
    one: &Letter,
) -> bool {
    if state(shared).resting {
        return false;
    }
    match one {
        Letter::Message { from, text, .. } => {
            desk.outbox.heard(from);
            let block = render::message(from, text);
            let line = record::user_from(&block, None, from, Some(text));
            let notice = Notice {
                seq: 0,
                job: MESSAGE.to_owned(),
                wakes: true,
                what: What::Message {
                    text: text.clone(),
                    session: from.clone(),
                },
            };
            hand(jobs, log, &line, notice);
        }
        Letter::Watch { from, since } => {
            let idle = !state(shared).busy;
            match idle && desk.finished_since(*since) {
                true => {
                    let status = log.upgrade().and_then(|l| lm2_core::jobs::peek(&l).reply);
                    desk.waited_by(from, *since, Some(status.as_deref()));
                }
                false => desk.waited_by(from, *since, None),
            }
        }
        Letter::Idle { from, status, .. } => {
            desk.outbox.heard(from);
            if desk.answered(from) {
                (desk.note)(from, "idle", status.as_deref());
            }
        }
        Letter::Closed { from, .. } => {
            if desk.answered(from) {
                (desk.note)(from, "closed", None);
            }
        }
        // 人从命令行说的一句、请放手：终端窗口的事，ACP 上没有这两条路，收下不办（不然每次扫都再读一遍）。
        Letter::Say { .. } | Letter::Handover { .. } => {}
    }
    true
}

impl Owner {
    /// 一轮结束、闲下来了：订着等这个会话的各回一封「空了」（同终端每一轮结束的 `idle_with`）。
    pub(in crate::cli::acp) fn peers_idle(&self) {
        if let Some(desk) = self.session.desk() {
            let log = Arc::clone(self.session.log());
            desk.idle_with(move || lm2_core::jobs::peek(&log).reply);
        }
    }

    /// 会话线程退出（关掉、歇下）：订着等这个会话的各回一封「关了」（同终端 `Live::close`）。
    pub(super) fn peers_closed(&self) {
        if let Some(desk) = self.session.desk() {
            desk.closed();
        }
    }
}

/// 叫醒的一轮的起因里别的会话来的这两种（[`MESSAGE`]、[`IDLE`]）写成 [`Cause`]；别的是 `None`（照后台任务写）。
pub fn cause(
    words: &lm2_ui::remote::usage::Words,
    data: &Path,
    (seq, job, what): (u64, &str, &What),
) -> Option<Cause> {
    let What::Message { text, session } = what else {
        return None;
    };
    let idle = match job {
        MESSAGE => None,
        IDLE => Some(text.as_str()),
        _ => return None,
    };
    let title = lm2_ui::remote::replayed::title_of(data, session);
    Some(from_session(words, seq, session, title.as_deref(), idle))
}

/// `session/list` 的一项：收件目录里留着别的会话发来的几封，有的另带 `_meta.litemiyu.mail`。
pub fn mark(entry: &mut Value, data: &Path, id: &str) {
    let dir = lm2_core::store::root(data).join(id);
    let mail = letter::scan(&dir)
        .iter()
        .filter(|(_, path)| matches!(letter::read(&dir, path), Some(Letter::Message { .. })))
        .count();
    if mail > 0 {
        put(
            entry,
            "_meta",
            obj([("litemiyu", obj([("mail", mail.into())]))]),
        );
    }
}

/// `send_message` 那一步做完的 `tool_call_update`（`update`）另带 `_meta.litemiyu.peer`：发给了谁（第十七节第五条）。`session` 是
/// 发话的会话。认不出的（参数读不懂、编号对不上）不带。
pub fn tagged(session: &str, (name, args): (&str, &str), mut update: Value) -> Value {
    if name != "send_message" {
        return update;
    }
    let input: Value = lm2_ui::json::from_str(args).unwrap_or_default();
    let Some(to) = input["to"]
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    else {
        return update;
    };
    let peer = match to {
        "parent" => Some(obj([("parent", true.into())])),
        _ => match super::jobs::agent(session, to) {
            Some((child, title)) => Some(obj([
                ("session", child.as_str().into()),
                ("short", lm2_core::peers::short(&child).into()),
                ("title", title.into()),
                ("job", to.into()),
            ])),
            None => named(to),
        },
    };
    if let Some(peer) = peer {
        if update["_meta"].is_null() {
            put(&mut update, "_meta", obj([]));
        }
        if update["_meta"]["litemiyu"].is_null() {
            put(&mut update["_meta"], "litemiyu", obj([]));
        }
        put(&mut update["_meta"]["litemiyu"], "peer", peer);
    }
    update
}

/// 别的主会话：完整编号，或者能认出唯一一个的开头、结尾（短编号）。
fn named(to: &str) -> Option<Value> {
    let data = lm2_core::setup::Paths::from_env().ok()?.data;
    let listed = lm2_core::store::list(&data).ok()?;
    let mut found = listed.iter().filter(|m| m.id == to);
    let one = match found.next() {
        Some(m) => m,
        None => {
            let mut near = listed
                .iter()
                .filter(|m| m.id.starts_with(to) || m.id.ends_with(to));
            let first = near.next()?;
            if near.next().is_some() {
                return None;
            }
            first
        }
    };
    Some(obj([
        ("session", one.id.as_str().into()),
        ("short", lm2_core::peers::short(&one.id).into()),
        ("title", one.title.as_str().into()),
        ("job", Value::Null),
    ]))
}
