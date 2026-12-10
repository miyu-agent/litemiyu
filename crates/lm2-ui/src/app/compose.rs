//! 让出终端去开编辑器（Miyu 终端 `app/compose.rs`）：`Ctrl+G` 把输入框的字写进一份临时文件，主循环让出终端给编辑器
//! （`main.rs`、`terminal::edit`），退出以后读回来放进输入框，粘贴块照样子接回去；配置界面写几行字的窗里 `Ctrl+G`（提示词、具体描述）也走这里。

use std::io;
use std::process::ExitStatus;

use super::App;
use crate::editor::{Edit, Then};
use crate::input::Draft;

impl App {
    /// 按了 `Ctrl+G`：写临时文件，交给主循环开编辑器。编辑器照 `$VISUAL`、`$EDITOR`，都没有的用 `vi`（`editor.rs`）。
    pub(super) fn compose(&mut self) {
        let before = self.typing.input.draft();
        // 写在自己的缓存目录里、只有自己读得到（`scratch.rs`，同 Miyu）。
        let file = match crate::scratch::write("prompt", &before.text) {
            Ok(file) => file,
            Err(error) => {
                let texts = self.config.text();
                let note = texts
                    .open
                    .failed
                    .replace("{reason}", &texts.why(&error.to_string()));
                self.hint(note, false);
                return;
            }
        };
        self.edit = Some(Edit {
            editor: crate::editor::command(|name| std::env::var(name).ok()),
            file,
            then: Then::Compose(before),
        });
    }

    /// 配置界面写几行字的窗里按了 `Ctrl+G`（`settings/prompt.rs`）：窗里的字写进临时文件，交给主循环开编辑器；写不了的把窗放回去、
    /// 状态行说为什么。
    pub(super) fn edit_sheet(&mut self, text: &str) {
        match crate::scratch::write("prompt", text) {
            Ok(file) => {
                self.edit = Some(Edit {
                    editor: crate::editor::command(|name| std::env::var(name).ok()),
                    file,
                    then: Then::Sheet,
                });
            }
            Err(error) => {
                let texts = self.config.text();
                let note = texts
                    .open
                    .failed
                    .replace("{reason}", &texts.why(&error.to_string()));
                if let Some(settings) = &mut self.settings {
                    settings.sheet_back(None, Some(note));
                }
            }
        }
    }

    /// 编辑器退出了（`ran` 是它怎么退的，起不来、等不到的是错误）：`Ctrl+G` 开的读回来放进输入框（末尾多出来的那个换行、开头
    /// 的 UTF-8 BOM 去掉），临时文件删掉；改提示词的起不来时弹一句原因。
    ///
    /// 取不回来的不删草稿（2026-11-28 帮手七十九，LM-13：原来读不成 UTF-8 的什么都不说、照样删掉，编辑器里写的字就没了）：编辑器
    /// 非零退出、被信号结束、起不来、等不到它，存下的不是 UTF-8（GBK、UTF-16、截断了的 UTF-8），读文件出错，输入框都照原样
    /// 不动，草稿文件留着，提示里说为什么没取回来、草稿在哪（一直留到下一次按键）。文件被编辑器删掉了的
    /// 没有可留的，照样说一句。常见的别的编码不猜着转：转错了的字比留着原文更难找回来。正常退出的照旧：内容没变的放回的还是
    /// 原来那些字，变空了的输入框跟着空。
    ///
    /// 配置界面写几行字的窗交出去的（`Then::Sheet`）一样：取回来的放回那个窗里接着写；没取回来的窗照原样放回去，同样的那句话写在
    /// 配置界面的状态行上（草稿文件同样留着）。
    pub fn edited(&mut self, edit: Edit, ran: io::Result<io::Result<ExitStatus>>) {
        let ran = ran.and_then(|ran| ran);
        let kept = match ran {
            Err(error) => Kept::Unstarted(error.to_string()),
            Ok(status) => match took_back(&edit.file, status) {
                Ok(text) => {
                    match &edit.then {
                        Then::Compose(before) => {
                            self.typing
                                .input
                                .editor
                                .set_draft(Draft::rebind(&text, before));
                        }
                        Then::Sheet => {
                            if let Some(settings) = &mut self.settings {
                                settings.sheet_back(Some(&text), None);
                            }
                        }
                    }
                    drop(std::fs::remove_file(&edit.file));
                    return;
                }
                Err(kept) => kept,
            },
        };
        let texts = self.config.text();
        let say = |key: &str| texts.refusal_hints.get(key).cloned().unwrap_or_default();
        let note = match kept {
            Kept::Unstarted(error) => {
                say("editor_unstarted").replace("{reason}", &texts.why(&error))
            }
            Kept::Exited(code) => say("editor_exit_code").replace("{code}", &code.to_string()),
            Kept::Killed(signal) => say("editor_killed").replace("{signal}", &signal.to_string()),
            Kept::NotUtf8 => say("editor_not_utf8"),
            Kept::Unread(error) => say("editor_unread").replace("{reason}", &texts.why(&error)),
            Kept::Gone => say("editor_gone"),
        };
        // 草稿在哪：目录一行（家目录写成 `~`），文件名单独一行接在最后（提示的每一行各自截，窄的窗口里目录那一行截掉尾巴，
        // 文件名整个留着，`ui/status.rs`）。留到下一次按键。
        let (dir, name) = shown_path(&edit.file);
        if matches!(edit.then, Then::Sheet) {
            let said = note.replace("{path}", &format!("{dir}{}", name.unwrap_or_default()));
            if let Some(settings) = &mut self.settings {
                settings.sheet_back(None, Some(said));
            }
            return;
        }
        let (text, after) = note.split_once("{path}").unwrap_or((note.as_str(), ""));
        let (text, tail) = match name {
            Some(name) => (format!("{text}{dir}\n"), format!("{name}{after}")),
            None => (format!("{text}{dir}"), after.to_string()),
        };
        self.typing.notice = Some(super::Notice {
            text,
            tail,
            until: None,
            good: false,
        });
    }
}

/// 提示里写的草稿在哪：所在的目录（家目录写成 `~`，末尾带 `/`）、文件名；没有文件名的整个当目录。
fn shown_path(file: &std::path::Path) -> (String, Option<String>) {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let dir = file
        .parent()
        .map(|dir| match home.as_deref().map(|h| dir.strip_prefix(h)) {
            Some(Ok(rest)) if !rest.as_os_str().is_empty() => format!("~/{}/", rest.display()),
            Some(Ok(_)) => "~/".to_string(),
            _ => format!("{}/", dir.display()),
        });
    match (dir, file.file_name()) {
        (Some(dir), Some(name)) => (dir, Some(name.to_string_lossy().into_owned())),
        _ => (file.display().to_string(), None),
    }
}

/// 编辑器退出以后草稿为什么没取回来（[`App::edited`]）。
#[derive(Debug, PartialEq, Eq)]
enum Kept {
    /// 编辑器起不来、等不到它（原话）。
    Unstarted(String),
    /// 非零退出（退出码）。
    Exited(i32),
    /// 被信号结束（信号的编号）。
    Killed(i32),
    /// 存下的不是 UTF-8。
    NotUtf8,
    /// 读文件出错（原话）。
    Unread(String),
    /// 文件不在了。
    Gone,
}

/// 编辑器照 `status` 退了以后取回 `file` 里的字：正常退出、读得成 UTF-8 的交回（末尾一个换行、开头的 BOM 去掉），别的交回为什么
/// 没取。
fn took_back(file: &std::path::Path, status: ExitStatus) -> Result<String, Kept> {
    use std::os::unix::process::ExitStatusExt;
    if let Some(signal) = status.signal() {
        return Err(Kept::Killed(signal));
    }
    if let Some(code) = status.code().filter(|code| *code != 0) {
        return Err(Kept::Exited(code));
    }
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(Kept::Gone),
        Err(error) => return Err(Kept::Unread(error.to_string())),
    };
    let mut text = String::from_utf8(bytes).map_err(|_| Kept::NotUtf8)?;
    if text.ends_with('\n') {
        text.pop();
    }
    if text.starts_with('\u{feff}') {
        text.drain(..'\u{feff}'.len_utf8());
    }
    Ok(text)
}

#[cfg(test)]
mod tests;
