//! 配置界面（施工 L8，`docs/00-设计.md` 第五节第 13 条）：`litemiyu config`、对话里 `/config`、第一次运行没配置时进的同一个
//! 东西。照 Miyu 终端的配置页（蓝图 `tui.md`「配置页」）：主菜单、照清单画的几页、盖在上面的选择窗和编辑窗。这里只有状态
//! 和按键，画在 `ui/settings/`；读写配置、存密钥都经配置服务（`crate::compat::settings`，替旧引擎 `lm-engine` 的配置服务）：读在界面线程，写（要同步、会等盘）
//! 排给写线程（`writer.rs`），界面先照在内存里算好的样子画（[`Service::preview`]），写完照读回的换上。
//!
//! 用到才初始化：这个模块、清单的字表、目录只在进配置界面时读，平常起来直接进对话的不碰（设计第七节）。

mod catalog_fetch;
mod events;
mod extras;
mod keys;
pub(crate) mod lists;
pub mod models;
mod mouse;
pub mod opening;
mod page;
mod popup;
pub mod prefs;
pub(crate) mod presets;
mod preview;
pub mod probe;
mod profile;
mod prompt;
mod providers;
mod saving;
pub mod startup;
pub mod texts;
pub mod writer;

use crate::compat::config::Value;
use crate::compat::settings::schema::{Schema, schema};
use crate::compat::settings::{Settings as Service, Snapshot};
use lm2_core::setup::Paths;

pub use events::PastePlace;
pub use extras::{EXTRAS, Extra};
pub use mouse::{Hit, Hits};
pub use page::Row;
pub use popup::{Choose, Edit as EditWindow, Popup, Sheet, Target, Window};
pub use presets::{
    Grid as PresetGrid, PresetTarget, Presets, Slot as PresetSlot, Tree as PresetTree,
};
use texts::Texts;

// 界面和 ACP 的设置扩展（`crate::remote`，2026-12-03 帮手五）共用的几样：从界面代码里抽出来的规则，只在 crate 里面用。门面只在
// Android 上编（和本机的单元测试），这几个转出去的名字也一样（界面自己照原来的路径调）。
#[cfg(any(target_os = "android", test))]
pub(crate) use catalog_fetch::catalog_why;
#[cfg(any(target_os = "android", test))]
pub(crate) use page::read_input;
#[cfg(any(target_os = "android", test))]
pub(crate) use presets::{listed as listed_presets, shown as shown_preset};
#[cfg(any(target_os = "android", test))]
pub(crate) use prompt::store as store_prompt;
#[cfg(any(target_os = "android", test))]
pub(crate) use saving::write as write_edits;

/// 按了一个键以后界面要做的。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// 接着开着。
    Stay,
    /// 回到对话。
    Back,
    /// 退出程序（照 `litemiyu config` 起来的）。
    Quit,
}

/// 状态行那一句的颜色。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// 平常的一句（黄）。
    Note,
    /// 成了。
    Good,
    /// 出错。
    Bad,
    /// 正在办（试一家通不通）。
    Busy,
}

/// 在看哪儿。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// 主菜单，光标在第几页。
    Menu(usize),
    /// 一页：主菜单里的第几页、光标在第几行。
    Page {
        /// 主菜单里的第几页。
        page: usize,
        /// 光标在第几行（[`Settings::rows`]）。
        at: usize,
    },
}

/// 开着的配置界面。
pub struct Settings {
    /// 读写配置的一层（写线程也拿着一份）。
    service: std::sync::Arc<Service>,
    /// 写盘的线程（`writer.rs`）：存配置、存 key、导入都排给它，界面不等盘。
    pub writer: writer::Writer,
    /// 排着的里面有一件没写成：原因，等排的都写完了照它说（不让后面写成的「已保存」盖掉）。
    write_failed: Option<String>,
    /// 最后一份照盘上读到的配置：排的写没成、又读不回的时候退回它。
    confirmed: Snapshot,
    /// 画哪几页、哪几项，字照界面语言。
    pub schema: Schema,
    /// 读到的配置：每次存完重读。
    pub snapshot: Snapshot,
    /// 界面上的字。
    pub texts: Texts,
    /// 在看哪儿。
    pub view: View,
    /// 「供应商和模型」那一页（进页时开、回主菜单放掉）；开头里借它的编辑窗、选模型的窗。
    pub models: Option<models::Models>,
    /// 盖在最上面的窗。
    pub popup: Option<Popup>,
    /// 界面语言：常用几家的名字照它挑。
    language: String,
    /// 状态行。
    pub status: Option<(String, Tone)>,
    /// 主菜单按 `Esc`：回对话，还是退出程序。
    leave: Outcome,
    /// 存过：回对话时引擎要换上新的配置。
    pub changed: bool,
    /// 配置目录：提示词照它存取（[`lm2_core::prompt::own`]，2026-11-30 起只有一份）。
    pub prompt_dir: std::path::PathBuf,
    /// 写几行字的窗里按了 `Ctrl+G`（`prompt.rs`）：交给外部编辑器的字，界面拿走去开（`app/settings.rs`）。
    pub editing: Option<String>,
    /// 交给外部编辑器时收起来的那个窗：编辑器退出以后放回去接着写（同 Miyu `sheet_out`）。
    sheet_out: Option<Popup>,
    /// 正在试的一家。
    pub probing: Option<probe::Running>,
    /// 存下来的、这一趟列到的供应商的模型列表，照编号（`lists.rs`）：打开时读一次。
    pub lists: std::collections::BTreeMap<String, Vec<String>>,
    /// 在后台拉列表的那一批（`lists.rs`），和排在它后面的几批。
    fetching: Option<lists::Fetching>,
    fetching_more: Vec<lists::Fetching>,
    /// 导入、存一家以后在后台拉它的模型列表（`lists.rs`）。照真的数据起的（[`Settings::open`]）开着；测试照 [`Settings::at`] 造的
    /// 关着（存的是目录里真的地址，不能去连），要测的自己打开。
    pub auto_lists: bool,
    /// 每一家最近一次在后台拉列表的时刻（`lists.rs`，Miyu `claim_list`）：对话那一头开 `/model` 也记在同一份里（`App::list_claims`）。
    pub claims: crate::compat::providers::lists::Claims,
    /// 在后台取模型目录的那一趟（`catalog_fetch.rs`，LM-9）。
    catalog_fetch: Option<catalog_fetch::Fetching>,
    /// 上一次没取到目录的时刻：半分钟里不再取。
    catalog_failed: Option<std::time::Instant>,
    /// 拉到了一家的模型列表，还没照新的列表看过目录缺不缺（`catalog_fetch.rs` 的 `recheck_catalog`，CM-1）。
    catalog_recheck: bool,
    /// 取目录这件事最后说的那一句（开头里画在接模型那一步）。
    catalog_said: Option<(String, Tone)>,
    /// 配置界面开着时留着的目录正文、从里面抽过的几家（`catalog_fetch.rs`，2026-12-01 帮手一百一十八）：关了一起放掉。
    pub kept: std::sync::Arc<crate::compat::models::catalog::Kept>,
    /// 要用到目录时去取（LM-9，`catalog_fetch.rs`）。照真的数据起的（[`Settings::open`]）开着；测试照 [`Settings::at`] 造的关着
    /// （不许去连真的 models.dev），要测的自己打开、把地址指到本机。
    pub auto_catalog: bool,
    /// 试一家最多等多久。
    pub wait: std::time::Duration,
    /// 技能页、MCP 页进页时读的那一份。
    pub extra_list: extras::Listed,
    /// 「预设」页（`presets.rs`，LM-29）：进页时开，回主菜单放掉。
    pub presets: Option<Presets>,
    /// 第一次运行的开头（`opening.rs`）：开着时画它、按键归它。
    pub opening: Option<opening::Opening>,
    /// 这一下存过：界面照读回的值把终端自己的几项换上（`prefs.rs`），换完放下。
    pub saved: bool,
    /// 正在预览的那一项和那一档（`preview.rs`）：「明暗」的挑选窗开着时光标停的那一档，界面照它换样子；没有的是空的。
    pub looked: Vec<(String, Value)>,
    /// 一页里从第几行露起：哪一页、第几行（Miyu `page_top`，画的时候照上一帧接着算）。
    pub page_top: std::cell::Cell<(usize, usize)>,
    /// 配置里有 MCP 服务（写错了的也算）：主菜单照它列不列 MCP（Miyu `entries`：有服务才列）。读配置、换了配置的样子时算
    /// （[`extras::any_server`]），`layout` 每一帧调，不读盘也不每次解析。
    mcp: bool,
    /// 随程序装的工具（CT-10，[`lm2_core::tooldir::bundled_dir`] 里有的几件的名字）：主菜单照它列不列工具页，预设的窗照它在
    /// 内置工具那一组后面加上。打开时找一次（测试另给）。
    pub bundled: Vec<String>,
    /// 这一帧点得到的地方（画的时候记，`mouse.rs`）。
    pub hits: Hits,
    /// 这一帧窗口太小、只画了一句「窗口太小」（`ui/settings`）：这时不收会改状态的键（清单己 3，2026-11-28 帮手八十三）。
    pub cramped: std::cell::Cell<bool>,
    /// 上一下点在哪、什么时候（认双击）。
    last_click: Option<(ratatui::layout::Position, std::time::Instant)>,
    /// 命令行那一边交来的开头「shell 集成」那一步要的两件（`opening/shell.rs`）：没交的（测试、shell 集成请来的配置引导）没有这一步。
    pub shell_step: Option<opening::shell::ShellStep>,
}

impl Settings {
    /// 打开：数据照 `LITEMIYU_HOME`、XDG 的环境变量，字照 `language`。主菜单按 `Esc` 照 `leave`。
    ///
    /// # Errors
    ///
    /// 找不到家目录、配置读不了、字表读不进来：一句给人看的原因。
    #[optimize(size)]
    pub fn open(language: &str, leave: Outcome) -> Result<Settings, String> {
        let paths = Paths::from_env().map_err(|error| error.to_string())?;
        let mut settings = Settings::at(paths, language, leave)?;
        settings.auto_lists = true;
        settings.auto_catalog = true;
        Ok(settings)
    }

    /// 同 [`Settings::open`]，数据在 `paths` 那一处。
    ///
    /// # Errors
    ///
    /// 同 [`Settings::open`]。
    #[optimize(size)]
    pub fn at(paths: Paths, language: &str, leave: Outcome) -> Result<Settings, String> {
        let prompt_dir = paths.config.clone();
        let paths_for_lists = paths.clone();
        let service = std::sync::Arc::new(Service::new(paths, |name| std::env::var(name).ok()));
        let writer = writer::Writer::new(std::sync::Arc::clone(&service));
        let schema = schema(service.items(), language).map_err(|error| error.to_string())?;
        let snapshot = service.read().map_err(|error| error.to_string())?;
        let texts = Texts::load(language)?;
        let mcp = extras::any_server(&snapshot.text);
        let bundled = lm2_core::tooldir::bundled_dir()
            .map(|dir| lm2_core::tooldir::bundled_names(&dir))
            .unwrap_or_default();
        let mut settings = Settings {
            mcp,
            bundled,
            service,
            writer,
            write_failed: None,
            confirmed: snapshot.clone(),
            schema,
            snapshot,
            texts,
            view: View::Menu(0),
            models: None,
            popup: None,
            language: language.to_string(),
            status: None,
            leave,
            changed: false,
            prompt_dir,
            editing: None,
            sheet_out: None,
            probing: None,
            lists: crate::compat::providers::lists::stored(&paths_for_lists),
            fetching: None,
            fetching_more: Vec::new(),
            auto_lists: false,
            claims: crate::compat::providers::lists::Claims::default(),
            catalog_fetch: None,
            catalog_failed: None,
            catalog_recheck: false,
            catalog_said: None,
            kept: std::sync::Arc::default(),
            auto_catalog: false,
            wait: probe::WAIT,
            extra_list: extras::Listed::default(),
            presets: None,
            opening: None,
            saved: false,
            looked: Vec::new(),
            page_top: std::cell::Cell::new((usize::MAX, 0)),
            hits: Hits::default(),
            cramped: std::cell::Cell::new(false),
            last_click: None,
            shell_step: None,
        };
        settings.warn_broken();
        Ok(settings)
    }

    /// 主菜单里的几页：「供应商和模型」一直在，别的有东西画的才列，照清单的先后。交回页在 `schema.pages` 里的下标。
    #[optimize(size)]
    pub fn menu(&self) -> Vec<usize> {
        (0..self.schema.pages.len())
            .filter(|&p| {
                let id = self.schema.pages[p].id;
                id == MODELS || !page::rows(&self.schema, id).is_empty()
            })
            .collect()
    }

    /// 主菜单的先后：照清单画的几页（通用、外观、供应商和模型），后面是预设页、MCP 页、技能页（MCP 在前；技能页是
    /// LiteMiyu 多的，挨着 MCP）。Miyu 的这几页插在「高级」前面；LiteMiyu 的「高级」并进了通用页（2026-11-24 项目主人定），
    /// 所以排在最后。配置里没有 MCP 服务的不列 MCP（Miyu `pages/mod.rs` 的 `entries`：
    /// `servers()` 是空的不列）；加服务在配置界面外头（手改配置，同 Miyu 装包、手改；LM-3 删了
    /// 命令行的 `mcp add`），加了再打开就列。
    #[optimize(size)]
    pub fn layout(&self) -> Vec<Entry> {
        let mut layout: Vec<Entry> = self.menu().into_iter().map(Entry::Page).collect();
        layout.extend(
            EXTRAS
                .iter()
                .filter(|&&extra| extra != Extra::Mcp || self.mcp)
                .filter(|&&extra| extra != Extra::Tools || !self.bundled.is_empty())
                .map(|&extra| Entry::Extra(extra)),
        );
        layout
    }

    /// 主菜单第 `entry` 项是照清单画的哪一页（在 `schema.pages` 里的下标）。
    #[optimize(size)]
    pub fn page_of(&self, entry: usize) -> Option<usize> {
        match self.layout().get(entry) {
            Some(Entry::Page(p)) => Some(*p),
            _ => None,
        }
    }

    /// 主菜单第 `entry` 页是不是「供应商和模型」。
    #[optimize(size)]
    pub fn is_models(&self, entry: usize) -> bool {
        self.page_of(entry)
            .is_some_and(|p| self.schema.pages[p].id == MODELS)
    }

    /// 打开时直接停在「供应商和模型」（测试里直接进这一页）。
    #[cfg(test)]
    #[optimize(size)]
    pub fn show_models(&mut self) {
        if let Some(entry) = (0..self.entries()).find(|&e| self.is_models(e)) {
            self.view = View::Page { page: entry, at: 0 };
            self.enter_models();
        }
    }

    /// 主菜单第 `entry` 页的几行。
    #[optimize(size)]
    pub fn rows(&self, entry: usize) -> Vec<Row> {
        self.page_of(entry)
            .map(|p| page::rows(&self.schema, self.schema.pages[p].id))
            .unwrap_or_default()
    }

    /// 一项现在的最终值和来自哪一层（`default`、`system`、`env`）。
    #[optimize(size)]
    pub fn value(&self, key: &str) -> Option<(&Value, &'static str)> {
        self.snapshot
            .resolved
            .get(key)
            .map(|(value, origin)| (value, origin.layer_name()))
    }

    /// 第 `item` 项现在的值写给人看。「默认预设」写预设给人看的名字（自带的两个照界面语言；写的名字现在没有的原样）。
    #[optimize(size)]
    pub fn shown_value(&self, item: usize) -> String {
        let shown = &self.schema.items[item];
        let value = self.value(shown.item.key).map(|(value, _)| value);
        match (shown.item.key, value) {
            (crate::compat::presets::DEFAULT, Some(Value::Text(name))) => self.preset_shown(name),
            _ => self.shown_of(item, value),
        }
    }

    /// 第 `item` 项是 `value` 时写给人看的样子。
    #[optimize(size)]
    pub fn shown_of(&self, item: usize, value: Option<&Value>) -> String {
        page::shown_value(&self.schema.items[item], value, &self.texts)
    }

    /// 「供应商和模型」在主菜单里是第几页（开头里借它的窗时，按键照这一页认）。
    #[optimize(size)]
    fn models_page(&self) -> usize {
        match self.view {
            View::Page { page, .. } => page,
            View::Menu(at) => at,
        }
    }

    /// 正在打字：编辑窗开着，或者「供应商和模型」的编辑窗里正在改一格（Miyu `settings/input.rs` 的 `writing`）。
    #[optimize(size)]
    fn writing(&self) -> bool {
        let editing = matches!(
            self.popup,
            Some(Popup {
                window: Window::Edit(_) | Window::Sheet(_),
                ..
            })
        );
        editing
            || self.opening_writing()
            || matches!(
                self.models.as_ref().and_then(|m| m.popup.as_ref()),
                Some(models::Popup::Form(form)) if form.editing.is_some()
            )
    }

    /// 配置文件读不懂：状态行说清是哪一行，交回真（这时只能看、不能存）。
    #[optimize(size)]
    pub(crate) fn warn_broken(&mut self) -> bool {
        let Err(why) = presets::rules::usable(&self.snapshot) else {
            return false;
        };
        self.status = why.said(&self.texts).map(|said| (said, Tone::Bad));
        true
    }
}

/// 「供应商和模型」那一页的编号。
const MODELS: &str = "models";

/// 主菜单的一项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    /// 照清单画的一页：在 `schema.pages` 里的下标。
    Page(usize),
    /// 技能页、MCP 页。
    Extra(Extra),
}

#[cfg(test)]
mod tests;

/// 测试的临时目录都放在这下面（`target/lm2-ui-settings-tests/`，不放系统的临时目录）。
#[cfg(test)]
#[optimize(size)]
pub(crate) fn test_root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/lm2-ui-settings-tests")
}

/// 测试用：缓存里放好一份取到过的模型目录（真目录裁出来的那一份，litemiyu `02f0b081` 的 `lm-kernel/testdata`；这里用端到端
/// 测试的零件里拷来的同一份）。LM-9 起程序不带目录，要照目录列、认供应商的测试先放它。2026-12-01 起缓存里不放原文：照这一刻的
/// 配置（先写好配置再调）走取到以后的那一段（`lm2_core::catalog::take_in`），盘上留下的和真取一次一样。
#[cfg(test)]
#[optimize(size)]
pub(crate) fn put_catalog(paths: &Paths) {
    let doc = lm2_core::setup::config(paths)
        .ok()
        .flatten()
        .unwrap_or_default();
    let lists = crate::compat::providers::lists::stored(paths);
    let want = lm2_core::catalog::Want::from_config(paths, &doc, &lists);
    lm2_core::catalog::take_in(
        &paths.cache,
        "http://test.invalid/api.json",
        &mut CATALOG_TEXT.as_bytes(),
        &want,
    )
    .unwrap();
}

/// 测试用：裁过的真目录的原文。
#[cfg(test)]
pub(crate) const CATALOG_TEXT: &str =
    include_str!("../../../lm2/tests/pty/support/models-dev-trimmed.json");

/// 测试用：配置界面手里留着一份目录正文（同取到过、配置界面还开着），没落盘的几家从它里面抽。
#[cfg(test)]
#[optimize(size)]
pub(crate) fn keep_catalog(settings: &Settings) {
    settings
        .kept
        .hold(std::sync::Arc::new(lm2_core::catalog::Held {
            bytes: CATALOG_TEXT.as_bytes().to_vec(),
            gzip: false,
        }));
}
