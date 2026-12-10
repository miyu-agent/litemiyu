//! 推一家配好的供应商（阶段 2 块五，照 litemiyu `lm-kernel/src/models/provider.rs` 的 `provider` 的先后）：配置界面的测试连接、
//! 列模型、列一家的模型照它。会话真发请求时的推法在 [`crate::setup::resolve`]、[`crate::models::facts`]。

use std::path::Path;

use crate::drivers::Driver;
use crate::toml;

/// 地址：写死的，或者一个环境变量的引用（`{ env = "…" }`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Address {
    Literal(String),
    Env(String),
}

/// key 在配置里怎么写的。
#[derive(Clone, PartialEq, Eq)]
pub enum KeyRef {
    /// 直接写着的。
    Literal(String),
    /// `{ secret = "<名字>" }`。
    Secret(String),
    /// `{ env = "<变量>" }`。
    Env(String),
}

/// `Debug` 不印写死的 key。
impl std::fmt::Debug for KeyRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KeyRef::Literal(_) => f.write_str("Literal(…)"),
            KeyRef::Secret(name) => write!(f, "Secret({name:?})"),
            KeyRef::Env(name) => write!(f, "Env({name:?})"),
        }
    }
}

/// 推好的一家。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub driver: Driver,
    pub base_url: Address,
    /// 没写的不带认证头。
    pub key: Option<KeyRef>,
    /// 它在模型目录里是哪一家：没认出来、没有目录的没有。
    pub recognized: Option<String>,
}

/// 推配置 `doc` 里的 `id` 这一家：配置里手写的、出厂的档案（写了 `catalog` 的照它、再照编号；都对不上的照目录里认出的那一家的
/// 档案）、目录里认出的那一家的地址和包名。`cache` 是缓存那一处（`None` 的不查目录）。驱动推不出的照 `openai-chat`。
///
/// # Errors
///
/// 配置里没有这一家、推不出地址：原话（英文，同旧程序）。
pub fn find(cache: Option<&Path>, doc: &toml::Doc, id: &str) -> Result<Found, String> {
    if !super::providers(doc).iter().any(|name| name == id) {
        return Err(format!("no provider {id:?}"));
    }
    let at = |leaf: &[&str]| {
        let mut path = vec!["providers", id];
        path.extend_from_slice(leaf);
        doc.get(&path)
    };
    let text = |leaf: &[&str]| match at(leaf) {
        Some(toml::Value::Str(text)) => Some(text.clone()),
        _ => None,
    };
    let written_catalog = text(&["catalog"]);
    let mut profile = super::profile(written_catalog.as_deref().unwrap_or(id));
    let written_url = text(&["base_url"])
        .map(Address::Literal)
        .or_else(|| text(&["base_url", "env"]).map(Address::Env));
    let literal = match &written_url {
        Some(Address::Literal(url)) => Some(url.clone()),
        Some(Address::Env(_)) => None,
        None => profile.1.clone(),
    };
    let recognized = cache.and_then(|cache| {
        crate::catalog::recognize(cache, id, literal.as_deref(), written_catalog.as_deref())
    });
    if written_catalog.is_none()
        && profile == (None, None)
        && let Some(found) = &recognized
    {
        profile = super::profile(&found.provider);
    }
    let base_url = written_url
        .or_else(|| profile.1.clone().map(Address::Literal))
        .or_else(|| recognized.as_ref()?.api.clone().map(Address::Literal))
        .ok_or_else(|| {
            format!("provider {id:?} needs base_url: it matches nothing in the catalog")
        })?;
    let driver = text(&["driver"])
        .as_deref()
        .and_then(Driver::parse)
        .or(profile.0)
        .or_else(|| {
            recognized
                .as_ref()?
                .npm
                .as_deref()
                .and_then(super::npm_driver)
        })
        .unwrap_or_default();
    let key = text(&["key"])
        .filter(|_| super::literal_key_allowed(id))
        .map(KeyRef::Literal)
        .or_else(|| text(&["key", "secret"]).map(KeyRef::Secret))
        .or_else(|| text(&["key", "env"]).map(KeyRef::Env));
    Ok(Found {
        driver,
        base_url,
        key,
        recognized: recognized.map(|found| found.provider),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_profiled_and_missing_providers() {
        let doc = toml::parse(
            "[providers.relay]\nbase_url = { env = \"RELAY_URL\" }\nkey = { secret = \"relay\" }\n\
             [providers.deepseek]\nkey = { env = \"DEEPSEEK_API_KEY\" }\n\
             [providers.mine]\ndriver = \"anthropic\"\nbase_url = \"http://127.0.0.1:9\"\nkey = \"sk-x\"\n\
             [providers.lost]\nname = \"x\"\n",
        )
        .unwrap();
        let relay = find(None, &doc, "relay").unwrap();
        assert_eq!(relay.base_url, Address::Env("RELAY_URL".into()));
        assert_eq!(relay.key, Some(KeyRef::Secret("relay".into())));
        assert_eq!(relay.driver, Driver::Chat, "推不出的照 openai-chat");
        let deepseek = find(None, &doc, "deepseek").unwrap();
        assert!(matches!(deepseek.base_url, Address::Literal(ref url) if url.contains("deepseek")));
        let mine = find(None, &doc, "mine").unwrap();
        assert_eq!(mine.driver, Driver::Anthropic);
        assert!(!format!("{mine:?}").contains("sk-x"));
        assert!(
            find(None, &doc, "lost")
                .unwrap_err()
                .contains("needs base_url")
        );
        assert_eq!(
            find(None, &doc, "nope").unwrap_err(),
            "no provider \"nope\""
        );
    }
}
