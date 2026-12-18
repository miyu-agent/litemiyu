//! 压缩报成 `compaction_update`（规范 v1「一轮对话」的 Session compaction 一节）：编辑器握手时声明了
//! `clientCapabilities.session.compaction` 才报，没声明的一条都不报（规范：MUST NOT）。一次压缩是一个有编号的条目：开始时报
//! `in_progress`，压完报 `completed`，没成报 `failed`（带原因），被打断报 `cancelled`；规范要求报过的压缩都要报一个结束的状态。
//! 摘要不报（规范说可以不报）。重放时不报（旧会话里的压缩是日志里的标记，`replay.rs` 本来就不报）。
//!
//! 主干交来的事（`turn::Event`）：`Compacting` 在每次发摘要请求时来一次、写摘要时又来很多次；摘要回复调了工具的，先来一次
//! `CompactFailed`（改走隔离式，接着又是 `Compacting`），所以 `CompactFailed` 先记着，等下一件不是压缩的事来了才算没成。
//!
//! Android 上每一条另带 `_meta.litemiyu` 的怎么起的、压完的另带前后的 token 数（`compaction/notice.rs`，2026-12-04 帮手四十四）。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use lm2_core::turn;

use super::rpc::{Rpc, obj, put};
use crate::cli::words::Words;

#[cfg(any(target_os = "android", test))]
pub(super) mod notice;

/// 这个进程里报过几次压缩：编号照它起，在会话里不重。
static NEXT: AtomicU64 = AtomicU64::new(0);

/// 跟着一个回合（或者一次 `/compact`）报压缩。
pub struct Compactions<'a> {
    rpc: &'a Rpc,
    session: &'a str,
    words: &'a Words,
    /// 编辑器声明了能显示压缩。
    on: bool,
    /// 报了 `in_progress`、还没报结束的那一次：编号，和没成的原因（`CompactFailed` 来过的）。
    open: Option<(String, Option<String>)>,
    /// 怎么起的：`auto`（一轮里自动压的）、`manual`（`/compact`）。
    #[cfg(target_os = "android")]
    trigger: &'static str,
    /// 压完了的那一次：压缩前后的 token 数、是不是提前压好的那一份。
    #[cfg(target_os = "android")]
    done: Option<(u64, u64, bool)>,
}

impl<'a> Compactions<'a> {
    /// `on` 是编辑器握手时声明了没有（[`super::session::Ctx::compaction`]）。
    pub fn new(rpc: &'a Rpc, session: &'a str, words: &'a Words, on: &AtomicBool) -> Self {
        Compactions {
            rpc,
            session,
            words,
            on: on.load(Ordering::SeqCst),
            open: None,
            #[cfg(target_os = "android")]
            trigger: "auto",
            #[cfg(target_os = "android")]
            done: None,
        }
    }

    /// `/compact` 的那一次（Android 上报成 `manual`）。
    #[cfg(target_os = "android")]
    #[must_use]
    pub fn manual(mut self) -> Self {
        self.trigger = "manual";
        self
    }

    /// 回合交来的一件事：是压缩的照上面的规矩报；别的事来了，记着没成的那一次报 `failed`。
    pub fn event(&mut self, e: &turn::Event<'_>) {
        if !self.on {
            return;
        }
        match e {
            turn::Event::Compacting { .. } => match &mut self.open {
                Some((_, failed)) => *failed = None,
                None => {
                    #[cfg(target_os = "android")]
                    {
                        self.done = None;
                    }
                    let n = NEXT.fetch_add(1, Ordering::Relaxed) + 1;
                    let id = format!("compaction-{}-{n}", std::process::id());
                    self.send(&id, "in_progress", None);
                    self.open = Some((id, None));
                }
            },
            turn::Event::Compacted { .. } => {
                #[cfg(target_os = "android")]
                if let turn::Event::Compacted {
                    before,
                    after,
                    prepared,
                    ..
                } = e
                {
                    self.done = Some((*before, *after, *prepared));
                }
                self.end("completed", None);
            }
            turn::Event::CompactFailed { failure, .. } => {
                if let Some((_, failed)) = &mut self.open {
                    let reason = crate::cli::why::remote(self.words, &failure.detail);
                    *failed = Some(reason);
                }
            }
            _ => self.settle(),
        }
    }

    /// 记着没成的那一次报 `failed`。
    fn settle(&mut self) {
        if let Some((_, Some(reason))) = &self.open {
            let reason = reason.clone();
            self.end("failed", Some(&reason));
        }
    }

    /// 回合（`/compact`）完了：还开着的那一次照被打断（`cancelled`）、没成（`failed`，原因是 `reason` 或者记着的那一句）报。
    pub fn finish(&mut self, cancelled: bool, reason: Option<&str>) {
        let Some((_, failed)) = &self.open else {
            return;
        };
        let reason = reason.map(str::to_owned).or_else(|| failed.clone());
        match cancelled {
            true => self.end("cancelled", None),
            false => self.end("failed", reason.as_deref()),
        }
    }

    /// 报那一次的结束状态。
    fn end(&mut self, status: &str, reason: Option<&str>) {
        if let Some((id, _)) = self.open.take() {
            self.send(&id, status, reason);
        }
    }

    fn send(&self, id: &str, status: &str, error: Option<&str>) {
        let mut update = obj([
            ("sessionUpdate", "compaction_update".into()),
            ("compactionId", id.into()),
            ("status", status.into()),
        ]);
        if let Some(error) = error.filter(|e| !e.is_empty()) {
            put(&mut update, "error", error.into());
        }
        #[cfg(target_os = "android")]
        {
            let done = self.done.filter(|_| status == "completed");
            put(&mut update, "_meta", notice::progress(self.trigger, done));
        }
        self.rpc.update(self.session, update);
    }
}
