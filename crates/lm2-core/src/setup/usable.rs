//! 一家供应商这时用不用得上（帮手四十五，照旧程序 `lm-kernel/src/models/provider.rs` 的 `provider`、`resolve_base_url` 和
//! `lm-engine/src/session/route/choice.rs` 的 `choice`）。
//!
//! 旧程序在每一次请求以前照这一轮的配置解析一遍：配置里没有这一家、推不出地址、地址是环境变量的引用而取不到、key 是引用而取
//! 不到的，这一次不发，照「没有可用的模型」（分类 `no_model`）结束这一轮，原话是下面这几句英文（进 `ask --format json` 的
//! `error.message`）。新主干照同样的判法在拼 [`super::Model`] 时判好，记进 `unusable`；回合发请求以前看它（`turn.rs`、
//! `turn/request.rs`），不发、照旧程序的原话报。

use super::Paths;
use crate::toml;

/// 引用的写法不对（旧程序 `reference.rs` 的 `Bad::NotAReference`）：`"<原样>" is not a model`。
pub fn not_a_model(reference: &str) -> String {
    format!("{reference:?} is not a model")
}

/// 没有 `[models] chat`、在用的那一家也没有了（旧程序 `provider::NOT_CONFIGURED`）。
pub const NOT_CONFIGURED: &str = "no model configured: set models.chat";

/// 没有默认的聊天模型时开会话、读会话用的那一个（DP-1b，2026-12-10）：哪一家都不是，用不上（发话时照 [`NOT_CONFIGURED`] 以
/// 「没有可用的模型」结束这一轮），会话照开、历史照读、照样能换模型。
pub fn unset_model() -> super::Model {
    super::Model {
        unusable: Some(NOT_CONFIGURED.to_owned()),
        ..super::Model::default()
    }
}

/// 是不是 [`unset_model`] 那一个。
pub fn is_unset(model: &super::Model) -> bool {
    model.provider.is_empty() && model.unusable.as_deref() == Some(NOT_CONFIGURED)
}

/// 默认的聊天模型（[`super::model`] 不点名）：有配置文件、只是没写能用的 `[models] chat` 的（没写，删一家供应商、一个模型时
/// 连带清掉了，还指着退役的池）交回 [`unset_model`]，不当成开不了；一个配置文件都没有的、配置读不了的照旧交回原因。
pub fn default_or_unset(paths: &Paths) -> Result<super::Model, super::Unready> {
    match super::model(paths, None) {
        Err(super::Unready::NoModel) if matches!(super::config(paths), Ok(Some(_))) => {
            Ok(unset_model())
        }
        other => other,
    }
}

/// 配置里没有这一家（旧程序 `provider::provider`、`reference::record`）。
pub fn no_provider(id: &str) -> String {
    format!("no provider {id:?}")
}

/// 配置里写了 `id` 这一家（同旧程序 `provider::configured`）。
pub fn listed(doc: &toml::Doc, id: &str) -> bool {
    crate::models::providers(doc).iter().any(|p| p == id)
}

/// `id` 这一家的地址：写死的、写对了的照写的（不是 `http://`、`https://` 的网址的照没写，同旧程序读配置时丢掉写错的值）；
/// 写成环境变量引用（`{ env = "…" }`）的照这个进程的环境取，没设、设成空的用不上；没写的照档案（写了 `catalog` 的照它）、再照
/// 目录里认出的那一家的 `api`，都没有的用不上。
pub(super) fn base_url(paths: &Paths, doc: &toml::Doc, id: &str) -> Result<String, String> {
    if let Some(name) = doc.str(&["providers", id, "base_url", "env"]) {
        return std::env::var(name)
            .ok()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("provider {id:?} has no usable base_url"));
    }
    let written = doc
        .str(&["providers", id, "base_url"])
        .filter(|url| lm2_net::Url::parse(url).is_ok());
    if let Some(url) = written {
        return Ok(url.to_owned());
    }
    let catalog = doc.str(&["providers", id, "catalog"]);
    crate::models::profile(catalog.unwrap_or(id))
        .1
        .or_else(|| crate::catalog::recognize(&paths.cache, id, None, catalog)?.api)
        .ok_or_else(|| format!("provider {id:?} needs base_url: it matches nothing in the catalog"))
}

/// `id` 这一家推得出地址：推不出的不列进 `/model`、ACP 的「模型」那一项（同旧程序：`model.list`
/// 照 `provider::provider` 列，它报错的那一家不列；key 取不到的照列、标「未设置密钥」）。
pub fn reachable(paths: &Paths, doc: &toml::Doc, id: &str) -> bool {
    !retired_agent(doc, id) && base_url(paths, doc, id).is_ok()
}

/// 这一家写着 `driver = "acp"`：以前的「把别的 agent 当模型」（RM-1，2026-12-05 项目主人定去掉）。这一家停用：不列进
/// `/model`，选到、`ask` 用到它照用不上的报 [`retired`] 那一句。
pub fn retired_agent(doc: &toml::Doc, id: &str) -> bool {
    doc.str(&["providers", id, "driver"]) == Some(RETIRED_DRIVER)
}

/// 以前「把别的 agent 当模型」的那一种接口的写法。
pub const RETIRED_DRIVER: &str = "acp";

/// 写着 `driver = "acp"` 的那一家用不上时的原话（界面照 `why` 换成各语言的一句）：这个版本不再支持、这一家停用了、怎么办
/// （2026-12-05 项目主人定：改用普通的供应商；想接着用那个 agent 的，经由提供兼容接口的网关把它当普通供应商接入）。
pub fn retired(id: &str) -> String {
    format!("provider {id:?}{RETIRED_TAIL}")
}

/// [`retired`] 那一句供应商名字后面的一截。
const RETIRED_TAIL: &str = " uses driver \"acp\", which this version no longer supports: using another agent as a model has \
                            been removed, so this provider is disabled; switch to a regular provider, or to keep using that \
                            agent, connect it as a regular provider through a gateway that offers a compatible interface";

/// `message` 是 [`retired`] 那一句：`ask`、全屏界面照它说明白，不只说「没有可用的模型」。
pub fn is_retired(message: &str) -> bool {
    message.starts_with("provider ") && message.ends_with(RETIRED_TAIL)
}

/// 模型分级的 `tier` 那一档没填模型（MP-1）：会话、`ask` 用着那一档时照这一句报（界面照 `why` 换成各语言的一句）。
pub fn tier_unset(tier: &str) -> String {
    format!("no model is set for the {tier} tier")
}

/// `message` 是 [`tier_unset`] 那一句：`ask`、全屏界面照它说明白，不只说「没有可用的模型」。
pub fn is_tier_unset(message: &str) -> bool {
    unset_tier(message).is_some()
}

/// [`tier_unset`] 那一句说的是哪一档（`flagship`、`normal`、`lite`）；不是那一句的交回 `None`（MP-3：经 ACP 时换一种说法）。
pub fn unset_tier(message: &str) -> Option<&'static str> {
    super::TIERS
        .iter()
        .copied()
        .find(|tier| message == tier_unset(tier))
}

/// key 写了引用却取不到（环境变量没设、设成空的，`secrets.toml` 里没有这一行）：旧程序这一家不当候选，照这一句报。
pub(super) fn no_usable_key(id: &str) -> String {
    format!("provider {id:?} has no usable key")
}

/// 只认了字面的 key 以外的写法：写了 `{ env }`、`{ secret }` 的。
pub(super) fn key_is_a_reference(doc: &toml::Doc, id: &str) -> bool {
    doc.str(&["providers", id, "key", "env"]).is_some()
        || doc.str(&["providers", id, "key", "secret"]).is_some()
}

#[cfg(test)]
mod tests {
    use super::{base_url, listed, no_provider, not_a_model};
    use crate::setup::Paths;

    fn doc(text: &str) -> crate::toml::Doc {
        crate::toml::parse(text).expect("写法对")
    }

    #[test]
    fn the_sentences_are_the_old_ones() {
        assert_eq!(not_a_model("nonsense"), r#""nonsense" is not a model"#);
        assert_eq!(no_provider("nobody"), r#"no provider "nobody""#);
    }

    #[test]
    fn a_written_address_that_is_not_a_url_counts_as_unwritten() {
        let paths = Paths::under(std::path::Path::new("/nonexistent/lm2-usable"));
        let d = doc("[providers.fake]\nbase_url = \"not a url\"\n");
        assert!(listed(&d, "fake") && !listed(&d, "nobody"));
        assert_eq!(
            base_url(&paths, &d, "fake"),
            Err(r#"provider "fake" needs base_url: it matches nothing in the catalog"#.to_owned())
        );
        let d = doc("[providers.fake]\nbase_url = \"http://127.0.0.1:9/v1\"\n");
        assert_eq!(
            base_url(&paths, &d, "fake"),
            Ok("http://127.0.0.1:9/v1".to_owned())
        );
        let d = doc("[providers.fake]\nbase_url = { env = \"LM2_USABLE_UNSET_URL\" }\n");
        assert_eq!(
            base_url(&paths, &d, "fake"),
            Err(r#"provider "fake" has no usable base_url"#.to_owned())
        );
    }
}
