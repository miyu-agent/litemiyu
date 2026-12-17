//! 配置只写了默认的思考强度（`effort`）、没写有哪几档（`reasoning = [...]`）、模型目录也没给档位时照的常见几档（CT-9k，
//! 2026-12-15）。以前这时档位是空的，配置里写的那一档被当成「这个模型没有」丢掉，请求不带思考强度，`/effort` 也说没有可选的。
//!
//! 规则只看接口和是不是 DeepSeek：
//!
//! - DeepSeek 的模型（照 DeepSeek 官方的档案，或者模型名里有 `deepseek`）：`high`、`max`；
//! - 别的 Anthropic 消息接口：`low`、`medium`、`high`、`max`；
//! - 别的两种 OpenAI 接口（Chat、Responses）：`low`、`medium`、`high`。
//!
//! 这一家能照开关关思考的（Anthropic 的接口自带，OpenAI Chat 要档案写了开关），前面多一档 `off`，同目录里有开关的模型。
//! 配置写的那一档不在这几档里的，照原来「不是这个模型有的一档」办：当没写。

use crate::drivers::Driver;

/// 照接口 `driver`、是不是 DeepSeek（`deepseek`）、能不能照开关关思考（`switchable`）给的常见几档。
pub fn common(driver: Driver, deepseek: bool, switchable: bool) -> Vec<String> {
    let named: &[&str] = match (deepseek, driver) {
        (true, _) => &["high", "max"],
        (false, Driver::Anthropic) => &["low", "medium", "high", "max"],
        (false, Driver::Chat | Driver::Responses) => &["low", "medium", "high"],
    };
    let off = switchable.then_some("off");
    off.into_iter()
        .chain(named.iter().copied())
        .map(str::to_owned)
        .collect()
}

/// 是不是 DeepSeek 的模型：照的档案是 DeepSeek 官方的（`key`），或者模型名里有 `deepseek`（不分大小写，经别的服务转的也算）。
pub fn is_deepseek(key: &str, model: &str) -> bool {
    key == "deepseek" || model.to_ascii_lowercase().contains("deepseek")
}

/// 界面（配置界面的模型那一页）用：这一家编号 `provider`、配置里写的驱动 `written`、目录里的包名 `npm`，照 [`common`] 给常见几档。
/// 驱动照配置写的、档案的、包名推的，都没有的是 OpenAI Chat（同 [`super::facts`]）；不查模型目录认这一家是谁。
pub fn common_of(
    provider: &str,
    model: &str,
    written: Option<Driver>,
    npm: Option<&str>,
) -> Vec<String> {
    let doc = super::profiles();
    let driver = written
        .or_else(|| {
            doc.str(&["providers", provider, "driver"])
                .and_then(Driver::parse)
        })
        .or_else(|| npm.and_then(super::npm_driver))
        .unwrap_or_default();
    let compat = super::compat::of(&doc, provider, driver, None);
    let switchable = driver == Driver::Anthropic || compat.toggle.is_some();
    common(driver, is_deepseek(provider, model), switchable)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn each_driver_has_its_common_levels() {
        assert_eq!(
            common(Driver::Chat, false, false),
            names(&["low", "medium", "high"])
        );
        assert_eq!(
            common(Driver::Responses, false, false),
            names(&["low", "medium", "high"])
        );
        assert_eq!(
            common(Driver::Anthropic, false, true),
            names(&["off", "low", "medium", "high", "max"])
        );
        assert_eq!(
            common(Driver::Chat, true, true),
            names(&["off", "high", "max"])
        );
        assert_eq!(common(Driver::Chat, true, false), names(&["high", "max"]));
    }

    #[test]
    fn deepseek_is_known_by_its_profile_or_its_name() {
        assert!(is_deepseek("deepseek", "whatever"));
        assert!(is_deepseek("relay", "DeepSeek-V4-Flash"));
        assert!(is_deepseek("opencode-go", "deepseek-v4.1-flash"));
        assert!(!is_deepseek("openai", "gpt-5"));
    }

    /// 界面用的那一个照档案推驱动：DeepSeek 官方是 OpenAI Chat、有开关；Anthropic 自带开关；没写、档案里也没有的是 OpenAI Chat。
    #[test]
    fn the_settings_page_reads_the_driver_from_the_profile() {
        assert_eq!(
            common_of("deepseek", "deepseek-chat", None, None),
            names(&["off", "high", "max"])
        );
        assert_eq!(
            common_of("anthropic", "claude-x", None, None),
            names(&["off", "low", "medium", "high", "max"])
        );
        assert_eq!(
            common_of("mine", "m", None, None),
            names(&["low", "medium", "high"])
        );
        assert_eq!(
            common_of("mine", "m", Some(Driver::Responses), None),
            names(&["low", "medium", "high"])
        );
    }

    /// 照 [`super::super::facts`]：只写了 `effort` 的照常见几档、写的那一档用上；写了 `reasoning` 的（空的也算）照写的；
    /// 不在几档里的当没写；什么都没写的还是没有档位。
    #[test]
    fn facts_use_the_common_levels_only_when_effort_is_written_alone() {
        let cache = std::path::Path::new("/nonexistent-lm2-test-cache");
        let of = |name: &str, effort: Option<&str>, reasoning: Option<Vec<String>>| {
            let m = crate::setup::Model {
                provider: "relay".into(),
                name: name.into(),
                base_url: "http://127.0.0.1:9".into(),
                driver: Some(Driver::Chat),
                effort: effort.map(str::to_owned),
                reasoning,
                ..crate::setup::Model::default()
            };
            let f = super::super::facts(cache, &m);
            (f.levels, f.effort)
        };
        assert_eq!(
            of("m", Some("high"), None),
            (names(&["low", "medium", "high"]), Some("high".into()))
        );
        assert_eq!(
            of("DeepSeek-V4-Flash", Some("max"), None),
            (names(&["high", "max"]), Some("max".into()))
        );
        assert_eq!(
            of("m", Some("max"), None),
            (names(&["low", "medium", "high"]), None)
        );
        assert_eq!(of("m", Some("high"), Some(Vec::new())), (Vec::new(), None));
        assert_eq!(of("m", None, None), (Vec::new(), None));
    }
}
