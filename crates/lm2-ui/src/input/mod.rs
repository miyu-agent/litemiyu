//! 输入框：文字编辑、折行、滚动、键盘和鼠标。
//!
//! 画在哪、多大由 `ui` 定；这里只记着上一次画的位置，好把鼠标坐标换回文字下标。

mod dropped;
mod editor;
mod field;
mod label;
mod mouse;
mod past;
mod pasted;
mod place;
mod recall;
mod saved;
mod shell;
mod wrap;

#[cfg(test)]
mod tests;

use std::time::{Duration, Instant};

use crate::term::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Position, Rect};

pub use editor::Editor;
pub use field::Field;
// `quoted` 是旧程序 ACP（`cli/acp/servers.rs`，阶段 3）用的。
#[allow(unused_imports)]
pub use label::quoted;
pub use pasted::{Block, Draft, PasteRule, Piece, Sent};
pub use saved::Saved;
pub use wrap::{VisualLine, locate, offset_at, pieces, tail_pieces, wrap, wrap_words};

/// 输入框处理完一个事件后，要外面做的事。
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    /// 什么都不用做。
    None,
    /// 发出去这段话（连同里面的粘贴块，`Draft::expand` 是全文）。
    Submit(Draft),
    /// 把这段字放进剪贴板。
    Copy(String),
    /// 退出程序。
    Quit,
    /// 空着按了 `Ctrl+C`：不退出，提示用 `Ctrl+D` 退出。
    ExitHint,
    /// `Ctrl+C` 清空了输入框：清掉的留着一份，提示按 `↑` 找回。
    Cleared,
    /// `Ctrl+Z`：挂起到后台，`fg` 回来接着用（Miyu 蓝图「按键」）。
    Suspend,
    /// `Ctrl+G`：用编辑器写输入框里的话（Miyu 蓝图「按键」）。
    Compose,
    /// 点了输入框里的文件块：用系统的程序打开这个文件（Miyu 终端 `input/mouse.rs`）。
    Open(String),
}

/// 输入框的全部状态。
#[derive(Debug)]
pub struct InputBox {
    /// 最多长到几行，再多就在框里滚。
    max_rows: u16,
    /// 两次点击隔多久以内算双击。
    double_click: Duration,
    /// 文字和光标。
    pub editor: Editor,
    /// 框里第一行显示的是第几行。
    scroll: usize,
    /// 上下移动时想回到的列：经过短行时列会变小，再到长行要回到原来的列。
    goal_col: Option<usize>,
    /// 按着左键在拖。
    dragging: bool,
    /// 上一次按下左键的时间和位置，判双击。
    last_click: Option<(Instant, usize)>,
    /// 按在文件块上还没松开：松开时打开这个文件；拖起来就从这个位置拖选（Miyu 终端 `input/mod.rs` 同名的那一项）。
    pressed: Option<(std::path::PathBuf, usize)>,
    /// 鼠标悬停在哪个文件块上（字节范围）：画的时候加下划线，指针变手。
    hover: Option<(usize, usize)>,
    /// 上一次画的时候，文字区在屏幕上的位置。
    area: Rect,
    /// `Ctrl+S` 暂存的字，连同粘贴块。
    stash: Option<Draft>,
    /// 发过的话和命令，从旧到新，连同粘贴块和发出去的时刻：翻历史、历史列表用。最近几句在内存里，更早的在文件里（`past.rs`）。
    history: past::Past,
    /// 正在翻历史，翻到第几条；没在翻是 `None`。
    browsing: Option<usize>,
    /// 翻到的那一条（第几条）的样子：`recalled` 每一帧都比，不为它读文件。
    browsed: Option<(usize, Draft)>,
    /// 输入历史列表开着时整份读进来的那一份（`past.rs` 的 `open_list`）。
    listed: Option<Vec<Sent>>,
    /// 开始翻历史之前没发的那句：翻过最新一条回到它。`draft_words` 是它 `!` 打头、是话不是命令（[`Sent::words`]）。
    draft: Draft,
    draft_words: bool,
    /// 开始翻历史时框里的字：不空的只翻以它开头的（像 fish，2026-10-17 项目主人定：打「/loop」按 `↑` 调出上一句
    /// 带参数的 `/loop`；原话拿已经砍掉的 `/goal` 举例）。
    prefix: String,
    /// 画的时候把光标滚进可见范围。滚轮滚过以后关掉，不然滚一下就被拽回光标那里。
    follow: bool,
    /// 大段粘贴什么时候收成一块、块上写什么（`pasted.rs`）。
    paste_rule: PasteRule,
    /// `Ctrl+C` 刚清掉的那一句，只留最近一份：空着按 `↑` 先拿回它；发出去一句话、再清一次就换掉。
    cleared: Option<Draft>,
    /// 在跑命令的模式里（`shell.rs`，「人自己跑命令 `!`」第 1 条）。
    shell: bool,
    /// 输入历史记在哪个文件（`saved.rs`），和读回来过没有：第一次翻历史时才读。
    saved: Saved,
    saved_read: bool,
    /// 撤销时放回来的那句（`recall.rs` 的 `put_back`）：恢复时还没动过的收回去。
    put_back: Option<String>,
    /// 在编辑上一句（`/edit`，`recall.rs` 的 `start_edit`）：改之前的那句。
    editing: Option<Draft>,
}

impl InputBox {
    /// 空的输入框。
    pub fn new(max_rows: u16, double_click: Duration) -> Self {
        Self {
            max_rows: max_rows.max(1),
            double_click,
            editor: Editor::default(),
            scroll: 0,
            goal_col: None,
            dragging: false,
            last_click: None,
            pressed: None,
            hover: None,
            area: Rect::default(),
            stash: None,
            history: past::Past::default(),
            browsing: None,
            browsed: None,
            listed: None,
            prefix: String::new(),
            draft: Draft::default(),
            draft_words: false,
            follow: false,
            paste_rule: PasteRule::never(),
            cleared: None,
            put_back: None,
            editing: None,
            saved: Saved::default(),
            saved_read: false,
            shell: false,
        }
    }

    /// 照配置设大段粘贴收成一块的门槛和写法（蓝图「输入框」第 11 条）。
    pub fn set_paste_rule(&mut self, rule: PasteRule) {
        self.paste_rule = rule;
    }

    /// 大段粘贴收成一块的门槛和写法：抽屉里写字的地方照同一条（`field.rs`）。
    pub fn paste_rule(&self) -> &PasteRule {
        &self.paste_rule
    }

    /// 现在输入框里的字，连同粘贴块。
    pub fn draft(&self) -> Draft {
        self.editor.draft()
    }

    /// 按当前宽度折好的行。
    pub fn lines(&self, width: u16) -> Vec<VisualLine> {
        wrap(self.editor.text(), width)
    }

    /// 框里要露出几行：跟着文字长，最少一行，最多到配置的上限。
    pub fn rows(&self, width: u16) -> u16 {
        let n = self.lines(width).len();
        u16::try_from(n)
            .unwrap_or(self.max_rows)
            .clamp(1, self.max_rows)
    }

    /// 画之前调用：记下文字区的位置，把光标滚进可见范围。返回第一行显示第几行。
    pub fn place(&mut self, area: Rect) -> usize {
        self.area = area;
        let lines = self.lines(area.width);
        let (row, _) = locate(self.editor.text(), &lines, self.editor.cursor());
        let rows = usize::from(area.height.max(1));
        self.scroll = field::keep_in_view(self.scroll, (row, rows, lines.len()), self.follow);
        self.scroll
    }

    /// 光标在屏幕上的位置；滚出框外时是 `None`。
    pub fn cursor_position(&self) -> Option<Position> {
        let lines = self.lines(self.area.width);
        let (row, col) = locate(self.editor.text(), &lines, self.editor.cursor());
        let row = row.checked_sub(self.scroll)?;
        if row >= usize::from(self.area.height) {
            return None;
        }
        Some(Position {
            x: self.area.x + u16::try_from(col).ok()?,
            y: self.area.y + u16::try_from(row).ok()?,
        })
    }

    /// 处理一个按键。
    pub fn key(&mut self, key: KeyEvent) -> Action {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        self.follow = true;
        // 字变了，悬停着的块的位置可能不对了：等鼠标再动一下重新认。
        self.hover = None;
        if !matches!(key.code, KeyCode::Up | KeyCode::Down) {
            self.goal_col = None;
        }
        if self.shell_key(key) {
            return Action::None;
        }
        let banged = self.editor.text().starts_with(shell::BANG);
        let action = self.edit_key(key, ctrl, shift);
        // 头一个字打成了 `!`：进跑命令的模式（`shell.rs`）。只认这一下手打的 `!`：粘进来的 `!` 打头的字之后再打字不算
        // （2026-11-28 帮手八十三，清单丁 5）。
        if !banged && key.code == KeyCode::Char(shell::BANG) {
            self.absorb_bang();
        }
        action
    }

    /// 照按键改框里的字（[`InputBox::key`] 分出来的）。
    fn edit_key(&mut self, key: KeyEvent, ctrl: bool, shift: bool) -> Action {
        // 打字、换行、左右、按词跳、按词删、退格、删除：和抽屉里写字的地方同一套（`field.rs`）。
        if field::edit(&mut self.editor, key) {
            return Action::None;
        }
        match key.code {
            KeyCode::Enter => {
                if self.editor.text().trim().is_empty() {
                    return Action::None;
                }
                self.scroll = 0;
                self.browse_at(None, None);
                return Action::Submit(self.editor.take_draft());
            }
            // Ctrl+Shift+C 在认得 kitty 键盘协议的终端里报成大写的 C。
            KeyCode::Char('c' | 'C') if ctrl => return self.ctrl_c(),
            KeyCode::Char('d') if ctrl && self.editor.is_empty() => return Action::Quit,
            KeyCode::Char('z') if ctrl => return Action::Suspend,
            KeyCode::Char('g') if ctrl => return Action::Compose,
            KeyCode::Char('s') if ctrl => self.swap_stash(),
            KeyCode::Up => self.vertical(-1, shift),
            KeyCode::Down => self.vertical(1, shift),
            KeyCode::Home => self.line_edge(false, shift),
            KeyCode::End => self.line_edge(true, shift),
            // 编辑上一句时 `Esc` 是取消：不编辑了，框里清空（「输入框」第 13 条）。
            KeyCode::Esc if self.editing() => self.cancel_edit(),
            KeyCode::Esc => self.editor.clear_selection(),
            _ => {}
        }
        Action::None
    }

    /// `Ctrl+V` 读来的是一批本机现成的文件、目录（文件管理器里复制的、复制的路径）：收成块，交回 `true`；不是的什么都
    /// 不做，交回 `false`（Miyu 终端 `input/mod.rs` 的 `paste_files`，蓝图「输入框」第 12 条）。`words` 交回块上文件、目录的
    /// 写法，是一批文件才问；交回 `None`（字读不懂）的也当不是。`image` 说一个文件是不是能当图片发的（LM-28）：是的收成
    /// 图片块（块上照 `picture` 写，`[图片 {n}]`），别的收成文件块（发出去写路径）。
    pub fn paste_files(
        &mut self,
        text: &str,
        words: impl FnOnce() -> Option<(String, String)>,
        picture: &str,
        image: impl FnMut(&std::path::Path) -> bool,
    ) -> bool {
        let pasted = place::drop_in(&mut self.editor, text, words, picture, image);
        if pasted {
            self.goal_col = None;
            self.follow = true;
        }
        pasted
    }

    /// 处理一次粘贴（终端送来的：`Ctrl+Shift+V`、拖文件进来）：照原样是字，路径也是字（2026-10-10 项目主人：
    /// 「ctrl+shift+V 粘贴文字，ctrl+V 粘贴占位符」）；大段的收成一块（蓝图「输入框」第 11 条）。
    pub fn paste(&mut self, text: &str) {
        self.goal_col = None;
        self.follow = true;
        field::paste_into(&mut self.editor, &self.paste_rule, text);
        // 粘进来的 `!` 打头的字不进跑命令的模式（清单丁 5：贴一段 `![图](a.png)`，回车就被当成命令跑了）：只有手打的 `!` 才算。
    }

    /// Ctrl+C：有选区复制；没有选区但有字，清空；空着不退出，要外面提示用 Ctrl+D 退出。
    fn ctrl_c(&mut self) -> Action {
        // 复制的是原文：选中的粘贴块换回来（`tui.md`「输入框」第 11 条）。
        if let Some(text) = self.editor.selected_full() {
            return Action::Copy(text);
        }
        if self.editor.is_empty() {
            return Action::ExitHint;
        }
        // 清掉的连同块、附件留最近一份，不进输入历史；空着按 `↑` 先拿回它（「按键」`Ctrl+C`）。正在翻历史的照旧，
        // 翻之前没发的那句还在，翻过最新一条回到它。
        self.cleared = Some(self.editor.take_draft());
        self.editing = None;
        Action::Cleared
    }

    /// 有没有暂存着的字：有就在输入框第一行最右边写一个标记。
    pub fn stashed(&self) -> bool {
        self.stash.is_some()
    }

    /// Ctrl+S 暂存（照旧版）：有字存起来、清空；空着取回来；两边都有互换。
    fn swap_stash(&mut self) {
        let current = (!self.editor.is_empty()).then(|| self.editor.take_draft());
        if let Some(back) = std::mem::replace(&mut self.stash, current) {
            self.editor.set_draft(back);
        }
    }

    fn vertical(&mut self, delta: isize, extend: bool) {
        let lines = self.lines(self.area.width);
        if field::vertical(&mut self.editor, &lines, &mut self.goal_col, delta, extend) {
            return;
        }
        // 第一行再往上、最后一行再往下：翻输入历史；按着 Shift 的照旧到开头、结尾。
        if !extend {
            return self.browse(delta);
        }
        let pos = if delta < 0 {
            0
        } else {
            self.editor.text().len()
        };
        self.editor.move_to(pos, extend);
    }

    fn line_edge(&mut self, end: bool, extend: bool) {
        let lines = self.lines(self.area.width);
        field::line_edge(&mut self.editor, &lines, end, extend);
    }
}
