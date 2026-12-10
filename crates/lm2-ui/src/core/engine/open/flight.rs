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

#[derive(Default)]
struct State {
    pushes: Vec<Push>,
    /// 本次请求发出时看到的日志行数（`Push::Sent { seen, .. }`）；还没发出前是 `None`。
    seen: Option<u64>,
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
                state.pushes.clear();
                state.seen = None;
                state.pushes.push(push.clone());
            }
            Push::Sent { seen, .. } => {
                // 这一轮的第一次请求（前面还没有落盘的 `assistant`）：保留开头的 `TurnStarted`。
                let started = state
                    .pushes
                    .first()
                    .filter(|p| matches!(p, Push::TurnStarted(..)))
                    .cloned();
                state.pushes.clear();
                if let Some(first) = started {
                    state.pushes.push(first);
                }
                state.seen = Some(*seen);
                state.pushes.push(push.clone());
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
                    state.pushes.push(push.clone());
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
                    state.pushes.push(push.clone());
                }
            }
            Push::CallOk | Push::TurnEnded(_) => {
                state.pushes.clear();
                state.seen = None;
            }
            _ => {}
        }
    }

    /// 拿着锁开闸：先补交 `read` 之后刚落盘的新行，若进行中的请求还没落盘则一并补交，再把 `muted` 设为 `false`。
    /// 与 [`gated`] 共用同一把锁，保证之后的新推送严格排在补交之后。
    pub fn open_gate(
        &self,
        deliver: &Deliver,
        muted: &Arc<AtomicBool>,
        log: &Log,
        read: usize,
        session: &str,
    ) {
        let state = self.lock();
        let now_len = log.len();
        if now_len > read {
            let mut replay = Replay::new(false);
            replay.waiting = true;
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
            for push in batch {
                let _ = deliver(Update::PushOf {
                    session: session.to_owned(),
                    push,
                });
            }
        }
        if !state.pushes.is_empty() && !already_landed(log, state.seen, now_len) {
            for push in &state.pushes {
                let _ = deliver(Update::PushOf {
                    session: session.to_owned(),
                    push: push.clone(),
                });
            }
        }
        muted.store(false, Ordering::SeqCst);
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
