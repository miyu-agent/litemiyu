//! 编辑预设的规矩（2026-12-07 帮手一百五十一，PF-1）：名字、新建、改名、删除、一项开关、全开全关、配置读不懂的不做，从终端预设页
//! 借 `self` 的方法里拆出来的自由函数。终端的预设页（`form.rs`、`names.rs`）和 ACP 的设置扩展（手机应用编辑预设）调同一份，
//! 两边不会走岔。
//!
//! 这里的函数不碰界面：吃配置的快照（[`Snapshot`]）、列好的预设（[`Listed`]，[`super::listed`]）、界面的字（[`Texts`]）、
//! 语言和数据目录，交回要改的几项（`Vec<Edit>`）或者不做的原因（[`Why`]）。存盘、挪光标、开关窗、状态行说哪一句由调的一方做；
//! 原因换成终端原来那一句用 [`Why::said`]。

use std::collections::BTreeMap;

use lm2_core::setup::Paths;

use crate::compat::config::{Value, Values};
use crate::compat::mcp::configured;
use crate::compat::presets::{self, BARE, DEFAULT, FULL, Listed, PresetPin};
use crate::compat::settings::presets as edits;
use crate::compat::settings::{Edit, Snapshot};
use crate::settings::texts::{Texts, fill};

use super::{FACTS, Feature, MEMORY, MISSING, Tree};

/// 新建的预设（`a`，没有以谁为底）一开始全部打开（同 Miyu：功能不写就是全开）；要「只开几样」的 `Ctrl+A` 全关再开要的。
/// 以自带的为底新建的不看它（全部功能为底的开，无功能为底的关）。
const NEW_PRESET_UNLISTED: bool = true;

/// 不做的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Why {
    /// 配置整份读不懂：第几行第几列（这时新建、改名、删除、开关一律不做）。
    Broken(usize, usize),
    /// 名字去掉两头的空白以后是空的。
    NameEmpty,
    /// 名字和自带的两个（`full`、`bare`）重了。
    NameBuiltIn,
    /// 名字不合写法（[`presets::valid_name`]：太长、以 `-` 开头、有点、空白、控制字符）。
    NameBad,
    /// 已经有这个名字的预设（改名时和原来的名字一样的不算）。
    NameTaken,
    /// 自带的两个不能删。
    BuiltInFixed,
    /// 自带的两个不能编辑（改名、开关）。
    BuiltInEdit,
    /// 没有这个预设（别的窗口删了、名字写错了）。终端碰到它什么都不说。
    Unknown,
}

impl Why {
    /// 终端原来那一句（照 `texts` 的语言）；[`Why::Unknown`] 终端不说，没有现成的话：`None`。
    #[optimize(size)]
    pub(crate) fn said(self, texts: &Texts) -> Option<String> {
        let words = &texts.presets;
        Some(match self {
            Why::Broken(line, column) => fill(
                &texts.broken,
                &[("line", &line.to_string()), ("column", &column.to_string())],
            ),
            Why::NameEmpty => words.name_empty.clone(),
            Why::NameBuiltIn => words.name_built_in.clone(),
            Why::NameBad => fill(&words.name_bad, &[("max", &edits::NAME_CHARS.to_string())]),
            Why::NameTaken => words.name_taken.clone(),
            Why::BuiltInFixed => words.built_in_fixed.clone(),
            Why::BuiltInEdit => words.built_in_edit.clone(),
            Why::Unknown => return None,
        })
    }

    /// 是名字不合格的四种之一（终端把它写在填名字的窗里、窗留着）。
    #[optimize(size)]
    pub(crate) fn is_name(self) -> bool {
        matches!(
            self,
            Why::NameEmpty | Why::NameBuiltIn | Why::NameBad | Why::NameTaken
        )
    }

    /// 给 ACP 的固定代号（终端不用，电脑版不编）。
    #[cfg(any(target_os = "android", test))]
    #[optimize(size)]
    pub(crate) fn code(self) -> &'static str {
        match self {
            Why::Broken(..) => "config_broken",
            Why::NameEmpty => "name_empty",
            Why::NameBuiltIn => "name_built_in",
            Why::NameBad => "name_bad",
            Why::NameTaken => "name_taken",
            Why::BuiltInFixed | Why::BuiltInEdit => "built_in",
            Why::Unknown => "unknown_preset",
        }
    }
}

/// 现在有的五样：编号、给人看的名字。
#[derive(Debug, Default)]
pub(crate) struct Known {
    tools: Vec<(String, String)>,
    mcp: Vec<(String, String)>,
    skills: Vec<(String, String)>,
    facts: Vec<(String, String)>,
    memory: Vec<(String, String)>,
}

/// 配置读得懂没有：读不懂的交回 [`Why::Broken`]（编辑预设的事一律不做）。
#[optimize(size)]
pub(crate) fn usable(snapshot: &Snapshot) -> Result<(), Why> {
    match snapshot.broken {
        Some((line, column)) => Err(Why::Broken(line, column)),
        None => Ok(()),
    }
}

/// 现在有的内置工具（连给人看的名字，照 `language`）、配置里的 MCP 服务、在 `paths` 下找得到的技能、环境信息的几项、记忆。
#[optimize(size)]
pub(crate) fn known(snapshot: &Snapshot, texts: &Texts, language: &str, paths: &Paths) -> Known {
    let human = crate::human::Human::load(language);
    let tools = edits::TOOLS
        .iter()
        .map(|tool| ((*tool).to_string(), human.tool_name(tool)))
        .collect();
    let (servers, _) = configured(&snapshot.text);
    let mcp = servers
        .iter()
        .map(|server| (server.feature_id(), String::new()))
        .collect();
    let (found, _) = crate::compat::skills::find(paths);
    let skills = found
        .into_iter()
        .map(|skill| {
            let head = skill.head;
            let shown = head
                .display_name
                .get(language)
                .or_else(|| head.display_name.get("en"))
                .cloned()
                .unwrap_or_default();
            (crate::compat::skills::feature_id(&head.name), shown)
        })
        .collect();
    let facts = edits::FACTS
        .iter()
        .zip(&texts.presets.facts)
        .map(|(key, shown)| ((*key).to_string(), shown.clone()))
        .collect();
    let memory = vec![(edits::MEMORY.to_string(), texts.presets.memory.clone())];
    Known {
        tools,
        mcp,
        skills,
        facts,
        memory,
    }
}

/// 叫 `name` 的那一张：自己定义的照配置；自带的两个只在只看（`view`）时有（[`built_in`]）。没有的是 `None`。
#[optimize(size)]
pub(crate) fn pin(listed: &Listed, name: &str, view: bool) -> Option<PresetPin> {
    if view && let Some(pin) = built_in(name) {
        return Some(pin);
    }
    listed.custom.iter().find(|pin| pin.name == name).cloned()
}

/// 能编辑（改名、开关）的那一张：自带的两个不能（[`Why::BuiltInEdit`]），没有的是 [`Why::Unknown`]。
#[optimize(size)]
pub(crate) fn editable<'a>(listed: &'a Listed, name: &str) -> Result<&'a PresetPin, Why> {
    if name == FULL || name == BARE {
        return Err(Why::BuiltInEdit);
    }
    listed
        .custom
        .iter()
        .find(|pin| pin.name == name)
        .ok_or(Why::Unknown)
}

/// 窗里功能那一块：内置工具、MCP 服务、技能、注入环境信息、记忆各一组，最后是名单里写了、现在已经没有的（有才列）。`values` 是配置
/// 的最终值：MCP 页、技能页的全局开关关着的标 `global_off`。
#[optimize(size)]
pub(crate) fn tree(known: &Known, pin: &PresetPin, values: &Values) -> Tree {
    let global = crate::compat::skills::switches::of(values);
    let mut tree = Tree {
        features: Vec::new(),
        groups: vec![0, 1, 2, FACTS, MEMORY],
    };
    let mut listed = std::collections::BTreeSet::new();
    let groups = [
        &known.tools,
        &known.mcp,
        &known.skills,
        &known.facts,
        &known.memory,
    ];
    for (group, known) in groups.into_iter().enumerate() {
        for (id, shown) in known {
            listed.insert(id.as_str());
            let name = id
                .strip_prefix("mcp-")
                .or_else(|| id.strip_prefix("skill-"))
                .filter(|_| group > 0)
                .unwrap_or(id);
            tree.features.push(Feature {
                id: id.clone(),
                name: name.to_string(),
                shown: shown.clone(),
                group,
                on: pin.on(id),
                global_off: matches!(group, 1 | 2)
                    && !crate::compat::skills::switches::on(&global, id),
                missing: false,
            });
        }
    }
    let gone: Vec<&String> = pin
        .features
        .keys()
        .filter(|id| !listed.contains(id.as_str()))
        .collect();
    if !gone.is_empty() {
        tree.groups.push(MISSING);
        tree.features.extend(gone.into_iter().map(|id| Feature {
            id: id.clone(),
            name: id.clone(),
            shown: String::new(),
            group: MISSING,
            on: pin.on(id),
            global_off: false,
            missing: true,
        }));
    }
    tree
}

/// 名字 `name`（已经去掉两头的空白）用不了的原因（`except` 是改名时原来的名字，和它一样的不算重名）；能用的是 `None`。
#[optimize(size)]
pub(crate) fn name_problem(listed: &Listed, name: &str, except: Option<&str>) -> Option<Why> {
    if name.is_empty() {
        return Some(Why::NameEmpty);
    }
    if name == FULL || name == BARE {
        return Some(Why::NameBuiltIn);
    }
    if !presets::valid_name(name) {
        return Some(Why::NameBad);
    }
    if Some(name) != except && listed.has(name) {
        return Some(Why::NameTaken);
    }
    None
}

/// 新建：填的名字 `typed`（去掉两头的空白）合格的，交回名字和要写的几项。`base` 是以自带的哪一个为底：没有底的、以全部功能为底的
/// 全开，以无功能为底的全关。
#[optimize(size)]
pub(crate) fn created(
    listed: &Listed,
    typed: &str,
    base: Option<&str>,
) -> Result<(String, Vec<Edit>), Why> {
    let name = typed.trim();
    if let Some(why) = name_problem(listed, name, None) {
        return Err(why);
    }
    let pin = PresetPin {
        name: name.to_string(),
        unlisted: match base {
            Some(BARE) => false,
            Some(_) => true,
            None => NEW_PRESET_UNLISTED,
        },
        features: BTreeMap::new(),
    };
    Ok((name.to_string(), edits::written(&pin)))
}

/// 改名：把 `old` 的每一项挪到填的名字 `typed`（去掉两头的空白）下面；`old` 是默认预设的，默认预设跟着改。交回新名字和要改的
/// 几项；新名字和原来的一样的，交回的几项是空的（什么都不用做）。
#[optimize(size)]
pub(crate) fn renamed(listed: &Listed, old: &str, typed: &str) -> Result<(String, Vec<Edit>), Why> {
    let name = typed.trim();
    if let Some(why) = name_problem(listed, name, Some(old)) {
        return Err(why);
    }
    if name == old {
        return Ok((name.to_string(), Vec::new()));
    }
    let pin = editable(listed, old)?;
    let mut out = edits::removed(pin, "");
    out.extend(edits::written(&PresetPin {
        name: name.to_string(),
        ..pin.clone()
    }));
    if listed.default == old {
        out.push(Edit::Set(
            DEFAULT.to_string(),
            Value::Text(name.to_string().into()),
        ));
    }
    Ok((name.to_string(), out))
}

/// 删除 `name` 要改的几项：自带的两个不能删（[`Why::BuiltInFixed`]）；它正好是默认预设的，默认预设那一项一起去掉（回到全部功能）。
#[optimize(size)]
pub(crate) fn deleted(listed: &Listed, name: &str) -> Result<Vec<Edit>, Why> {
    if name == FULL || name == BARE {
        return Err(Why::BuiltInFixed);
    }
    let pin = listed
        .custom
        .iter()
        .find(|pin| pin.name == name)
        .ok_or(Why::Unknown)?;
    Ok(edits::removed(pin, &listed.default))
}

/// 预设 `name` 里开关一项（[`tree`] 列出来的 `feature`）要改的几项：已经没有的从名单里去掉；环境信息只存关掉的，打开就是去掉
/// 那一项；记忆同上，连旧的键一起去掉；别的写成和现在相反的开关。
#[optimize(size)]
pub(crate) fn toggled(name: &str, feature: &Feature) -> Vec<Edit> {
    let key = edits::feature_key(name, &feature.id);
    if feature.missing || (feature.group == FACTS && !feature.on) {
        vec![Edit::Unset(key)]
    } else if feature.group == MEMORY {
        edits::memory_edits(name, !feature.on)
    } else {
        vec![Edit::Set(key, Value::Bool(!feature.on))]
    }
}

/// 全开全关（`Ctrl+A`）：`tree` 里现在有的各项有没开的就全开，都开着才全关。工具、MCP 服务、技能照 `unlisted`（全开写 `"on"`、
/// 全关写 `"off"`），同时去掉 `pin` 里它们单独写的键；「注入环境信息」那一组、「记忆」不跟 `unlisted`：全开去掉它们写的键，全关
/// 每一项写 `false`。已经没有的那几项不管。
#[optimize(size)]
pub(crate) fn toggled_all(name: &str, pin: &PresetPin, tree: &Tree) -> Vec<Edit> {
    let present: Vec<&Feature> = tree.features.iter().filter(|f| !f.missing).collect();
    let open = present.iter().any(|feature| !feature.on);
    let value = if open { "on" } else { "off" };
    let mut out = vec![Edit::Set(
        edits::unlisted_key(name),
        Value::Text(value.into()),
    )];
    for feature in &present {
        let key = edits::feature_key(name, &feature.id);
        if feature.group == MEMORY {
            out.extend(edits::memory_edits(name, open));
        } else if feature.group == FACTS && !open {
            out.push(Edit::Set(key, Value::Bool(false)));
        } else if pin.features.contains_key(&feature.id) {
            out.push(Edit::Unset(key));
        }
    }
    out
}

/// 自带的两个照预设的名单写成的那一张（只看的窗用，2026-11-30）：全部功能的全开；无功能的全关，注入环境信息那一组、记忆也都关
/// （同 `lm2_core::presets::Chosen::Bare`）。
#[optimize(size)]
fn built_in(name: &str) -> Option<PresetPin> {
    let (unlisted, features) = match name {
        FULL => (true, BTreeMap::new()),
        BARE => (
            false,
            edits::FACTS
                .iter()
                .chain([&edits::MEMORY])
                .map(|key| ((*key).to_string(), false))
                .collect(),
        ),
        _ => return None,
    };
    Some(PresetPin {
        name: name.to_string(),
        unlisted,
        features,
    })
}

#[cfg(test)]
mod tests;
