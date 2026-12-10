//! `/model` 的框（蓝图 `tui.md`「配置与模型」第 1 条）：和会话列表一个位置、一个样子。名字一列对齐，暗色写供应商和
//! 窗口（池写分法和成员数，挡位写指向哪个）；右边写「当前」、冷却还要几分钟（黄）、没有 key（整行暗）。

use crate::config::texts;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use super::panel::{self, Chrome, Row};
use crate::app::list_search;
use crate::app::model_list::ModelList;
use crate::config::Config;
use crate::core::{Choice, ChoiceState};
use crate::theme;

texts! {
    /// 框里的字。
    #[derive(Debug, Clone)]
    pub struct Texts {
        /// 上边框写的。
        pub title: String,
        /// 几个，`{count}`。
        pub count: String,
        /// 打了字时接在后面的。
        pub query: String,
        /// 下边框的按键提示（PK-1：`Enter` 设默认、`Ctrl+S` 只切换）。
        pub hint: String,
        /// 按键模式是 Vim 时的（`/ 搜索 · j/k`，蓝图「按键」表「按键模式」那一行；只切换写 `s`）。
        pub hint_vim: String,
        /// 应急模式（回车和只切换一样，只管这一次运行）的 [`Texts::hint`]：只写「Enter 切换」。
        pub hint_rescue: String,
        /// 应急模式的 [`Texts::hint_vim`]。
        pub hint_vim_rescue: String,
        /// 按了 `/`、正在打搜索的字时的。
        pub searching: String,
        /// 核心还没交回来。
        pub loading: String,
        /// 一个都对不上。
        pub empty: String,
        /// 没有 key。
        pub no_key: String,
        /// 选了没有 key 的。
        pub refuse_no_key: String,
        /// 模型分级的三档给人看的写法（MP-1）：`@旗舰`、`@普通`、`@轻量`。
        pub tiers: [String; 3],
        /// 模型分级的一档没填模型时右边写的。
        pub unset: String,
        /// 选了没填模型的那一档，`{tier}` 是那一档的写法。
        pub refuse_unset: String,
    }
}

/// `reference` 是模型分级的一档（`@flagship`）：照界面语言写成 `@旗舰` 这类；别的是 `None`（照原样写）。底栏、状态框、
/// `/model`、shell 集成里写「当前模型」的地方共用（MP-1：选着一档的只写那一档，真用的模型只在回答末尾那一行写）。
pub fn tier_name(reference: &str, texts: &Texts) -> Option<String> {
    let tier = lm2_core::setup::tier_of(reference)?;
    let at = lm2_core::setup::TIERS.iter().position(|t| *t == tier)?;
    texts.tiers.get(at).cloned()
}

/// 框（标题、提示）、排好的行、每一行是对得上的第几个；`current` 是会话现在用的引用。
pub fn lines(
    list: &ModelList,
    current: Option<&str>,
    config: &Config,
    width: u16,
    max: usize,
) -> (Chrome, Vec<Line<'static>>, Vec<Option<usize>>) {
    let texts = &config.text().model_panel;
    let found = list.matches();
    // 个数只数模型：模型分级的三档永远列着，不算（MP-1）。
    let models = found
        .iter()
        .filter(|c| lm2_core::setup::tier_of(&c.reference).is_none())
        .count();
    let mut meta = vec![Span::styled(
        texts.count.replace("{count}", &models.to_string()),
        theme::dim(),
    )];
    meta.extend(panel::searched(&texts.query, &list.query, list.typing));
    // 应急模式回车和只切换一样：提示行只写「Enter 切换」（PK-1）。
    let (plain, vim) = match lm2_core::rescue::on() {
        true => (&texts.hint_rescue, &texts.hint_vim_rescue),
        false => (&texts.hint, &texts.hint_vim),
    };
    let hint = list_search::hint(config.layout.vim, list.typing, plain, vim, &texts.searching);
    let chrome = Chrome::new(&texts.title, meta).hint(hint);
    if !list.loaded || found.is_empty() {
        let note = if list.loaded {
            &texts.empty
        } else {
            &texts.loading
        };
        let line = panel::item(
            false,
            vec![Span::styled(note.clone(), theme::faint())],
            None,
            width,
        );
        return (chrome, vec![line], vec![None]);
    }
    let shown = config.layout.session_rows.max(1);
    let top = crate::menu::edge(
        list.selected,
        list.pinned,
        list.top.get(),
        found.len(),
        shown,
    );
    list.top.set(top);
    let column = found
        .iter()
        .map(|c| c.name.width())
        .max()
        .unwrap_or(0)
        .min(config.layout.session_title_width);
    let rows: Vec<Row> = found
        .iter()
        .enumerate()
        .skip(top)
        .take(shown)
        .map(|(i, choice)| {
            let off = choice.state != ChoiceState::Ok;
            let name_style = if off { theme::dim() } else { Style::new() };
            let name = super::rows::clip(&choice.name, u16::try_from(column).unwrap_or(u16::MAX));
            let pad = column.saturating_sub(name.width());
            // 搜索对上的字换成强调色（2026-10-23 项目主人）。
            let detail_style = if off { theme::faint() } else { theme::dim() };
            let mut content = super::rows::marked(&name, &list.query, name_style);
            content.push(Span::raw(" ".repeat(pad + 2)));
            // 引用和窗口用 `dim`：原来 `faint` 太暗（2026-10-01 项目主人）；没有 key 的整行压暗。
            content.extend(super::rows::marked(
                &choice.detail,
                &list.query,
                detail_style,
            ));
            let right = right(choice, texts);
            // 会话现在用的那一个行首写 `●`，选中了也照旧（2026-10-19 项目主人）。
            let on = current == Some(choice.reference.as_str());
            let lead = panel::current_lead(&config.layout.current_mark, on);
            (
                Some(i),
                panel::item_with(i == list.selected, lead, content, right, width),
            )
        })
        .collect();
    let rows = panel::fit(rows, Some(list.selected), max);
    let (map, lines) = rows.into_iter().unzip();
    (chrome, lines, map)
}

/// 右边那一格：没有 key 的暗着写；正在用的不写（行首写 `●`）。
fn right(choice: &Choice, texts: &Texts) -> Option<Span<'static>> {
    match choice.state {
        ChoiceState::NoKey => Some(Span::styled(texts.no_key.clone(), theme::faint())),
        ChoiceState::Unset => Some(Span::styled(texts.unset.clone(), theme::faint())),
        ChoiceState::Ok => None,
    }
}

#[cfg(test)]
mod tests {
    use super::lines;
    use crate::app::model_list::ModelList;
    use crate::config::Config;
    use crate::core::{Choice, ChoiceState};

    fn choice(reference: &str, name: &str, state: ChoiceState) -> Choice {
        Choice {
            reference: reference.into(),
            name: name.into(),
            detail: "dev · 300k".into(),
            state,
        }
    }

    #[test]
    fn rows_say_current_and_no_key_on_the_right() {
        let config = Config::builtin().unwrap();
        let mut list = ModelList::default();
        list.replace(
            vec![
                choice("dev/m1", "Flash", ChoiceState::Ok),
                choice("dev/m2", "Pro", ChoiceState::Ok),
                choice("dev/m3", "Old", ChoiceState::NoKey),
            ],
            Some("dev/m1"),
        );
        let (_, rows, _) = lines(&list, Some("dev/m1"), &config, 80, 20);
        let text: Vec<String> = rows.iter().map(ToString::to_string).collect();
        // 正在用的行首写 `●`、右边不写（2026-10-19 项目主人）。
        assert!(text[0].starts_with("● Flash"), "{text:#?}");
        assert!(!text.iter().any(|l| l.contains("当前")), "{text:#?}");
        assert!(text[1].trim_end().ends_with("dev · 300k"), "{text:#?}");
        assert!(text[2].trim_end().ends_with("未设置密钥"), "{text:#?}");
        assert!(text.iter().all(|l| l.contains("dev · 300k")));
    }

    #[test]
    fn going_back_up_does_not_scroll_until_the_top_edge() {
        // 2026-10-27 项目主人：模型列表触底往下以后，往上一下立刻往上翻，要碰到上边才翻（`menu::edge`）。
        let config = Config::builtin().unwrap();
        let shown = config.layout.session_rows.max(1);
        let mut list = ModelList::default();
        let all = (0..shown + 6)
            .map(|i| {
                choice(
                    &format!("dev/m{i}"),
                    &format!("model{i:02}"),
                    ChoiceState::Ok,
                )
            })
            .collect();
        list.replace(all, None);
        let first = |list: &ModelList| {
            let (_, rows, _) = lines(list, None, &config, 80, 40);
            rows[0].to_string()
        };
        // 一路往下到底：露出最后 `shown` 个，第一行是第 6 个。
        for selected in 0..shown + 6 {
            list.selected = selected;
            first(&list);
        }
        let bottom = first(&list);
        assert!(bottom.contains("model06"), "{bottom}");
        // 往回走到窗口最上面那一行：窗里不挪（居中滚动的话早往上翻了）。
        for selected in (6..shown + 5).rev() {
            list.selected = selected;
            let top = first(&list);
            assert!(
                top.contains("model06"),
                "往回第 {selected} 个：窗里不挪：{top}"
            );
        }
        list.selected = 5;
        assert!(first(&list).contains("model05"), "碰到上边才挪");
    }
}
