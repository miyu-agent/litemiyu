//! 看门的线程（旧程序每个起来的服务一个异步任务 `watch_over`；这里整个进程一条）：有服务连着时才有它，没有了就退。它看着
//! 每个连着的服务，断了的、闲够了的收掉（关标准输入、等一会儿、整组杀掉）；程序退出时 [`stop_all`] 当场整组杀掉。
//!
//! 只记服务的弱引用：服务没人要了（会话结束）由它自己的 `Drop` 收掉，这里跟着认不出它就不记了。

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use super::server::{GRACE, Server};

/// 看门的线程看着的一样：MCP 服务。
pub(crate) trait Kept: Send + Sync {
    /// 该收了的交回收的那一下（在看门的线程上做，不拿着锁）；已经不连着、不用再看的交回 `Ok(None)`；还不到的交回下一次该看的
    /// 时刻。
    fn due(&self) -> Result<Option<Box<dyn FnOnce() + Send>>, Instant>;

    /// 当场整组杀掉（程序退出）。
    fn kill(&self);

    /// 被叫醒时（[`poke`]：MCP 服务说工具变了）看一眼要不要做什么：MCP 服务说过工具变了、后台没在列的，当场在后台再列一次
    /// （同旧程序 `watch_over` 收到「变了」就列）。不拿着看门的锁做。
    #[optimize(size)]
    fn refresh(self: Arc<Self>) {}
}

impl Kept for Server {
    #[optimize(size)]
    fn due(&self) -> Result<Option<Box<dyn FnOnce() + Send>>, Instant> {
        Ok(Server::due(self)?.map(|client| {
            let finish: Box<dyn FnOnce() + Send> = Box::new(move || client.wire.finish(GRACE));
            finish
        }))
    }

    #[optimize(size)]
    fn kill(&self) {
        Server::kill(self);
    }

    #[optimize(size)]
    fn refresh(self: Arc<Self>) {
        Server::relist_soon(&self);
    }
}

/// 看门的线程的栈：只比时刻、收进程。
const STACK: usize = 64 * 1024;

/// 最久隔多久看一次（服务的闲置时限很长，这里不睡过头就行）。
const LONGEST: Duration = Duration::from_secs(60);

struct Keeper {
    servers: Vec<Weak<dyn Kept>>,
    running: bool,
    /// 有服务说工具变了，还没看（[`poke`]）。
    poked: bool,
}

static KEEPER: Mutex<Keeper> = Mutex::new(Keeper {
    servers: Vec::new(),
    running: false,
    poked: false,
});
static WAKE: Condvar = Condvar::new();

#[optimize(size)]
fn lock() -> MutexGuard<'static, Keeper> {
    KEEPER.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `kept`（服务）刚起来：记下，叫醒看门的（没有的起一条）。
#[optimize(size)]
pub(crate) fn watch(kept: Weak<dyn Kept>) {
    let mut keeper = lock();
    keeper
        .servers
        .retain(|s| s.strong_count() > 0 && !s.ptr_eq(&kept));
    keeper.servers.push(kept);
    if keeper.running {
        WAKE.notify_all();
        return;
    }
    let started = std::thread::Builder::new()
        .name("mcp-keeper".into())
        .stack_size(STACK)
        .spawn(run);
    keeper.running = started.is_ok();
}

/// 有服务说工具变了（读服务输出的线程、读网址回应的线程收到 `notifications/tools/list_changed`）：叫醒看门的，让它照
/// [`Kept::refresh`] 当场再列一次。只在服务推来时才叫，空闲时不多醒。
#[optimize(size)]
pub(crate) fn poke() {
    let mut keeper = lock();
    keeper.poked = true;
    WAKE.notify_all();
}

/// 看门：算出最早该看的时刻，睡到那时（有新服务起来会被叫醒），收掉该收的。一个都不连着了就退。
#[optimize(size)]
fn run() {
    let mut keeper = lock();
    loop {
        if std::mem::take(&mut keeper.poked) {
            let all: Vec<Arc<dyn Kept>> = keeper.servers.iter().filter_map(Weak::upgrade).collect();
            drop(keeper);
            for kept in all {
                kept.refresh();
            }
            keeper = lock();
        }
        let mut next = Instant::now() + LONGEST;
        let mut due = Vec::new();
        keeper.servers.retain(|weak| {
            let Some(server) = weak.upgrade() else {
                return false;
            };
            match server.due() {
                Ok(Some(finish)) => {
                    due.push(finish);
                    false
                }
                Ok(None) => false,
                Err(at) => {
                    next = next.min(at);
                    true
                }
            }
        });
        if !due.is_empty() {
            // 收进程要等一会儿：不拿着锁等，别的服务照常能记进来。
            drop(keeper);
            for finish in due {
                finish();
            }
            keeper = lock();
            continue;
        }
        if keeper.servers.is_empty() {
            keeper.running = false;
            return;
        }
        let wait = next
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(10));
        keeper = WAKE
            .wait_timeout(keeper, wait)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
}

/// 程序退出前：连着的服务都当场整组杀掉（`ask` 收到 Ctrl+C、全屏界面退出时，同 `shell` 的后台命令，[`crate::tools::stop_jobs`]）。
#[optimize(size)]
pub fn stop_all() {
    let servers: Vec<Arc<dyn Kept>> = lock().servers.iter().filter_map(Weak::upgrade).collect();
    for server in servers {
        server.kill();
    }
}
