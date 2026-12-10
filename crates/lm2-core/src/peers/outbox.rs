//! 发给别的窗口的话（同旧程序 `peers/outbox.rs`）：写进对方的收件目录，对方开没开着都一样，没开着的下次打开先读。
//!
//! 防刷屏在发的一方当场拦（同旧程序，数照旧程序内核 `policy/peers.rs` 的 `PEERS`）：一字不差（600 秒里给它发过一字不差的一句，
//! 先查、不占数）、太多（600 秒里、它上一次回话以后给它发了 5 句）、没读（它上一次回话以后给它发了 50 句）。「回话」是收件目录里
//! 读到它发来的话、空了的通知（[`Outbox::heard`]）。数只在内存里，窗口关了清零。

use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::Mutex;

use super::letter::{self, Letter};

/// 限速的窗口（秒）、窗口里最多几句、最多几句没回。
const WINDOW_MS: i64 = 600 * 1000;
const BURST: usize = 5;
const UNREAD: u64 = 50;

/// 送不到的原因（`send_message` 照它说那几句）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotSent {
    Duplicate,
    TooMany,
    InboxFull,
    Undelivered,
}

/// 一个主会话发给别的窗口的话，和它给每个对方发过的账。
#[derive(Default)]
pub struct Outbox {
    sent: Mutex<Vec<(String, Sent)>>,
}

/// 给一个对方发过的：窗口里的几句（时刻、字的哈希），它上一次回话的时刻，那以后发了几句。
#[derive(Default)]
struct Sent {
    recent: VecDeque<(i64, u64)>,
    replied: i64,
    unanswered: u64,
}

fn now() -> i64 {
    i64::try_from(crate::store::now_ms()).unwrap_or(i64::MAX)
}

impl Outbox {
    /// 会话 `me` 第 `call` 次调用把 `text` 发给 `to`（会话目录是 `dir`）：过了防刷屏，写进它的收件目录。
    pub fn send(
        &self,
        (me, call): (&str, &str),
        (to, dir): (&str, PathBuf),
        text: &str,
    ) -> Result<(), NotSent> {
        let at = now();
        let digest = digest(text);
        self.check(to, at, digest)?;
        let one = Letter::Message {
            from: me.to_owned(),
            call: call.to_owned(),
            text: text.to_owned(),
        };
        letter::post(&dir, &one).map_err(|_| NotSent::Undelivered)?;
        let mut all = self.locked();
        let sent = match all.iter().position(|(id, _)| id == to) {
            Some(i) => &mut all[i].1,
            None => {
                all.push((to.to_owned(), Sent::default()));
                &mut all.last_mut().expect("刚放进去").1
            }
        };
        sent.recent.push_back((at, digest));
        sent.unanswered = sent.unanswered.saturating_add(1);
        Ok(())
    }

    /// 读到了 `from` 发来的话、空了的通知：它回过话了。
    pub fn heard(&self, from: &str) {
        if let Some((_, sent)) = self.locked().iter_mut().find(|(id, _)| id == from) {
            sent.replied = now();
            sent.unanswered = 0;
        }
    }

    fn locked(&self) -> std::sync::MutexGuard<'_, Vec<(String, Sent)>> {
        self.sent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn check(&self, to: &str, at: i64, digest: u64) -> Result<(), NotSent> {
        let mut all = self.locked();
        let Some((_, sent)) = all.iter_mut().find(|(id, _)| id == to) else {
            return Ok(());
        };
        let since = at.saturating_sub(WINDOW_MS);
        while sent.recent.front().is_some_and(|(t, _)| *t < since) {
            sent.recent.pop_front();
        }
        if sent.recent.iter().any(|(_, d)| *d == digest) {
            return Err(NotSent::Duplicate);
        }
        let replied = sent.replied;
        if sent.recent.iter().filter(|(t, _)| *t > replied).count() >= BURST {
            return Err(NotSent::TooMany);
        }
        if sent.unanswered >= UNREAD {
            return Err(NotSent::InboxFull);
        }
        Ok(())
    }
}

fn digest(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}
