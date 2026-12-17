//! 线程之间传消息的通道：和标准库的 `std::sync::mpsc::channel` 一样用（同样的名字、同样的报错类型），只做不限长的那一种。
//!
//! 为什么不用标准库的（2026-11-28 帮手六十七，程序文件大小）：标准库的 `Sender<T>` 是三种通道（限长、不限长、零长）合成的
//! 一个枚举，每种消息的类型都要把三种的收、发、等各编一份，一种类型约 5 kB；程序里二十几种消息，一共 133 kB，而用到的
//! 只有不限长的那一种。这里是一把锁、一个条件变量、一条队列，一种类型只编一份。
//!
//! 和标准库的一样的地方：先发的先收；发的一头全放下以后，收的一头先收完队列里剩下的，再报断开；收的一头放下以后，发的报
//! 失败、把消息交回，队列里还没收的当场放掉（消息里带着别的通道的发送端的，等着那一头的人就会知道）；`recv_timeout` 照
//! 「从现在起最多等多久」，到点前收到的照收。空着等的时候没有定时的唤醒。

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

pub use std::sync::mpsc::{RecvError, RecvTimeoutError, SendError, TryRecvError};

/// 一条通道两头共用的。
struct Shared<T> {
    state: Mutex<State<T>>,
    /// 有消息了、发的一头都放下了：叫醒等着的收的一头。
    ready: Condvar,
}

struct State<T> {
    queue: VecDeque<T>,
    /// 还拿着发送端的个数。
    senders: usize,
    /// 收的一头还在。
    receiver: bool,
}

impl<T> Shared<T> {
    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// 队列空着时最多留着多大的地方（几条消息）：一阵子发得多、收空了以后，多出来的还给分配器（同标准库的不限长通道：它一块
/// 一块地要、收完一块放一块）。不然流式回答那一阵堆起来的几千条的地方一直占着（2026-11-28 量到红线 9 多了 90 kB 上下）。
const KEEP: usize = 16;

impl<T> State<T> {
    /// 取最早的一条；取完空了、地方又大的，放掉。
    fn take(&mut self) -> Option<T> {
        let value = self.queue.pop_front();
        if value.is_some() && self.queue.is_empty() && self.queue.capacity() > KEEP {
            self.queue = VecDeque::new();
        }
        value
    }
}

/// 发的一头：可以复制给几个线程。
pub struct Sender<T> {
    shared: Arc<Shared<T>>,
}

/// 收的一头。
pub struct Receiver<T> {
    shared: Arc<Shared<T>>,
}

/// 开一条不限长的通道。
pub fn channel<T>() -> (Sender<T>, Receiver<T>) {
    let shared = Arc::new(Shared {
        state: Mutex::new(State {
            queue: VecDeque::new(),
            senders: 1,
            receiver: true,
        }),
        ready: Condvar::new(),
    });
    (
        Sender {
            shared: Arc::clone(&shared),
        },
        Receiver { shared },
    )
}

impl<T> Sender<T> {
    /// 发一条。
    ///
    /// # Errors
    ///
    /// 收的一头已经放下了：消息原样交回。
    pub fn send(&self, value: T) -> Result<(), SendError<T>> {
        let mut state = self.shared.lock();
        if !state.receiver {
            drop(state);
            return Err(SendError(value));
        }
        state.queue.push_back(value);
        drop(state);
        self.shared.ready.notify_one();
        Ok(())
    }

    /// 同 [`Sender::send`]；队尾那一条还没被收走、`merge` 肯把这一条并进去的，并进去、不另排一条（`merge` 并不了的交回 `Some`、把这一条
    /// 原样交回）。全屏界面的主循环写终端卡住时，引擎一段段推来的字照这样并成一条（审计 L-2，2026-12-04：原来一段一条，排着
    /// 的是字本身的约 6.7 倍）。
    ///
    /// # Errors
    ///
    /// 同 [`Sender::send`]。
    pub fn send_merging(
        &self,
        value: T,
        merge: impl FnOnce(&mut T, T) -> Option<T>,
    ) -> Result<(), SendError<T>> {
        let mut state = self.shared.lock();
        if !state.receiver {
            drop(state);
            return Err(SendError(value));
        }
        let value = match state.queue.back_mut() {
            Some(last) => merge(last, value),
            None => Some(value),
        };
        if let Some(value) = value {
            state.queue.push_back(value);
        }
        drop(state);
        self.shared.ready.notify_one();
        Ok(())
    }
}

impl<T> Sender<T> {
    /// 一个不算数的发送端（[`WeakSender`]，CT-1：会话的通道叫醒会话线程用）：它拿着的时候，别的发送端全放下了，收的一头照样
    /// 报断开。
    pub fn downgrade(&self) -> WeakSender<T> {
        WeakSender {
            shared: Arc::downgrade(&self.shared),
        }
    }
}

/// 不算数的发送端（[`Sender::downgrade`]）：还有算数的发送端、收的一头还在时发得出去，不然把消息交回。
pub struct WeakSender<T> {
    shared: std::sync::Weak<Shared<T>>,
}

impl<T> WeakSender<T> {
    /// 发一条。
    ///
    /// # Errors
    ///
    /// 算数的发送端全放下了、收的一头放下了：消息原样交回。
    pub fn send(&self, value: T) -> Result<(), SendError<T>> {
        let Some(shared) = self.shared.upgrade() else {
            return Err(SendError(value));
        };
        let mut state = shared.lock();
        if !state.receiver || state.senders == 0 {
            drop(state);
            return Err(SendError(value));
        }
        state.queue.push_back(value);
        drop(state);
        shared.ready.notify_one();
        Ok(())
    }
}

impl<T> Clone for Sender<T> {
    fn clone(&self) -> Self {
        self.shared.lock().senders += 1;
        Sender {
            shared: Arc::clone(&self.shared),
        }
    }
}

impl<T> Drop for Sender<T> {
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        state.senders -= 1;
        let last = state.senders == 0;
        drop(state);
        if last {
            self.shared.ready.notify_all();
        }
    }
}

impl<T> fmt::Debug for Sender<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Sender { .. }")
    }
}

impl<T> Receiver<T> {
    /// 等到有一条；发的一头都放下了、队列也空了就报断开。
    ///
    /// # Errors
    ///
    /// 断开了。
    pub fn recv(&self) -> Result<T, RecvError> {
        let mut state = self.shared.lock();
        loop {
            if let Some(value) = state.take() {
                return Ok(value);
            }
            if state.senders == 0 {
                return Err(RecvError);
            }
            state = self
                .shared
                .ready
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// 有就拿一条，没有当场回。
    ///
    /// # Errors
    ///
    /// 空着（`Empty`），或者断开了（`Disconnected`）。
    pub fn try_recv(&self) -> Result<T, TryRecvError> {
        let mut state = self.shared.lock();
        match state.take() {
            Some(value) => Ok(value),
            None if state.senders == 0 => Err(TryRecvError::Disconnected),
            None => Err(TryRecvError::Empty),
        }
    }

    /// 最多等 `timeout`。时长大到算不出到点的时刻的，照 [`Receiver::recv`] 一直等。
    ///
    /// # Errors
    ///
    /// 到点了还没有（`Timeout`），或者断开了（`Disconnected`）。
    pub fn recv_timeout(&self, timeout: Duration) -> Result<T, RecvTimeoutError> {
        let Some(deadline) = Instant::now().checked_add(timeout) else {
            return self
                .recv()
                .map_err(|RecvError| RecvTimeoutError::Disconnected);
        };
        let mut state = self.shared.lock();
        loop {
            if let Some(value) = state.take() {
                return Ok(value);
            }
            if state.senders == 0 {
                return Err(RecvTimeoutError::Disconnected);
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(RecvTimeoutError::Timeout);
            }
            state = self
                .shared
                .ready
                .wait_timeout(state, deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// 把这一刻队列里有的一条条拿出来，不等。
    pub fn try_iter(&self) -> impl Iterator<Item = T> + '_ {
        std::iter::from_fn(|| self.try_recv().ok())
    }

    /// 一条条等着收，断开了就完（同 `for x in &receiver`）。
    pub fn iter(&self) -> impl Iterator<Item = T> + '_ {
        std::iter::from_fn(|| self.recv().ok())
    }
}

/// `for x in receiver`：一条条等着收，断开了就完（同标准库的）。
impl<T> IntoIterator for Receiver<T> {
    type Item = T;
    type IntoIter = IntoIter<T>;

    fn into_iter(self) -> IntoIter<T> {
        IntoIter(self)
    }
}

/// [`Receiver`] 交出来的那一串（同标准库的 `IntoIter`）。
pub struct IntoIter<T>(Receiver<T>);

impl<T> Iterator for IntoIter<T> {
    type Item = T;

    fn next(&mut self) -> Option<T> {
        self.0.recv().ok()
    }
}

impl<T> Drop for Receiver<T> {
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        state.receiver = false;
        // 没收的消息在锁外面放掉：消息里可能带着这条通道自己的发送端，放它要再拿这把锁。
        let left = std::mem::take(&mut state.queue);
        drop(state);
        drop(left);
    }
}

impl<T> fmt::Debug for Receiver<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Receiver { .. }")
    }
}

#[cfg(test)]
mod tests;
