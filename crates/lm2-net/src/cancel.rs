//! 从别的线程取消一次请求。

use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::Error;

/// 取消一次请求：在别的线程上叫 [`Cancel::cancel`]。一个 `Cancel` 可以先后给好几次请求用；取消过以后再拿它发请求，马上交回
/// [`Error::Cancelled`]。同一时刻只给一次请求用（同时给两次的，只有后发的那次能被打断）。
///
/// 做法：请求连上以后在这里放一份它的 TCP 连接（`try_clone`），`cancel` 时设标志、`shutdown` 这条连接，阻塞着的读写马上
/// 返回；读写出错（或者读到关）时先看标志，取消了的报 [`Error::Cancelled`]。还在解析主机名、建 TCP 连接时取消的，等的那一方
/// 每 50 毫秒看一次标志（`dial.rs`），看见了马上交回。
#[derive(Clone, Default)]
pub struct Cancel {
    inner: Arc<Inner>,
}

#[derive(Default)]
struct Inner {
    cancelled: AtomicBool,
    /// 取消是因为有计划地停下、交给别的窗口接着做（LiteMiyu 的阶段 3 P5）：回合照「重启了」收。
    restart: AtomicBool,
    /// 只断这一次请求的连接、不算取消（[`Cancel::sever`]）：之后再接上连接的也马上断，直到 [`Cancel::mend`]。
    severed: AtomicBool,
    live: Mutex<Live>,
}

/// 正在用的那条连接。`token` 分清是哪次请求放的，旧的回应收尾时不会把新请求的连接拿掉。
#[derive(Default)]
struct Live {
    token: u64,
    sock: Option<TcpStream>,
}

impl Cancel {
    pub fn new() -> Cancel {
        Cancel::default()
    }

    pub fn cancel(&self) {
        self.inner.cancelled.store(true, Ordering::SeqCst);
        if let Some(sock) = &lock(&self.inner.live).sock {
            // 对方已经关了的连接再关会报错；不管成没成，标志已经设了，读写的一方照标志报取消。
            let _ = sock.shutdown(Shutdown::Both);
        }
    }

    /// 同 [`Cancel::cancel`]，另记下这是有计划地停下（回合照「重启了」收，调的一方照 [`Cancel::is_restart`] 认）。
    pub fn restart(&self) {
        self.inner.restart.store(true, Ordering::SeqCst);
        self.cancel();
    }

    /// 只断开正在用的那条连接（读写马上出错），不设取消的标志：LiteMiyu 撤掉一次还没回字的请求、带上新的话重发（2026-11-28
    /// 帮手九十一，旧程序 `supersede.rs`）。断开以后这次请求再接上的连接（空连接失效换一条重发）也马上断，到 [`Cancel::mend`] 为止。
    pub fn sever(&self) {
        self.inner.severed.store(true, Ordering::SeqCst);
        if let Some(sock) = &lock(&self.inner.live).sock {
            let _ = sock.shutdown(Shutdown::Both);
        }
    }

    /// [`Cancel::sever`] 断完了：之后的请求照常接连接。
    pub fn mend(&self) {
        self.inner.severed.store(false, Ordering::SeqCst);
    }

    /// 是 [`Cancel::restart`] 取消的。
    pub fn is_restart(&self) -> bool {
        self.inner.restart.load(Ordering::SeqCst)
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::SeqCst)
    }

    /// 这次请求开始用 `tcp`。已经取消了的交回错（连接留给调用的一方扔掉）。
    pub(crate) fn arm(&self, tcp: &TcpStream) -> Result<u64, Error> {
        let sock = tcp.try_clone().map_err(Error::Io)?;
        let token = {
            let mut live = lock(&self.inner.live);
            live.token = live.token.wrapping_add(1);
            live.sock = Some(sock);
            live.token
        };
        // 先放连接、再看标志：`cancel` 先设标志、再拿连接，两边总有一边看得见对方。
        if self.is_cancelled() || self.inner.severed.load(Ordering::SeqCst) {
            self.disarm(token);
            return Err(Error::Cancelled);
        }
        Ok(token)
    }

    /// 这次请求不再用那条连接了（读完、出错或者扔掉）。
    pub(crate) fn disarm(&self, token: u64) {
        let mut live = lock(&self.inner.live);
        if live.token == token {
            live.sock = None;
        }
    }
}

/// 锁上；别的线程拿着锁时崩了的，里面的东西照样能用（只是一条连接的副本或者空着的连接）。
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}
