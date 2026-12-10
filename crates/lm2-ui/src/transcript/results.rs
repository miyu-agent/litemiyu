//! 工具的结果、在跑时的进度（从 `mod.rs` 拆出来，2026-10-26）：照调用编号找回那一步，结果停表、写状态和字，进度写最新
//! 的一行（蓝图 `tui.md`「时间线」第 8、8a 条）。

use super::Transcript;
use super::steps::{StepKind, ToolState};
use crate::core::Push;

impl Transcript {
    /// 一件工具的结果：停表，写状态、字、结果那一句；进度去掉。
    pub(super) fn tool_result(&mut self, push: Push) {
        let Push::ToolResult {
            call_id,
            status,
            text,
            said: result_said,
            display,
            detail,
        } = push
        else {
            return;
        };
        self.progress.over(&call_id);
        // 那一次调用有了结果：要是在等人确认、答题，等到这里为止（`waited.rs`）。
        self.waited.end(&call_id, self.clock.now());
        let at = self.call_at(&call_id);
        let now = self.clock.now();
        if let Some(step) = at.and_then(|at| self.step_mut(at)) {
            step.stop_at(now);
            step.display = display;
            step.detail = detail;
            step.progress = None;
            if let StepKind::Tool {
                state,
                output,
                said,
                ..
            } = &mut step.kind
            {
                *state = ToolState::Done(status);
                *output = text;
                *said = result_said;
            }
            step.left = None;
        }
        // 整份先留着，日志里有了、画不到再放（`output.rs`）。
        if let Some((i, j)) = at {
            self.fresh_output(i, j);
        }
        // 编辑、写入成了的记进改过的文件的小账（`changed.rs`）。
        if let Some(at) = at {
            self.note_change(at, status);
        }
    }

    /// 在跑的工具推来一段输出：收全了一行进度的，写进那一步。
    pub(super) fn tool_progress(&mut self, call_id: &str, text: &str) {
        let Some(line) = self.progress.feed(call_id, text) else {
            return;
        };
        let at = self.call_at(call_id);
        if let Some(step) = at.and_then(|at| self.step_mut(at)) {
            step.progress = Some(line);
        }
    }

    /// 调用 `call_id` 那一步现在在第几条第几步：照记着的条目编号从正文末尾往前找（交来结果、进度的都是最近的几条）。
    fn call_at(&self, call_id: &str) -> Option<(usize, usize)> {
        let &(id, j) = self.calls.get(call_id)?;
        let i = self.entries.iter().rposition(|e| e.id == id)?;
        Some((i, j))
    }
}
