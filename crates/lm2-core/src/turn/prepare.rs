//! 提前压好、到线换上（阶段 3；照 litemiyu `02f0b081` 的 `lm-kernel/src/kernel/session/prepare.rs`、`breaker.rs` 的
//! `output_cap`）：用量过了起压线（压缩线减提前量 G），就照现在的切法切出 N（尾巴的预算 T），在一条短命的线程上发一次摘要请求，
//! 主请求照发；取到的摘要只放在内存里（[`Slot`]）。
//!
//! - 到线了（[`at_line`]）：手里有一份还用得上的（N 以前没变、N 以后的尾巴放得下）就换上，不再请求；在路上的那一次还用得上、请求
//!   还放得下的照发主请求（压缩不等），放不下了才等它；都没有的、请求还放得下的照发主请求，没有在路上的这时在后台起压；放不下的
//!   当场压。
//! - 还用得上：起压时照最近的压缩、拼请求跳过的几段算一个指纹（[`key`]），换上前再算一次比：撤销、清空、中间压过一次都会让它变。
//! - 放不下整份输出预留、还放得下回答的下限（4096）的，这一次的回答压到窗口剩下的（[`cap`]，请求带 `max_tokens`）。
//! - 出错、取不出摘要的扔掉，不重试。只在内存里：重开会话以后没有，到了起压线再压一次。
//!
//! 线程：只在用量过了起压线、要起压的那一刻起一条（256 kB 栈），摘要请求说完就退；它用另一份连供应商要的（[`Conn::twin`]）、
//! 同一份日志的另一个把手（[`crate::store::Session::shadow`]），边读日志边编请求体，不在内存里拼出整段历史。空闲的窗口不起。

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::compact::{self, Done, Progress, Trigger};
use super::{Conn, Event, Failure, Prepare};
use crate::record::Usage;
use crate::store::Session;
use lm2_net::Cancel;

/// 尾巴的预算、提前量的上限（旧程序 `policy/shipped.rs` 的 `tail`、`lead`）；回答的下限（旧 `breaker.rs` 的 `LEAST_OUTPUT`）。
const TAIL: u64 = 16_000;
const LEAD: u64 = 16_000;
const LEAST_OUTPUT: u64 = 4096;

/// 那条线程的栈：连 HTTPS（TLS 握手）、流式读回答、边读日志边编请求体。
const STACK: usize = 256 * 1024;

/// 在路上的那一次，或者压好了的那一份（连供应商要的 [`Conn`] 里留着一份，摘要请求的那条线程写回来）。
#[derive(Default)]
pub(crate) struct Slot {
    state: Mutex<State>,
    /// 会话关了、换了模型：叫还在路上的那一次别等了。
    pub(crate) cancel: Cancel,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    /// 在路上：替代到哪、起压时的指纹、收到了多少字。
    Asking {
        upto: usize,
        key: u64,
        written: u64,
    },
    Ready(Prepared),
}

/// 压好了的那一份。
struct Prepared {
    upto: usize,
    key: u64,
    paths: Vec<String>,
    summary: compact::Summary,
    usage: Usage,
}

impl Slot {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// 尾巴的预算 T 和提前量 G：T = min(16000, 压缩线的四分之一)，G = min(16000, 压缩线的四分之一 − T)。
fn lead(conn: &Conn) -> Option<(u64, u64)> {
    let quarter = compact::line(conn)? / 4;
    let tail = TAIL.min(quarter);
    Some((tail, LEAD.min(quarter - tail)))
}

/// 输出预留：模型的最大输出，至多 20000（同压缩线的算法）。
fn reserve(conn: &Conn) -> u64 {
    conn.max_output.map_or(20_000, |m| m.min(20_000))
}

/// 压好的、在路上的那一份能留多长的尾巴：T + G，加上压缩线到「窗口减输出预留」之间还能接着长的那一截。
fn room(conn: &Conn) -> Option<u64> {
    let (tail, lead) = lead(conn)?;
    let line = compact::line(conn)?;
    let headroom = conn
        .window_now()?
        .saturating_sub(reserve(conn))
        .saturating_sub(line);
    Some(tail + lead + headroom)
}

/// 这一份请求还放得下：用量加回答的下限（和输出预留取小的）不超过窗口。不知道窗口的照放得下。
pub(super) fn fits(conn: &Conn, used: u64) -> bool {
    conn.window_now()
        .is_none_or(|window| used.saturating_add(LEAST_OUTPUT.min(reserve(conn))) <= window)
}

/// 这一份请求明知放不下（同旧程序 `breaker.rs` 的 `cannot_fit`）：用量加回答的下限超过窗口的，交回原话；放得下的、不知道窗口的没有。
pub(super) fn wont_fit(conn: &Conn, used: u64) -> Option<String> {
    let window = conn.window_now()?;
    let least = LEAST_OUTPUT.min(reserve(conn));
    (used.saturating_add(least) > window).then(|| {
        format!(
            "the request would not fit: {used} tokens used + {least} reserved for output > window {window}"
        )
    })
}

/// 这一次回答至多多少（旧 `breaker.rs` 的 `output_cap`）：用量加输出预留超过窗口的，是窗口减用量；放得下整份输出预留的、不知道窗口
/// 的没有。
pub(super) fn cap(conn: &Conn, used: u64) -> Option<u64> {
    let window = conn.window_now()?;
    (used.saturating_add(reserve(conn)) > window).then(|| window.saturating_sub(used))
}

/// 有效历史里第 `upto` 行以前的指纹：最近一次还算数的压缩在哪一行，拼请求跳过的那几段里落在它前面的。
fn key(s: &Session, upto: usize) -> u64 {
    let log = s.log();
    let mut hasher = DefaultHasher::new();
    log.checkpoint(log.len()).map(|c| c.line).hash(&mut hasher);
    for (from, to) in log.skips() {
        if from < upto {
            (from, to).hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// 替代到 `upto`、起压时指纹是 `key` 的那一份还用得上：那以前没变，以后的尾巴（估）不超过 [`room`]。
fn usable(s: &Session, conn: &Conn, upto: usize, key_then: u64) -> bool {
    if key(s, upto) != key_then || upto > s.len() {
        return false;
    }
    let Some(room) = room(conn) else {
        return false;
    };
    let mut buf = Vec::new();
    let Ok(lens) = super::body::fill_lens(conn, s, s.len(), &mut buf) else {
        return false;
    };
    let skips = s.log().skips();
    // 尾巴一条一条照旧程序 `estimate::event` 估（`estimate.rs`）。
    let tail: u64 = (upto..s.len())
        .filter(|&i| !skips.iter().any(|&(f, t)| (f..t).contains(&i)))
        .map(|i| super::estimate::tokens(u64::from(lens.4[i])))
        .sum();
    tail <= room
}

/// 发主请求以前、过了压缩线（`used` 是现在的用量）：换上压好的、照发、当场压（[`at_line`]），压过了的补那几行
/// （`refresh.rs`）、重估用量。交回压缩没成的错。
pub(super) fn at_the_line(
    s: &mut Session,
    conn: &Conn,
    (cwd, replied): (&std::path::Path, bool),
    used: &mut Option<u64>,
    cancel: &Cancel,
    on: &mut dyn FnMut(Event<'_>),
) -> Option<Failure> {
    let at = (*used)?;
    // 摘要请求不带这一次主请求的输出上限。
    conn.set_cap(None);
    let failed = match at_line(s, conn, at, cancel, on) {
        Ok(AtLine::Now) => compact::compact(s, conn, cancel, Trigger::Auto, None, on).err(),
        Ok(_) => None,
        Err(f) => Some(f),
    };
    let fresh = s
        .log()
        .checkpoint(s.len())
        .is_some_and(|c| c.line + 1 == s.len());
    if failed.is_none() && fresh {
        super::refresh::after_compaction(s, conn, cwd, replied);
    }
    *used = compact::used(s, conn).ok();
    failed
}

/// 发主请求以前（压过了、不用压的）：这一次的回答压到窗口剩下的（[`cap`]），过了起压线的在后台提前压（[`up`]）。
pub(super) fn before_request(
    s: &Session,
    conn: &Conn,
    used: Option<u64>,
    on: &mut dyn FnMut(Event<'_>),
) {
    conn.set_cap(used.and_then(|u| cap(conn, u)));
    if let Some(u) = used {
        up(s, conn, u, on);
    }
}

/// 到线了怎么办（模块文档）。
pub(super) enum AtLine {
    /// 换上了压好的那一份（记下了压缩）。
    Swapped,
    /// 照发主请求。
    Send,
    /// 当场压。
    Now,
}

/// 自动压缩到线了（旧 `begin_compaction`、`defer_compaction`）：`used` 是现在的用量。关着提前压的照旧当场压。
fn at_line(
    s: &mut Session,
    conn: &Conn,
    used: u64,
    cancel: &Cancel,
    on: &mut dyn FnMut(Event<'_>),
) -> Result<AtLine, Failure> {
    if !conn.prepare_on || room(conn).is_none() {
        return Ok(AtLine::Now);
    }
    let fits = fits(conn, used);
    let mut state = conn.prepare.state();
    match std::mem::take(&mut *state) {
        State::Ready(prepared) if usable(s, conn, prepared.upto, prepared.key) => {
            drop(state);
            swap(s, conn, used, prepared, on)?;
            Ok(AtLine::Swapped)
        }
        // 用不上的扔掉（它花掉的照辅助请求算进账），照一次都没有。
        State::Ready(prepared) => {
            drop(state);
            spent(s, conn, &prepared.usage, on);
            Ok(if fits { AtLine::Send } else { AtLine::Now })
        }
        State::Idle => Ok(if fits { AtLine::Send } else { AtLine::Now }),
        State::Asking { upto, key, written } => {
            *state = State::Asking { upto, key, written };
            drop(state);
            if !usable(s, conn, upto, key) {
                return Ok(AtLine::Now);
            }
            if fits {
                return Ok(AtLine::Send);
            }
            awaited(s, conn, used, cancel, on)
        }
    }
}

/// 放不下了、在路上的那一次还用得上：等它（推进度，收到的字数），回来了用得上的换上，用不上的当场压。等的时候被打断的照打断收。
fn awaited(
    s: &mut Session,
    conn: &Conn,
    used: u64,
    cancel: &Cancel,
    on: &mut dyn FnMut(Event<'_>),
) -> Result<AtLine, Failure> {
    let expected = used.clamp(20_000, 80_000);
    let mut told = None;
    loop {
        let mut state = conn.prepare.state();
        match std::mem::take(&mut *state) {
            State::Asking { upto, key, written } => {
                *state = State::Asking { upto, key, written };
                drop(state);
                if told != Some(written) {
                    told = Some(written);
                    on(Event::Compacting {
                        written,
                        expected,
                        manual: false,
                    });
                }
                if cancel.is_cancelled() {
                    return Ok(AtLine::Send);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            State::Ready(prepared) if usable(s, conn, prepared.upto, prepared.key) => {
                drop(state);
                swap(s, conn, used, prepared, on)?;
                return Ok(AtLine::Swapped);
            }
            State::Ready(prepared) => {
                drop(state);
                spent(s, conn, &prepared.usage, on);
                return Ok(AtLine::Now);
            }
            State::Idle => return Ok(AtLine::Now),
        }
    }
}

/// 换上压好的那一份：记一条压缩（为什么压照自动的），推「压完了」。
fn swap(
    s: &mut Session,
    conn: &Conn,
    used: u64,
    prepared: Prepared,
    on: &mut dyn FnMut(Event<'_>),
) -> Result<(), Failure> {
    let done = Done {
        upto: prepared.upto,
        paths: prepared.paths,
        trigger: Trigger::Auto,
        asked: None,
        before: used,
        prepared: true,
    };
    compact::write(s, conn, done, prepared.summary, &prepared.usage, on).map(drop)
}

/// 扔掉了用不上的那一份：它花掉的记进日志（SU-1，[`crate::price::bill`]），照辅助请求交给界面算进账。
fn spent(s: &Session, conn: &Conn, usage: &Usage, on: &mut dyn FnMut(Event<'_>)) {
    crate::price::bill::note(s, usage, &conn.label);
    on(Event::Prepare(Prepare::Spent(usage)));
}

/// 发主请求以前（旧 `prepare_up`）：用量过了起压线、没有在路上的、手里没有一份还用得上的，在后台起压（手里那一份用不上了的扔掉）。
fn up(s: &Session, conn: &Conn, used: u64, on: &mut dyn FnMut(Event<'_>)) {
    if !conn.prepare_on {
        return;
    }
    let (Some((_, lead)), Some(line)) = (lead(conn), compact::line(conn)) else {
        return;
    };
    if used <= line - lead {
        return;
    }
    {
        let mut state = conn.prepare.state();
        match std::mem::take(&mut *state) {
            kept @ State::Asking { .. } => {
                *state = kept;
                return;
            }
            State::Ready(p) if usable(s, conn, p.upto, p.key) => {
                *state = State::Ready(p);
                return;
            }
            State::Ready(p) => {
                drop(state);
                spent(s, conn, &p.usage, on);
            }
            State::Idle => {}
        }
    }
    let Some((upto, paths)) = compact::plan_of(s, conn) else {
        return;
    };
    let key = key(s, upto);
    let Ok(twin) = conn.twin() else {
        return;
    };
    *conn.prepare.state() = State::Asking {
        upto,
        key,
        written: 0,
    };
    let slot = Arc::clone(&conn.prepare);
    let shadow = s.shadow();
    let started = std::thread::Builder::new()
        .name("prepare".into())
        .stack_size(STACK)
        .spawn(move || {
            let cancel = slot.cancel.clone();
            let got = compact::summarize(&shadow, &twin, &cancel, upto, None, &mut |p| {
                if let Progress::Written(n) = p
                    && let State::Asking { written, .. } = &mut *slot.state()
                {
                    *written = n;
                }
            });
            let mut state = slot.state();
            // 还是这一次在路上才收（中途被换掉、扔掉的不理）。
            if matches!(&*state, State::Asking { upto: u, key: k, .. } if *u == upto && *k == key) {
                *state = match got {
                    Ok((summary, usage)) => State::Ready(Prepared {
                        upto,
                        key,
                        paths,
                        summary,
                        usage,
                    }),
                    Err(_) => State::Idle,
                };
            }
        });
    match started {
        Ok(_) => on(Event::Prepare(Prepare::Started)),
        Err(_) => *conn.prepare.state() = State::Idle,
    }
}
