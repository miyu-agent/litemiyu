//! 配置界面画什么（替旧 `lm-engine/src/settings/schema.rs`）：几页、几组、一项项，名字和说明照界面语言
//! （`resources/settings/<语言>.json`，只读选中的那一种）。
//!
//! 和旧的一样：项照登记的先后，页照 [`ORDER`]，组照 [`PAGES`]。旧的另有一张「登记了、界面不画」的表，并且查字表和画的项
//! 对不对得上（出厂的两份由旧的测试守着）；这里画的是字表里有名字、页和组在 [`PAGES`] 里的项，字表里没有的不画（效果同旧的）。

use std::collections::BTreeMap;

use crate::compat::config::Item;
use crate::json::Value as Json;

/// 一页。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// 编号。
    pub id: &'static str,
    /// 名字。
    pub name: String,
}

/// 一组。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// 编号。
    pub id: &'static str,
    /// 名字。
    pub name: String,
    /// 在哪一页。
    pub page: &'static str,
}

/// 一项给人看的字（旧 `config/words.rs` 的 `ItemWords`，只留界面用的）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemWords {
    /// 名字。
    pub name: String,
    /// 说明。
    pub description: String,
    /// 选项名。
    pub options: BTreeMap<String, String>,
}

/// 画出来的一项：声明（`ui.page` 换成了这里的页）和字。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// 声明。
    pub item: Item,
    /// 名字、说明、选项名。
    pub words: ItemWords,
}

/// 界面画的全部。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schema {
    /// 页，照 [`ORDER`]。
    pub pages: Vec<Page>,
    /// 组，照 [`PAGES`] 的先后。
    pub groups: Vec<Group>,
    /// 项，照登记的先后。
    pub items: Vec<Shown>,
}

/// 页的先后（照 Miyu 终端的主菜单：通用、外观、供应商和模型、用户；「用户」那一页 LiteMiyu 叫「提示词」，2026-11-28 项目主人定）。Miyu 另有「隐私与安全」「高级」两页：LiteMiyu 这两页一共只有
/// 三项，单列一页太空，并进通用页（2026-11-24 项目主人定，旧程序 2026.11.3 的 LM-70），画在通用页的最后两组。「隐私与安全」
/// 那一页只有确认时限一项，2026-12-05 随要人确认的那一套去掉了（RM-1），那一组（「权限」）跟着去掉。
pub const ORDER: [&str; 4] = ["general", "appearance", "models", "user"];

/// 声明的页、组 → 这里的页（旧的同一张表）：「压缩」那一组画在通用页的最后（同旧程序 2026.11.3）。「提示词」页（2026-11-28）
/// 两组：「AI 提示词」（`prompt.md` 那一行，不是登记的项，[`PROMPT_GROUP`]）、「用户提示词」（用户身份的三项）。
pub const PAGES: [(&str, &str, &str); 13] = [
    ("general", "display", "general"),
    ("general", "new_session", "general"),
    ("general", "sessions", "general"),
    ("general", "tui", "general"),
    ("general", "timeline", "general"),
    ("general", "keys", "general"),
    ("appearance", "theme", "appearance"),
    ("appearance", "icons", "appearance"),
    ("models", "providers", "models"),
    ("models", "uses", "models"),
    ("user", "prompt", "user"),
    ("user", "profile", "user"),
    ("advanced", "compaction", "general"),
];

/// 「AI 提示词」那一组的编号：只有 `prompt.md` 那一行。
pub const PROMPT_GROUP: &str = "prompt";

/// 编进程序的字：语言、原文（`resources/settings/<语言>.json` 去掉排版空白、再压成 gzip 的那一份，`build.rs`，ZT-1；只有设置页
/// 读，用到时才解开）。
const WORDS: [(&str, &[u8]); 2] = [
    (
        "zh",
        include_bytes!(concat!(env!("OUT_DIR"), "/settings/zh.json.gz")),
    ),
    (
        "en",
        include_bytes!(concat!(env!("OUT_DIR"), "/settings/en.json.gz")),
    ),
];

/// 字表读不进来。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadWords(pub String);

impl std::fmt::Display for BadWords {
    #[optimize(size)]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "settings words unreadable: {}", self.0)
    }
}

impl std::error::Error for BadWords {}

/// 一张「编号 → 字」的表。
#[optimize(size)]
fn table(json: &Json) -> BTreeMap<String, String> {
    json.as_object()
        .map(|map| {
            map.iter()
                .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

/// 读 `language` 那一种的字（不认识的照英文），照 `items` 出要画的全部。
///
/// # Errors
///
/// 字表读不进来。
#[optimize(size)]
pub fn schema(items: &[Item], language: &str) -> Result<Schema, BadWords> {
    let packed = WORDS
        .iter()
        .find(|(code, _)| *code == language)
        .or_else(|| WORDS.iter().find(|(code, _)| *code == "en"))
        .map_or(&[][..], |(_, packed)| packed);
    let words: Json = crate::json::from_str(&lm2_core::packed::unpack(packed))
        .map_err(|error| BadWords(error.to_string()))?;
    let page_names = table(&words["pages"]);
    let group_names = table(&words["groups"]);
    let shown: Vec<Shown> = items
        .iter()
        .filter_map(|item| {
            let said = words["items"].get(item.key)?;
            let page = PAGES
                .iter()
                .find(|(page, group, _)| *page == item.ui.page && *group == item.ui.group)?
                .2;
            let mut item = item.clone();
            item.ui.page = page;
            Some(Shown {
                item,
                words: ItemWords {
                    name: said["name"].as_str().unwrap_or_default().to_string(),
                    description: said["description"].as_str().unwrap_or_default().to_string(),
                    options: table(&said["options"]),
                },
            })
        })
        .collect();
    let pages = ORDER
        .iter()
        .filter(|page| shown.iter().any(|one| one.item.ui.page == **page))
        .map(|page| Page {
            id: page,
            name: page_names.get(*page).cloned().unwrap_or_default(),
        })
        .collect();
    let mut groups: Vec<Group> = Vec::new();
    for one in &shown {
        if !groups.iter().any(|group| group.id == one.item.ui.group) {
            groups.push(Group {
                id: one.item.ui.group,
                name: group_names
                    .get(one.item.ui.group)
                    .cloned()
                    .unwrap_or_default(),
                page: one.item.ui.page,
            });
        }
    }
    // 「AI 提示词」那一组只有 `prompt.md` 那一行（`settings/page.rs` 的 `Row::Prompt`），没有登记的项：照样列进来。
    groups.push(Group {
        id: PROMPT_GROUP,
        name: group_names.get(PROMPT_GROUP).cloned().unwrap_or_default(),
        page: "user",
    });
    groups.sort_by_key(|group| PAGES.iter().position(|(_, id, _)| *id == group.id));
    Ok(Schema {
        pages,
        groups,
        items: shown,
    })
}
