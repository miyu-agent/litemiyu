//! 读回界面放掉的段（`Command::ReadBack`，红线 5、7、9，`app/window.rs`）、列日志里你说的话（`Command::Spoken`，`/jump`）：
//! 界面要了才读，照日志里的位置读那一截、读成推送交回（阶段 2 块二，T8；旧程序 `core/engine/readback.rs`）。交回去的界面办完、
//! 放掉时自己扔，这里不另留一份。正在说话的会话、只读打开的会话都照它自己的日志读；换过会话以后才到的不读。

use std::sync::Arc;

use lm2_core::record::Record;
use lm2_core::store::Log;

use super::replay::Replay;
use super::{Engine, Push, Update};
use crate::config::Texts;
use crate::transcript::Gather;

impl Engine {
    /// 会话 `id` 的日志：正在说话的、只读打开的；别的（换过会话以后才到的）没有。
    pub(super) fn log_of(&self, id: &str) -> Option<&Log> {
        if let Some(live) = self.live.as_ref().filter(|l| l.id() == id) {
            return Some(live.log());
        }
        // 切进去看着的子会话（阶段 3 P1）。
        if let Some((_, log)) = self.viewing.as_ref().filter(|(v, _)| v == id) {
            return Some(log);
        }
        self.view.as_ref().filter(|v| v.id == id).map(|v| &v.log)
    }

    /// 读回从第 `piece` 段起的 `count` 段：日志的第 `after` 行到第 `upto` 行以前（序号在 `after` 之后、`upto` 为止）。
    pub(super) fn read_back(
        &self,
        session: String,
        (piece, count): (u32, u32),
        (after, upto): (u64, u64),
    ) {
        let Some(log) = self.log_of(&session) else {
            return;
        };
        let pushes = read(log, after, upto, false, &mut |_| {}).map(|(mut pushes, mut replay)| {
            replay.finish(false, &mut pushes);
            pushes
        });
        let _ = (self.deliver)(Update::ReadBack {
            session,
            piece,
            count,
            pushes,
        });
    }

    /// 列日志里序号到 `upto` 为止你说的话：一条条读（不读回答、结果那些大的字）、当场读成推送、办进草稿（`transcript/said.rs`），
    /// 不攒整份推送。
    pub(super) fn spoken(&self, session: String, upto: u64, texts: Arc<Texts>) {
        let Some(log) = self.log_of(&session) else {
            return;
        };
        let mut gather = Gather::new(texts);
        let said = read(log, 0, upto, true, &mut |pushes| {
            for push in pushes.drain(..) {
                gather.push(push);
            }
        })
        .map(|(mut rest, mut replay)| {
            replay.finish(false, &mut rest);
            for push in rest {
                gather.push(push);
            }
            gather.finish()
        });
        let _ = (self.deliver)(Update::Spoken { session, said });
    }
}

impl Engine {
    /// 「文件修改」那一页要的、日志里改过文件 `path` 的那几步（`Command::Changes`，阶段 2 块三 T27）：序号在 `after` 之后、`upto`
    /// 为止的那一截照补发读成推送、当场办进草稿（`transcript/changed.rs` 的 `Lookup`：照工具调用的参数现算差异），交回找到的几步。
    /// 不攒整份推送，草稿办完就放。
    pub(super) fn changes(
        &self,
        session: String,
        path: String,
        (after, upto): (u64, u64),
        (texts, workdir): (Arc<Texts>, Option<std::path::PathBuf>),
    ) {
        let Some(log) = self.log_of(&session) else {
            return;
        };
        let mut lookup = crate::transcript::Lookup::new(texts, path.clone()).within(workdir);
        let found = read(log, after, upto, false, &mut |pushes| {
            for push in pushes.drain(..) {
                lookup.push(push);
            }
        })
        .map(|(mut rest, mut replay)| {
            replay.finish(false, &mut rest);
            for push in rest {
                lookup.push(push);
            }
            lookup.finish()
        });
        let _ = (self.deliver)(Update::Changes {
            session,
            path,
            found,
        });
    }
}

/// 读日志的第 `after` 行到第 `upto` 行以前（读到日志末尾为止），读成推送；每读一条把攒着的交给 `each`（它拿走的不再留）。交回
/// 剩下的推送和读到哪了；读不了的交回原因。
fn read(
    log: &Log,
    after: u64,
    upto: u64,
    light: bool,
    each: &mut dyn FnMut(&mut Vec<Push>),
) -> Result<(Vec<Push>, Replay), String> {
    let mut replay = Replay::new(light);
    let mut pushes = Vec::new();
    let mut line = Vec::new();
    let end = usize::try_from(upto).unwrap_or(usize::MAX).min(log.len());
    let from = usize::try_from(after).unwrap_or(usize::MAX).min(end);
    for i in from..end {
        log.read(i, &mut line)
            .map_err(|e| format!("session log not read: {e}"))?;
        // 轻读（列你说的话）工具的结果那几行只认种类和时刻，不解析（同 ACP 的小表，PG-2a）：读出来的推送一条不差。
        let parsed = if light {
            Record::skim(&line)
        } else {
            Record::parse(&line, false)
        };
        // 特别长的一行解完就放掉（同 `open.rs`，帮手一百四十一，P1）。
        if line.capacity() > 256 * 1024 {
            line = Vec::new();
        }
        if let Ok(rec) = parsed {
            replay.read(i, rec, &mut pushes);
        }
        each(&mut pushes);
    }
    Ok((pushes, replay))
}
