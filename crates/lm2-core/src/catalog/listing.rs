//! 配置界面列哪几家、先试哪个模型（阶段 2 块五；照 litemiyu `lm-kernel/src/models/onboard/` 的 `listing.rs`、`featured.rs`、
//! `recommend.rs`）：目录和档案里的每一家（[`listed`]）、常用的几家（[`featured`]，`resources/models/featured.toml`）、一家
//! 列不出模型时拿哪个试（[`recommend`]）。

use std::path::Path;

use super::{Info, vendors};
use crate::{models, toml};

/// 常用的几家怎么列。
const FEATURED: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/models/featured.toml"
));

/// 出厂的档案（列每一家时档案里的几家也算）。
const PROFILES: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/models/profiles.toml"
));

/// 窗口最少多大才够格推荐。
pub const MIN_WINDOW: u64 = 64_000;

/// 列给人选的一家。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// 目录、档案里的编号。
    pub id: String,
    /// 给人看的名字：目录的，没有的是编号。
    pub name: String,
    /// 接口是现在有的、有地址：选得了。
    pub supported: bool,
    /// 目录写的放 key 的环境变量，原样。
    pub env: Vec<String>,
}

/// 目录里的几家并上档案里的几家，照编号排：接口照档案的、再是目录的 `npm` 照档案的 `[npm]` 换的；地址照档案的、再是目录的
/// `api`。缓存里没有目录的是 `None`（一家都不列：档案里认得的几家不当预设）。
pub fn listed(cache: &Path) -> Option<Vec<Choice>> {
    let vendors = vendors(cache)?;
    let profiles = toml::parse(PROFILES).unwrap_or_default();
    let mut ids: Vec<String> = vendors.iter().map(|vendor| vendor.id.clone()).collect();
    ids.extend(models::providers(&profiles));
    ids.sort();
    ids.dedup();
    Some(
        ids.into_iter()
            .map(|id| {
                let vendor = vendors.iter().find(|vendor| vendor.id == id);
                let (driver, base_url) = models::profile(&id);
                let driver = driver.or_else(|| vendor?.npm.as_deref().and_then(models::npm_driver));
                let base_url = base_url.or_else(|| vendor?.api.clone());
                Choice {
                    name: vendor
                        .and_then(|vendor| vendor.name.clone())
                        .unwrap_or_else(|| id.clone()),
                    supported: driver.is_some() && base_url.is_some(),
                    env: vendor.map(|vendor| vendor.env.clone()).unwrap_or_default(),
                    id,
                }
            })
            .collect(),
    )
}

/// 常用的几家，照 `featured.toml` 的先后，名字照 `language` 挑（一句字的就是它；语言表照 `language`、`en`、`zh`、`ja` 的先后）。
/// `listed` 里没有的不列。
pub fn featured(listed: &[Choice], language: &str) -> Vec<Choice> {
    let doc = toml::parse(FEATURED).unwrap_or_default();
    let mut out = Vec::new();
    for n in 0.. {
        let n = n.to_string();
        let Some(id) = doc.str(&["providers", &n, "catalog"]) else {
            break;
        };
        let zh = doc
            .str(&["providers", &n, "catalog_zh"])
            .filter(|_| language == "zh");
        let Some(found) = listed.iter().find(|one| one.id == zh.unwrap_or(id)) else {
            continue;
        };
        let mut found = found.clone();
        let name = doc.str(&["providers", &n, "name"]).or_else(|| {
            [language, "en", "zh", "ja"]
                .iter()
                .find_map(|language| doc.str(&["providers", &n, "name", language]))
        });
        if let Some(name) = name.map(str::trim).filter(|name| !name.is_empty()) {
            found.name = name.to_owned();
        }
        out.push(found);
    }
    out
}

/// 照列表的先后 `offered`（模型名、目录里对上的那一条）挑一个：能调工具、窗口不小于 [`MIN_WINDOW`]、不是停用的够格；够格的
/// 里面发布最晚的（照字比，没有日期的排最后，一样的取靠前的）。一个都不够格的取第一个；列表是空的没有。
pub fn recommend(offered: &[(String, Option<&Info>)]) -> Option<String> {
    let fit = |info: &Info| {
        info.tool_call == Some(true)
            && info.window.is_some_and(|window| window >= MIN_WINDOW)
            && info.status.as_deref() != Some("deprecated")
    };
    let mut best: Option<(&str, Option<&str>)> = None;
    for (name, info) in offered {
        let Some(info) = info.filter(|info| fit(info)) else {
            continue;
        };
        let date = info.release_date.as_deref();
        let newer = match best {
            None => true,
            Some((_, held)) => date.is_some() && (held.is_none() || date > held),
        };
        if newer {
            best = Some((name, date));
        }
    }
    best.map(|(name, _)| name.to_owned())
        .or_else(|| offered.first().map(|(name, _)| name.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRIMMED: &str = super::super::tests::TRIMMED;

    /// 同旧程序 `settings/catalog.rs` 的测试：常用的几家里目录有的都在、DeepSeek 叫 DeepSeek；全目录比常用的多；没有目录的一家
    /// 都不列。推荐：够格的里面最新的，都不够格的取第一个。
    #[test]
    fn featured_and_all_providers_and_the_recommended_model() {
        let empty = super::super::tests::scratch("listing-none");
        assert!(listed(&empty).is_none());
        let root = super::super::tests::seed("listing", TRIMMED, &super::super::Want::default());
        let all = listed(&root).unwrap();
        let featured = featured(&all, "zh");
        assert!(
            featured
                .iter()
                .any(|one| one.id == "deepseek" && one.name == "DeepSeek" && one.supported)
        );
        assert!(all.len() > featured.len());
        let _ = std::fs::remove_dir_all(&root);
        let info = |tools, window, date: &str| Info {
            tool_call: Some(tools),
            window: Some(window),
            release_date: Some(date.to_owned()),
            ..Info::default()
        };
        let (old, new, small) = (
            info(true, 128_000, "2025-01-01"),
            info(true, 128_000, "2026-01-01"),
            info(true, 8_000, "2027-01-01"),
        );
        let offered = [
            ("old".to_owned(), Some(&old)),
            ("small".to_owned(), Some(&small)),
            ("new".to_owned(), Some(&new)),
            ("none".to_owned(), None),
        ];
        assert_eq!(recommend(&offered).as_deref(), Some("new"));
        assert_eq!(
            recommend(&[("a".to_owned(), Some(&small)), ("b".to_owned(), None)]).as_deref(),
            Some("a")
        );
        assert_eq!(recommend(&[]), None);
    }
}
