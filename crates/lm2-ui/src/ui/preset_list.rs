//! `/preset` 的框（LM-29，`docs/00-设计.md` 第六节第 14 条；状态和按键在 `app/presets.rs`）：和 `/effort` 一个位置、一个样子。
//! 一个预设一行：自带的两个在前，自己定义的照名字排；默认预设行首一个强调色的 `●`，名字后面暗色写「自带」「默认」「当前会话」。
//! 问要不要当场换的时候（`app/presets/ask.rs`）框里换成那一句和三个选项，框不写标题（照 Miyu 问要不要压缩的那个框）。

use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use super::panel::{self, Chrome, Row};
use crate::app::Seen;
use crate::compat::presets::{BARE, FULL};
use crate::config::texts;
use crate::theme;

texts! {
    /// 预设的字：`/preset` 的框、`/new <名字>`、侧边栏。
    #[derive(Debug, Clone)]
    pub struct Texts {
        /// 上边框写的。
        pub title: String,
        /// 下边框的按键提示。
        pub hint: String,
        /// 引擎还没交回来。
        pub loading: String,
        /// 自带的「全部功能」的名字。
        pub full: String,
        /// 自带的「无功能」的名字。
        pub bare: String,
        /// 名字后面的几个记号：自带、默认预设、当前会话用的。
        pub marks: [String; 3],
        /// 记号之间的分隔。
        pub marks_join: String,
        /// 侧边栏那一行，`{name}`。
        pub side: String,
        /// 钉着的预设后来改过了，`{name}`。
        pub changed: String,
        /// 钉着的预设后来删掉了，`{name}`。
        pub gone: String,
        /// 设成了默认预设（会话的预设已经固定，只改默认），`{name}`。
        pub default_set: String,
        /// 设成了默认预设，当前会话也切过去了，`{name}`。
        pub default_set_switched: String,
        /// 只切换了当前会话，`{name}`。
        pub switched: String,
        /// 自带的不能删。
        pub built_in_fixed: String,
        /// 自带的不能编辑（2026-11-30 项目主人的原话）。
        pub built_in_edit: String,
        /// 说过话的会话里当场换以前问的那一句（项目主人的原话）。
        pub ask: String,
        /// 问的时候的三个选项：确认、压缩并切换、取消（项目主人的原话）。
        pub ask_choices: [String; 3],
        /// 问的时候下边框的按键提示。
        pub ask_hint: String,
        /// 换成了以后正文那一行旁白，`{name}`（Miyu「预设已换成「名字」」）。
        pub switched_to: String,
        /// 再按一次 `d` 才删，`{name}`。
        pub delete_again: String,
        /// 删掉了，`{name}`。
        pub deleted: String,
        /// `/new <名字>`：没有这个预设，`{name}`。
        pub unknown: String,
        /// 应急模式下 `/new` 后面只认自带的两个。
        pub rescue: String,
    }
}

/// 框、排好的行、每一行是第几个预设。
pub fn lines(
    seen: &Seen,
    width: u16,
    max: usize,
) -> (Chrome, Vec<Line<'static>>, Vec<Option<usize>>) {
    let config = seen.config;
    let texts = &config.text().presets;
    let fixed = seen.talk.main_transcript().session.is_some();
    if let Some(asking) = seen.boxes.presets.as_ref().and_then(|l| l.asking.as_ref()) {
        return asked(texts, asking.selected, width, max);
    }
    let chrome = Chrome::new(&texts.title, Vec::new()).hint(&texts.hint);
    let note = |text: &str| {
        panel::item(
            false,
            vec![Span::styled(text.to_string(), theme::faint())],
            None,
            width,
        )
    };
    let Some((list, listed)) = seen
        .boxes
        .presets
        .as_ref()
        .and_then(|list| Some((list, list.listed.as_ref()?)))
    else {
        return (chrome, vec![note(&texts.loading)], vec![None]);
    };
    // 当前会话用的那一个：开了的照引擎说的，还没开的照定好了的下一个、默认预设。
    let current = match (&seen.talk.preset, fixed) {
        (Some(pinned), _) => Some(pinned.name.clone()),
        (None, true) => None,
        (None, false) => Some(
            seen.link
                .next_preset
                .clone()
                .unwrap_or_else(|| listed.effective_default().to_string()),
        ),
    };
    let default = listed.effective_default();
    let mut rows: Vec<Row> = listed
        .names()
        .enumerate()
        .map(|(i, name)| {
            let shown = match name {
                FULL => texts.full.clone(),
                BARE => texts.bare.clone(),
                name => crate::cli::clean(name),
            };
            let marks: Vec<&str> = [
                (name == FULL || name == BARE, &texts.marks[0]),
                (name == default, &texts.marks[1]),
                (current.as_deref() == Some(name), &texts.marks[2]),
            ]
            .into_iter()
            .filter(|(on, _)| *on)
            .map(|(_, mark)| mark.as_str())
            .collect();
            let mut content = vec![Span::raw(shown)];
            if !marks.is_empty() {
                content.push(Span::styled(
                    format!("  {}", marks.join(&texts.marks_join)),
                    theme::faint(),
                ));
            }
            (
                Some(i),
                panel::item_with(
                    i == list.selected,
                    panel::current_lead(&config.layout.current_mark, name == default),
                    content,
                    None,
                    width,
                ),
            )
        })
        .collect();
    rows = panel::fit(rows, Some(list.selected), max.max(1));
    rows.truncate(max);
    let (map, lines) = rows.into_iter().unzip();
    (chrome, lines, map)
}

/// 问要不要当场换的那个框：框不写标题，那一句照框宽折行，空一行，下面一行一个选项（第几个选项记在行的映射里，点一下就选它）。
/// 放不下的先少露那一句的末尾几行，选项一直露全。
fn asked(
    texts: &Texts,
    selected: usize,
    width: u16,
    max: usize,
) -> (Chrome, Vec<Line<'static>>, Vec<Option<usize>>) {
    let chrome = Chrome::new("", Vec::new()).hint(&texts.ask_hint);
    let choices: Vec<Row> = texts
        .ask_choices
        .iter()
        .enumerate()
        .map(|(i, choice)| {
            let line = panel::item(i == selected, vec![Span::raw(choice.clone())], None, width);
            (Some(i), line)
        })
        .collect();
    let room = max.saturating_sub(choices.len() + 1);
    let mut rows: Vec<Row> = wrapped(&texts.ask, usize::from(width).saturating_sub(2))
        .into_iter()
        .take(room)
        .map(|line| (None, panel::item(false, vec![Span::raw(line)], None, width)))
        .collect();
    if !rows.is_empty() {
        rows.push((None, Line::default()));
    }
    rows.extend(choices);
    let (map, lines) = rows.into_iter().unzip();
    (chrome, lines, map)
}

/// 一句话照 `width` 列折成几行：照字折（中文没有空格），不拆开一个字。
fn wrapped(text: &str, width: usize) -> Vec<String> {
    let width = width.max(2);
    let mut lines = vec![String::new()];
    let mut used = 0;
    for c in text.chars() {
        let w = c.to_string().width();
        if used + w > width {
            lines.push(String::new());
            used = 0;
        }
        if let Some(line) = lines.last_mut() {
            line.push(c);
        }
        used += w;
    }
    lines
}
