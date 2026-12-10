//! 文件在不在，在别的线程里问（帮手七十四，2026-11-28，审计第一批第 5 条）：步骤标题、回答里写的路径原来在界面线程上同步
//! `stat`，没有缓存；落在挂死的网络盘上时界面整个卡死，流式时每帧再卡一次。
//!
//! - 问过的照那段字记住，在有效期内不重问：工具做完、人跑的命令做完、后台命令结束、开了新的一轮（[`changed`]），或者记了
//!   [`FRESH`] 以上的算过期。
//! - 要问的放进队列，由做完就退的线程去问（队列空了再等 [`LINGER`]，没有新活就退出，不常驻）。界面线程最多等 [`WAIT`]：本机的盘
//!   上只要几微秒，平常照旧在同一帧里拿到结果；等不到的这一帧当它不在，同一处（[`place`]）的盘卡着的时候以后也不等、不再问。
//! - 晚到的结果和界面上一次用的不一样：认出文件的代数加一（排好的行的缓存照 `theme::generation` 认，代数一变就重排），再叫醒主循环。
//! - 卡在挂死的盘上的线程回不来：现有的都在一件活上超过 [`STUCK`] 才再起一条，最多 [`WORKERS`] 条。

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
    /// 放进队列的时刻。
    since: Instant,
    /// 界面线程正在等它（等到了的不用重排）。
    waiting: bool,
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

/// 同一处有一件问了 [`WAIT`] 还没回来。
fn stalled(state: &State, bare: &str, now: Instant) -> bool {
    let here = place(bare);
    state
        .asking
        .iter()
        .any(|(k, a)| now.duration_since(a.since) >= WAIT && place(k) == here)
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
        return last;
    }
    if !state.asking.contains_key(bare) {
        state.asking.insert(
            bare.to_string(),
            Asking {
                since: now,
                waiting: false,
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
        match state.asking.get_mut(bare) {
            Some(asking) => asking.waiting = true,
            None => return state.known.get(bare).and_then(|k| k.found.clone()),
        }
        let Some(left) = until
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
        else {
            break;
        };
        state = p
            .done
            .wait_timeout(state, left)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
    if let Some(asking) = state.asking.get_mut(bare) {
        asking.waiting = false;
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
        state.workers.insert(id, Some(Instant::now()));
        drop(state);
        let found = super::look(&bare);
        state = lock(p);
        let asked = state.asking.remove(&bare);
        let before = state.known.get(&bare).and_then(|k| k.found.clone());
        let waited = asked.as_ref().is_some_and(|a| a.waiting);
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
        // 界面没在等（等过了时限）、结果又和它上一次用的不一样：重排、叫醒。
        if moved && !waited {
            FOUND.fetch_add(1, Ordering::Relaxed);
            if let Some(wake) = state.wake.clone() {
                drop(state);
                wake();
                state = lock(p);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{generation, place};

    /// 后台那条路、真的文件：问到有答案为止（时限放宽到 20 秒，不靠头一次赶得上），在的交回绝对路径，不在的一直是 `None`。
    #[test]
    fn a_real_file_is_found_through_the_background_thread() {
        let dir = std::env::temp_dir().join(format!("lm2-probe-real-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("在的👍🏽.rs");
        std::fs::write(&file, "x").unwrap();
        let shown = file.canonicalize().unwrap().display().to_string();
        let end = Instant::now() + Duration::from_secs(20);
        let got = loop {
            if let Some(got) = crate::local::existing(&format!("{shown}:7")) {
                break got;
            }
            assert!(Instant::now() < end, "20 秒里一直没问到");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(got, shown);
        assert_eq!(crate::local::existing(&format!("{shown}.gone")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 等不到的这一次当它不在；结果晚到了记下来、代数加一（排好的行照它重排，链接补上），以后问到的是它。
    #[test]
    fn a_late_answer_is_remembered_and_bumps_the_generation() {
        let path = format!("{}/c/晚到的👍🏽.rs", crate::local::hung::PREFIX);
        let before = generation();
        assert_eq!(crate::local::existing(&path), None, "头一次等不到");
        let end = Instant::now() + Duration::from_secs(20);
        while crate::local::existing(&path).is_none() {
            assert!(Instant::now() < end, "结果一直没到");
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(
            crate::local::existing(&path).as_deref(),
            Some(path.as_str())
        );
        assert!(generation() > before, "晚到、变了的结果让代数加一");
    }

    #[test]
    fn the_place_is_the_first_two_parts_of_the_path() {
        assert_eq!(place("/mnt/nas/备份/a.txt"), "/mnt/nas");
        assert_eq!(place("/net/主机"), "/net/主机");
        assert_eq!(place("/etc"), "/etc");
        assert_eq!(
            place("~/文档/a.md"),
            "~/文档",
            "家目录下面再取一段（帮手一百零四）"
        );
        assert_eq!(place("src/main.rs"), "src");
        assert_eq!(place("Cargo.toml"), "Cargo.toml");
    }

    /// 家目录下面的两个地方不算同一处：一个挂死了，另一个照样问（2026-11-30 帮手一百零四，复核第四节第 3 条）。
    #[test]
    fn paths_under_home_are_told_apart_one_level_below_it() {
        assert_ne!(place("~/挂死的盘/a.txt"), place("~/文档/b😀.md"));
        assert_eq!(place("~/文档/b😀.md"), place("~/文档/子目录/c.md"));
        assert_eq!(place("~/a.txt"), "~/a.txt");
        let home = std::env::var("HOME").unwrap_or_default();
        let home = home.trim_end_matches('/');
        if !home.is_empty() {
            let (hung, other) = (
                format!("{home}/挂死的盘/a.txt"),
                format!("{home}/文档/b😀.md"),
            );
            assert_ne!(place(&hung), place(&other), "{hung} 和 {other}");
            assert_eq!(place(&other), format!("{home}/文档"));
            assert_eq!(
                place(&format!("{home}文档😀/x")),
                place(&format!("{home}文档😀/y"))
            );
        }
    }
}
