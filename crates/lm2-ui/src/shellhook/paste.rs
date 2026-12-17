//! shell 集成里按 `Ctrl+V`（SP-1，2026-12-07 项目主人报：fish 里贴截图，命令行里出来 `�PNG`；照 Miyu 终端的 `shellhook paste` 搬）：
//! 程序自己读剪贴板，照全屏界面输入框那一套收成块（复制的文件、图片收成块，大段的字收成「已粘贴 N 行」，别的照字，
//! `app/inline/paste.rs`），块上的字交给脚本插进命令行；块的原文、附件记在这个终端的那一份里（`<状态>/shellhook/<终端的记号>.pasted`），
//! 说这句话时（`run/step.rs`）照命令行里还在的块换回原文、带上附件（[`take`]）。那一份留到 shell 退出（`records.rs` 的 `sweep`
//! 照名字开头的进程号清）：从历史里调出来再发照样认得出块，图片的编号在这个终端里一直往下排。
//!
//! 读不成的分两种（项目主人 2026-12-07 定，方案 A）：剪贴板命令没装、读失败、剪贴板是空的，交回 [`Pasted::Fallback`]，fish 退回
//! 它自己的粘贴；剪贴板里有东西但不是文字（图片没收成、不认得的图、太大），或者剪贴板说它有图片，交回 [`Pasted::Refused`]：什么都
//! 不插进命令行，只把原因说给人看（不然 fish 自己的粘贴会把图片的字节插进命令行）。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use lm2_core::setup::Paths;

use super::records::Terminal;
use crate::app::App;
use crate::clipboard::{self, Staging, Unreadable};
use crate::config::Config;
use crate::core::Core;
use crate::input::{Block, Draft};

/// 按一下 `Ctrl+V` 的结局。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pasted {
    /// 插进命令行的字（块上的字）。
    Insert(String),
    /// 读不到剪贴板（命令没装、失败了、是空的）：这一句说给人看，fish 退回它自己的粘贴。
    Fallback(String),
    /// 剪贴板里有东西、收不成（不是文字、图片收不下）：这一句说给人看，什么都不插。
    Refused(String),
}

/// 记着的一块。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Stored {
    /// 块上的字。
    label: String,
    /// 原文（图片块就是块上的字）。
    text: String,
    /// 文件块、图片块的文件。
    path: Option<PathBuf>,
    /// 图片块。
    image: bool,
}

/// 读剪贴板、收成块（SP-1）：`token` 是终端的记号，`shell` 是 shell 的进程号（暂存图片的目录照它起名）。
///
/// # Errors
///
/// 找不到数据目录、读不了配置。
#[optimize(size)]
pub fn paste(token: &str, shell: u32) -> Result<Pasted, String> {
    let paths = Paths::from_env()?;
    let store = Terminal::of(&paths, token).map(|terminal| terminal.pasted());
    let config = config()?;
    let mut app = App::new(config, Core::idle());
    let mut staging = Staging::for_shell(&paths.cache, shell);
    let grabbed = clipboard::grab(false, staging.spool());
    // 读不到剪贴板（不是「读到了、收不成」）：只有这时才让 fish 退回它自己的粘贴。剪贴板说它有图的，读不成也不退回。
    let unread = !grabbed.pictured
        && grabbed.files.is_none()
        && grabbed.image.is_none()
        && matches!(
            &grabbed.text,
            Err(Unreadable::Missing | Unreadable::Failed) | Ok(_)
        );
    let stored = store.as_deref().map(load).unwrap_or_default();
    let base = stored.iter().filter(|s| s.image).count();
    match app.paste_shell(grabbed, staging, base) {
        Ok(draft) => {
            if let Some(store) = &store {
                remember(store, stored, &draft).map_err(|e| e.to_string())?;
            }
            Ok(Pasted::Insert(draft.text))
        }
        Err(note) if unread => Ok(Pasted::Fallback(note)),
        Err(note) => Ok(Pasted::Refused(note)),
    }
}

/// 读界面的配置（界面语言、`[tui]` 那几项，同全屏）：说话的后台进程、`shellhook paste`（SP-1）都用。
///
/// # Errors
///
/// 读不了配置。
#[optimize(size)]
pub(super) fn config() -> Result<Config, String> {
    let env = |name: &str| std::env::var(name).ok();
    let table = crate::language::LanguageTable::builtin()?;
    let startup = crate::settings::startup::read(&table, env);
    let mut config = Config::load(&startup.language, startup.auto)?;
    crate::settings::prefs::apply(&mut config, |key| startup.tui(key));
    Ok(config)
}

/// 说这一句：照字里还在的块换回原文、带上附件。没贴过的、记着的那一份读不了的照原样（[`Draft::plain`]）。
#[optimize(size)]
pub fn take(store: &Path, text: &str) -> Draft {
    let stored = load(store);
    if stored.is_empty() {
        return Draft::plain(text);
    }
    found(text, &stored)
}

/// 记着的那一份：一行一块，四格用制表符隔开（块上的字、原文、文件、是不是图片），格里的 `\`、制表符、换行写成 `\\`、`\t`、`\n`。
#[optimize(size)]
fn load(store: &Path) -> Vec<Stored> {
    let Ok(text) = std::fs::read_to_string(store) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let cells: Vec<String> = line.split('\t').map(unescape).collect();
            let [label, text, path, image] = cells.as_slice() else {
                return None;
            };
            Some(Stored {
                label: label.clone(),
                text: text.clone(),
                path: (!path.is_empty()).then(|| PathBuf::from(path)),
                image: image == "1",
            })
        })
        .collect()
}

/// 这一次收成的块接在记着的后面写回去（只有自己读得到）。
#[optimize(size)]
fn remember(store: &Path, mut stored: Vec<Stored>, draft: &Draft) -> std::io::Result<()> {
    if draft.blocks.is_empty() {
        return Ok(());
    }
    stored.extend(draft.blocks.iter().map(|b| Stored {
        label: draft.text[b.start..b.end].to_string(),
        text: b.text.to_string(),
        path: b.path.clone(),
        image: b.image,
    }));
    let mut out = String::new();
    for s in &stored {
        let path = s.path.as_deref().map(|p| p.to_string_lossy().into_owned());
        let cells = [
            escape(&s.label),
            escape(&s.text),
            escape(path.as_deref().unwrap_or_default()),
            if s.image { "1" } else { "0" }.to_string(),
        ];
        out.push_str(&cells.join("\t"));
        out.push('\n');
    }
    if let Some(dir) = store.parent() {
        lm2_core::private::dirs(dir)?;
    }
    lm2_core::private::write(store, out.as_bytes())
}

#[optimize(size)]
fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
}

#[optimize(size)]
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// 字里认出记着的块：从前往后扫，哪个块上的字在这里起头就是它（同一个样子贴过几次的认最近的那次）。块的先后不论：从历史
/// 调出来的那句，块不一定照贴的先后（同 Miyu `shellhook/paste.rs` 的 `found`）。
#[optimize(size)]
fn found(text: &str, stored: &[Stored]) -> Draft {
    let mut blocks = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let here = &text[at..];
        let hit = stored
            .iter()
            .rev()
            .find(|s| !s.label.is_empty() && here.starts_with(s.label.as_str()));
        let Some(s) = hit else {
            at += here.chars().next().map_or(1, char::len_utf8);
            continue;
        };
        let end = at + s.label.len();
        blocks.push(Block {
            start: at,
            end,
            text: Arc::from(s.text.as_str()),
            path: s.path.clone(),
            image: s.image,
        });
        at = end;
    }
    Draft {
        text: text.to_string(),
        blocks,
    }
}

#[cfg(test)]
mod tests {
    use super::{Stored, escape, found, unescape};

    fn stored() -> Vec<Stored> {
        vec![
            Stored {
                label: "[已粘贴 14 行]".into(),
                text: "很长的\n日志\t🙂".into(),
                path: None,
                image: false,
            },
            Stored {
                label: "[图片 1]".into(),
                text: "[图片 1]".into(),
                path: Some("/缓存/tui/pasted/42/a.png".into()),
                image: true,
            },
        ]
    }

    #[test]
    fn blocks_still_on_the_command_line_come_back_as_their_text_and_files() {
        let draft = found("看看 [已粘贴 14 行] 和 [图片 1]😀", &stored());
        assert_eq!(draft.expand(), "看看 很长的\n日志\t🙂 和 [图片 1]😀");
        assert_eq!(
            draft.images(),
            vec![std::path::PathBuf::from("/缓存/tui/pasted/42/a.png")]
        );
        // 命令行里删掉了的块不要。
        assert!(found("只说这个", &stored()).images().is_empty());
        // 从历史里调出来的：块的先后和贴的不一样也认得出。
        let draft = found("[图片 1] 先说图，再看 [已粘贴 14 行]", &stored());
        assert_eq!(draft.expand(), "[图片 1] 先说图，再看 很长的\n日志\t🙂");
        assert_eq!(draft.images().len(), 1);
    }

    #[test]
    fn cells_survive_tabs_newlines_and_backslashes() {
        for text in ["一\t二\n三\\四🙂", "\\t不是制表符", "末尾的\\"] {
            assert_eq!(unescape(&escape(text)), text);
            assert!(!escape(text).contains(['\t', '\n']));
        }
    }
}
