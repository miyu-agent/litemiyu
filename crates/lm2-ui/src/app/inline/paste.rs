//! shell 集成里按 `Ctrl+V`（SP-1，`shellhook/paste.rs`）：剪贴板里的东西照全屏界面输入框那一套收成块（复制的文件、图片收成块，
//! 大段的字收成「已粘贴 N 行」，别的照字），不另写一份。

use super::super::App;
use crate::clipboard::{Grabbed, Staging};
use crate::input::Draft;

impl App {
    /// 收一次读到的剪贴板（同全屏的 `Ctrl+V`，`paste.rs` 的 `paste_grabbed`）：图片暂存在 `staging`（替 shell 暂存的那一处），
    /// 图片块从第 `base + 1` 张往下编号（这个 shell 里已经贴过 `base` 张）。交回收成的那一段；没收成的交回该说的那一句。
    pub fn paste_shell(
        &mut self,
        grabbed: Grabbed,
        staging: Staging,
        base: usize,
    ) -> Result<Draft, String> {
        self.typing.staging = Some(staging);
        let note = self.paste_grabbed(grabbed, false);
        let label = self.config.text().image_label.clone();
        self.typing.input.renumber(base, &label);
        let draft = self.typing.input.draft();
        if !draft.text.is_empty() {
            return Ok(draft);
        }
        // 图片超了上限、缩不了这类，全屏里写在输入框上面的提示（`hint`）。
        let hinted = self.typing.notice.as_ref().map(|n| n.text.clone());
        Err(note.or(hinted).unwrap_or_default())
    }
}
