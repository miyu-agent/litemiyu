//! 重做、编辑上一句要的（Miyu 终端 `transcript/redo.rs`，蓝图 `tui.md`「斜杠命令」`/redo`、「输入框」第 13 条）：你最近发出的
//! 那一句是哪条（UN-1：一轮中途插的话也算）；重做发出去时先藏掉要重来的那一段、没发出去再显示回来。说的话没发出去时撤掉先画上
//! 的那句在 `queue.rs`。

use super::{Entry, Kind, Transcript};

impl Transcript {
    /// 你最近发出的那一句话（UN-1）：最后一轮（没藏着的）里人在中途说的最后一句，没有的是开这一轮的那一句；最后一轮不是你说的话
    /// 开的（别处来的话）、中途也没说过的是 `None`。
    pub fn last_said(&self) -> Option<&Entry> {
        let shown = || self.entries.iter().filter(|e| !e.hidden);
        let last = shown().filter_map(|e| e.turn).max()?;
        let said = |e: &&Entry| e.kind == Kind::User && e.turn == Some(last) && e.from.is_none();
        // 别处来的话开的那一轮不算（「别处来的话」第 3 条）。
        let opening = shown().find(said);
        let later = (shown().rev()).find(|e| said(e) && e.woke.is_none() && e.shell.is_none());
        later.or(opening)
    }

    /// 重做发出去时先在界面上藏掉要重来的那一段：重发的那句落在它原来的位置，不先在底下闪一下（会话推来的 `turn.reverted` 照样
    /// 再藏一次）。交回藏掉的是哪一段（开这一轮的那一句是这一轮的编号，中途的那一句是它的序号）；没有能重来的是 `None`。
    pub fn hide_last_turn(&mut self) -> Option<u64> {
        let said = self.last_said()?;
        let turn = said.turn?;
        let opening = (self.entries.iter())
            .find(|e| e.kind == Kind::User && e.turn == Some(turn) && e.from.is_none())
            .map(|e| e.id);
        let id = match opening == Some(said.id) {
            true => turn,
            false => said.seq?,
        };
        self.hide(&[id], true);
        Some(id)
    }

    /// 重做没发出去：先藏掉的那一段显示回来。
    pub fn show_turn(&mut self, turn: u64) {
        self.hide(&[turn], false);
    }
}
