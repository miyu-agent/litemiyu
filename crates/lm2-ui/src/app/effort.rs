//! `/effort`：换这个会话的思考程度（Miyu 终端 `app/effort.rs`，蓝图 `tui.md`「配置与模型」思考程度，核心 SM-1；2026-10-30
//! 项目主人定：`/effort` 只管当前会话，配置页管新会话的默认）。开框时向引擎要正在用的模型（没有的照会话的引用、默认的聊天
//! 模型）有哪几级，第一行「默认」（供应商自己的默认）。`Enter` 交给引擎（内核的 `SetEffort`），同时把这一档记成这个模型默认的
//! 思考程度（配置里这个模型的 `effort`，PK-1，2026-12-05 项目主人：同 `/preset`）；`s`、`Ctrl+S` 只换这个会话。关框，不弹提示
//! （2026-10-01 项目主人定，PK-1 维持；默认写不进配置的照实说，`defaults.rs`），成了底栏当场变。「默认」那一行上回车（CT-9c，
//! 2026-12-14 项目主人）：这个会话不再自己定，配置里给这个模型记的那一档也删掉，请求里不再带思考程度；`s` 只去掉这个会话自己
//! 定的，配置不动。应急模式里回车和 `s` 一样，只管这一次运行。还没开会话的引擎记着，开会话时带上。用的是模型池的提示一句，不开框（2026-10-02、10-30 项目主人定：池不能设）。
//!
//! `/effort 档位`（PK-2）：先不开框，引擎交回几级以后照档位找（比法同搜索，[`crate::fuzzy::key`]），只对上一个的直接换（算哪一种
//! 照 [`super::defaults::ARGUMENT_SETS_DEFAULT`]），对不上的开框（这个框不能搜，不带词）。
//!
//! 和 Miyu 不一样的：Miyu 每次连上、换了会话都要一次 `model.list` 给底栏写这一档；LiteMiyu 的底栏照回合开始时推来的
//! `model.changed` 写，只在开框时问引擎（平常不多跑）。还没开会话时用 `/model`、`/effort` 换了的，引擎照开会话时的算法
//! 算出头一次请求用的那一档交回来（[`crate::core::Update::Upcoming`]），底栏照它写，不自己照上一个模型的猜。

use crate::term::event::{KeyCode, KeyEvent, MouseEvent, MouseEventKind};
use ratatui::layout::Position;

use super::{App, Panel};
use crate::core::{Command, Efforts};

impl App {
    /// 开框，向引擎要几级。带了档位的（`words`，PK-2）先不开框，等几级交回来照档位找。
    pub(super) fn open_effort(&mut self, words: Option<&str>) {
        if !self.reachable() {
            return;
        }
        let reference = self.effort_reference();
        self.boxes.efforts = None;
        self.boxes.effort_wanted = words
            .map(str::trim)
            .filter(|w| !w.is_empty())
            .map(str::to_owned);
        self.boxes.panel = self
            .boxes
            .effort_wanted
            .is_none()
            .then_some(Panel::Effort { selected: 0 });
        self.link.core.send(Command::Efforts(reference));
    }

    /// 改哪个模型的：这一轮真发的那个（底栏写着的），没有的照会话的引用；都没有的是 `None`，引擎照默认的聊天模型补。
    fn effort_reference(&self) -> Option<String> {
        let t = &self.talk.transcript;
        t.model
            .as_ref()
            .filter(|(_, endpoint)| !endpoint.is_empty())
            .map(|(model, endpoint)| format!("{endpoint}/{model}"))
            .or_else(|| t.model_ref().map(str::to_string))
    }

    /// 引擎交回了这个模型有哪几级：框开着的照它排，选着会话自己定的那一级。
    pub(super) fn efforts_listed(&mut self, reference: String, levels: Vec<String>) {
        let wanted = self.boxes.effort_wanted.take();
        if wanted.is_none() && !matches!(self.boxes.panel, Some(Panel::Effort { .. })) {
            return;
        }
        let name = reference
            .split_once('/')
            .map_or(reference.as_str(), |(_, model)| model)
            .to_string();
        let target = Efforts {
            reference,
            name,
            levels,
            current: self.talk.transcript.own_effort().map(str::to_string),
        };
        let selected = crate::ui::effort_list::initial(&target);
        // `/effort 档位`：只对上一级的直接换（第 0 行是「默认」，几级从第 1 行起），别的开框（PK-2）。
        let word = wanted
            .map(|w| crate::fuzzy::key(&w))
            .filter(|w| !w.is_empty());
        let found: Vec<usize> = word.map_or_else(Vec::new, |word| {
            (0..target.levels.len())
                .filter(|&i| crate::fuzzy::key(&target.levels[i]) == word)
                .collect()
        });
        self.boxes.efforts = Some(target);
        if let [one] = found.as_slice() {
            return self.choose_effort(one + 1, super::defaults::ARGUMENT_SETS_DEFAULT);
        }
        self.boxes.panel = Some(Panel::Effort { selected });
    }

    /// 框开着时的按键。
    pub(super) fn effort_key(&mut self, selected: usize, key: KeyEvent) {
        let last = self.boxes.efforts.as_ref().map_or(0, |t| t.levels.len());
        let at = |selected| Some(Panel::Effort { selected });
        // `j`、`k` 在前头换成了 `↓`、`↑`（开着不能打字的框，`vim.rs`，同 Miyu）。
        match key.code {
            KeyCode::Up => self.boxes.panel = at(selected.saturating_sub(1)),
            KeyCode::Down => self.boxes.panel = at((selected + 1).min(last)),
            KeyCode::Enter => self.choose_effort(selected, true),
            KeyCode::Esc => self.boxes.panel = None,
            _ if super::defaults::only_switch(key, true) => self.choose_effort(selected, false),
            _ => {}
        }
    }

    /// 鼠标在框上：悬停选中，点一下换；交回归不归它。
    pub(super) fn effort_mouse(&mut self, mouse: MouseEvent, at: Position) -> bool {
        let Some(Panel::Effort { .. }) = self.boxes.panel else {
            return false;
        };
        let areas = self.screen.areas;
        if !areas.menu.contains(at) {
            return false;
        }
        let row = at.y.checked_sub(areas.menu_text.y).map(usize::from);
        let index = row.and_then(|row| self.screen.panel_rows.get(row).copied().flatten());
        if let Some(index) = index.filter(|_| areas.menu_text.contains(at)) {
            self.boxes.panel = Some(Panel::Effort { selected: index });
            if matches!(mouse.kind, MouseEventKind::Down(_)) {
                self.choose_effort(index, true);
            }
        }
        true
    }

    /// 换成第 `index` 行（第 0 行「默认」）：交给引擎，关框，不弹提示（2026-10-01 项目主人：改模型、思考程度不要通知）。
    /// `default`（回车）的另把这一档记成这个模型默认的思考程度，写不成的照实说（`defaults.rs`）；和现在一样的照样记默认。
    /// 「默认」那一行上回车删掉配置里给这个模型记的那一档（CT-9c）。应急模式不记默认。成了底栏照 [`App::effort_set`] 变。
    fn choose_effort(&mut self, index: usize, default: bool) {
        self.boxes.panel = None;
        let Some(target) = self.boxes.efforts.take() else {
            return;
        };
        let level = index
            .checked_sub(1)
            .and_then(|i| target.levels.get(i).cloned());
        if index > 0 && level.is_none() {
            return;
        }
        let switched = level != target.current;
        if switched {
            self.link.core.send(Command::Effort(level.clone()));
        }
        // 一档都没有的模型（框里只写「没有可选的思考程度」）不碰配置。
        if default && self.rescue.is_none() && !target.levels.is_empty() {
            self.link.core.send(Command::EffortDefault {
                reference: target.reference.clone(),
                level: level.clone(),
            });
            self.default_effort_asked(target.reference, level, switched);
        }
    }

    /// 这个会话自己定的思考程度，给人看的写法：跟着配置的写 `/effort` 框里第一行的字（「默认」）。shell 里换了思考程度
    /// 留一行结果用（SH-6）。
    pub fn effort_inline(&self) -> String {
        match self.talk.transcript.own_effort() {
            Some(level) => level.to_string(),
            None => self.config.text().effort.default.clone(),
        }
    }

    /// 这个会话的思考程度换成了（引擎答应了，或者还没开会话、引擎记下了）：定了一档的底栏当场写它。
    pub(super) fn effort_set(&mut self, level: Option<String>) {
        let reset = level.is_none();
        self.talk.transcript.own_effort_set(level);
        if reset && self.talk.transcript.session.is_none() {
            self.footer_default();
        }
    }

    /// 还没开会话：引擎算好了接下来开的那个会话头一次请求用的思考强度（[`crate::core::Update::Upcoming`]），底栏照它写
    /// （`model` 是 `/model` 先选了的，没选的照默认的聊天模型）。开了会话的照推来的，不动。
    pub(super) fn upcoming(&mut self, model: Option<String>, effort: Option<String>) {
        if self.talk.transcript.session.is_some() {
            return;
        }
        if let Some(reference) = model.or_else(|| self.link.default_chat.clone()) {
            self.talk.transcript.show_default(&reference, effort);
        }
    }

    /// 默认的聊天模型换成了 `reference`，引擎交回它照配置用的思考强度：记下，`/new` 以后的底栏照它写（`footer_default`）。
    /// 这中间默认又换了别的不记。
    pub(super) fn default_effort_known(&mut self, reference: &str, effort: Option<String>) {
        if self.link.default_chat.as_deref() == Some(reference) {
            self.link.default_effort = effort;
        }
    }

    /// 读到默认的聊天模型（Miyu 终端 `chat_configured`）：记下，还没开会话的底栏照它写。Miyu 是连上核心时向核心要
    /// `models.chat`；LiteMiyu 照启动时已经读进来的 `config.toml`、配置界面存了的、`/model` 选了的，引擎线程不为这一格起来。
    /// 原来有、现在没有了的（删一家供应商、一个模型时连带清掉了，DP-1）：还没开会话的底栏不再写它（`footer_default`）。
    pub fn chat_configured(&mut self, chat: Option<String>) {
        self.link.default_chat = chat;
        self.footer_default();
    }

    /// 底栏：还没开会话的照默认的聊天模型写（Miyu 终端 `footer_effort` 还没开会话那一支，`Transcript::show_default`）；
    /// 开了会话的照推来的，不动。思考程度写会话自己定的那一档（`/effort` 开会话前选了的）；跟着配置的不写——那一档要照模型
    /// 目录算，LiteMiyu 不为底栏读目录，开了会话照推来的写（和 Miyu 不一样的一处）。没配默认模型的照旧空着（同 Miyu）。
    pub(super) fn footer_default(&mut self) {
        let Some(chat) = self.link.default_chat.clone() else {
            // 没有默认的聊天模型（没配，或者删一家供应商、一个模型时连带清掉了，DP-1）：还没开会话的底栏空着，`/new` 以后也不留
            // 上一个会话的模型。
            self.talk.transcript.forget_default();
            return;
        };
        let effort = self
            .talk
            .transcript
            .own_effort()
            .map(str::to_string)
            .or_else(|| self.link.default_effort.clone());
        self.talk.transcript.show_default(&chat, effort);
    }
}
