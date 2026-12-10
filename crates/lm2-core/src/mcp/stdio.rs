//! 本机拉起的服务（照旧程序 `mcp/launch.rs`、`mcp/link.rs`）：起进程，经它的标准输入输出一行一条地说 JSON-RPC。
//!
//! - 起：程序照命令第一项交给系统找（只有名字的照 `PATH`），工作目录是状态那一处的 `mcp/<服务名>/`，环境是这个进程的加上配置
//!   写的（引用的在起的这一刻取，取不到的不设），标准错误接到 `<状态>/logs/mcp-<服务名>.stderr`（拉起前超过 1 MiB 的先挪成
//!   `.old`）。自成一个进程组：停的时候整组杀掉，它自己再起的子进程（`npx` 起的 `node` 这一类）一起没。
//! - 读：一条线程（小栈）一行行读它的标准输出，回应交给在等的那一个，它反过来的请求当场回（`ping` 回空的，别的「没有这个
//!   方法」），「工具变了」数一次；读到头、一行太长（[`LINE_LIMIT`]）、读不了，这条连接就断了，在等的都收到 [`Failed::Closed`]。
//! - 写：调的那条线程自己写一行（锁着标准输入）。管子不阻塞（[`super::outlet`]）：写不下的等可写，照调用的时限、停没停；
//!   没写完的（对方不读、停了、到了时限）也算断了。
//! - 等：照编号等回应，每 50 毫秒看一眼调的一方停没停、到没到时限；不等了的拿掉，要发取消的发 `notifications/cancelled`。
//!
//! 和旧程序不一样的：旧的起在一个看门的 `/bin/sh` 的组里（主程序没了它跟着没）；这里同 `shell` 的命令自成一组，程序退出时
//! 由 [`super::stop_all`] 整组杀掉。服务推来的进度（`notifications/progress`）认得、丢掉：旧程序交给界面，界面也不画（见
//! [`super`] 的说明）。

use crate::mpsc;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use super::failed::{self, Failed, Incoming, LINE_LIMIT, Stop};
use super::json::J;

/// 读的那条线程的栈：一行行认 JSON（不递归），一行的字节在堆上。
const READER_STACK: usize = 128 * 1024;

/// 标准错误的文件拉起前超过这么大的挪走：1 MiB。
pub(super) const LARGEST: u64 = 1 << 20;

/// 等回应时多久看一眼停没停。
const TICK: Duration = super::outlet::TICK;

/// 不是调用的那几样（读的线程回服务的请求、发通知）最多等多久写进去：对方这么久不读它的标准输入，算断了。
const BRIEF: Duration = Duration::from_secs(10);

/// 怎么起：程序、参数、另给的环境变量（引用的已经取出来了：里面有密钥，不打出来）。
pub(crate) struct Launch {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

#[optimize(size)]
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 读写两头和发请求的一方共用的。
struct Shared {
    input: Mutex<Option<ChildStdin>>,
    waiting: Mutex<HashMap<u64, mpsc::Sender<Result<J, J>>>>,
    open: AtomicBool,
    /// 服务说工具变了几次。
    changes: AtomicU64,
}

impl Shared {
    /// 断了：在等的都放下（它们收到 [`Failed::Closed`]）。
    #[optimize(size)]
    fn close(&self) {
        self.open.store(false, Ordering::SeqCst);
        lock(&self.waiting).clear();
    }

    /// 写一行（[`super::outlet::write`]）：最晚写到 `until`，`stop` 了、断了（[`Pipe::finish`]）的不写了。没写完的算断了。
    #[optimize(size)]
    fn write(&self, line: &[u8], until: Option<Instant>, stop: Stop<'_>) -> bool {
        let mut input = lock(&self.input);
        let Some(pipe) = input.as_mut() else {
            return false;
        };
        let closed = || stop() || !self.open.load(Ordering::SeqCst);
        let written = super::outlet::write(pipe, line, until, &closed);
        if !written {
            drop(input);
            self.close();
        }
        written
    }
}

/// 连着的一个进程。
pub(crate) struct Pipe {
    shared: Arc<Shared>,
    child: Mutex<Option<Child>>,
    /// 看门的 `/bin/sh`（同后台命令，`jobs::run::watcher`）：主程序没了（`kill -9` 也算）它杀掉服务那一组。起不来的没有。
    watch: Mutex<Option<Child>>,
    /// 读标准错误的那条线程收尾的那一头（[`super::errlog::Done`]）：收掉服务以后放下。
    errlog: Mutex<Option<super::errlog::Done>>,
    next: AtomicU64,
}

impl Pipe {
    /// 起 `launch`：工作目录 `dir`（没有的建），标准错误接到 `log`。
    #[optimize(size)]
    pub(crate) fn spawn(launch: &Launch, dir: &Path, log: &Path) -> std::io::Result<Pipe> {
        crate::private::dirs(dir)?;
        let (errors, errlog) = super::errlog::piped(log)?;
        // 起在新的会话里（没有控制终端，`tools/shell/alone.rs`；不常起，用标准库的 `setsid`），自成一组。主程序没了它跟着没（同
        // 旧程序 `mcp/launch.rs` 的 lifeline）：看门的后起、记着这一组。
        let mut child = Command::new(&launch.program)
            .args(&launch.args)
            .envs(launch.env.iter().map(|(k, v)| (k, v)))
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(errors)
            .setsid(true)
            .spawn()?;
        let watch = crate::jobs::run::watcher(child.id());
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            kill(&mut child, watch);
            return Err(std::io::Error::other("no pipes"));
        };
        if let Err(e) = super::outlet::nonblocking(&input) {
            kill(&mut child, watch);
            return Err(e);
        }
        let shared = Arc::new(Shared {
            input: Mutex::new(Some(input)),
            waiting: Mutex::new(HashMap::new()),
            open: AtomicBool::new(true),
            changes: AtomicU64::new(0),
        });
        let reading = Arc::clone(&shared);
        let started = std::thread::Builder::new()
            .name("mcp-read".into())
            .stack_size(READER_STACK)
            .spawn(move || read(output, &reading));
        if let Err(e) = started {
            kill(&mut child, watch);
            return Err(e);
        }
        Ok(Pipe {
            shared,
            child: Mutex::new(Some(child)),
            watch: Mutex::new(watch),
            errlog: Mutex::new(errlog),
            next: AtomicU64::new(1),
        })
    }

    #[optimize(size)]
    pub(crate) fn is_open(&self) -> bool {
        self.shared.open.load(Ordering::SeqCst)
    }

    #[optimize(size)]
    pub(crate) fn changes(&self) -> u64 {
        self.shared.changes.load(Ordering::SeqCst)
    }

    /// 发请求 `method`，等回应：`wait` 是最多等多久（没写的一直等），`stop` 交回 `true` 时不等了。`cancel` 的，没等到回应就
    /// 不等了时发 `notifications/cancelled`（握手那几个不发：MCP 规范不许取消 `initialize`）。
    #[optimize(size)]
    pub(crate) fn ask(
        &self,
        method: &str,
        params: J,
        wait: Option<Duration>,
        stop: Stop<'_>,
        cancel: bool,
    ) -> Result<J, Failed> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (reply, answer) = mpsc::channel();
        {
            let mut waiting = lock(&self.shared.waiting);
            if !self.is_open() {
                return Err(Failed::Closed);
            }
            waiting.insert(id, reply);
        }
        // 时限从写请求以前算起：对方不读、写不进去的，到了时限照样回来（审计 2026-11-28 第 10 条）。
        let deadline = wait.map(|w| Instant::now() + w);
        if !self
            .shared
            .write(&failed::request(id, method, params), deadline, stop)
        {
            return Err(if stop() {
                Failed::Stopped
            } else if deadline.is_some_and(|d| Instant::now() >= d) {
                Failed::TimedOut
            } else {
                Failed::Closed
            });
        }
        loop {
            match answer.recv_timeout(TICK) {
                Ok(Ok(result)) => return Ok(result),
                Ok(Err(error)) => return Err(failed::rpc(&error)),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Failed::Closed),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            let gave_up = if stop() {
                Some(Failed::Stopped)
            } else if deadline.is_some_and(|d| Instant::now() >= d) {
                Some(Failed::TimedOut)
            } else {
                None
            };
            if let Some(why) = gave_up {
                let was_waiting = lock(&self.shared.waiting).remove(&id).is_some();
                if was_waiting && cancel {
                    self.tell(
                        "notifications/cancelled",
                        J::obj()
                            .with("requestId", J::Num(id.to_string()))
                            .with("reason", J::str_of("the caller stopped waiting")),
                    );
                }
                return Err(why);
            }
        }
    }

    /// 发通知。断了的不发；对方一个 [`TICK`] 里都不收的（不读它的标准输入）算断了：调用停下、到了时限时发的取消，不让停下的
    /// 一方再等。
    #[optimize(size)]
    pub(crate) fn tell(&self, method: &str, params: J) {
        if self.is_open() {
            let until = Instant::now() + TICK;
            self.shared
                .write(&failed::notice(method, params), Some(until), &|| false);
        }
    }

    /// 停：关它的标准输入（MCP 的 stdio 关法，服务读到头自己退出），等它退出最多 `grace`，没退的杀掉；最后整组杀掉。
    /// 先记下断了：正写不进去的一方一个 [`TICK`] 里放下标准输入的锁。
    #[optimize(size)]
    pub(crate) fn finish(&self, grace: Duration) {
        self.shared.close();
        drop(lock(&self.shared.input).take());
        let Some(mut child) = lock(&self.child).take() else {
            return;
        };
        let until = Instant::now() + grace;
        while Instant::now() < until {
            match crate::tools::shell::alone::ended(&child) {
                Ok(false) => std::thread::sleep(Duration::from_millis(20)),
                _ => break,
            }
        }
        kill(&mut child, lock(&self.watch).take());
        drop(lock(&self.errlog).take());
        self.shared.close();
    }
}

impl Drop for Pipe {
    /// 没收尾就丢了：整组杀掉。
    #[optimize(size)]
    fn drop(&mut self) {
        drop(lock(&self.shared.input).take());
        if let Some(mut child) = lock(&self.child).take() {
            kill(&mut child, lock(&self.watch).take());
        }
        drop(lock(&self.errlog).take());
    }
}

/// 整组杀掉、收掉看门的，再收尸（组号是它自己的进程号，收尸以前一直占着）。组里已经没有进程的不算出错。
#[optimize(size)]
fn kill(child: &mut Child, watch: Option<Child>) {
    crate::tools::shell::alone::kill_group(child);
    let _ = child.kill();
    unguard(watch);
    let _ = child.wait();
}

/// 看门的收掉（起不来服务、收尾时）：杀了、收尸。
#[optimize(size)]
fn unguard(watch: Option<Child>) {
    if let Some(mut w) = watch {
        let _ = w.kill();
        let _ = w.wait();
    }
}

/// 读的一头：一行行认，回应交给在等的，服务的请求当场回，通知照种类办。读到头、太长、读不了就断了。
#[optimize(size)]
fn read(output: ChildStdout, shared: &Shared) {
    let mut reader = BufReader::new(output);
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut reader)
            .take(LINE_LIMIT as u64 + 1)
            .read_until(b'\n', &mut line)
        {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if line.last() == Some(&b'\n') {
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
        } else if line.len() > LINE_LIMIT {
            break;
        }
        match failed::parse(&line) {
            Incoming::Answer(id, outcome) => {
                let reply = lock(&shared.waiting).remove(&id);
                if let Some(reply) = reply {
                    let _ = reply.send(outcome);
                }
            }
            Incoming::Request(id, method) => {
                let until = Instant::now() + BRIEF;
                shared.write(&failed::answer(id, &method), Some(until), &|| false);
            }
            Incoming::Notice(method, _) => {
                if method == "notifications/tools/list_changed" {
                    shared.changes.fetch_add(1, Ordering::SeqCst);
                    super::keeper::poke();
                }
            }
            Incoming::Bad => {}
        }
        if line.capacity() > 1 << 20 {
            line = Vec::new();
        }
    }
    shared.close();
}

/// 打开 `path` 接标准错误：目录没有的建，太大的先挪成 `.old`，追加。
#[optimize(size)]
pub(crate) fn stderr(path: &Path) -> std::io::Result<std::fs::File> {
    if let Some(dir) = path.parent() {
        crate::private::dirs(dir)?;
    }
    if std::fs::metadata(path).is_ok_and(|meta| meta.len() > LARGEST) {
        let mut old = path.as_os_str().to_owned();
        old.push(".old");
        std::fs::rename(path, old)?;
    }
    let file = crate::private::options()
        .create(true)
        .append(true)
        .open(path)?;
    crate::private::tighten_file(&file);
    Ok(file)
}
