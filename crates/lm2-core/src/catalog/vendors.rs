//! 配置界面要的整份目录的列法（阶段 2 块五；照 litemiyu `lm-engine/src/settings/catalog.rs` 和 `lm-kernel/src/models/onboard/`
//! 的行为）：目录里有哪几家（[`vendors`]）、一家配好的供应商是目录里的哪一家（[`recognize`]）、目录里一家的模型（[`models_of`]）。
//!
//! 旧程序进配置界面时把整份目录读进内存（几 MB），用完放掉；这里照缓存里每一家一行的清单列、认，一家的模型照落了盘的那几家的
//! 资料列（配置里认出的那几家；别的由配置界面从留着的正文里现抽，`fetch.rs` 的 `extract`）。

use std::path::Path;

use super::{Info, local};

/// 目录里的一家。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vendor {
    /// 目录里的编号。
    pub id: String,
    /// 显示名；没写的没有。
    pub name: Option<String>,
    /// AI SDK 的包名（照档案的 `[npm]` 推接口）。
    pub npm: Option<String>,
    /// 那一家的地址（`api`）。
    pub api: Option<String>,
    /// 目录写的放 key 的环境变量，原样。
    pub env: Vec<String>,
    /// 目录里有几个模型。
    pub models: usize,
}

fn some(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}

/// 目录里的每一家，照编号的字节排。缓存里没有目录、读不懂的是 `None`。
pub fn vendors(cache: &Path) -> Option<Vec<Vendor>> {
    local::with(cache, |local| {
        let mut out: Vec<Vendor> = local?
            .rows
            .iter()
            .map(|row| Vendor {
                id: row.id.clone(),
                name: some(&row.name),
                npm: some(&row.npm),
                api: some(&row.api),
                env: row.env.clone(),
                models: row.count,
            })
            .collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out.dedup_by(|a, b| a.id == b.id);
        Some(out)
    })
}

/// 一家配好的供应商在目录里是哪一家：目录里的编号、那一家的包名、地址。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recognized {
    pub provider: String,
    pub npm: Option<String>,
    pub api: Option<String>,
}

/// 认一家配好的供应商（编号 `id`、地址 `base_url`、手写的 `catalog`），同 [`super::lookup`] 的第 2 层。认不出、没有目录的是
/// `None`。
pub fn recognize(
    cache: &Path,
    id: &str,
    base_url: Option<&str>,
    written: Option<&str>,
) -> Option<Recognized> {
    local::with(cache, |local| {
        let (row, _) = local?.recognize(id, base_url, written)?;
        Some(Recognized {
            provider: row.id.clone(),
            npm: some(&row.npm),
            api: some(&row.api),
        })
    })
}

/// 目录里 `provider` 那一家的模型和每一个的资料：新发布的在前，一样新的照名字。没有这一家、没有目录、本地没有它的资料的是空的。
pub fn models_of(cache: &Path, provider: &str) -> Vec<(String, Info)> {
    models_known(cache, provider).unwrap_or_default()
}

/// 同 [`models_of`]；本地没有那一家的资料（不是配置里认出的那几家、没有目录）的是 `None`。
pub fn models_known(cache: &Path, provider: &str) -> Option<Vec<(String, Info)>> {
    local::with(cache, |local| {
        let block = local?.block(provider)?;
        let models: Vec<(String, Info)> = block
            .names()
            .enumerate()
            .filter_map(|(at, (name, _))| Some((name.to_owned(), block.info(at)?)))
            .collect();
        Some(super::take::sorted(&models))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::tests::{TRIMMED, scratch, seed, want};
    use crate::catalog::{Want, take_in};

    /// 同旧程序 `settings/catalog.rs` 的两条：取到过目录的列得出每一家、DeepSeek 有模型（新发布的在前）、认得出；没有目录、
    /// 坏了的目录一家都列不出（2026-12-01 起坏了的写不进缓存，原来有的照旧）。
    #[test]
    fn a_fetched_catalog_lists_vendors_and_their_models() {
        let root = scratch("vendors-none");
        assert!(vendors(&root).is_none(), "没有目录");
        let root = seed("vendors", TRIMMED, &want(&[], &["deepseek"]));
        let all = vendors(&root).expect("读得懂");
        let deepseek = all
            .iter()
            .find(|v| v.id == "deepseek")
            .expect("有 DeepSeek");
        assert_eq!(deepseek.name.as_deref(), Some("DeepSeek"));
        assert!(deepseek.models > 0);
        assert_eq!(deepseek.env, ["DEEPSEEK_API_KEY"]);
        assert!(all.windows(2).all(|pair| pair[0].id < pair[1].id));
        let models = models_of(&root, "deepseek");
        assert_eq!(models.len(), deepseek.models);
        assert!(
            models
                .windows(2)
                .all(|pair| pair[0].1.release_date >= pair[1].1.release_date)
        );
        assert!(models_of(&root, "no-such-provider").is_empty());
        assert_eq!(
            models_known(&root, "aihubmix"),
            None,
            "没落盘的一家：本地答不了"
        );
        assert_eq!(
            recognize(&root, "my-relay", None, Some("deepseek")).map(|r| r.provider),
            Some("deepseek".to_owned())
        );
        assert_eq!(
            recognize(&root, "deepseek", None, None).map(|r| r.provider),
            Some("deepseek".to_owned())
        );
        for broken in ["{not json", &TRIMMED[..TRIMMED.len() / 2], "{}", "[]"] {
            let fresh = scratch("vendors-broken");
            assert!(take_in(&fresh, "u", &mut broken.as_bytes(), &Want::default()).is_err());
            assert!(vendors(&fresh).is_none(), "{:.20}", broken);
            assert!(models_of(&fresh, "deepseek").is_empty());
            assert!(take_in(&root, "u", &mut broken.as_bytes(), &Want::default()).is_err());
            assert!(vendors(&root).is_some(), "原来有的照旧");
        }
    }
}
