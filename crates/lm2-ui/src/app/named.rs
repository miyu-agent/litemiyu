//! `/sessions 名字`、`/preset 名字`（PK-3，2026-12-05 项目主人定：照 `shell.md` 写的做，同 PK-2 的 `/model 名字`）：带了参数的
//! 先不开框，引擎交回列表以后照名字找，比法同列表里的搜索（[`crate::fuzzy::key`]：不分大小写，标点、空白、表情不算）。只对上
//! 一个的直接办，对上多个、都对不上的开框：会话列表能搜，把这个词带进搜索；预设的框不能搜，只开框。
//!
//! - 会话：照标题（没标题的照第一句话的开头，同列表里的搜索）比，或者照列表里写的短编号的开头、整个编号的开头比（至少 4 个
//!   字母、数字，`#` 不算；编号照时刻排，开头几位个个一样，所以先看短编号）；对上的切过去，同在框里选（正在跑一轮的照旧留在
//!   后台接着跑）。
//! - 预设：照名字比，自带的两个也照给人看的名字（「全部功能」「无功能」）比；对上的照
//!   [`super::defaults::ARGUMENT_SETS_DEFAULT`] 办（现在是同回车：切换并设为默认），会话中切换要先问的照样问。

use super::{App, Panel};
use crate::fuzzy::key;

/// 编号的开头至少几个字母、数字才拿来比（太短的几乎个个对得上）。
const ID_HEAD: usize = 4;

/// 带的那个词：去掉两头的空白，空的没有。
fn wanted(words: Option<&str>) -> Option<String> {
    words
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
}

impl App {
    /// `/sessions`：带了名字的先不开框，等引擎交回列表照名字找（[`App::sessions_named`]）。
    pub(super) fn open_sessions_named(&mut self, words: Option<&str>) {
        self.open_sessions();
        if let (Some(word), Some(list)) = (wanted(words), self.boxes.sessions.as_mut()) {
            list.wanted = Some(word);
            self.boxes.panel = None;
        }
    }

    /// 引擎交回了会话列表：`/sessions 名字` 只对上一个的切过去，别的开框、带着这个词搜；列不出来的也开框。
    pub(super) fn sessions_named(&mut self, listed: bool) {
        let Some(list) = self.boxes.sessions.as_mut() else {
            return;
        };
        let Some(word) = list.wanted.take() else {
            return;
        };
        let target = key(&word);
        let found: Vec<crate::compat::session::Listed> = match target.is_empty() || !listed {
            true => Vec::new(),
            false => list
                .all
                .iter()
                .filter(|s| {
                    key(crate::session_list::name(s)) == target
                        || (target.len() >= ID_HEAD
                            && (key(&crate::session_id::short(&s.id)).starts_with(&target)
                                || key(&s.id).starts_with(&target)))
                })
                .cloned()
                .collect(),
        };
        if let [one] = found.as_slice() {
            let one = one.clone();
            return self.switch_session(&one);
        }
        list.typed(word);
        self.boxes.panel = Some(Panel::Sessions);
    }

    /// `/preset`：带了名字的先不开框，等引擎交回列表照名字找（[`App::presets_named`]）。
    pub(super) fn open_presets_named(&mut self, words: Option<&str>) {
        self.open_presets();
        if let (Some(word), Some(list)) = (wanted(words), self.boxes.presets.as_mut()) {
            list.named = Some(word);
            self.boxes.panel = None;
        }
    }

    /// 引擎交回了预设列表：`/preset 名字` 只对上一个的照回车（或者 `s`，[`super::defaults::ARGUMENT_SETS_DEFAULT`]）办，
    /// 别的开框（这个框不能搜，不带词）。
    pub(super) fn presets_named(&mut self) {
        let Some(word) = self
            .boxes
            .presets
            .as_mut()
            .and_then(|list| list.named.take())
        else {
            return;
        };
        let target = key(&word);
        let names: Vec<String> = self
            .boxes
            .presets
            .as_ref()
            .map(|list| list.names().into_iter().map(str::to_owned).collect())
            .unwrap_or_default();
        let found: Vec<usize> = (0..names.len())
            .filter(|&i| {
                !target.is_empty()
                    && (key(&names[i]) == target || key(&self.preset_shown(&names[i])) == target)
            })
            .collect();
        match (found.as_slice(), self.boxes.presets.as_mut()) {
            ([one], Some(list)) => {
                list.selected = *one;
                match super::defaults::ARGUMENT_SETS_DEFAULT {
                    true => self.preset_default(),
                    false => self.preset_switch(),
                }
            }
            _ => self.boxes.panel = Some(Panel::Presets),
        }
    }

    /// `/sessions 名字`、`/preset 名字` 还在等引擎交回列表（shell 集成照它等着、不收工）。
    pub(super) fn picking_named(&self) -> bool {
        self.boxes
            .sessions
            .as_ref()
            .is_some_and(|l| l.wanted.is_some())
            || self
                .boxes
                .presets
                .as_ref()
                .is_some_and(|l| l.named.is_some())
    }
}

#[cfg(test)]
mod tests {
    use crate::app::{App, Panel};
    use crate::compat::presets::{Listed, PresetPin};
    use crate::config::Config;
    use crate::core::{Command, Core, PinState, Pinned, Switch, Update};

    fn listed(custom: &[&str]) -> Listed {
        Listed {
            default: "full".to_string(),
            custom: custom
                .iter()
                .map(|name| PresetPin {
                    name: (*name).to_string(),
                    unlisted: false,
                    features: std::collections::BTreeMap::new(),
                })
                .collect(),
        }
    }

    /// 说过话的会话里 `/preset 名字`：同回车，交引擎当场换、照样先问（`Switch::Ask`）；引擎说要问的开问的那个框。名字照搜索的
    /// 比法：大小写、表情不算。对不上的开框、不交引擎。
    #[test]
    fn a_preset_name_in_a_started_session_switches_like_enter_and_still_asks() {
        let (core, sent) = Core::recording();
        let mut app = App::new(Config::builtin().expect("出厂的配置读得懂"), core);
        app.core(Update::Ready("s-1".to_string()));
        app.core(Update::Preset(Pinned {
            name: "full".to_string(),
            state: PinState::Same,
        }));
        app.open_presets_named(Some("只读"));
        assert_eq!(app.boxes.panel, None, "列表交回来以前不开框");
        app.core(Update::Presets(listed(&["只读😀"])));
        let switched: Vec<Command> = sent.try_iter().collect();
        assert!(
            switched.iter().any(|c| matches!(c,
                Command::PresetSwitch { name, default: true, how: Switch::Ask } if name == "只读😀")),
            "{switched:?}"
        );
        assert_eq!(app.boxes.panel, None, "不开框");
        app.core(Update::PresetAsk {
            name: "只读😀".to_string(),
            default: true,
        });
        assert_eq!(app.boxes.panel, Some(Panel::Presets), "照样问");
        // 对不上：开框，不交引擎换。
        app.boxes.panel = None;
        app.boxes.presets = None;
        app.open_presets_named(Some("没有这个"));
        app.core(Update::Presets(listed(&["只读😀"])));
        assert_eq!(app.boxes.panel, Some(Panel::Presets));
        assert!(
            !sent
                .try_iter()
                .any(|c| matches!(c, Command::PresetSwitch { .. }))
        );
    }
}
