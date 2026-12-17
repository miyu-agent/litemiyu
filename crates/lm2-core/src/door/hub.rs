//! 整个进程一条线程看着所有会话的套接字（CT-1）：会话开门时登记（[`add`]），关门时撤掉（[`remove`]），各经一对本地套接字叫醒它
//! 重看一遍。有连接进来的，每条连接起一条短命的小线程办（[`super::handle`]）。一个门都没开过的进程不起这条线程。

use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use rustix::event::{PollFd, PollFlags, poll};

use super::{Ask, STACK, Shared, handle};
use crate::mpsc;

/// 登记的一个门。
struct Entry {
    id: u64,
    listener: UnixListener,
    shared: Arc<Shared>,
    tx: mpsc::Sender<Ask>,
}

struct Hub {
    entries: Mutex<Vec<Entry>>,
    /// 写一个字节叫醒看门的线程（登记、撤掉以后重看）。
    poke: UnixStream,
    next: AtomicU64,
}

impl Hub {
    fn entries(&self) -> MutexGuard<'_, Vec<Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn poke(&self) {
        let _ = (&self.poke).write(&[1]);
    }
}

/// 起好的那一份；起不了（造不了套接字对、起不了线程）的是 `None`。
fn hub() -> Option<&'static Hub> {
    static HUB: OnceLock<Option<Hub>> = OnceLock::new();
    HUB.get_or_init(|| {
        let (poke, woken) = UnixStream::pair().ok()?;
        poke.set_nonblocking(true).ok()?;
        woken.set_nonblocking(true).ok()?;
        std::thread::Builder::new()
            .name("doors".into())
            .stack_size(STACK)
            .spawn(move || watch(&woken))
            .ok()?;
        Some(Hub {
            entries: Mutex::new(Vec::new()),
            poke,
            next: AtomicU64::new(0),
        })
    })
    .as_ref()
}

/// 登记一个门，交回编号；看门的线程起不了的是 `None`。
pub(super) fn add(
    listener: UnixListener,
    shared: Arc<Shared>,
    tx: mpsc::Sender<Ask>,
) -> Option<u64> {
    let hub = hub()?;
    listener.set_nonblocking(true).ok()?;
    let id = hub.next.fetch_add(1, Ordering::SeqCst);
    hub.entries().push(Entry {
        id,
        listener,
        shared,
        tx,
    });
    hub.poke();
    Some(id)
}

/// 撤掉一个门（它的套接字、发送端跟着放下）。
pub(super) fn remove(id: u64) {
    if let Some(hub) = hub() {
        hub.entries().retain(|e| e.id != id);
        hub.poke();
    }
}

/// 看门：等叫醒的那一头和每个门的套接字，有连接的收下、交给小线程。
fn watch(woken: &UnixStream) {
    let Some(hub) = hub() else { return };
    let mut buf = [0u8; 64];
    loop {
        // 照这时登记的抄一份（各复制一个描述符，看的时候不拿着锁）。
        let seen: Vec<(UnixListener, Arc<Shared>, mpsc::Sender<Ask>)> = hub
            .entries()
            .iter()
            .filter_map(|e| {
                Some((
                    e.listener.try_clone().ok()?,
                    Arc::clone(&e.shared),
                    e.tx.clone(),
                ))
            })
            .collect();
        let mut fds = Vec::with_capacity(seen.len() + 1);
        fds.push(PollFd::new(woken, PollFlags::IN));
        let borrowed: Vec<_> = seen.iter().map(|(l, _, _)| l.as_fd()).collect();
        fds.extend(borrowed.iter().map(|fd| PollFd::new(fd, PollFlags::IN)));
        if poll(&mut fds, None).is_err() {
            continue;
        }
        let ready: Vec<bool> = fds.iter().map(|f| !f.revents().is_empty()).collect();
        drop(fds);
        if ready[0] {
            while matches!((&*woken).read(&mut buf), Ok(n) if n > 0) {}
        }
        for (i, (listener, shared, tx)) in seen.iter().enumerate() {
            if !ready[i + 1] {
                continue;
            }
            loop {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let (shared, tx) = (Arc::clone(shared), tx.clone());
                        // 起不了线程的：这条连接放下，命令那一头读不到答，报连不上。
                        let _ = std::thread::Builder::new()
                            .name("door".into())
                            .stack_size(STACK)
                            .spawn(move || handle(&stream, &shared, &tx));
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
        }
    }
}
