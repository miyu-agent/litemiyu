//! 你说的话里的块（蓝图 `tui.md`「正文」第 2 条、「输入框」第 11、12 条）：粘贴块点开看全文；图片块（LM-28）只写块上的字、
//! 不展开，点块用系统的程序打开那个文件，编号整个会话一直往下排。Miyu 另有 PDF、音频、视频的附件块：LiteMiyu 只有图片。

use std::path::PathBuf;

use super::Transcript;

/// 你说的话里的一块。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    /// 块上写的：`[已粘贴 14 行]`、`[图片 1]`。
    pub label: String,
    /// 原文：粘贴块点开换成它；图片块的就是块上的字。正文的行里复制时换回原文的那一块（`ui/user_rows.rs` 的 `CopyBlock`）
    /// 共用这一份，不另拷（帮手四十）。
    pub full: std::sync::Arc<str>,
    /// 是图片块：编号照它数，不展开。
    pub image: bool,
    /// 图片块是本机的哪个文件：点块用系统的程序打开它。粘贴块、不知道在哪的图片（应急模式里发的）是 `None`。
    pub file: Option<PathBuf>,
}

impl Transcript {
    /// 正文里你说的话还留着几张图片：撤销藏起来的不算，`/new` 清空了从头数（蓝图「输入框」第 12 条）。正文只留几屏、
    /// 放掉了的段里的照旧算（`pieces.rs` 放的时候记下）。
    pub fn image_count(&self) -> usize {
        self.shed_images + super::pieces::images_in(&self.entries)
    }
}

impl Transcript {
    /// 序号是 `seq` 的那一句带着图片（[`crate::core::Push::Images`]，Miyu 终端 `transcript/attached.rs` 的 `attach_to`）：
    /// `files` 是每一张在本机的哪儿。你在这个界面发的那句已经画着图片块，只把块指的文件换成会话记的那一份（暂存的截图过后
    /// 会删，会话目录里那一份留着）；补发来的那句字里照 `template`（`[图片 {n}]`）写着块上的字，照先后对上、画成块，字里
    /// 没写的（别的语言的界面发的）接在字后面，编号照正文里已有的接着数。
    pub(super) fn images(&mut self, seq: u64, files: Vec<Option<String>>, template: &str) {
        let Some(at) = self
            .entries
            .iter()
            .rposition(|e| e.kind == super::Kind::User && e.seq == Some(seq))
        else {
            return;
        };
        let files = files.into_iter().map(|file| file.map(PathBuf::from));
        if self.entries[at].pasted.iter().any(|c| c.image) {
            let drawn = self.entries[at].pasted.iter_mut().filter(|c| c.image);
            for (chip, file) in drawn.zip(files) {
                if file.is_some() {
                    chip.file = file;
                }
            }
            return;
        }
        let next = self.image_count() + 1;
        let entry = &mut self.entries[at];
        let mut written = labels_in(&entry.text, template).into_iter();
        for (count, file) in (next..).zip(files) {
            let label = written.next().unwrap_or_else(|| {
                let label = template.replace("{n}", &count.to_string());
                if !entry.text.is_empty() && !entry.text.ends_with(char::is_whitespace) {
                    entry.text.push(' ');
                }
                entry.text.push_str(&label);
                label
            });
            entry.pasted.push(Chip {
                full: label.as_str().into(),
                label,
                image: true,
                file,
            });
        }
    }
}

impl Transcript {
    /// 补发、读回的那一句（序号 `seq`）里收成块的粘贴（[`crate::core::Push::Pasted`]，帮手六十五）：照看着发时那样，字里每一块
    /// 换成块上写的字、原文记进块里（同 `app/paste.rs` 的 `chips`）；已经画成块的（这个窗口里发的）不动。块要照先后、不重叠、
    /// 落在字的边界上，有一块对不上的一块都不收，照原样整段画（不猜）。先到的图片块照它在字里的位置和粘贴块排在一起。
    pub(super) fn pasted_back(&mut self, seq: u64, blocks: &[(usize, usize, String)]) {
        let Some(at) = self
            .entries
            .iter()
            .rposition(|e| e.kind == super::Kind::User && e.seq == Some(seq))
        else {
            return;
        };
        let entry = &mut self.entries[at];
        if blocks.is_empty() || entry.pasted.iter().any(|c| !c.image) {
            return;
        }
        let full = entry.text.as_str();
        let mut prev = 0;
        for (from, to, _) in blocks {
            if *from < prev
                || from > to
                || *to > full.len()
                || !full.is_char_boundary(*from)
                || !full.is_char_boundary(*to)
            {
                return;
            }
            prev = *to;
        }
        let inside = |p: usize| blocks.iter().any(|(f, t, _)| (*f..*t).contains(&p));
        // 图片块在原文里的位置：照先后往后找块上的字，落在粘贴块里的不算。
        let mut images = Vec::new();
        let mut from = 0;
        for chip in std::mem::take(&mut entry.pasted) {
            let mut found = None;
            let mut look = from;
            while let Some(k) = full
                .get(look..)
                .and_then(|rest| rest.find(chip.label.as_str()))
            {
                if !inside(look + k) {
                    found = Some(look + k);
                    break;
                }
                look += k + chip.label.len().max(1);
            }
            let pos = found.unwrap_or(full.len());
            from = found.map_or(from, |p| p + chip.label.len());
            images.push((pos, chip));
        }
        // 收好以后的字只有原文减去粘贴块再加块上的字那么长：照它要容量（原来照原文要，600 kB 的粘贴收成一行以后还留着 600 kB
        // 的空容量，跟着这一句一直留着，帮手一百四十一，P1）。
        let kept: usize = full.len() - blocks.iter().map(|(f, t, _)| t - f).sum::<usize>()
            + blocks
                .iter()
                .map(|(_, _, label)| label.len())
                .sum::<usize>();
        let mut text = String::with_capacity(kept);
        let mut chips: Vec<(usize, Chip)> = Vec::with_capacity(blocks.len() + images.len());
        let mut at = 0;
        // 原文里的位置换成收好以后的位置：前面每一块原文换成了块上的字。
        let moved = |p: usize| {
            let shrunk: usize = blocks
                .iter()
                .filter(|(_, t, _)| *t <= p)
                .map(|(f, t, label)| (t - f).saturating_sub(label.len()))
                .sum();
            let grown: usize = blocks
                .iter()
                .filter(|(_, t, _)| *t <= p)
                .map(|(f, t, label)| label.len().saturating_sub(t - f))
                .sum();
            p + grown - shrunk
        };
        for (f, t, label) in blocks {
            text.push_str(&full[at..*f]);
            chips.push((
                text.len(),
                Chip {
                    label: label.clone(),
                    full: full[*f..*t].into(),
                    image: false,
                    file: None,
                },
            ));
            text.push_str(label);
            at = *t;
        }
        text.push_str(&full[at..]);
        chips.extend(images.into_iter().map(|(p, chip)| (moved(p), chip)));
        chips.sort_by_key(|(p, _)| *p);
        entry.text = text;
        entry.rewrites += 1;
        entry.pasted = chips.into_iter().map(|(_, c)| c).collect();
    }
}

/// 字里照 `template`（`[图片 {n}]`）写的块，照先后（Miyu 终端 `transcript/attached.rs` 的 `labels_in`）。
fn labels_in(text: &str, template: &str) -> Vec<String> {
    let Some((head, tail)) = template.split_once("{n}") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(head) {
        let after = &rest[at + head.len()..];
        let digits = after.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 && after[digits..].starts_with(tail) {
            out.push(format!("{head}{}{tail}", &after[..digits]));
            rest = &after[digits + tail.len()..];
        } else if head.is_empty() {
            // 模板以 `{n}` 开头（清单小表）：`find("")` 一直交回 0，往后挪一个字，到头了停（原来死循环）。
            let Some(c) = after.chars().next() else {
                break;
            };
            rest = &after[c.len_utf8()..];
        } else {
            rest = after;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    /// 清单小表（2026-11-28 帮手八十三）：图片标签的模板以 `{n}` 开头时不死循环，照样认得出。
    #[test]
    fn a_template_starting_with_the_number_ends_模板以编号开头() {
        assert_eq!(
            super::labels_in("看 3号图 和 12号图😀，号图", "{n}号图"),
            ["3号图", "12号图"]
        );
        assert!(super::labels_in("没有图片的字", "{n}").is_empty());
        assert_eq!(super::labels_in("a1b22", "{n}"), ["1", "22"]);
    }
}
