//! 往输入框里放一个本机的文件（Miyu 终端 `input/place.rs`，蓝图「输入框」第 12 条）：`Ctrl+V` 复制进来的走这里，收成文件块：
//! 块上写文件名，发出去换回路径（`label.rs`），点一下打开那个文件。
//! Miyu 认得出种类的（图片、PDF、音频、视频）收成附件；LiteMiyu 只有图片收成图片块（LM-28），别的一律是文件块。

use std::path::PathBuf;

use super::InputBox;
use super::editor::Editor;
use super::label::{file_label, quoted};

/// 收成文件块：块上写文件名（`file`、`folder` 是文件、目录的写法），发出去换回路径（Miyu 的 `put_path`）。
fn put_path(editor: &mut Editor, path: PathBuf, words: (&str, &str)) {
    let label = file_label(&path, path.is_dir(), words);
    editor.insert_file(label, quoted(&path), path);
}

/// 放一个图片块，先写第 0 张占着位置，编号等 `renumber`（输入框的 [`InputBox::renumber`]、抽屉的写字处）。
pub(super) fn put_image(editor: &mut Editor, path: PathBuf, label: &str) {
    editor.insert_image(label.replace("{n}", "0"), path);
}

/// 一段字全是本机现成的文件、目录：在光标处收成块（中间隔一个空格），交回 `true`；不是的什么都不放。`image` 认得的收成图片块
/// （块上照 `picture` 写），别的收成文件块（块上的写法 `words` 是一批文件时才读，读不成的当不是）。输入框和抽屉里写字的地方
/// 共用（[`InputBox::paste_files`]、[`super::Field::paste_files`]）。
pub(super) fn drop_in(
    editor: &mut Editor,
    text: &str,
    words: impl FnOnce() -> Option<(String, String)>,
    picture: &str,
    mut image: impl FnMut(&std::path::Path) -> bool,
) -> bool {
    let home = std::env::var("HOME").ok();
    let Some(items) = super::dropped::dropped(text, home.as_deref()) else {
        return false;
    };
    let Some((file, folder)) = words() else {
        return false;
    };
    for (i, path) in items.into_iter().enumerate() {
        if i > 0 {
            editor.insert(" ");
        }
        if image(&path) {
            put_image(editor, path, picture);
        } else {
            put_path(editor, path, (&file, &folder));
        }
    }
    true
}

impl InputBox {
    /// 收一张图片（LM-28，Miyu 的 `attach`）：光标处放一个图片块，块上的字随后照先后编号（[`InputBox::renumber`]）。
    /// `label` 是块上的写法（`[图片 {n}]`）。
    pub fn attach_image(&mut self, path: PathBuf, label: &str) {
        self.goal_col = None;
        self.follow = true;
        put_image(&mut self.editor, path, label);
    }

    /// 输入框里的图片块照先后接着 `base`（正文里你说的话还留着几张）编号（「输入框」第 12 条：整个会话一直往下排），
    /// 块上照 `label` 写。没有图片块的什么都不做。
    pub fn renumber(&mut self, base: usize, label: &str) {
        if self.editor.has_images() {
            self.editor
                .renumber(|n| label.replace("{n}", &(base + n).to_string()));
        }
    }
}
