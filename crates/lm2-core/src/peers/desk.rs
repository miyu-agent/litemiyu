//! 一个会话发话、订「空了告诉我」要的（[`Desk`]，会话那一头开会话时备好交进会话，[`crate::store::Session::set_desk`]）：`send_message`
//! 照它认收的一方（自己派的子代理、父会话、别的主会话），`sessions` 照它列。
//!
//! 记下的几样（同旧程序 `peers.rs` 的 `Peers`）：这个会话订着等谁空下来（[`Desk::watch`]），谁订着等这个会话（[`Desk::waited_by`]，
//! 闲下来时回一封 `idle`、关了回 `closed`，[`Desk::idle`]、[`Desk::closed`]）。

use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use super::letter::{self, Letter};
use super::outbox::Outbox;
use crate::jobs::Jobs;

/// 一条通知交给会话那一头记下：等的会话、原因（`idle`、`closed`、`expired`、`gone`）、`idle` 的那一行、会不会叫醒她。
pub type Note = Box<dyn Fn(&str, &str, Option<&str>) + Send + Sync>;

/// 一个会话发话的那一头。
pub struct Desk {
    pub data: PathBuf,
    pub me: String,
    pub outbox: Outbox,
    /// 子会话往上（父会话的任务表、它在那里的编号）；主会话没有。
    pub upstream: Option<(Arc<Jobs>, String)>,
    /// 能发给别的会话、能订（主会话）。
    pub main: bool,
    /// 别的会话发来的话收得到（全屏界面开着收件目录）：`ask`、ACP、子代理（[`Desk::logged`]）收不到（2026-11-28 帮手六十九：
    /// 不许前台等的那一句照它说什么会叫醒她）。
    pub hears: bool,
    /// 对方没开着、订作废时当场记一条（会话那一头写进日志、推给界面）。
    pub note: Note,
    /// 订着等谁空下来：对方会话、从哪一刻起。
    watching: Mutex<Vec<(String, i64)>>,
    /// 谁订着等这个会话：等的会话、它从哪一刻起。
    waiters: Mutex<Vec<(String, i64)>>,
    /// 这个会话最近一次闲下来的那一刻（Unix 毫秒，系统时间；还没闲下来过的是 `i64::MIN`）：订的那一刻不晚于它、读到登记时闲着的
    /// 当场回（[`Desk::finished_since`]，同旧程序 `waiters.rs`，C-206）。
    finished: AtomicI64,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn now() -> i64 {
    i64::try_from(crate::store::now_ms()).unwrap_or(i64::MAX)
}

impl Desk {
    pub fn new(
        data: PathBuf,
        me: String,
        upstream: Option<(Arc<Jobs>, String)>,
        note: Note,
    ) -> Desk {
        let main = upstream.is_none();
        Desk {
            data,
            me,
            outbox: Outbox::default(),
            upstream,
            main,
            hears: true,
            note,
            watching: Mutex::default(),
            waiters: Mutex::default(),
            finished: AtomicI64::new(i64::MIN),
        }
    }

    /// 只记进日志的一份（`ask`、ACP、子代理的线程用：通知落盘，下一句话时带上）。
    pub fn logged(
        log: Arc<crate::store::Log>,
        data: PathBuf,
        me: String,
        upstream: Option<(Arc<Jobs>, String)>,
    ) -> Desk {
        let note: Note = Box::new(move |peer, reason, status| {
            let text = super::render::idle(peer, reason, status, 24);
            let _ = log.append(&crate::record::peer_idle(&text, peer, reason, status));
        });
        Desk {
            hears: false,
            ..Desk::new(data, me, upstream, note)
        }
    }

    /// 会话 `id` 的目录。
    pub fn dir_of(&self, id: &str) -> PathBuf {
        crate::store::root(&self.data).join(id)
    }

    /// 订着等 `session` 空下来：往它的收件目录放一封登记；它没开着的当场照 `closed` 记一条、不再等。
    pub fn watch(&self, session: &str) {
        let since = now();
        let open = crate::store::taken(&self.data, session);
        let posted = letter::post(
            &self.dir_of(session),
            &Letter::Watch {
                from: self.me.clone(),
                since,
            },
        );
        if !open || posted.is_err() {
            (self.note)(session, "closed", None);
            return;
        }
        let mut watching = locked(&self.watching);
        watching.retain(|(s, _)| s != session);
        watching.push((session.to_owned(), since));
    }

    /// 收件目录里读到 `from` 的空了、关了的通知：是在等的才认（交回认没认），认了的不再等。
    pub fn answered(&self, from: &str) -> bool {
        let mut watching = locked(&self.watching);
        let had = watching.iter().any(|(s, _)| s == from);
        watching.retain(|(s, _)| s != from);
        had
    }

    /// `from` 从 `since` 起订着等这个会话：记进名单；这个会话这时闲着（`idle`）的当场回一封。
    pub fn waited_by(&self, from: &str, since: i64, idle: Option<Option<&str>>) {
        if let Some(status) = idle {
            self.tell(from, since, Some(status));
            return;
        }
        let mut waiters = locked(&self.waiters);
        waiters.retain(|(w, _)| w != from);
        waiters.push((from.to_owned(), since));
    }

    /// 这个会话闲下来了：名单上的各回一封 `idle`（带最近那一轮最后一条有字的回答的第一行），名单清空。
    pub fn idle(&self, status: Option<&str>) {
        self.finished.store(now(), Ordering::SeqCst);
        let waiters = std::mem::take(&mut *locked(&self.waiters));
        for (from, since) in waiters {
            self.tell(&from, since, Some(status));
        }
    }

    /// 同 [`Desk::idle`]，那一行到名单上真有人时才算（`status`，2026-11-28 帮手六十三）：没人等着的不算。主会话每一轮结束都走这里，
    /// 算那一行要从头过一遍整份日志（`jobs::peek`），拟真剧本 80 轮里一共约 2.8 亿条指令，而名单几乎总是空的。
    pub fn idle_with(&self, status: impl FnOnce() -> Option<String>) {
        self.finished.store(now(), Ordering::SeqCst);
        let waiters = std::mem::take(&mut *locked(&self.waiters));
        if waiters.is_empty() {
            return;
        }
        let status = status();
        for (from, since) in waiters {
            self.tell(&from, since, Some(status.as_deref()));
        }
    }

    /// 从 `since` 起订的登记、这个会话这时闲着：它在那以后（不早于那一刻）闲下来过（带话又订、这边手快先忙完了一轮的；登记在
    /// 忙完以后才读到的），照样当场回（同旧程序 `waiters.rs` 的「上膛」）。不然闲着时订的等它下一次忙完。
    pub fn finished_since(&self, since: i64) -> bool {
        self.finished.load(Ordering::SeqCst) >= since
    }

    /// 这个会话关了：名单上的各回一封 `closed`。
    pub fn closed(&self) {
        let waiters = std::mem::take(&mut *locked(&self.waiters));
        for (from, since) in waiters {
            self.tell(&from, since, None);
        }
    }

    fn tell(&self, to: &str, since: i64, idle: Option<Option<&str>>) {
        let from = self.me.clone();
        let one = match idle {
            Some(status) => Letter::Idle {
                from,
                since,
                status: status.map(first_line),
            },
            None => Letter::Closed { from, since },
        };
        let _ = letter::post(&self.dir_of(to), &one);
    }
}

/// 「空了」那一行：回答的第一行，最多 200 个字（同旧程序 `STATUS_CHARS`）。
fn first_line(text: &str) -> String {
    text.trim()
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(200)
        .collect()
}
