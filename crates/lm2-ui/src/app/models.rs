//! `/model`：换这个会话的模型（Miyu 终端 `app/models.rs`，蓝图 `tui.md`「配置与模型」第 1 条）。开框时向引擎要一次一行行
//! （`Command::Choices`，池、配好的几家的模型）；打字筛（Vim 按键模式下先按 `/`，`list_search.rs`），`↑` `↓` 选，`Enter`
//! 换并设为默认，`Ctrl+S`（Vim 按键模式下没在打搜索的字时 `s` 也行）只换这个会话（PK-1，同 `/preset`，`defaults.rs`）；
//! 换都是下一个回合开始生效，没有 key 的不换、提示为什么；`Esc` 关。鼠标悬停选中、点一下等于 `Enter`，滚轮滚（照会话列表）。
//!
//! 换的是这个会话的（内核的 `Configure`；还没开会话的引擎记着，开会话时照它开）；回车的也记成新会话的默认（`models.chat`，同
//! Miyu：手动换的也记成新会话的默认，2026-10-02 项目主人定），选的就是正在用的那个的只记默认。底栏当场写成选的那个，不弹提示
//! （2026-10-01 项目主人定，PK-1 维持）；默认写不进配置的照实说（`defaults.rs`）。
//!
//! `/model 名字`（PK-2，2026-12-05 项目主人：照 `shell.md` 写的做）：带了参数的先不开框，核心交回一行行以后照名字找
//! （[`ModelList::named`]），只对上一个的直接换（算哪一种照 [`super::defaults::ARGUMENT_SETS_DEFAULT`]，同框里那样不提示），
//! 对不上、对上多个的开框、把这个词带进搜索。
//!
//! 应急模式（设计第五节第 16 条）照样开这个框，只在这一次运行里换，回车和 `s` 一样：「记成新会话的默认」引擎只记在内存里、不写配置
//! （`core/engine/models.rs` 的 `chat_default`），不在后台拉供应商的模型列表（拉到了要存）；另多一行照打的字换
//! （`rescue.rs` 的 `rescue_models`）。

use crate::term::event::{KeyCode, KeyEvent, MouseEvent, MouseEventKind};
use ratatui::layout::Position;

use super::list_search::{self, Step};
use super::{App, Panel};
use crate::app::model_list::ModelList;
use crate::core::{Choice, Command};

impl App {
    /// 开框，向引擎要一行行。带了名字的（`words`，PK-2）先不开框，等一行行交回来照名字找。
    pub(super) fn open_models(&mut self, words: Option<&str>) {
        if !self.reachable() {
            return;
        }
        let wanted = words
            .map(str::trim)
            .filter(|w| !w.is_empty())
            .map(str::to_owned);
        let direct = wanted.is_some();
        let mut list = ModelList::default();
        list.wanted = wanted;
        self.boxes.model_list = Some(list);
        self.boxes.panel = (!direct).then_some(Panel::Models);
        self.link.core.send(Command::Choices);
        if self.rescue.is_none() && !direct {
            self.lists.start();
        }
    }

    /// `/model 名字`、`/effort 档位`、`/sessions 名字`、`/preset 名字` 还在等引擎交回列表（PK-2、PK-3）：交回来以前不算完，shell 集成照它等着、不收工
    /// （`shellhook/run/step.rs`）。
    pub fn picking_inline(&self) -> bool {
        let model = self.boxes.model_list.as_ref();
        model.is_some_and(|list| list.wanted.is_some())
            || self.boxes.effort_wanted.is_some()
            || self.picking_named()
    }

    /// 引擎交回了一行行：光标停在正在用的那一个；后台拉到了新列表又交一次的，停在原来选着的那一个上。
    pub(super) fn models_listed(&mut self, mut all: Vec<Choice>) {
        // 模型分级的三档（MP-1，照 Miyu 的 `@旗舰池`）：名字照界面语言写；写法和编号不一样的（中文的 `@旗舰`），编号不带 `@`
        // 接在暗字前面（`flagship · dev/m1`）。搜索照旧认引用。
        let texts = &self.config.text().model_panel;
        for choice in &mut all {
            if let Some(name) = crate::ui::model_list::tier_name(&choice.reference, texts) {
                let id = choice.reference.trim_start_matches('@');
                if name.trim_start_matches('@') != id {
                    choice.detail = match choice.detail.is_empty() {
                        true => id.to_owned(),
                        false => format!("{id}{}{}", crate::sheet::sep(), choice.detail),
                    };
                }
                choice.name = name;
            }
        }
        let current = self.talk.transcript.current_ref();
        let (all, manual) = self.rescue_models(all, current.as_deref());
        if let Some(list) = &mut self.boxes.model_list {
            list.manual = manual;
            let kept = list
                .loaded
                .then(|| list.picked().map(|choice| choice.reference.clone()))
                .flatten();
            list.replace(all, kept.as_deref().or(current.as_deref()));
        }
        // `/model 名字`：只对上一个的直接换，别的开框、带着这个词搜（PK-2）。
        let Some(list) = self.boxes.model_list.as_mut() else {
            return;
        };
        let Some(word) = list.wanted.take() else {
            return;
        };
        if let Some(choice) = list.named(&word).cloned() {
            return self.choose_model(&choice, super::defaults::ARGUMENT_SETS_DEFAULT);
        }
        list.typed(word);
        self.boxes.panel = Some(Panel::Models);
        if self.rescue.is_none() {
            self.lists.start();
        }
    }

    /// 每一拍收一下 `/model` 开框时在后台拉的列表（[`Lists`]）：拉到了、存下了的，叫引擎重读存下的列表，框还开着的再要一次一行行。
    pub(super) fn poll_lists(&mut self) {
        if !self.lists.done() {
            return;
        }
        self.link.core.send(Command::ReloadLists);
        if self.boxes.panel == Some(Panel::Models) {
            self.link.core.send(Command::Choices);
        }
    }

    /// 后台取到了模型目录的新一代：框开着的再要一次一行行（窗口、目录里那一家的模型补上），不说话。
    pub(super) fn catalog_arrived(&mut self) {
        if self.boxes.panel == Some(Panel::Models) {
            self.link.core.send(Command::Choices);
        }
    }

    /// 框开着时的按键。
    pub(super) fn models_key(&mut self, key: KeyEvent) {
        let vim = self.config.layout.vim;
        let Some(list) = self.boxes.model_list.as_mut() else {
            self.boxes.panel = None;
            return;
        };
        // 只切换：`Ctrl+S` 一律是（打搜索的字时也是，它不是字）；`s` 只在 Vim 按键模式下没在打搜索的字时（PK-1）。
        if super::defaults::only_switch(key, vim && !list.typing) {
            if let Some(choice) = list.picked().cloned() {
                self.choose_model(&choice, false);
            }
            return;
        }
        match list_search::key(vim, &mut list.typing, &list.query, key) {
            Step::Query(query) => return list.typed(query),
            Step::Kept => return,
            Step::Pass => {}
        }
        match key.code {
            KeyCode::Esc => self.close_models(),
            KeyCode::Up => list.step(false),
            KeyCode::Down => list.step(true),
            KeyCode::Enter => {
                if let Some(choice) = list.picked().cloned() {
                    self.choose_model(&choice, true);
                }
            }
            _ => {}
        }
    }

    /// 鼠标在框上：悬停选中，点一下换，滚轮挪露出的那一段；交回归不归它。
    pub(super) fn models_mouse(&mut self, mouse: MouseEvent, at: Position) -> bool {
        if self.boxes.panel != Some(Panel::Models) || !self.screen.areas.menu.contains(at) {
            return false;
        }
        let rows = self.config.layout.session_rows.max(1);
        let by = match mouse.kind {
            MouseEventKind::ScrollUp => -1,
            MouseEventKind::ScrollDown => 1,
            _ => 0,
        };
        let row =
            at.y.checked_sub(self.screen.areas.menu_text.y)
                .map(usize::from);
        let index = row.and_then(|row| self.screen.panel_rows.get(row).copied().flatten());
        let inside = self.screen.areas.menu_text.contains(at);
        let Some(list) = self.boxes.model_list.as_mut() else {
            return true;
        };
        let count = list.matches().len();
        if by != 0 {
            // 从现在露出的那一段起挪（`menu::edge` 记着的）。
            list.pinned = list.pinned.or(Some(list.top.get()));
            crate::menu::pin(list.selected, &mut list.pinned, count, rows, by);
            return true;
        }
        let Some(index) = index.filter(|_| inside) else {
            return true;
        };
        crate::menu::pin(list.selected, &mut list.pinned, count, rows, 0);
        list.selected = index;
        if matches!(mouse.kind, MouseEventKind::Down(_))
            && let Some(choice) = list.picked().cloned()
        {
            self.choose_model(&choice, true);
        }
        true
    }

    fn close_models(&mut self) {
        self.boxes.panel = None;
        self.boxes.model_list = None;
    }

    /// 换成选中的那个：没有 key 的不换，提示为什么；别的（[`crate::core::ChoiceState::pickable`]）交给引擎，关框。换这个会话的
    /// （还没开会话的引擎记着，开会话时照它开）；`default`（回车）的另记成新会话的默认，选的就是正在用的那个的只记默认。
    /// 应急模式照旧：开着会话的换这个会话的，都记成这一次运行里新会话的默认（引擎只记在内存里），回车和 `s` 一样。
    fn choose_model(&mut self, choice: &Choice, default: bool) {
        if !choice.state.pickable() {
            let texts = &self.config.text().model_panel;
            let note = match choice.state {
                crate::core::ChoiceState::Unset => {
                    texts.refuse_unset.replace("{tier}", &choice.name)
                }
                _ => texts.refuse_no_key.clone(),
            };
            self.hint(note, false);
            // 带名字直接换的（框没开）：不再留着那一份列表。
            if self.boxes.panel.is_none() {
                self.boxes.model_list = None;
            }
            return;
        }
        self.close_models();
        let reference = choice.reference.clone();
        let same = self.talk.transcript.current_ref().as_deref() == Some(reference.as_str());
        if self.rescue.is_some() {
            if same {
                return;
            }
            if self.talk.transcript.session.is_some() {
                self.link.core.send(Command::Configure(reference.clone()));
            }
            self.link.core.send(Command::ChatDefault(reference.clone()));
            self.default_asked(None, true);
            self.link.default_chat = Some(reference.clone());
            return self.talk.transcript.chose_model(&reference);
        }
        if !same {
            self.link.core.send(Command::Configure(reference.clone()));
            self.talk.transcript.chose_model(&reference);
        }
        if default {
            self.link.core.send(Command::ChatDefault(reference.clone()));
            self.default_asked(None, !same);
            if self.link.default_chat.as_deref() != Some(reference.as_str()) {
                self.link.default_effort = None;
            }
            self.link.default_chat = Some(reference);
        }
    }
}

/// `/model` 开框时在后台拉模型列表（配置 五，照 Miyu：开选模型的框时 `model.list` 列整份的，每家最多一分钟在后台拉一次）：配好的几家里
/// 用得上的、到了时候的（`crate::compat::providers::lists::due`）在一条做完就退的线程里列、存下；读配置、读目录、列、存都在那条线程里，
/// 界面不等。照 Miyu 不说话：拉不到的不打扰（Miyu 记一行运行日志；LiteMiyu 的界面这一头没有运行日志），拉到的框里直接多出来。记的「拉过」和配置界面共用一份。
#[derive(Debug, Default)]
pub struct Lists {
    /// 每一家最近一次在后台拉的时刻（配置界面打开时拿同一份）。
    pub claims: crate::compat::providers::lists::Claims,
    /// 正在拉的那一条线程：拉完交回存下了没有。
    running: Option<lm2_core::mpsc::Receiver<bool>>,
}

impl Lists {
    /// 起一条线程拉；上一条还没完的不再起。
    fn start(&mut self) {
        if self.running.is_some() {
            return;
        }
        let Ok(paths) = lm2_core::setup::Paths::from_env() else {
            return;
        };
        let claims = self.claims.clone();
        let (sender, running) = lm2_core::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("lists".to_string())
            // 栈 256 KiB：读配置、算一份最终值，连 HTTPS（TLS 握手）拉列表（同测试连接的那一条）。
            .stack_size(256 * 1024)
            .spawn(move || {
                let stored = refresh(&paths, &claims);
                if sender.send(stored).is_err() {}
            });
        if spawned.is_ok() {
            self.running = Some(running);
        }
    }

    /// 设置页的子进程关上时还有几家没拉完（CF-1，`app/embed.rs`）：照 `/model` 这一路在后台拉一次到了时候的几家。
    pub(super) fn after_settings(&mut self) {
        self.start();
    }

    /// 在拉：主循环照节拍醒来收（`deadline.rs`）。
    pub fn running(&self) -> bool {
        self.running.is_some()
    }

    /// 拉完了、存下了新的列表：交回真（交一次）。
    fn done(&mut self) -> bool {
        let Some(running) = &self.running else {
            return false;
        };
        match running.try_recv() {
            Ok(stored) => {
                self.running = None;
                stored
            }
            Err(lm2_core::mpsc::TryRecvError::Empty) => false,
            Err(lm2_core::mpsc::TryRecvError::Disconnected) => {
                self.running = None;
                false
            }
        }
    }
}

/// 在后台线程里：照盘上的配置、目录，配好的几家里用得上的、到了时候的列一次、存下；交回存下了没有。
fn refresh(
    paths: &lm2_core::setup::Paths,
    claims: &crate::compat::providers::lists::Claims,
) -> bool {
    use crate::compat::providers::{lists, probe};
    let env = |name: &str| std::env::var(name).ok();
    let service = crate::compat::settings::Settings::new(paths.clone(), env);
    let Ok(snapshot) = service.read() else {
        return false;
    };
    if snapshot.broken.is_some() {
        return false;
    }
    let Ok(catalog) = crate::compat::settings::catalog::Catalog::load(paths) else {
        return false;
    };
    let mut stored = false;
    for id in crate::compat::models::provider::configured(&snapshot.resolved.values()) {
        let Ok(target) = probe::target(&service, &snapshot, &catalog, &id, None, &env) else {
            continue;
        };
        if !lists::due(paths, claims, &id) {
            continue;
        }
        let (_keep, never) = lm2_core::mpsc::channel::<()>();
        // 拉不到、存不下的照 Miyu 不打扰：框里照旧列存下的、配置里写的、目录里的。
        if let Some(Ok(names)) = probe::list(&target, crate::settings::lists::WAIT, never)
            && !names.is_empty()
            && lists::store(paths, &id, &names).is_ok()
        {
            stored = true;
        }
    }
    stored
}
