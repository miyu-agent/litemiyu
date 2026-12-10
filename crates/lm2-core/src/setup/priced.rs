//! 配置里模型写的价格、倍率（`[providers.<家>.models."<模型>"]` 的 `price`、`price_multiplier`；照旧程序 `models/facts/priced.rs`，
//! 2026-11-28 帮手九十二补倍率，M-12）。

use super::Price;
use crate::toml;

/// 手写的价格：写了一项（只写了币种的也算）就整份照手写的，币种不写是美元；一项都没写的是 `None`（照模型目录、本机的服务算 0）。
pub(super) fn written(doc: &toml::Doc, provider: &str, name: &str) -> Option<Price> {
    let at = |what: &str| -> Option<f64> {
        match doc.get(&["providers", provider, "models", name, "price", what])? {
            toml::Value::Float(f) => Some(*f),
            toml::Value::Int(i) => Some(*i as f64),
            _ => None,
        }
    };
    let rates = crate::price::Rates {
        input: at("input"),
        output: at("output"),
        cache_read: at("cache_read"),
        cache_write: at("cache_write"),
    };
    let currency = doc.str(&["providers", provider, "models", name, "price", "currency"]);
    (rates != crate::price::Rates::default() || currency.is_some())
        .then(|| Price::of(rates, currency.unwrap_or(crate::price::USD)))
}

/// 倍率（同旧程序配置清单的 `kind: float [0, 1000]`：小数也收整数，有限、在 0 到 1000 之间的才算，别的照没写）。
pub(super) fn multiplier(value: Option<&toml::Value>) -> Option<f64> {
    let m = match value? {
        toml::Value::Float(f) => *f,
        toml::Value::Int(i) => *i as f64,
        _ => return None,
    };
    (m.is_finite() && (0.0..=1000.0).contains(&m)).then_some(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::Usage;
    use crate::setup::Model;

    const CONFIG: &str = "[providers.relay.models.\"m-1\"]\nprice = { input = 1000.0, output = 2000, currency = \"CNY\" }\n\
                          price_multiplier = 0.5\n\n[providers.relay.models.\"m-2\"]\nprice = { currency = \"EUR\" }\n\
                          price_multiplier = 5000\n";

    #[test]
    fn the_currency_and_the_multiplier_are_read() {
        let doc = toml::parse(CONFIG).expect("读得懂");
        let price = written(&doc, "relay", "m-1").expect("写了价格");
        assert_eq!(
            (price.currency.as_str(), price.rates.output),
            ("CNY", Some(2000.0))
        );
        let at =
            |model: &str| doc.get(&["providers", "relay", "models", model, "price_multiplier"]);
        assert_eq!(multiplier(at("m-1")), Some(0.5));
        assert_eq!(multiplier(at("m-2")), None, "超过 1000 的照没写");
        // 只写了币种的也算手写（整份照手写的：一项价都没有，算不出金额）。
        assert_eq!(
            written(&doc, "relay", "m-2").map(|p| p.currency),
            Some("EUR".to_owned())
        );
        assert_eq!(written(&doc, "relay", "m-3"), None);
    }

    /// M-12、M-13：本机地址的供应商手写了价格的照价格算（旧程序 `facts/priced.rs`），倍率乘上、币种照写的；没写价格的照 0。
    #[test]
    fn a_written_price_counts_on_this_machine_with_its_multiplier() {
        let cache = std::path::Path::new("/nonexistent-lm2-test-cache");
        let local = Model {
            provider: "p".into(),
            name: "本机的模型".into(),
            base_url: "http://127.0.0.1:9/v1".into(),
            price: Some(Price::of(
                crate::price::Rates {
                    input: Some(1000.0),
                    output: Some(2000.0),
                    ..crate::price::Rates::default()
                },
                "CNY",
            )),
            price_multiplier: Some(0.5),
            ..Model::default()
        };
        let price = crate::models::facts(cache, &local).price.expect("有价格");
        let spent = Usage {
            input: 120,
            output: 12,
            ..Usage::default()
        };
        let cost = price.charge(&spent).expect("算得出");
        assert!((cost - 0.072).abs() < 1e-9, "{cost}");
        assert_eq!(price.currency, "CNY");
        let bare = Model {
            price: None,
            price_multiplier: None,
            ..local
        };
        let free = crate::models::facts(cache, &bare)
            .price
            .expect("本机的照 0");
        assert_eq!(free.charge(&spent), Some(0.0));
    }
}
