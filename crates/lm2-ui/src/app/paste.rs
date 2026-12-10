//! 粘贴和复制（蓝图 `tui.md`「按键」`Ctrl+V`、「输入框」第 11、12 条、「斜杠命令」`/copy`）：粘进来的字、图片、文件去哪，
//! 发出去在正文里记成什么，复制以后提示一句。

use std::path::Path;

use crate::compat::session::{Attach, AttachSource};
use crate::compat::tool::{Kind, TooBig, kind, sized};

use super::App;
use crate::clipboard::{self, Staging, Unreadable};
use crate::input::{Draft, Piece};
use crate::transcript::Chip;

/// 发出去的一句在正文里记成的块：块上的字、原文（「正文」第 2 条）；图片块另记是哪个文件。
pub(super) fn chips(draft: &Draft) -> Vec<Chip> {
    draft
        .blocks
        .iter()
        .map(|b| Chip {
            label: draft.text[b.start..b.end].to_string(),
            full: std::sync::Arc::clone(&b.text),
            image: b.image,
            file: b.path.clone().filter(|_| b.image),
        })
        .collect()
}

/// 被退回的一句拼回输入框用的块。
pub(super) fn pasted(chips: Vec<Chip>) -> Vec<Piece> {
    chips
        .into_iter()
        .map(|c| Piece {
            label: c.label,
            full: c.full,
            image: c.image,
            file: c.file,
        })
        .collect()
}

/// 照扩展名像图片的（Miyu 终端 `attachments.json` 的 `image`）：是的才去读它的内容认。
fn image_name(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["png", "jpg", "jpeg", "gif", "webp"]
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
        })
}

/// 文件的开头（量宽高够用的那么多，同 `lm2_core::attach`）和长度（CF-2：剪贴板里的图直接写进了文件）。
fn head_of(path: &Path) -> std::io::Result<(Vec<u8>, u64)> {
    use std::io::Read;
    let file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let mut head = Vec::new();
    (&file).take(256 * 1024).read_to_end(&mut head)?;
    Ok((head, len))
}

/// 本机的一个文件能不能当图片发：扩展名像图片、内容认得出是图片、没超上限。`Some(false)` 是图片但超了上限（改成只写路径，
/// 要提示一句）；`None` 不是图片。只读开头量宽高，大小照文件的长度算（2026-12-08 起超了的不再缩，PX-1）。
fn image_file(path: &Path) -> Option<bool> {
    if !image_name(path) || !path.is_file() {
        return None;
    }
    let (head, len) = head_of(path).ok()?;
    match sized(&head, len, None) {
        Ok(Kind::Image { .. }) => Some(true),
        Ok(Kind::File { .. }) => None,
        Err(TooBig) => Some(false),
    }
}

impl App {
    /// 粘贴进来的字（终端送来的、`Ctrl+V` 读剪贴板的）：历史列表开着的进「历史：」，抽屉开着的进抽屉里写的字，`/model`、
    /// 会话列表开着的进它们的搜索（`list_search.rs`），别的进输入框（大段的收成一块，`tui.md`「输入框」第 11 条）。
    pub(super) fn paste(&mut self, text: &str) {
        if self.typing.history.open {
            self.typing
                .history
                .type_text(&text.replace(['\r', '\n'], " "));
        } else if self.talk.drawers.open() {
            self.drawer_paste(text);
        } else if !self.paste_into_list(text) {
            self.typing.input.paste(text);
        }
    }

    /// `Ctrl+V` 读回来的贴进去（Miyu 终端 `app/paste.rs::paste_clipboard`；读在一条小线程上，`clip_wait.rs`）：`text_only` 是
    /// 按下时那一处只收字（历史列表、`/model`、会话列表、抽屉的选项）。输入框里复制的是文件的收成块（图片文件是图片块，别的是
    /// 文件块），剪贴板里有图片的收成一个图片块，读来的字全是本机现成的文件的也收成块；别的照字粘贴（`tui.md`「输入框」
    /// 第 12 条，2026-10-10 项目主人：「ctrl+shift+V 粘贴文字，ctrl+V 粘贴占位符」）。抽屉里答题时正在写字的（「其他」、补充）
    /// 一样收（2026-11-28 项目主人：回答的时候要能贴图），块放进写字的那一处；确认的「不允许」的理由只收字（2026-11-28：要
    /// 确认的只剩对方 agent 要的，理由里的图交不过去；按下时就定了 `text_only`，`clip_wait.rs`）。粘不了的交回照原因说的那一句
    /// （2026-11-21 项目主人：剪贴板里是截图，提示「无法读取剪贴板」，不知道是什么情况）。
    pub(super) fn paste_grabbed(
        &mut self,
        grabbed: clipboard::Grabbed,
        text_only: bool,
    ) -> Option<String> {
        if !text_only {
            if let Some(files) = &grabbed.files
                && self.paste_files(files)
            {
                return None;
            }
            if let Some(pasted) = grabbed.image {
                self.paste_image(pasted);
                return None;
            }
        }
        let read = match grabbed.text {
            Ok(text) if !text_only && !text.is_empty() && self.paste_files(&text) => return None,
            Ok(text) if !text.is_empty() => {
                self.paste(&text);
                return None;
            }
            read => read,
        };
        Some(self.unreadable(read.err(), text_only))
    }

    /// 读不到字时说的那一句：`why` 是空的是剪贴板是空的；`text_only` 的地方读到的不是字说「这里只能粘贴文字」。
    pub(super) fn unreadable(&self, why: Option<Unreadable>, text_only: bool) -> String {
        let words = self.config.text();
        match why {
            None => words.clipboard_empty.clone(),
            // 抽屉、历史搜索里读不成字的多半是剪贴板里放着图片：这里只收字。
            Some(Unreadable::NotText) if text_only => words.clipboard_text_only.clone(),
            Some(Unreadable::NotText) => words.clipboard_not_text.clone(),
            Some(Unreadable::TooBig) => words.clipboard_too_big.clone(),
            Some(Unreadable::Missing) => words.clipboard_missing.clone(),
            Some(Unreadable::Failed) => words.clipboard_unreadable.clone(),
        }
    }

    /// 剪贴板里的图片（截图）收成一个图片块（LM-28，蓝图「输入框」第 12 条）：照内容认是不是能发的图片、超没超上限（供应商里
    /// 最严的：5 MiB、最长边 2000 像素），超了的当场说清、不收（2026-12-08 起不再缩，人自己裁剪或压缩，PX-1）；能发的暂存下来
    /// （[`Staging`]），输入框里出一块 `[图片 N]`。
    fn paste_image(&mut self, pasted: clipboard::Pasted) {
        // 直接写进了文件的（CF-2）：只读开头量宽高、照文件的长度比上限，整张不进内存。收不下的那个文件跟着 `pasted` 放下时
        // 删掉（`clipboard::Spooled`），暂存的目录不建（同改前：收不下的不暂存）。
        let (head, len) = match &pasted {
            clipboard::Pasted::Bytes(bytes) => (None, bytes.len() as u64),
            clipboard::Pasted::File(spooled) => match head_of(spooled.path()) {
                Ok((head, len)) => (Some(head), len),
                Err(_) => (Some(Vec::new()), 0),
            },
        };
        let Ok(words) = self.config.file_block_texts() else {
            return;
        };
        let looked = match (&pasted, &head) {
            (clipboard::Pasted::Bytes(bytes), _) => kind(bytes, None),
            (_, Some(head)) => crate::compat::tool::sized(head, len, None),
            (_, None) => kind(&[], None),
        };
        let ext = match looked {
            Ok(Kind::Image { media_type, .. }) => match media_type.as_str() {
                "image/png" => "png",
                "image/jpeg" => "jpg",
                "image/gif" => "gif",
                _ => "webp",
            },
            Ok(Kind::File { .. }) => {
                let note = self.config.text().clipboard_not_text.clone();
                return self.hint(note, false);
            }
            Err(TooBig) => return self.hint(words.over_limit, false),
        };
        let staging = self.staging();
        let staged = match pasted {
            clipboard::Pasted::Bytes(bytes) => staging.put(bytes, ext),
            clipboard::Pasted::File(spooled) => staging.adopt(spooled.path(), ext),
        };
        match staged {
            Ok(path) => {
                let label = &self.config.text().image_label;
                // 抽屉里正在写字的放进那一处（2026-11-28）。
                let drawer = self.talk.drawers.current.as_mut();
                if !drawer.is_some_and(|d| d.attach_image(path.clone(), label)) {
                    self.typing.input.attach_image(path, label);
                }
            }
            Err(error) => {
                let reason = self.config.text().why(&error.to_string());
                let note = words.unstaged.replace("{reason}", &reason);
                self.hint(note, false);
            }
        }
    }

    /// 贴进来的图片暂存在哪（[`Staging`]）：头一回用到时开。应急模式什么都不写盘，放内存里；找不到缓存目录的也放内存里。
    pub(super) fn staging(&mut self) -> &mut Staging {
        let rescue = self.rescue.is_some();
        self.typing.staging.get_or_insert_with(|| {
            let cache = (!rescue)
                .then(|| lm2_core::setup::Paths::from_env().ok())
                .flatten()
                .map(|paths| paths.cache);
            cache.map_or_else(Staging::in_memory, |cache| Staging::on_disk(&cache))
        })
    }

    /// 刚发出去的那句话附了图片，这时的模型看不了图（[`crate::core::Update::ImagesUnseen`]）：提示一句。Miyu 终端这时把图片块
    /// 改成文件路径（「照模型收」）；LiteMiyu 照发，由会话转述或者换成一句带文件名、路径的占位。
    pub(super) fn images_unseen(&mut self) {
        if let Ok(words) = self.config.file_block_texts() {
            self.hint(words.unseen, false);
        }
    }

    /// 输入框里的图片块照正文里已有几张接着编号（每一帧画之前，「输入框」第 12 条：整个会话一直往下排）。
    pub fn renumber_images(&mut self) {
        // 抽屉里写字处的图片块另从 1 数（2026-11-28，[`crate::drawer::Drawer::renumber`]）。
        if let Some(d) = self.talk.drawers.current.as_mut()
            && d.has_images()
        {
            d.renumber(&self.config.text().image_label);
        }
        // 每一帧都走这里（`main.rs` 的 `frame`）：没有图片块的不往下走。往下要读整份界面的字（`Config::text`，起一条线程
        // 拆一大张表）：原来不管有没有图片块都先读，启动到画出输入框多了 0.6 ms，空闲多占几十 kB（LM-28 带进来的，
        // 2026-11-22 量出来）。
        if !self.typing.input.editor.has_images() {
            return;
        }
        let base = self.talk.transcript.image_count();
        let label = &self.config.text().image_label;
        self.typing.input.renumber(base, label);
    }

    /// 一句话里的图片块交给引擎的样子，照先后（`Command::Send` 的 `images`）：剪贴板贴的（暂存的）让会话另拷一份留着，
    /// 应急模式下在内存里的交字节，别的交路径、会话自己读。
    pub(super) fn images(&self, draft: &Draft) -> Vec<Attach> {
        self.attachments(draft.images())
    }

    /// 图片块的文件交给引擎的样子（[`App::images`]；抽屉里的回答贴的同样，2026-11-28）。
    pub(super) fn attachments(&self, paths: Vec<std::path::PathBuf>) -> Vec<Attach> {
        let staging = self.typing.staging.as_ref();
        paths
            .into_iter()
            .map(|path| {
                let held = staging.and_then(|staging| staging.held(&path));
                Attach {
                    name: path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    keep: held.is_some() || clipboard::is_staged(&path),
                    source: match held {
                        Some(bytes) => AttachSource::Held(bytes),
                        None => AttachSource::File(path),
                    },
                }
            })
            .collect()
    }

    /// 一段字全是本机现成的文件、目录：收成块，交回 `true`（`InputBox::paste_files`）。能当图片发的图片文件收成图片块，别的
    /// 收成文件块；图片文件超了上限的也收成文件块（只把路径交给模型），提示一句。块上的字照 `file_block` 那几句（Miyu 的
    /// `attach.file`、`attach.folder`），是一批文件才读；读不懂的（安装坏了）当不是，照字粘。
    fn paste_files(&mut self, text: &str) -> bool {
        let config = &self.config;
        let mut words = None;
        let mut over: Option<String> = None;
        let block = || {
            let read = config.file_block_texts().ok()?;
            let block = (read.file.clone(), read.folder.clone());
            words = Some(read);
            Some(block)
        };
        let image = |path: &Path| match image_file(path) {
            Some(true) => true,
            Some(false) => {
                over = path.file_name().map(|n| n.to_string_lossy().into_owned());
                false
            }
            None => false,
        };
        let label = &config.text().image_label;
        // 抽屉里正在写字的收进那一处（2026-11-28）。
        let field = self
            .talk
            .drawers
            .current
            .as_mut()
            .and_then(crate::drawer::Drawer::field_mut);
        let pasted = match field {
            Some(field) => field.paste_files(text, block, label, image),
            None => self.typing.input.paste_files(text, block, label, image),
        };
        if let (Some(name), Some(words)) = (over, words) {
            self.hint(words.file_over_limit.replace("{name}", &name), false);
        }
        pasted
    }

    /// 复制进剪贴板，提示一句。
    pub(super) fn copy(&mut self, text: &str) {
        let words = self.config.text();
        let (message, good) = match clipboard::copy(text) {
            Ok(()) => (
                words
                    .copied
                    .replace("{count}", &text.chars().count().to_string()),
                true,
            ),
            // 太大的没有复制（`clipboard::COPY_LIMIT`）。
            Err(e) if e.get_ref().is_some_and(|e| e.is::<clipboard::TooBig>()) => {
                (words.copy_too_big.clone(), false)
            }
            Err(e) => (
                words
                    .copy_failed
                    .replace("{reason}", &words.why(&e.to_string())),
                false,
            ),
        };
        self.hint(message, good);
    }
}

#[cfg(test)]
#[path = "paste_tests.rs"]
mod shared_tests;

#[cfg(test)]
#[path = "paste_image_tests.rs"]
mod tests;
