//! 开头里打字的一格（照 Miyu 终端 `oobe/field.rs` 搬，去掉几行字的那一种：LiteMiyu 的开头没有要写几行的格）：一行的、
//! 不显示的（密钥）。`Enter`、`Esc`、上下这些交回去由那一步管；粘贴照收，去掉换行。光标停上去不能直接打字：`Enter` 开始编辑，
//! 编辑时 `Enter` 写好、`Esc` 回到开始编辑以前的字（同 Miyu，2026-10-10 项目主人：「回车编辑回车退出编辑才对」）。

use crate::term::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::input::Editor;

/// 遮住的密钥一个字画成什么。
pub const DOT: &str = "•";

/// 一格。
#[derive(Debug, Default)]
pub struct Field {
    /// 字和光标。
    pub editor: Editor,
    /// 不显示（密钥）：一个字一个 [`DOT`]。
    pub secret: bool,
    /// 在编辑：开始编辑以前的字（`Esc` 回到它）。
    editing: Option<String>,
    /// 画的时候 `://` 中间插一个零宽的空格，终端不把它认成网址（地址那一格）。
    pub unlinked: bool,
    /// 折成几行画时上一帧露出的第一行（Miyu `Field::top`）：光标碰到上边、下边才挪。
    pub top: std::cell::Cell<usize>,
}

/// 地址里的 `://` 中间插一个零宽空格，终端认不成网址、不给点（Miyu `oobe/field.rs` 的 `unlink`）。
#[optimize(size)]
pub fn unlink(text: &str) -> String {
    text.replace("://", "\u{200B}://")
}

/// 编辑时按了一个键以后。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    /// 接着编辑。
    Stay,
    /// `Enter`：写好了。
    Done,
    /// `Esc`：字回到开始编辑以前。
    Cancelled,
}

impl Field {
    /// 一行字。
    #[optimize(size)]
    pub fn line() -> Self {
        Self::default()
    }

    /// 密钥。
    #[optimize(size)]
    pub fn secret() -> Self {
        Self {
            secret: true,
            ..Self::default()
        }
    }

    /// 地址。
    #[optimize(size)]
    pub fn url() -> Self {
        Self {
            unlinked: true,
            ..Self::default()
        }
    }

    /// 一开始就在编辑的（搜模型那一格：`/` 以后直接打字）。
    #[must_use]
    #[optimize(size)]
    pub fn live(mut self) -> Self {
        self.editing = Some(String::new());
        self
    }

    /// 在编辑。
    #[optimize(size)]
    pub fn editing(&self) -> bool {
        self.editing.is_some()
    }

    /// 开始编辑：光标挪到最后。
    #[optimize(size)]
    pub fn begin(&mut self) {
        self.editing = Some(self.text().to_string());
        let end = self.text().len();
        self.editor.move_to(end, false);
    }

    /// 编辑时按一个键。
    #[optimize(size)]
    pub fn edit(&mut self, key: KeyEvent) -> Edit {
        match key.code {
            KeyCode::Enter => {
                self.editing = None;
                Edit::Done
            }
            KeyCode::Esc => {
                if let Some(before) = self.editing.take() {
                    self.editor.set(&before);
                }
                Edit::Cancelled
            }
            _ => {
                self.key(key);
                Edit::Stay
            }
        }
    }

    /// 字。
    #[optimize(size)]
    pub fn text(&self) -> &str {
        self.editor.text()
    }

    /// 去掉前后空白的字。
    #[optimize(size)]
    pub fn trimmed(&self) -> String {
        self.text().trim().to_string()
    }

    /// 打字、挪光标、删字；不认的交回假。
    #[optimize(size)]
    pub fn key(&mut self, key: KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let editor = &mut self.editor;
        match key.code {
            KeyCode::Backspace if ctrl || alt => editor.delete_word(),
            KeyCode::Char('w') if ctrl => editor.delete_word(),
            KeyCode::Backspace => editor.backspace(),
            KeyCode::Delete => editor.delete(),
            KeyCode::Left if ctrl || alt => editor.word_left(false),
            KeyCode::Right if ctrl || alt => editor.word_right(false),
            KeyCode::Left => editor.left(false),
            KeyCode::Right => editor.right(false),
            KeyCode::Home => editor.move_to(0, false),
            KeyCode::End => editor.move_to(editor.text().len(), false),
            KeyCode::Char('a') if ctrl => editor.move_to(0, false),
            KeyCode::Char('e') if ctrl => editor.move_to(editor.text().len(), false),
            KeyCode::Char('u') if ctrl => editor.set(""),
            KeyCode::Char(c) if !ctrl && !alt => editor.insert(&c.to_string()),
            _ => return false,
        }
        true
    }

    /// 粘贴：去掉换行。密钥、地址里不会有空白：折成几行的接回一整串（每行前后的空白一起去掉，原来换成一个空格，贴进去的
    /// 密钥就错了），整段前后的空白也去掉（保存时照样 `trim`，框里画的点数和存的对得上）；别的格换行换成一个空格。
    #[optimize(size)]
    pub fn paste(&mut self, text: &str) {
        let flat = if self.secret || self.unlinked {
            text.lines().map(str::trim).collect::<String>()
        } else {
            text.trim_end_matches(['\r', '\n'])
                .replace(['\r', '\n'], " ")
        };
        self.editor.insert(&flat);
    }

    /// 画出来的样子：密钥一个字一个点。
    #[optimize(size)]
    pub fn shown(&self) -> String {
        if self.secret {
            DOT.repeat(self.text().chars().count())
        } else {
            self.text().to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::term::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::{Edit, Field};

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    /// 同 Miyu `oobe/field.rs` 的 `typing_editing_and_what_is_left_to_the_step`：`Enter` 才开始编辑，`Esc` 回到以前的字。
    #[test]
    fn enter_begins_esc_puts_the_text_back_and_secrets_are_dots() {
        let mut field = Field::secret();
        assert!(!field.editing());
        field.begin();
        for c in "sk-1".chars() {
            assert_eq!(field.edit(key(KeyCode::Char(c))), Edit::Stay);
        }
        assert_eq!(field.shown(), "••••");
        assert_eq!(field.edit(key(KeyCode::Enter)), Edit::Done);
        assert_eq!(field.text(), "sk-1");
        field.begin();
        field.edit(key(KeyCode::Backspace));
        assert_eq!(field.edit(key(KeyCode::Esc)), Edit::Cancelled);
        assert_eq!(field.text(), "sk-1", "Esc 回到开始编辑以前");
        field.paste("x\ny\n");
        assert_eq!(field.text(), "sk-1xy", "密钥里的换行去掉，不换成空格");
        let mut line = Field::line();
        line.paste("x\ny\n");
        assert_eq!(line.text(), "x y", "一行字的格换行换成空格");
    }

    /// 贴进密钥、地址的：折行接回、前后空白去掉；中文、表情放在开头、中间、结尾都原样收下（只按字处理，不切在字中间）。
    #[test]
    fn a_pasted_key_is_joined_trimmed_and_keeps_multibyte_text() {
        let mut field = Field::secret();
        field.paste("  sk-abc \r\n  def\n");
        assert_eq!(field.text(), "sk-abcdef");
        assert_eq!(field.shown(), "•".repeat(9));
        let mut field = Field::secret();
        field.paste("密钥sk-😀\n中间é\n结尾钥");
        assert_eq!(field.text(), "密钥sk-😀中间é结尾钥");
        assert_eq!(field.shown().chars().count(), field.text().chars().count());
        let mut url = Field::url();
        url.paste(" https://例子.invalid/\nv1 \n");
        assert_eq!(url.text(), "https://例子.invalid/v1");
    }
}
