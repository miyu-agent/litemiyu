//! 开着的窗口等收件目录（同旧程序 `peers/listen.rs`）：一个主会话一条小线程，会话开好以后才起（空闲的窗口不起，第七节）、会话
//! 停下时跟着停。先绑门铃（[`super::bell::bind`]），再扫一遍目录（没开着时攒下的），照文件名一封一封交给会话那一头
//! （[`Arrived`]），交了的删掉；之后门铃每响一次扫一遍（读掉套接字里的字节，不看内容）。绑不上门铃的每 5 秒扫一次。
//!
//! 绑上门铃的不定时扫（2026-12-03，PL-1，项目主人定）：放着不动时这条线程一次都不醒。门铃的文件被别人删了的（少见）敲不响，
//! 信留在收件目录里，下次打开这个会话时读；信不会丢。停的时候敲的是绑的时候就连上的那一头（[`super::bell::Bound::knocker`]），
//! 门铃的文件没了也敲得响，不然等门铃的线程停不下来。

use crate::mpsc;
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use super::letter::{self, Letter};

/// 测试的口子：设了的，敲自己的门铃一律敲不响（[`Listener::start`]，同 `lm2-ui/src/reader.rs` 的同名口子）。
const KNOCK_LOST: &str = "LITEMIYU_TEST_KNOCK_LOST";
/// 绑不上门铃的隔多久扫一次（同旧程序 `Bell::bare`）。
const BARE: Duration = Duration::from_secs(5);
/// 线程的栈：只读文件、读门铃。
const STACK: usize = 64 * 1024;

/// 收件目录里读到一封交给会话那一头：交回真的办了（删掉），假的留着下次再交（会话在停下）。
pub type Arrived = Arc<dyn Fn(&Letter) -> bool + Send + Sync>;

/// 连在自己门铃上的那一头：线程绑好以后放进来，绑不上的一直是空的。
type Knock = Arc<Mutex<Option<UnixDatagram>>>;

/// 等收件目录的那条线程：放下时停。
pub struct Listener {
    dir: PathBuf,
    stop: Arc<AtomicBool>,
    wake: Option<mpsc::Sender<()>>,
    knock: Knock,
    thread: Option<JoinHandle<()>>,
}

impl Listener {
    /// 照会话目录 `dir` 起：绑门铃，扫一遍，之后等。起不了线程的是 `None`（收件目录留着，下次打开再读）。
    pub fn start(dir: &Path, arrived: Arrived) -> Option<Listener> {
        let stop = Arc::new(AtomicBool::new(false));
        let (wake, woken) = mpsc::channel::<()>();
        let knock: Knock = Arc::new(Mutex::new(None));
        let (at, halt, own) = (dir.to_path_buf(), Arc::clone(&stop), Arc::clone(&knock));
        let thread = std::thread::Builder::new()
            .name("peers".into())
            .stack_size(STACK)
            .spawn(move || {
                // 连不上自己门铃的当绑不上办（放下门铃、照 5 秒扫）：没有那一头，门铃的文件一没就叫不醒这条线程。
                let bound = super::bell::bind(&at).and_then(|b| {
                    let knocker = b.knocker()?;
                    // 测试的口子（RD-2）：敲门的那一头换成没连到任何地方的，敲一律敲不响（`ENOTCONN`），演内存很紧时发不出去
                    // （`ENOBUFS`、`ENOMEM`）。
                    let knocker = match std::env::var_os(KNOCK_LOST) {
                        Some(_) => UnixDatagram::unbound().ok()?,
                        None => knocker,
                    };
                    *own.lock().unwrap_or_else(PoisonError::into_inner) = Some(knocker);
                    Some(b)
                });
                let mut buf = [0u8; 64];
                // 头一遍先删掉写到一半被杀留下的临时文件（同旧程序，C-205）。
                letter::sweep(&at);
                loop {
                    if halt.load(Ordering::SeqCst) {
                        break;
                    }
                    deliver(&at, &arrived, &halt);
                    match &bound {
                        Some(b) => {
                            let _ = b.socket.recv(&mut buf);
                        }
                        None => {
                            if let Err(mpsc::RecvTimeoutError::Disconnected) =
                                woken.recv_timeout(BARE)
                            {
                                break;
                            }
                        }
                    }
                    // 读空套接字里攒下的字节（敲了几下都是一次扫）。
                    if let Some(b) = &bound {
                        let _ = b.socket.set_nonblocking(true);
                        while b.socket.recv(&mut buf).is_ok() {}
                        let _ = b.socket.set_nonblocking(false);
                    }
                }
            })
            .ok()?;
        Some(Listener {
            dir: dir.to_path_buf(),
            stop,
            wake: Some(wake),
            knock,
            thread: Some(thread),
        })
    }

    /// 敲自己的门铃：绑好了的敲连着的那一头（门铃的文件被删了也响），还没绑好、绑不上的照路径敲一下（响不响都行：
    /// 线程绑好以后先看停没停、先扫一遍才等；绑不上的线程照 [`BARE`] 自己醒）。交回睡在门铃上的线程叫不叫得醒：连着的那一头
    /// 写不进（RD-2：内存很紧时 `ENOBUFS`、`ENOMEM`）是假。写不进是因为门铃里已经攒满了（`EAGAIN`，连着的那一头不阻塞）的，
    /// 线程本来就会醒，算真。
    fn knock(&self) -> bool {
        let own = self.knock.lock().unwrap_or_else(PoisonError::into_inner);
        match own.as_ref() {
            Some(socket) => match socket.send(&[1]) {
                Ok(_) => true,
                Err(error) => error.kind() == std::io::ErrorKind::WouldBlock,
            },
            None => {
                super::bell::ring(&self.dir);
                true
            }
        }
    }

    /// 叫它现在就扫一遍（敲自己的门铃）。
    pub fn poke(&self) {
        // 敲不响的这一次不扫（同原来：响不响都行），下一封信敲门时一起扫。
        let _rang = self.knock();
        if let Some(wake) = &self.wake {
            let _ = wake.send(());
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.wake = None;
        let knocked = self.knock();
        // 敲不响的（RD-2）不等：线程睡在门铃上醒不来，原来没有期限地 `join`，关会话、删会话、退出时引擎一直停住。不等就是把线程
        // 留着：下次有人敲这个门铃（来信）它醒过来，先看见停了就退，不再交信。
        if let Some(thread) = self.thread.take()
            && knocked
        {
            let _ = thread.join();
        }
    }
}

/// 扫一遍，一封一封交：办了的删掉，会话在停下（交回假）的留着。读不懂的挪到一边（`letter::read`）。
fn deliver(dir: &Path, arrived: &Arrived, halt: &AtomicBool) {
    for (_, path) in letter::scan(dir) {
        if halt.load(Ordering::SeqCst) {
            return;
        }
        let Some(one) = letter::read(dir, &path) else {
            continue;
        };
        if arrived(&one) {
            let _ = std::fs::remove_file(&path);
        }
    }
}
