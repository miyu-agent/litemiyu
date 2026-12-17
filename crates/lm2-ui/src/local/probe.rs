//! 文件在不在，在别的线程里问（帮手七十四，2026-11-28，审计第一批第 5 条）：步骤标题、回答里写的路径原来在界面线程上同步
//! `stat`，没有缓存；落在挂死的网络盘上时界面整个卡死，流式时每帧再卡一次。
//!
//! - 问过的照那段字记住，在有效期内不重问：工具做完、人跑的命令做完、后台命令结束、开了新的一轮（[`changed`]），或者记了
//!   [`FRESH`] 以上的算过期。
//! - 要问的放进队列，由做完就退的线程去问（队列空了再等 [`LINGER`]，没有新活就退出，不常驻）。界面线程最多等 [`WAIT`]：本机的盘
//!   上只要几微秒，平常照旧在同一帧里拿到结果；等不到的这一帧当它不在，同一处（[`place`]）的盘卡着的时候以后也不等、不再问。
//! - 有问的一方没等到、晚到的结果又和它上一次用的不一样：认出文件的代数加一（排好的行的缓存照 `theme::generation` 认，代数一变就重排），再叫醒主循环。
//! - 卡在挂死的盘上的线程回不来：现有的都在一件活上超过 [`STUCK`] 才再起一条，最多 [`WORKERS`] 条。放进队列时没起、后来线程
//!   都卡住了的，等着的一方每过 [`STUCK`] 看一眼，还排着的照这一条再起（[`staff`]，FL-1）。

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// 界面线程最多等这么久。测试里放宽：测试机重压时起一条线程也可能超过两毫秒，原来的测试照旧确定地拿到结果。
const WAIT: Duration = if cfg!(test) {
    Duration::from_secs(2)
} else {
    Duration::from_millis(2)
};
/// 记的结果过了这么久算过期（别的程序在外面建了、删了文件）。
const FRESH: Duration = Duration::from_secs(2);
/// 队列空了，线程再等这么久没有新活就退出。
const LINGER: Duration = Duration::from_millis(100);
/// 现有的线程都在一件活上超过这么久，才再起一条。
const STUCK: Duration = Duration::from_millis(20);
/// 最多同时几条线程。
const WORKERS: usize = 4;
/// 最多记几段字，超过了清掉（在问的不清）。
const KEEP: usize = 4096;
/// 线程的栈：解析路径、`stat`，用不了多少。
const STACK: usize = 64 * 1024;

/// 晚到、和上一次用的不一样的结果来过几次：加进 `theme::generation`。
static FOUND: AtomicU64 = AtomicU64::new(0);
/// 文件可能变了几次（[`changed`]）：记的结果比它旧的算过期。
static EPOCH: AtomicU64 = AtomicU64::new(0);

/// 记着的一段字：打开时用的绝对路径（不在的是 `None`），什么时候问的，问的时候是第几代。
struct Known {
    found: Option<String>,
    at: Instant,
    epoch: u64,
}

/// 在问的一段字。
struct Asking {
    /// 问的线程拿去问的时刻；还排在队列里的是 `None`（排着等的不算盘卡着，FL-1）。
    started: Option<Instant>,
    /// 有问的一方没等到它就交回了（等过了时限，或者这一处的盘卡着没等）：结果晚到、又和记着的不一样时，代数加一，排好的行重排。
    /// 原来只看结果到的那一刻有没有人在等，前一个没等到、后一个等到了的不加，前一个排好的行一直没有链接（FL-5）。
    missed: bool,
    /// 问的线程已经拿去问了，问的一方等满 [`WAIT`] 还没回来：这一处的盘当卡着，直到它回来（FL-5）。
    gave_up: bool,
    epoch: u64,
}

#[derive(Default)]
struct State {
    known: HashMap<String, Known>,
    asking: HashMap<String, Asking>,
    queue: VecDeque<String>,
    /// 起着的线程（编号）各自在问的那一件从什么时候起；闲着等活的是 `None`。
    workers: HashMap<u64, Option<Instant>>,
    next_worker: u64,
    /// 叫醒主循环（`run.rs` 装上；测试里没有）。
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
}

struct Probe {
    state: Mutex<State>,
    /// 问完了一件。
    done: Condvar,
    /// 来了新活。
    work: Condvar,
}

fn probe() -> &'static Probe {
    static PROBE: OnceLock<Probe> = OnceLock::new();
    PROBE.get_or_init(|| Probe {
        state: Mutex::new(State::default()),
        done: Condvar::new(),
        work: Condvar::new(),
    })
}

fn lock(probe: &Probe) -> MutexGuard<'_, State> {
    probe.state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 认出文件的代数：晚到的结果改了什么就加一。
pub fn generation() -> u64 {
    FOUND.load(Ordering::Relaxed)
}

/// 文件可能变了（工具做完、命令跑完、开了新的一轮）：记着的全算过期，下次问到时重问。
pub fn changed() {
    EPOCH.fetch_add(1, Ordering::Relaxed);
}

/// 晚到的结果改了什么时怎么叫醒主循环。
pub fn wake_with(wake: impl Fn() + Send + Sync + 'static) {
    lock(probe()).wake = Some(Arc::new(wake));
}

/// 同一处：同一处的盘卡着时，别的路径也不等。绝对路径是前两段（`/mnt/nas`、`/net/主机`），相对路径是头一段；家目录下面的
/// （`~/…`、写成绝对路径的 `$HOME/…`）是家目录再往下一段（`~/nas`、`/home/名字/nas`）。原来家目录下面的绝对路径都是
/// `/home/名字` 一处、`~/…` 都是 `~` 一处：家目录下面一个挂死的挂载点被提到过，之后家目录下面别的路径都不再问、不画成链接
/// （2026-11-30 帮手一百零四，复核第四节第 3 条）。
fn place(bare: &str) -> &str {
    static HOME: OnceLock<String> = OnceLock::new();
    let home = HOME.get_or_init(|| {
        std::env::var("HOME")
            .map(|h| h.trim_end_matches('/').to_owned())
            .unwrap_or_default()
    });
    // 家目录这一截有多长（`~`、`$HOME`）：下面再取一段。
    let under = match bare.strip_prefix('~') {
        Some(rest) if rest.starts_with('/') => Some(1),
        _ if !home.is_empty()
            && bare
                .strip_prefix(home.as_str())
                .is_some_and(|rest| rest.starts_with('/')) =>
        {
            Some(home.len())
        }
        _ => None,
    };
    if let Some(at) = under {
        let next = bare[at + 1..].find('/').map(|i| at + 1 + i);
        return next.map_or(bare, |end| &bare[..end]);
    }
    let mut cut = bare
        .char_indices()
        .filter(|&(_, c)| c == '/')
        .map(|(i, _)| i);
    let end = match bare.strip_prefix('/') {
        Some(_) => cut.nth(2),
        None => cut.next(),
    };
    end.map_or(bare, |end| &bare[..end])
}

/// 同一处有一件问的线程拿去问了 [`WAIT`] 还没回来，或者线程拿去问了以后有问的一方等满 [`WAIT`] 没等到（[`Asking::gave_up`]）。
/// 还排在队列里的不算：它是在等线程，不是盘卡着（FL-1）。后一条（FL-5）：线程拿走它比问的一方开始等晚一点（起线程、排在别的
/// 后面），只照线程拿走的时刻算，问的一方刚等满时还差这一点，同一处的下一个路径又要等满一次。
fn stalled(state: &State, bare: &str, now: Instant) -> bool {
    let here = place(bare);
    state.asking.iter().any(|(k, a)| {
        (a.gave_up || a.started.is_some_and(|t| now.duration_since(t) >= WAIT)) && place(k) == here
    })
}

/// `bare` 还排在队列里、没有线程拿去问：现有的线程都卡在别的活上时再起一条（[`hire`]），叫一声。不然它排在卡死的盘后面，
/// 一直等到那几条线程回来（FL-1：问的时候有一条闲着的线程就不起新的，那条线程随后拿走排在前面的、挂死的盘上的路径，
/// 后面排着的本机路径就没人问了）。
fn staff(p: &Probe, state: &mut State, bare: &str, now: Instant) {
    if state.asking.get(bare).is_some_and(|a| a.started.is_none()) {
        hire(state, now);
        p.work.notify_one();
    }
}

/// `bare`（去掉了行号）是不是一个在的文件：在的交回打开时用的绝对路径。界面线程最多等 [`WAIT`]。
pub fn ask(bare: &str) -> Option<String> {
    let p = probe();
    let mut state = lock(p);
    let now = Instant::now();
    let epoch = EPOCH.load(Ordering::Relaxed);
    let last = match state.known.get(bare) {
        Some(k) if k.epoch == epoch && now.duration_since(k.at) < FRESH => return k.found.clone(),
        Some(k) => k.found.clone(),
        None => None,
    };
    if stalled(&state, bare, now) {
        if let Some(asking) = state.asking.get_mut(bare) {
            asking.missed = true;
        }
        return last;
    }
    if !state.asking.contains_key(bare) {
        state.asking.insert(
            bare.to_string(),
            Asking {
                started: None,
                missed: false,
                gave_up: false,
                epoch,
            },
        );
        state.queue.push_back(bare.to_string());
        hire(&mut state, now);
        // 一条线程都起不来（线程数到了上限）：这一件没人问，放掉，下次问到时再试；不然它一直「在问」，这一处的盘一直当卡着。
        if state.workers.is_empty() {
            state.asking.remove(bare);
            state.queue.retain(|q| q != bare);
            return last;
        }
        p.work.notify_one();
    }
    let until = now + WAIT;
    loop {
        if !state.asking.contains_key(bare) {
            return state.known.get(bare).and_then(|k| k.found.clone());
        }
        let at = Instant::now();
        let Some(left) = until.checked_duration_since(at).filter(|d| !d.is_zero()) else {
            break;
        };
        staff(p, &mut state, bare, at);
        // 最多等 [`STUCK`] 就醒来看一眼：还排着、线程都卡住了的，再起一条。
        state = p
            .done
            .wait_timeout(state, left.min(STUCK))
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
    if let Some(asking) = state.asking.get_mut(bare) {
        asking.missed = true;
        asking.gave_up |= asking.started.is_some();
    }
    last
}

/// 没有线程、或者现有的都卡在一件活上：再起一条（最多 [`WORKERS`] 条）。
fn hire(state: &mut State, now: Instant) {
    let busy = |b: &Option<Instant>| b.is_some_and(|t| now.duration_since(t) >= STUCK);
    if !state.workers.is_empty()
        && (state.workers.len() >= WORKERS || !state.workers.values().all(busy))
    {
        return;
    }
    let id = state.next_worker;
    state.next_worker += 1;
    state.workers.insert(id, None);
    let spawned = std::thread::Builder::new()
        .name("paths".to_string())
        .stack_size(STACK)
        .spawn(move || work(id));
    if spawned.is_err() {
        state.workers.remove(&id);
    }
}

/// 一条问的线程：队列里有就问，空了再等 [`LINGER`]，还是没有就退出。
fn work(id: u64) {
    let p = probe();
    let mut state = lock(p);
    loop {
        let Some(bare) = state.queue.pop_front() else {
            state.workers.insert(id, None);
            let (back, waited) = p
                .work
                .wait_timeout(state, LINGER)
                .unwrap_or_else(PoisonError::into_inner);
            state = back;
            if waited.timed_out() && state.queue.is_empty() {
                state.workers.remove(&id);
                return;
            }
            continue;
        };
        let now = Instant::now();
        state.workers.insert(id, Some(now));
        if let Some(asking) = state.asking.get_mut(&bare) {
            asking.started = Some(now);
        }
        drop(state);
        let found = super::look(&bare);
        state = lock(p);
        if answered(p, &mut state, bare, found)
            && let Some(wake) = state.wake.clone()
        {
            drop(state);
            wake();
            state = lock(p);
        }
    }
}

/// 问完了一件：记下结果，叫醒等着的。有问的一方没等到（交回的是上一次记的）、结果又和它不一样的，代数加一（排好的行照它
/// 重排），交回真：要叫醒主循环。
fn answered(p: &Probe, state: &mut State, bare: String, found: Option<String>) -> bool {
    let asked = state.asking.remove(&bare);
    let before = state.known.get(&bare).and_then(|k| k.found.clone());
    // 不在问的表里的（不会有）照原来当没人等到。
    let missed = asked.as_ref().is_none_or(|a| a.missed);
    let epoch = asked.map_or_else(|| EPOCH.load(Ordering::Relaxed), |a| a.epoch);
    let moved = found != before;
    if state.known.len() >= KEEP {
        state.known.clear();
    }
    state.known.insert(
        bare,
        Known {
            found,
            at: Instant::now(),
            epoch,
        },
    );
    p.done.notify_all();
    let bump = moved && missed;
    if bump {
        FOUND.fetch_add(1, Ordering::Relaxed);
    }
    bump
}

#[cfg(test)]
mod tests;
