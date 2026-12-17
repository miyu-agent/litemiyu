//! 会话专属的通道（CT-1，2026-12-14）：模型在 shell 里执行 `"$LITEMIYU_BIN" tool <名> …` 时，命令经这条通道把调用交回正在运行
//! 的会话，会话用原生调用的那一套代码去跑，结果交回命令打印出来。
//!
//! - 一个会话一个 Unix 套接字，放在 `$XDG_RUNTIME_DIR/litemiyu-<uid>/` 或者临时目录下的 `litemiyu-<uid>/`（[`crate::peers::spot`]：
//!   只有自己能进的目录，地址放不下的换下一处），名字是 `t-` 加 16 位随机十六进制。绑好改成 0600。
//! - 令牌：32 位随机十六进制，经环境变量交给这个会话起的命令（[`Door::vars`]）。环境变量里的令牌后面接 `.` 和外层调用的编号，
//!   会话只核对前一半；不对的连接读完那一问当场断开，什么都不答。不同会话的令牌互不通用（各自随机）。
//! - 整个进程一条小线程看着所有会话的套接字（[`hub`]，会话再多也只多一条线程）；连上来的每一条连接一条短命的小线程：读那一问、
//!   核对令牌，经 [`crate::mpsc`] 交给会话线程（[`Door::take`]，工具在会话线程上跑：`Conn` 里有 `RefCell`，跨不了线程），等回信。
//!   等着时每 [`PEEK`] 看一眼命令那一头还在不在，不在了的记下（[`Ask::gone`]），内层的调用照它停下。
//! - 排着的最多 [`QUEUE_MAX`] 件，再来的回「排队满了」。会话放下门（会话结束）时排着的、正在等的都回「会话已经结束」，套接字
//!   文件删掉，再来的连不上。

mod hub;
pub mod wire;

use std::io::{BufReader, Read};
use std::os::fd::AsFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::drivers::media::Image;
use crate::mpsc;
use crate::peers::spot;
pub use wire::{Op, Status};

/// 程序的位置。
pub const BIN: &str = "LITEMIYU_BIN";
/// 套接字的位置。
pub const SOCK: &str = "LITEMIYU_TOOL_SOCK";
/// 令牌（后面接 `.` 和外层调用的编号）。
pub const TOKEN: &str = "LITEMIYU_TOOL_TOKEN";

/// 排着的调用最多几件。
pub const QUEUE_MAX: usize = 32;
/// 等回信时多久看一眼命令那一头还在不在。
const PEEK: Duration = Duration::from_millis(50);
/// 读一问最多等多久（命令那一头连上了不说话的不一直占着）。
const READ_WAIT: Duration = Duration::from_secs(10);
/// 线程的栈。
const STACK: usize = 128 * 1024;

/// 监听线程、等回信的线程和会话线程共用的。
struct Shared {
    secret: String,
    closed: AtomicBool,
    queued: AtomicUsize,
    /// 有新的一问交进来了：叫醒闲着的会话线程（全屏界面、ACP、子代理各自的收件箱）。
    wake: Arc<dyn Fn() + Send + Sync>,
}

/// 交给会话线程的一问。
pub struct Ask {
    /// 外层调用的编号（环境变量里令牌的后一半；人用 `!` 打的命令里的是空的）。
    pub parent: String,
    pub op: Op,
    pub name: String,
    /// 命令那一头的工作目录（CT-9b，[`wire::Request::cwd`]）。
    pub cwd: Option<PathBuf>,
    pub args: String,
    gone: Arc<AtomicBool>,
    reply: mpsc::Sender<(Status, String)>,
}

impl Ask {
    /// 命令那一头已经不在了（被杀、被中断）：内层的调用照它停下。
    pub fn gone(&self) -> bool {
        self.gone.load(Ordering::SeqCst)
    }

    /// 答它。命令那一头不在了的答不到，不碍事。
    pub fn answer(self, status: Status, body: String) {
        let _ = self.reply.send((status, body));
    }
}

/// 一个会话的通道（会话放下它就关）。
pub struct Door {
    shared: Arc<Shared>,
    asks: mpsc::Receiver<Ask>,
    path: PathBuf,
    bin: String,
    /// 内层调用的编号用到第几了。
    seq: AtomicU64,
    /// 在 [`hub`] 里登记的编号。
    id: u64,
    /// 前台 `shell` 跑着时（CT-4，[`Door::collect`]）：外层调用的编号和这期间经命令调的工具交回的图。
    pictures: Mutex<Option<(String, Vec<Image>)>>,
}

impl Door {
    /// 开一个：`wake` 在交进新的一问时叫（叫醒闲着的会话线程）。开不了的（没有合用的目录、地址太长、读不到随机数、绑不上）是
    /// `None`：这个会话起的命令拿不到通道，`litemiyu tool` 照「连不上」报。
    pub fn open(wake: Arc<dyn Fn() + Send + Sync>) -> Option<Door> {
        let bin = std::env::current_exe().ok()?.to_str()?.to_owned();
        let secret = random_hex()?;
        // 不以 `.sock` 结尾：和同一个目录里的门铃（`peers/bell.rs`）分开。
        let name = format!("t-{}.door", &random_hex()?[..16]);
        let uid = spot::euid();
        let bases = spot::runtime(uid)
            .into_iter()
            .chain(std::iter::once(std::env::temp_dir()));
        let (listener, path) = bases
            .filter_map(|base| spot::folder(&base, uid, true).ok())
            .map(|dir| dir.join(&name))
            .filter(|path| spot::fits(path))
            .find_map(|path| Some((UnixListener::bind(&path).ok()?, path)))?;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        let shared = Arc::new(Shared {
            secret,
            closed: AtomicBool::new(false),
            queued: AtomicUsize::new(0),
            wake,
        });
        let (tx, asks) = mpsc::channel();
        let id = hub::add(listener, Arc::clone(&shared), tx);
        let Some(id) = id else {
            let _ = std::fs::remove_file(&path);
            return None;
        };
        Some(Door {
            shared,
            asks,
            path,
            bin,
            seq: AtomicU64::new(0),
            id,
            pictures: Mutex::default(),
        })
    }

    /// 前台 `shell`（外层调用 `parent`）开跑：这以后经命令调的工具交回的图收起来（[`Door::attach`]），跑完由 [`Door::collected`]
    /// 一起交回，挂到这次 `shell` 的结果上（CT-4：模型看得到 MCP 工具交回的图）。
    pub fn collect(&self, parent: &str) {
        *self.pictures.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((parent.to_owned(), Vec::new()));
    }

    /// 前台 `shell` 跑完：交回收起来的图，不再收。
    pub fn collected(&self) -> Vec<Image> {
        self.pictures
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .map(|(_, images)| images)
            .unwrap_or_default()
    }

    /// 外层调用 `parent` 里一次内层调用交回的图：外层正是在跑的前台 `shell` 的收起来；别的（后台命令、`!` 命令里调的）不收，
    /// 只记在内层调用那一条上。
    pub fn attach(&self, parent: &str, images: &[Image]) {
        let mut slot = self.pictures.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((running, got)) = slot.as_mut()
            && running == parent
        {
            got.extend_from_slice(images);
        }
    }

    /// 交给命令的三个环境变量：程序的位置、套接字、令牌（后面接 `.` 和外层调用的编号 `parent`）。
    pub fn vars(&self, parent: &str) -> Vec<(&'static str, String)> {
        vec![
            (BIN, self.bin.clone()),
            (SOCK, self.path.display().to_string()),
            (TOKEN, format!("{}.{parent}", self.shared.secret)),
        ]
    }

    /// 取一件排着的（没有的是 `None`，不等）。
    pub fn take(&self) -> Option<Ask> {
        self.asks.try_recv().ok()
    }

    /// 下一个内层调用的编号：外层的编号后面接 `.i` 和这个会话里的序号。
    pub fn inner_id(&self, parent: &str) -> String {
        let n = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        match parent.is_empty() {
            true => format!("i{n}"),
            false => format!("{parent}.i{n}"),
        }
    }

    /// 内层调用的编号 `inner`（[`Door::inner_id`] 给的）是在哪一次外层调用里办的：外层调用的编号；人用 `!` 打的命令里办的、
    /// 不是内层调用的编号的是 `None`。
    pub fn outer_of(inner: &str) -> Option<&str> {
        let (outer, n) = inner.rsplit_once(".i")?;
        (!outer.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            .then_some(outer)
    }

    /// 套接字在哪（测试用）。
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::SeqCst);
        // 不再看这个套接字；排着的随收的一头放下，等回信的那几条收到「断开」，答「会话已经结束」。
        hub::remove(self.id);
        let _ = std::fs::remove_file(&self.path);
    }
}

/// 16 字节随机数写成 32 位十六进制；读不到 `/dev/urandom` 的是 `None`。
fn random_hex() -> Option<String> {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .ok()?;
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// 逐字节比、不提前收手。
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// 一条连接：读那一问、核对令牌，交给会话线程，等回信。令牌不对的什么都不答，断开。
fn handle(stream: &UnixStream, shared: &Arc<Shared>, tx: &mpsc::Sender<Ask>) {
    let _ = stream.set_read_timeout(Some(READ_WAIT));
    let Ok(request) = wire::read_request(&mut BufReader::new(stream)) else {
        return;
    };
    let (secret, parent) = request
        .token
        .split_once('.')
        .unwrap_or((request.token.as_str(), ""));
    if !same(secret.as_bytes(), shared.secret.as_bytes()) {
        return;
    }
    let mut writer = stream;
    if shared.closed.load(Ordering::SeqCst) {
        let _ = wire::write_answer(&mut writer, Status::Ended, "");
        return;
    }
    if shared.queued.fetch_add(1, Ordering::SeqCst) >= QUEUE_MAX {
        shared.queued.fetch_sub(1, Ordering::SeqCst);
        let _ = wire::write_answer(&mut writer, Status::Busy, "");
        return;
    }
    let (reply, answers) = mpsc::channel();
    let gone = Arc::new(AtomicBool::new(false));
    let ask = Ask {
        parent: parent.to_owned(),
        op: request.op,
        name: request.name,
        cwd: request.cwd,
        args: request.args,
        gone: Arc::clone(&gone),
        reply,
    };
    match tx.send(ask) {
        Ok(()) => {
            (shared.wake)();
            wait(stream, &answers, &gone);
        }
        Err(_) => {
            let _ = wire::write_answer(&mut writer, Status::Ended, "");
        }
    }
    shared.queued.fetch_sub(1, Ordering::SeqCst);
}

/// 等会话线程的回信，答给命令；等着时命令那一头读得到东西（关了、被杀了）的记下 `gone`。会话放下了收的一头的答「会话已经结束」。
fn wait(stream: &UnixStream, answers: &mpsc::Receiver<(Status, String)>, gone: &AtomicBool) {
    let (status, body) = loop {
        match answers.recv_timeout(PEEK) {
            Ok(answer) => break answer,
            Err(mpsc::RecvTimeoutError::Disconnected) => break (Status::Ended, String::new()),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if !gone.load(Ordering::SeqCst) && peer_left(stream) {
                    gone.store(true, Ordering::SeqCst);
                }
            }
        }
    };
    if !gone.load(Ordering::SeqCst) {
        let mut writer = stream;
        let _ = wire::write_answer(&mut writer, status, &body);
    }
}

/// 命令那一头问完以后不会再写：读得到东西、挂断了的就是不在了。
fn peer_left(stream: &UnixStream) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let now = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let fd = stream.as_fd();
    let mut fds = [PollFd::new(&fd, PollFlags::IN)];
    matches!(poll(&mut fds, Some(&now)), Ok(n) if n > 0) && !fds[0].revents().is_empty()
}

#[cfg(test)]
mod tests;
