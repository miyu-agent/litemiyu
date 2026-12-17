//! 进行中的请求缓冲（BG-1）：会话留在后台（闸关着）时，模型正在流的那一次请求还没有落盘，原来它的
//! `TurnStarted`、`Sent`、`BlockStart`、`Delta` 都关在闸后面丢了；切回来补发日志后直接开闸，接着到的
//! `Delta` 沿用上一次请求的块编号，把新字接进旧段、后台命令那一步一直钉在正文最底下。
//!
//! 这里在闸里记下还没落盘的那一次请求的推送（连着的同一块 `Delta` 原地拼在一起），切回开闸时先补读日志
//! 新增的行，再按顺序把还没落盘的那一次推送补交给界面，然后开闸；请求落盘（`CallOk`）或回合结束时清空。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use lm2_core::record::{Record, read::Kind};
use lm2_core::store::Log;

use super::super::replay::Replay;
use super::super::{Deliver, Push, Update};
use crate::time::Timestamp;

#[derive(Default)]
struct State {
    pushes: Vec<Push>,
    /// 每一条推送到的时刻（和 `pushes` 一一对应；拼在一起的 `Delta` 记头一段的）：切进子会话（CT-9e）、切回留在后台的会话
    /// （CT-9g）补交时照它垫钟，正在想的那一段照它真开始的时刻读秒。
    stamps: Vec<Timestamp>,
    /// 本次请求发出时看到的日志行数（`Push::Sent { seen, .. }`）；还没发出前是 `None`。
    seen: Option<u64>,
}

impl State {
    fn add(&mut self, push: &Push) {
        self.pushes.push(push.clone());
        self.stamps.push(Timestamp::now());
    }

    fn clear(&mut self) {
        self.pushes.clear();
        self.stamps.clear();
    }
}

/// 跟着一道闸记下正在进行、还没落盘的那一次请求的推送。
#[derive(Default)]
pub(in crate::core::engine) struct Flight {
    state: Mutex<State>,
}

impl Flight {
    pub fn new() -> Arc<Flight> {
        Arc::new(Flight::default())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// 按本次请求的生命周期记下或清空一条推送。
    fn record(state: &mut State, push: &Push) {
        match push {
            Push::TurnStarted(..) => {
                state.clear();
                state.seen = None;
                state.add(push);
            }
            Push::Sent { seen, .. } => {
                // 这一轮的第一次请求（前面还没有落盘的 `assistant`）：保留开头的 `TurnStarted`。
                let started = state
                    .pushes
                    .first()
                    .filter(|p| matches!(p, Push::TurnStarted(..)))
                    .cloned()
                    .zip(state.stamps.first().copied());
                state.clear();
                if let Some((first, at)) = started {
                    state.pushes.push(first);
                    state.stamps.push(at);
                }
                state.seen = Some(*seen);
                state.add(push);
            }
            Push::Delta { index, text } => {
                if state.pushes.is_empty() {
                    return;
                }
                if let Some(Push::Delta {
                    index: prev,
                    text: buf,
                }) = state.pushes.last_mut()
                    && prev == index
                {
                    buf.push_str(text);
                } else {
                    state.add(push);
                }
            }
            Push::Heard(_)
            | Push::BlockStart { .. }
            | Push::BlockEnd(_)
            | Push::Cut(_)
            | Push::Model { .. }
            | Push::Calls(_)
            | Push::Usage(_)
            | Push::Speed { .. }
            | Push::CallFailed(_)
            | Push::Retry { .. } => {
                if !state.pushes.is_empty() {
                    state.add(push);
                }
            }
            Push::CallOk | Push::TurnEnded(_) => {
                state.clear();
                state.seen = None;
            }
            _ => {}
        }
    }

    /// 拿着锁开闸：先补交 `read` 之后刚落盘的新行，若进行中的请求还没落盘则一并补交（照它们到的时刻垫钟，CT-9g），再把
    /// `muted` 设为 `false`。与 [`gated`] 共用同一把锁，保证之后的新推送严格排在补交之后。原来这里补交时不垫钟：切回来的
    /// 那一刻正在想的那一段从补交的这一刻起读秒，切回来以前已经想了多久都不算（同 CT-9e 以前切进子会话的毛病）。
    pub fn open_gate(
        &self,
        deliver: &Deliver,
        muted: &Arc<AtomicBool>,
        log: &Log,
        read: usize,
        session: &str,
    ) {
        let emit = |push| {
            let _ = deliver(Update::PushOf {
                session: session.to_owned(),
                push,
            });
        };
        self.catch_up(log, read, &emit, || {
            muted.store(false, Ordering::SeqCst);
        });
    }

    /// 切进子会话、它的日志读完了（`viewing.rs`，CT-9e）：拿着同一把锁补交 `read` 之后刚落盘的新行、进行中还没落盘的那一次请求
    /// （照 [`Update::ViewPush`] 交），再把 `viewed` 设为 `true`，之后它推的另交一份。原来读完日志直接设 `viewed`：正在流的那一次
    /// 请求的开头（`Sent`、`BlockStart`、已经到了的字）一条都没交，接着到的字照块编号接进了日志里上一次请求同编号的那一块
    /// （已经想完的思考、已经说完的回答），画在它后来那几步的上面，标题照旧写「已思考」；切出来再切进去又照日志画，接进去的字没了。
    pub fn open_view(
        &self,
        deliver: &Deliver,
        viewed: &AtomicBool,
        log: &Log,
        read: usize,
        session: &str,
    ) {
        let emit = |push| {
            let _ = deliver(Update::ViewPush {
                session: session.to_owned(),
                push,
            });
        };
        self.catch_up(log, read, &emit, || viewed.store(true, Ordering::SeqCst));
    }

    /// 拿着锁：照 `emit` 补交 `read` 之后刚落盘的新行和还没落盘的那一次请求的推送，再办 `open`（开闸）。还没落盘的每条推送
    /// 前面垫上它到的时刻、末了把钟拨回现在（[`Push::Clock`]）：补交的思考、调用照真开始的时刻读秒，不从补交的这一刻起算。
    fn catch_up(&self, log: &Log, read: usize, emit: &dyn Fn(Push), open: impl FnOnce()) {
        let state = self.lock();
        let now_len = log.len();
        if now_len > read {
            let mut replay = Replay::new(false);
            let mut batch = Vec::new();
            let mut line = Vec::new();
            for i in read..now_len {
                if log.read(i, &mut line).is_ok()
                    && let Ok(rec) = Record::parse(&line, false)
                {
                    replay.read(i, rec, &mut batch);
                }
            }
            replay.finish(false, &mut batch);
            batch.into_iter().for_each(emit);
        }
        if !state.pushes.is_empty() && !already_landed(log, state.seen, now_len) {
            for (push, at) in state.pushes.iter().zip(&state.stamps) {
                emit(Push::Clock(Some(*at)));
                emit(push.clone());
            }
            emit(Push::Clock(None));
        }
        open();
    }
}

/// 本次请求的回答记录是否已经写进日志（会话线程刚写盘、还没走到 `CallOk` 的极短窗口）。
fn already_landed(log: &Log, seen: Option<u64>, upto: usize) -> bool {
    let Some(seen) = seen else {
        return false;
    };
    let from = (seen as usize).min(upto);
    let mut line = Vec::new();
    for i in from..upto {
        if log.read(i, &mut line).is_ok()
            && let Ok(rec) = Record::parse(&line, false)
            && rec.kind == Kind::Assistant
        {
            return true;
        }
    }
    false
}

/// 经闸转发一条更新：在锁内更新 [`Flight`]、判断是否放行并转发，确保与 [`Flight::open_gate`] 严格有序。
pub(super) fn gated(
    deliver: &Deliver,
    muted: &Arc<AtomicBool>,
    flight: &Arc<Flight>,
    session: String,
) -> Deliver {
    let gate = Arc::clone(muted);
    let flight = Arc::clone(flight);
    let inner = deliver.clone();
    Arc::new(move |update| {
        let mut state = flight.lock();
        if let Update::Push(push) = &update {
            Flight::record(&mut state, push);
        }
        let told = matches!(
            update,
            Update::Renamed(_) | Update::RetitleFailed { .. } | Update::Saved
        );
        (gate.load(Ordering::SeqCst) && !told)
            || inner(match update {
                Update::Push(push) => Update::PushOf {
                    session: session.clone(),
                    push,
                },
                other => other,
            })
    })
}
