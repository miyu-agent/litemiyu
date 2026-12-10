//! 「预设」页（LM-29，`docs/00-设计.md` 第六节第 13、14 条）：新建、编辑、删除预设。不照清单画，主菜单里排在 MCP 页前面。
//! 对话里 `/preset` 的框按 `e`、`a` 打开的就是这一页和它的预设窗（[`Settings::open_preset`]），不另做一套编辑界面。
//!
//! 照 Miyu 终端的预设页和预设的窗（`settings/pages/keys.rs` 的 `section_key`、`settings/pages/preset_edit.rs`、
//! `features.rs`、`features/grid.rs`，蓝图「配置页」第 38、39 条；LM-33，2026-11-21 项目主人：「编辑预设的操作逻辑和
//! miyu-agent不一致」）：
//!
//! - 列表：`j` `k` 挪，`Enter` 打开这个预设的窗，`a` 新建（先填名字，建好就开它的窗），`d` 先问再删，`Esc` `q` `h` `←` 回
//!   主菜单。默认预设在通用页「默认预设」那一项设（Miyu 也在通用页，`preset.default`），这一页不设。
//! - 预设的窗是浮在页上的窗，不是换一整页：名字一行，空一行，下面内置工具、MCP 服务、技能、注入环境信息（2026-11-28，Miyu 的
//!   「注入环境信息」那一栏）、记忆（2026-11-30，Miyu 排在「注入环境信息」后面的「人格」那一组里的「人格记忆」；LiteMiyu 没有
//!   人格，单列一组，组里就这一项）各一组，放得下排成两列（Miyu 的功能树），放不下排一列。`j` `k` 在一列里上下走（到顶回名字那一行），`h` `l` 换到另一列离得最近的那一行；空格、`Tab`、
//!   `Enter` 开关这一项，`Ctrl+A` 有没开的就全开、都开着才全关；名字那一行 `Enter` 在窗里改名；`d` 先问再删；`Esc` `q` 关窗。
//!   改一项存一项，不用另按保存。
//!
//! 和 Miyu 不同的：
//!
//! - 自带的两个（全部功能、无功能）不能改、不能删：在它们上面按 `Enter` 提示「无法编辑内置预设。」（2026-11-30 项目主人；原来
//!   是以它为底新建一份；Miyu 的出厂预设能改）。只看的窗（`/preset` 里按空格）自带的两个也开得了。
//! - 功能只有三组，一项就是一件工具、一个 MCP 服务、一个技能，没有功能下面再分工具的那一层；没有描述、编号那两行。
//! - 一项后面写它为什么不可用：MCP 页、技能页的全局开关关着的，预设里开了也不可用。名单里写了、现在已经没有的工具、
//!   服务、技能单列一组，空格、`Enter` 把它从名单里去掉（Miyu 是暗着、光标不停）。
//!
//! 预设写在 `config.toml` 的 `[presets.<名字>]`（旧引擎 `lm-engine` 的 `presets.rs`，这里照 `crate::compat::settings::presets`），照平常改配置的路子存（[`Settings::save_edits`]）。
//! 存盘的格式还是 `unlisted` 和 `features`，窗里不露 `unlisted`：一项一项开关写这一项自己的键；`Ctrl+A` 全开写
//! `unlisted = "on"`、全关写 `"off"`，同时去掉现有各项单独写的键。以后新装的 MCP 服务、新加的技能照 `unlisted`：全开过的
//! 预设跟着开，全关过再挑的不跟着开。读技能目录、工具的显示名只在开窗时做一次。

use std::cell::Cell;

use crate::compat::config::Value;
use crate::compat::presets::{BARE, DEFAULT, FULL, Listed, PresetPin};
use crate::compat::settings::Edit;
use crate::compat::settings::presets as edits;
use crate::term::event::{KeyCode, KeyEvent};

use super::popup::{self, Confirm};
use super::texts::fill;
use super::{Outcome, Popup, Settings, Target, Tone, View, Window, writer};
use rules::{Known, Why};

/// 从对话里的 `/preset` 框进来要办的。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetTarget {
    /// 新建一个：以自带的哪一个为底（`full`、`bare`）；`None` 是全开的一份。先开填名字的窗。
    New(Option<String>),
    /// 编辑叫这个名字的那一个。
    Edit(String),
    /// 只看叫这个名字的那一个（`/preset` 里按空格，2026-11-30；自带的两个也能看）。
    View(String),
}

/// 「预设」页开着时的状态。
#[derive(Debug, Default)]
pub struct Presets {
    /// 开着的预设的窗；没有的在看列表。
    pub form: Option<Form>,
    /// 是从对话里的 `/preset` 框直接进来的：窗里按 `Esc`、填名字的窗取消了，直接回对话。
    direct: bool,
    /// 这一下按键以后要回对话。
    leave: bool,
    /// 最后编辑、新建的那个预设的名字：回到 `/preset` 的框时停在它上面。
    pub edited: Option<String>,
}

/// 一个预设的窗。
#[derive(Debug)]
pub struct Form {
    /// 在编辑哪个预设。
    pub name: String,
    /// 光标停在哪：`None` 是名字那一行，不然是那一项的编号。
    pub at: Option<String>,
    /// 上一次画的时候排成了两列没有（Miyu `PresetView::two`）：`h` `l` 照它换列。
    pub two: Cell<bool>,
    /// 窗里从第几行露起（照上一帧接着露，选中的碰到上下边才挪）。
    pub top: Cell<usize>,
    /// 只看不改（[`PresetTarget::View`]）：只认挪光标和关窗。
    pub view: bool,
    /// 现在有的内置工具、MCP 服务、技能、环境信息：开窗时读一次。
    known: Known,
}

/// 「注入环境信息」那一组是第几组（2026-11-28）：没写的一律开着，只存关掉的（`lm2_core::presets::Fact`）；全局开关不管它。
pub const FACTS: usize = 3;

/// 「记忆」那一组是第几组（2026-11-30，`lm2_core::presets::MEMORY`）：组里就「记忆」一项；同上，没写的开着，只存关掉的。
pub const MEMORY: usize = 4;

/// 名单里写了、现在已经没有的那一组是第几组。
pub const MISSING: usize = 5;

/// 窗里的一项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feature {
    /// 编号：工具名、`mcp-<服务名>`、`skill-<技能名>`。
    pub id: String,
    /// 编号去掉 `mcp-`、`skill-` 的那一截：工具名、服务名、技能名（窗的右上角写它）。
    pub name: String,
    /// 给人看的名字：工具、技能的显示名；没有的是空的（照 `name` 写）。
    pub shown: String,
    /// 在第几组：内置工具、MCP 服务、技能、注入环境信息、记忆、已经没有的（第 0 到 5 组）。
    pub group: usize,
    /// 在这个预设里开着没有。
    pub on: bool,
    /// MCP 页、技能页的全局开关关着：预设里开了也不可用。
    pub global_off: bool,
    /// 名单里写了、现在已经没有了。
    pub missing: bool,
}

/// 窗里功能那一块的一格（Miyu `features::Row`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// 一组的名字（第几组），后面写开着几项、一共几项；光标不停。
    Group(usize),
    /// 一组一项都没有：写「还没有…」（第几组），光标不停。
    Empty(usize),
    /// 组和组之间空的一行。
    Blank,
    /// 一项（[`Tree::features`] 的第几个）。
    Feature(usize),
}

/// 窗里功能那一块：一项项，照组的先后。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tree {
    /// 一项项。
    pub features: Vec<Feature>,
    /// 画出来的几组（第几组）：内置工具一直有，MCP 服务、技能没有的也画（写「还没有…」），已经没有的那一组有才画。
    pub groups: Vec<usize>,
}

impl Tree {
    /// 一组的几格：组名（已经没有的那一组不写，同 Miyu 把没装的排在最后一段、不写组名），一项都没有的写「还没有…」，
    /// 再是一项项。
    #[optimize(size)]
    fn block(&self, group: usize) -> Vec<Slot> {
        let mut out = Vec::new();
        if group < MISSING {
            out.push(Slot::Group(group));
        }
        let members: Vec<Slot> = (0..self.features.len())
            .filter(|&i| self.features[i].group == group)
            .map(Slot::Feature)
            .collect();
        if members.is_empty() {
            out.push(Slot::Empty(group));
        }
        out.extend(members);
        out
    }

    /// 一组里开着几项、一共几项（组名后面写；同 Miyu `features::tally`）。
    #[optimize(size)]
    pub fn tally(&self, group: usize) -> (usize, usize) {
        self.features
            .iter()
            .filter(|feature| feature.group == group)
            .fold((0, 0), |(on, all), feature| {
                (on + usize::from(feature.on), all + 1)
            })
    }

    /// 编号是 `id` 的那一项是第几个。
    #[optimize(size)]
    pub fn find(&self, id: &str) -> Option<usize> {
        self.features.iter().position(|feature| feature.id == id)
    }
}

/// 排好的一列或两列（Miyu `features::Grid`），每一列从上往下一格格（组和组之间空一行）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Grid {
    /// 一列或两列。
    pub cols: Vec<Vec<Slot>>,
}

impl Grid {
    /// 排：`two` 的在组和组之间切成左右两列，切在两列行数最接近的地方，先后不变；不然排一列。
    #[optimize(size)]
    pub fn new(tree: &Tree, two: bool) -> Grid {
        let blocks: Vec<Vec<Slot>> = tree.groups.iter().map(|&g| tree.block(g)).collect();
        let at = if two { split(&blocks) } else { blocks.len() };
        let mut cols = vec![column(&blocks[..at])];
        if at < blocks.len() {
            cols.push(column(&blocks[at..]));
        }
        Grid { cols }
    }

    /// 光标停得上的一项项，照先后：左列从上往下，再右列。
    #[optimize(size)]
    pub fn stops(&self) -> Vec<usize> {
        self.cols
            .iter()
            .flatten()
            .filter_map(|cell| match cell {
                Slot::Feature(i) => Some(*i),
                _ => None,
            })
            .collect()
    }

    /// 第 `i` 项在第几列第几行。
    #[optimize(size)]
    pub fn find(&self, i: usize) -> Option<(usize, usize)> {
        self.cols.iter().enumerate().find_map(|(c, col)| {
            col.iter()
                .position(|cell| *cell == Slot::Feature(i))
                .map(|row| (c, row))
        })
    }

    /// 同一列往上一项；到顶了是 `None`（交给外面：回到名字那一行）。
    #[optimize(size)]
    pub fn up(&self, i: usize) -> Option<usize> {
        let (c, row) = self.find(i)?;
        self.cols[c][..row].iter().rev().find_map(feature_of)
    }

    /// 同一列往下一项；到底了是 `None`。
    #[optimize(size)]
    pub fn down(&self, i: usize) -> Option<usize> {
        let (c, row) = self.find(i)?;
        self.cols[c][row + 1..].iter().find_map(feature_of)
    }

    /// 换到另一列（`right` 往右）离得最近的那一项；没有另一列的是 `None`。
    #[optimize(size)]
    pub fn side(&self, i: usize, right: bool) -> Option<usize> {
        let (c, row) = self.find(i)?;
        let other = if right { c + 1 } else { c.checked_sub(1)? };
        self.cols
            .get(other)?
            .iter()
            .enumerate()
            .filter_map(|(k, cell)| feature_of(cell).map(|f| (k, f)))
            .min_by_key(|(k, _)| k.abs_diff(row))
            .map(|(_, f)| f)
    }
}

/// 一格是一项的，交回它是第几项。
#[optimize(size)]
fn feature_of(cell: &Slot) -> Option<usize> {
    match cell {
        Slot::Feature(i) => Some(*i),
        _ => None,
    }
}

/// 几组接成一列：组和组之间空一行。
#[optimize(size)]
fn column(blocks: &[Vec<Slot>]) -> Vec<Slot> {
    let mut out = Vec::new();
    for (k, block) in blocks.iter().enumerate() {
        if k > 0 {
            out.push(Slot::Blank);
        }
        out.extend(block.iter().copied());
    }
    out
}

/// 在第几组前面切：左列至少一组，切在两列行数（连同组间的空行）最接近的地方，一样近的切在前面（同 Miyu `grid::split`）。
#[optimize(size)]
fn split(blocks: &[Vec<Slot>]) -> usize {
    let lines = |part: &[Vec<Slot>]| {
        part.iter().map(Vec::len).sum::<usize>() + part.len().saturating_sub(1)
    };
    (1..=blocks.len())
        .min_by_key(|&at| lines(&blocks[..at]).abs_diff(lines(&blocks[at..])))
        .unwrap_or(blocks.len())
}

impl Settings {
    /// 配置里这一刻的预设和默认预设（照界面上已经算好的那一份配置，存了还没写完盘的也算）。
    #[optimize(size)]
    pub fn presets_listed(&self) -> Listed {
        listed(&self.snapshot.resolved.values())
    }

    /// 预设 `name` 给人看的名字：自带的两个照界面语言，自己定义的原样。
    #[optimize(size)]
    pub fn preset_shown(&self, name: &str) -> String {
        shown(&self.texts, name)
    }

    /// 进「预设」页：停在列表。
    #[optimize(size)]
    pub(super) fn enter_presets(&mut self) {
        self.presets = Some(Presets::default());
    }

    /// 「预设」页在主菜单里是第几项。
    #[optimize(size)]
    fn presets_entry(&self) -> usize {
        (0..self.entries())
            .find(|&entry| self.extra(entry) == Some(super::Extra::Presets))
            .unwrap_or(0)
    }

    /// 从对话里的 `/preset` 框进来：直接停在「预设」页，照 `target` 开预设的窗或者开填名字的窗（同 Miyu `Settings::one`、
    /// `create_one`：不经过主菜单）。办完按 `Esc` 直接回对话。
    #[optimize(size)]
    pub fn open_preset(&mut self, target: PresetTarget) {
        let page = self.presets_entry();
        self.presets = Some(Presets {
            direct: true,
            ..Presets::default()
        });
        self.status = None;
        let listed = self.presets_listed();
        match target {
            PresetTarget::Edit(name) => {
                let at = listed.names().position(|n| n == name).unwrap_or(0);
                self.view = View::Page { page, at };
                match listed.custom.iter().any(|pin| pin.name == name) {
                    true => self.open_preset_form(&name),
                    // 没有这个预设了（刚被别的窗口删了）：回对话。
                    false => self.leave_presets(),
                }
            }
            PresetTarget::New(base) => {
                self.view = View::Page { page, at: 0 };
                self.ask_new(base);
            }
            PresetTarget::View(name) => {
                let at = listed.names().position(|n| n == name).unwrap_or(0);
                self.view = View::Page { page, at };
                match listed.names().any(|n| n == name) {
                    true => {
                        self.open_preset_form(&name);
                        if let Some(form) = self.presets.as_mut().and_then(|o| o.form.as_mut()) {
                            form.view = true;
                        }
                    }
                    false => self.leave_presets(),
                }
            }
        }
    }

    /// 最后编辑、新建的那个预设（回到 `/preset` 的框时停在它上面）。
    #[optimize(size)]
    pub fn preset_edited(&self) -> Option<String> {
        self.presets.as_ref().and_then(|open| open.edited.clone())
    }

    /// 这一下按键以后要不要回对话（从 `/preset` 的框直接进来、办完了的）：问一次就放下。
    #[optimize(size)]
    pub(super) fn presets_leaving(&mut self) -> bool {
        self.presets
            .as_mut()
            .is_some_and(|open| std::mem::take(&mut open.leave))
    }

    /// 从 `/preset` 的框直接进来的：记下要回对话。
    #[optimize(size)]
    fn leave_presets(&mut self) {
        if let Some(open) = &mut self.presets {
            open.leave = true;
        }
    }

    /// 预设的窗开着没有。
    #[optimize(size)]
    pub fn preset_window_open(&self) -> bool {
        self.presets
            .as_ref()
            .is_some_and(|open| open.form.is_some())
    }

    /// 「预设」页的按键。
    #[optimize(size)]
    pub(super) fn presets_key(&mut self, page: usize, at: usize, key: KeyEvent) -> Outcome {
        // 按一个键先清掉上一句，正在办的留着（同别的页）。
        self.status = self.status.take().filter(|(_, tone)| *tone == Tone::Busy);
        match self.preset_window_open() {
            true => self.preset_form_key(key),
            false => self.preset_list_key(page, at, key),
        }
        match self.presets_leaving() {
            true => Outcome::Back,
            false => Outcome::Stay,
        }
    }

    /// 列表（同 Miyu `section_key`）：上下挪，`Enter` 打开这个预设的窗（自带的是以它为底新建），`a` 新建，`d` 删除，
    /// `Esc` `q` `h` `←` 回主菜单。
    #[optimize(size)]
    fn preset_list_key(&mut self, page: usize, at: usize, key: KeyEvent) {
        let listed = self.presets_listed();
        let names: Vec<String> = listed.names().map(str::to_string).collect();
        let at = at.min(names.len().saturating_sub(1));
        let picked = names.get(at).cloned().unwrap_or_default();
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Left | KeyCode::Char('h') => {
                self.presets = None;
                self.view = View::Menu(page);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let at = (at + 1).min(names.len().saturating_sub(1));
                self.view = View::Page { page, at };
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.view = View::Page {
                    page,
                    at: at.saturating_sub(1),
                };
            }
            // 自带的两个不能编辑（2026-11-30 项目主人：原来是以它为底新建一份）。
            KeyCode::Enter => match rules::editable(&listed, &picked) {
                Err(why @ Why::BuiltInEdit) => {
                    self.status = why.said(&self.texts).map(|said| (said, Tone::Note));
                }
                _ => self.open_preset_form(&picked),
            },
            KeyCode::Char('a') => self.ask_new(None),
            KeyCode::Char('d') => self.ask_delete(&picked),
            _ => {}
        }
    }
}

/// 照最终值 `values` 列的预设和默认预设（从 [`Settings::presets_listed`] 抽出来，ACP 的设置扩展也照它列，`crate::remote`）。
#[optimize(size)]
pub(crate) fn listed(values: &crate::compat::config::Values) -> Listed {
    let default = match values.get(DEFAULT) {
        Some(Value::Text(name)) => name.to_string(),
        _ => FULL.to_string(),
    };
    Listed {
        default,
        custom: edits::custom(values),
    }
}

/// 预设 `name` 给人看的名字（从 [`Settings::preset_shown`] 抽出来）：自带的两个照 `texts` 的语言，自己定义的原样。
#[optimize(size)]
pub(crate) fn shown(texts: &super::texts::Texts, name: &str) -> String {
    match name {
        FULL => texts.presets.built_in[0].clone(),
        BARE => texts.presets.built_in[1].clone(),
        _ => crate::cli::clean(name),
    }
}

mod form;
mod names;
pub(crate) mod rules;

#[cfg(test)]
mod tests;
