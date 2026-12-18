//! 编辑预设（2026-12-07 帮手一百二十五，能力号 `presets = 3`）：看一个预设的各项、新建、改名、删除、开关一项、全开全关。规矩一律调
//! 终端预设页那一份（[`crate::settings::presets::rules`]，PF-1 从终端的方法里拆出来的）：名字怎么查、自带的两个只能看、改名和删除时
//! 默认预设怎么跟、各组开关怎么存、配置读不懂时一律不做。这里只读配置、调规矩、照设置界面的那一件写（[`Remote::commit`]），
//! 不另写一份。给人看的话是终端那一句（[`Why::said`]）；没有这个预设的终端不说，用 `/new <名字>` 的那一句。
//!
//! 会话正在用的预设被改了、删了：照终端，会话照旧用它开时的那一份（钉在会话里），只是「这个会话」那一行的样子变了；告诉应用的
//! 那一条通知在 `lm2` 的薄壳里发。

use crate::compat::presets::{BARE, FULL, Listed, Pin};
use crate::compat::settings::{Edit, Snapshot};
use crate::settings::presets::rules::{self, Why};
use crate::settings::presets::{Tree, listed, shown};

use super::{Refused, Remote};

/// 一个预设在列表里的样子（同 `presets/list` 的一项）：编号、终端写的名字、是不是自带的、是不是现在用的默认预设。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub id: String,
    pub name: String,
    pub builtin: bool,
    pub default: bool,
}

/// 看一个预设（终端预设的窗）：它自己、各组各项。自带的两个只能看（`builtin`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub preset: Listing,
    pub tree: Tree,
}

impl Remote {
    /// 这一刻的配置（读不懂的拒成 `config_broken`）和照它列的预设（同终端预设页：[`listed`]）。
    fn presets_now(&self) -> Result<(Snapshot, Listed), Refused> {
        let snapshot = self.read()?;
        let listed = listed(&snapshot.resolved.values());
        Ok((snapshot, listed))
    }

    /// 规矩不做的原因换成约定的错误：名字不合格的四种是 `name` 字段，配置读不懂的是 `config`，别的是 `preset`；代号照
    /// [`Why::code`]，话照 [`Why::said`]（没有这个预设的照 `/new <名字>` 那一句，`name` 是要的那个预设）。
    fn refused_by(&self, why: Why, name: &str) -> Refused {
        let field = match why {
            _ if why.is_name() => "name",
            Why::Broken(..) => "config",
            _ => "preset",
        };
        let said = (why.said(&self.texts))
            .or_else(|| crate::acp_ext::presets::unknown_said(&self.language, name));
        Refused::new(field, why.code(), said)
    }

    /// 列表里的一项（`listed` 是这一刻的）。
    fn listing(&self, listed: &Listed, id: &str) -> Listing {
        Listing {
            id: id.to_owned(),
            name: shown(&self.texts, id),
            builtin: id == FULL || id == BARE,
            default: id == listed.effective_default(),
        }
    }

    /// 看叫 `name` 的预设（终端的窗；自带的两个是只看的那一种：全部功能全开，无功能全关，环境、记忆也关）。
    ///
    /// # Errors
    ///
    /// 没有这个预设（`unknown_preset`）；配置读不懂。
    pub fn preset_page(&self, name: &str) -> Result<Page, Refused> {
        let (snapshot, listed) = self.presets_now()?;
        let pin =
            rules::pin(&listed, name, true).ok_or_else(|| self.refused_by(Why::Unknown, name))?;
        let bundled = self.bundled_tool_names();
        let known = rules::known(
            &snapshot,
            &self.texts,
            &self.language,
            self.paths(),
            &bundled,
        );
        let mut tree = rules::tree(&known, &pin, &snapshot.resolved.values());
        // 随程序装的那几件（第 0 组）在工具页关掉了的标 `global_off`（AD-109，同 MCP 页、技能页关掉的；注的字在 `wire/presets.rs`）。
        // 终端的预设页不标（电脑上的行为不变）。
        for feature in &mut tree.features {
            if feature.group == 0 && bundled.contains(&feature.id) {
                feature.global_off = !super::tools::switched_on(&snapshot, &feature.id);
            }
        }
        Ok(Page {
            preset: self.listing(&listed, name),
            tree,
        })
    }

    /// 新建之前查一下（终端按 `a` 开填名字的窗以前看配置读不读得懂）。
    ///
    /// # Errors
    ///
    /// 配置读不懂。
    pub fn preset_can_create(&self) -> Result<(), Refused> {
        self.presets_now().map(|_| ())
    }

    /// 新建：填的名字 `typed`（去掉两头的空白），以自带的 `base` 为底（`None`、`full` 全开，`bare` 全关）。交回新预设在列表里的样子。
    ///
    /// # Errors
    ///
    /// 名字不合格（`name_empty`、`name_built_in`、`name_bad`、`name_taken`）；配置读不懂；写不进。
    pub fn preset_create(&self, typed: &str, base: Option<&str>) -> Result<Listing, Refused> {
        let (snapshot, listed) = self.presets_now()?;
        let (name, edits) =
            rules::created(&listed, typed, base).map_err(|why| self.refused_by(why, typed))?;
        self.commit(&snapshot, edits, None, "name")?;
        self.listed_now(&name)
    }

    /// 改名之前查一下：自带的两个不能改（`built_in`）、没有的（`unknown_preset`）、配置读不懂。
    ///
    /// # Errors
    ///
    /// 见上。
    pub fn preset_can_rename(&self, old: &str) -> Result<Listing, Refused> {
        let (_, listed) = self.presets_now()?;
        rules::editable(&listed, old).map_err(|why| self.refused_by(why, old))?;
        Ok(self.listing(&listed, old))
    }

    /// 把 `old` 改名成填的 `typed`（去掉两头的空白；是默认预设的，默认预设跟着改）。交回改完的那一项和改了没有（和原来一样的
    /// 不写）。
    ///
    /// # Errors
    ///
    /// 名字不合格；自带的、没有的；配置读不懂；写不进。
    pub fn preset_rename(&self, old: &str, typed: &str) -> Result<(Listing, bool), Refused> {
        let (snapshot, listed) = self.presets_now()?;
        let (name, edits) =
            rules::renamed(&listed, old, typed).map_err(|why| self.refused_by(why, old))?;
        let changed = !edits.is_empty();
        if changed {
            self.commit(&snapshot, edits, None, "preset")?;
        }
        Ok((self.listed_now(&name)?, changed))
    }

    /// 删除 `name` 要改的几项（自带的 `built_in`、没有的 `unknown_preset`）：先问的时候也照它查。
    fn delete_edits(&self, name: &str) -> Result<(Snapshot, Vec<Edit>), Refused> {
        let (snapshot, listed) = self.presets_now()?;
        let edits = rules::deleted(&listed, name).map_err(|why| self.refused_by(why, name))?;
        Ok((snapshot, edits))
    }

    /// 删除之前查一下（同终端按 `d`：自带的当场说「无法删除内置预设。」，不问）。交回终端问的标题里写的名字。
    ///
    /// # Errors
    ///
    /// 自带的、没有的；配置读不懂。
    pub fn preset_can_delete(&self, name: &str) -> Result<String, Refused> {
        self.delete_edits(name)?;
        Ok(shown(&self.texts, name))
    }

    /// 删除 `name`（是默认预设的，默认预设一起去掉，回到全部功能）。会话正在用的照删（同终端：会话照旧用它开时的那一份）。
    ///
    /// # Errors
    ///
    /// 自带的、没有的；配置读不懂；写不进。
    pub fn preset_delete(&self, name: &str) -> Result<(), Refused> {
        let (snapshot, edits) = self.delete_edits(name)?;
        self.commit(&snapshot, edits, None, "preset")
    }

    /// 把 `name` 里编号是 `feature` 的那一项开成 `on`（已经没有的那一项不看 `on`，从名单里去掉，同终端「已不存在，Enter 移除」）。
    /// 交回改完的样子和写了没有（本来就是这样的不写）。
    ///
    /// # Errors
    ///
    /// 自带的、没有的预设；没有这一项（`feature` 的 `bad_value`）；配置读不懂；写不进。
    pub fn preset_set(&self, name: &str, feature: &str, on: bool) -> Result<(Page, bool), Refused> {
        let (snapshot, _, tree) = self.edit_tree(name)?;
        let found = (tree.features.iter().find(|f| f.id == feature))
            .ok_or_else(|| Refused::new("feature", "bad_value", None))?;
        let changed = found.missing || found.on != on;
        if changed {
            self.commit(&snapshot, rules::toggled(name, found), None, "preset")?;
        }
        Ok((self.preset_page(name)?, changed))
    }

    /// 全开全关（终端窗里的 `Ctrl+A`）：现在有的各项有没开的就全开，都开着才全关；已经没有的那几项不管。交回改完的样子。
    ///
    /// # Errors
    ///
    /// 自带的、没有的；配置读不懂；写不进。
    pub fn preset_all(&self, name: &str) -> Result<Page, Refused> {
        let (snapshot, pin, tree) = self.edit_tree(name)?;
        self.commit(
            &snapshot,
            rules::toggled_all(name, &pin, &tree),
            None,
            "preset",
        )?;
        self.preset_page(name)
    }

    /// 能编辑的 `name`（自带的 `built_in`、没有的 `unknown_preset`）：读到的配置、它这一张、各项。
    fn edit_tree(&self, name: &str) -> Result<(Snapshot, Pin, Tree), Refused> {
        let (snapshot, listed) = self.presets_now()?;
        let pin = rules::editable(&listed, name).map_err(|why| self.refused_by(why, name))?;
        let known = rules::known(
            &snapshot,
            &self.texts,
            &self.language,
            self.paths(),
            &self.bundled_tool_names(),
        );
        let tree = rules::tree(&known, pin, &snapshot.resolved.values());
        Ok((snapshot, pin.clone(), tree))
    }

    /// 写完以后再读一次，交回 `name` 在列表里的样子。
    fn listed_now(&self, name: &str) -> Result<Listing, Refused> {
        let (_, listed) = self.presets_now()?;
        Ok(self.listing(&listed, name))
    }
}
