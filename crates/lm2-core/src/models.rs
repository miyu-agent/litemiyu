//! 模型的资料（阶段 2 块四：T16、T19、T21；照 litemiyu 02f0b081 的 `lm-kernel/src/models/` 里界面和请求用到的那几样）：
//!
//! - 配置里有哪几家、每家写了哪些模型（[`providers`]、[`written_models`]），key 写了没有、取不取得到（[`key`]：字面的、
//!   `{ env = … }`、`{ secret = … }`）。
//! - 出厂的档案（`resources/models/profiles.toml`，[`profile`]）：配置里没写驱动、地址的照它推；模型目录里 AI SDK 的包名照它的
//!   `[npm]` 推驱动（[`npm_driver`]）。
//! - 一个模型这时的资料（[`facts`]）：配置里写了的照配置，没写的照模型目录（[`crate::catalog`]）：窗口、最大输出、看不看得了图、
//!   思考强度有哪几档、默认的那一档、价格（本机的服务照 0 算）、走哪种接口。

use std::path::Path;

use crate::drivers::Driver;
use crate::setup::{Model, Paths, Price};
use crate::{catalog, toml};

mod added;
mod compat;
mod find;
pub mod headers;
pub mod learned;
pub mod levels;
pub use added::{added_models, reported};
pub use compat::{Compat, Continuation, Replay, Toggle, with_placeholders};
pub use find::{Address, Found, KeyRef, find};

const PROFILES: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/models/profiles.toml"
));

fn profiles() -> toml::Doc {
    // 编进程序的档案读不懂的只有改坏了 resources（门禁的指纹守着）：当没有。
    toml::parse(PROFILES).unwrap_or_default()
}

/// 档案里这一家写的驱动、地址。
pub fn profile(provider: &str) -> (Option<Driver>, Option<String>) {
    let doc = profiles();
    (
        doc.str(&["providers", provider, "driver"])
            .and_then(Driver::parse),
        doc.str(&["providers", provider, "base_url"])
            .map(str::to_owned),
    )
}

/// 档案里另配的头（名字、模板，[`headers`]）：照编号 `id`，档案里没有这一家的照 `recognized`（目录认出来的那一家）。试连接用
/// （[`crate::probe::Target::headers`]）。
pub fn profile_headers(id: &str, recognized: Option<&str>) -> Vec<(String, String)> {
    let doc = profiles();
    let key = match (compat::known(&doc, id), recognized) {
        (false, Some(r)) => r,
        _ => id,
    };
    compat::of(&doc, key, Driver::Responses, None).headers
}

/// 模型目录里的包名照档案的 `[npm]` 推驱动。
pub fn npm_driver(npm: &str) -> Option<Driver> {
    profiles().str(&["npm", npm]).and_then(Driver::parse)
}

/// 配置里写了的几家，照编号排好（同旧程序 `provider::configured`）。
pub fn providers(doc: &toml::Doc) -> Vec<String> {
    let mut ids: Vec<String> = doc
        .entries
        .iter()
        .filter_map(|(path, _)| match path.as_slice() {
            [top, id, ..] if top == "providers" => Some(id.clone()),
            _ => None,
        })
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// 配置里给 `id` 这一家写了资料的模型（`[providers.<id>.models."<模型>"]` 下面有格的），照名字排好。
pub fn written_models(doc: &toml::Doc, id: &str) -> Vec<String> {
    let mut names: Vec<String> = doc
        .entries
        .iter()
        .filter_map(|(path, _)| match path.as_slice() {
            [top, p, models, name, _, ..]
                if top == "providers" && p == id && models == "models" =>
            {
                Some(name.clone())
            }
            _ => None,
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

/// 一家的 key。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Key {
    /// 配置里写了 key。
    pub written: bool,
    /// 取到的值（写了、取不到、取到空的都是 `None`）。
    pub value: Option<String>,
}

/// 照配置取 `id` 这一家的 key：`{ env = "…" }` 照环境变量；`{ secret = "…" }` 照 `secrets.toml` 里平铺的 `名字 = "值"`。
/// 直接写成明文的（`key = "sk-…"`）同旧程序当写错、不认（照没写 key 发，界面的「已忽略」里列它），只有应急模式自己拼的那一家
/// （[`literal_key_allowed`]）照写的。
pub fn key(paths: &Paths, doc: &toml::Doc, id: &str) -> Key {
    let value = |v: Option<String>| v.filter(|v| !v.is_empty());
    if let Some(toml::Value::Str(s)) = doc.get(&["providers", id, "key"])
        && literal_key_allowed(id)
    {
        return Key {
            written: true,
            value: value(Some(s.clone())),
        };
    }
    if let Some(name) = doc.str(&["providers", id, "key", "env"]) {
        return Key {
            written: true,
            value: value(std::env::var(name).ok()),
        };
    }
    if let Some(name) = doc.str(&["providers", id, "key", "secret"]) {
        return Key {
            written: true,
            value: value(crate::secrets::get(paths, name)),
        };
    }
    Key::default()
}

/// 配置里直接写明文 key 认不认：旧程序的密钥只走 `secrets.toml` 和环境变量（`lm-kernel/src/config/secret.rs`），明文的当类型
/// 不对丢掉。只有应急模式照环境变量 `LITEMIYU_RESCUE_API_KEY` 拼进这一次运行的配置里的那一家（[`crate::rescue::PROVIDER`]）照写的。
pub fn literal_key_allowed(id: &str) -> bool {
    crate::rescue::on() && id == crate::rescue::PROVIDER
}

/// 地址在本机（同旧程序 `provider::on_this_machine`）：`127.0.0.1`、`localhost`、`::1`，不分大小写。
pub fn on_this_machine(base_url: &str) -> bool {
    let rest = base_url
        .split_once("://")
        .map_or(base_url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = match authority.strip_prefix('[') {
        Some(inside) => inside.split(']').next().unwrap_or_default(),
        None => authority.split(':').next().unwrap_or_default(),
    };
    ["127.0.0.1", "localhost", "::1"]
        .iter()
        .any(|local| host.eq_ignore_ascii_case(local))
}

/// 照配置里的这一家、这个模型查目录的那几样。
pub fn query(model: &Model) -> catalog::Query<'_> {
    catalog::Query {
        provider: &model.provider,
        model: &model.name,
        provider_catalog: model.catalog.as_deref(),
        model_catalog: model.model_catalog.as_deref(),
        base_url: Some(&model.base_url),
    }
}

/// 模型目录里认出的 `id` 这一家列的模型（`/model` 在供应商报不出列表时也列它们）。
pub fn catalog_models(paths: &Paths, doc: &toml::Doc, id: &str) -> Vec<String> {
    catalog_models_known(paths, doc, id).unwrap_or_default()
}

/// 同 [`catalog_models`]；本地答不了的（没有目录、认出的那一家的资料没落盘）是 `None`（2026-12-01 帮手一百一十八：`/model` 照它
/// 决定要不要在后台补取）。
pub fn catalog_models_known(paths: &Paths, doc: &toml::Doc, id: &str) -> Option<Vec<String>> {
    let base_url = doc.str(&["providers", id, "base_url"]);
    let q = catalog::Query {
        provider: id,
        model: "",
        provider_catalog: doc.str(&["providers", id, "catalog"]),
        model_catalog: None,
        base_url,
    };
    catalog::provider_models_known(&paths.cache, &q)
}

/// 一个模型这时的资料。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub driver: Driver,
    pub window: Option<u64>,
    pub max_output: Option<u64>,
    /// 看得了图。
    pub sees: bool,
    /// 思考强度有哪几档（规整过，[`levels`]）。
    pub levels: Vec<String>,
    /// 配置里写的默认那一档（在档位里的）。
    pub effort: Option<String>,
    pub price: Option<Price>,
    /// 这一次请求带的温度（同旧程序 `models/temperature.rs` 的 `usable`）：配置里写的；模型目录说这个模型不收温度的、超过它走的
    /// 驱动的上限（Anthropic 是 1，别的是 2）的不带。
    pub temperature: Option<f64>,
    /// OpenAI Chat 各家不一样的几处（[`compat::of`]：档案的开关思考、思考怎么写回）。
    pub compat: Compat,
}

/// 驱动收的温度的上限（同旧程序 `temperature::ceiling`）：Anthropic 的消息接口只收 0 到 1，另两种收 0 到 2。
fn temperature_ceiling(driver: Driver) -> f64 {
    match driver {
        Driver::Anthropic => 1.0,
        _ => 2.0,
    }
}

/// 规整一串档位名（同旧程序 `effort::levels`）：`none`、`disabled` 读成 `off`，重复的只留第一个。
pub fn levels(names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(names.len());
    for name in names {
        let name = match name.as_str() {
            "none" | "disabled" => "off",
            other => other,
        };
        if !out.iter().any(|seen| seen == name) {
            out.push(name.to_owned());
        }
    }
    out
}

/// 一次请求用的思考强度（同旧程序 `effort::held`）：会话定的、这个模型有的那一档（`levels` 里的）；不然照配置的默认；都
/// 没有的不写。发请求的（`turn::Conn::effort`）和界面写在底栏上的（还没开会话时照接下来要开的那个模型算）都照它。
pub fn held<'a>(
    levels: &[String],
    session: Option<&'a str>,
    default: Option<&'a str>,
) -> Option<&'a str> {
    session
        .filter(|e| levels.iter().any(|l| l == e))
        .or(default)
}

/// 照配置、模型目录（缓存在 `cache` 下）算 `model` 这时的资料。
pub fn facts(cache: &Path, model: &Model) -> Facts {
    let info = catalog::lookup(cache, &query(model));
    let local = model
        .local
        .unwrap_or_else(|| on_this_machine(&model.base_url));
    // 照哪一家的档案（写了 `catalog` 的照它，编号对不上档案的照目录认出来的那一家，同旧程序 `provider::provider`）。
    let doc = profiles();
    let key = compat::key_of(cache, model, &doc);
    let profile = doc
        .str(&["providers", &key, "driver"])
        .and_then(Driver::parse);
    let driver = model
        .driver
        .or(profile)
        .or_else(|| info.as_ref()?.npm.as_deref().and_then(npm_driver))
        .unwrap_or_default();
    let compat = compat::of(
        &doc,
        &key,
        driver,
        info.as_ref().and_then(|i| i.interleaved.as_deref()),
    );
    // 这一家能照开关关思考：Anthropic 的接口自带，OpenAI Chat 要档案写了开关（同旧程序 `Provider::switchable`）。
    let switchable = driver == Driver::Anthropic || compat.toggle.is_some();
    let mut levels = match (&model.reasoning, &info) {
        (Some(written), _) => levels(written),
        (None, Some(info)) => levels(&catalog::levels(info, switchable)),
        (None, None) => Vec::new(),
    };
    // 配置写了默认的那一档、没写有哪几档、目录也没给的，照接口的常见几档（CT-9k，`levels.rs`）。
    if levels.is_empty() && model.reasoning.is_none() && model.effort.is_some() {
        levels = levels::common(driver, levels::is_deepseek(&key, &model.name), switchable);
    }
    let effort = model
        .effort
        .clone()
        .or_else(|| info.as_ref()?.effort.clone())
        .filter(|e| levels.iter().any(|l| l == e));
    let inputs = match &model.inputs {
        Some(written) => catalog::Inputs::of(written.iter().map(String::as_str)),
        None => info.as_ref().and_then(|i| i.inputs).unwrap_or_default(),
    };
    let sees = inputs.has("image");
    // 手写的价格整份照它（本机的服务也是，M-13：同旧程序 `facts/priced.rs`）；没写的本机的服务算 0、别的照模型目录。倍率照
    // 模型写的（M-12）。
    let price = match model.price.clone() {
        Some(written) => Some(written),
        None if local => Some(Price::free()),
        None => info.as_ref().and_then(|i| i.price.clone()),
    }
    .map(|mut price| {
        price.multiplier = model.price_multiplier.unwrap_or(1.0);
        price
    });
    Facts {
        driver,
        // 配置里写的、用出来的（`learned.json`）、模型目录的，先有的算（同旧程序 `facts`）。
        window: model
            .window
            .or(model.learned)
            .or(info.as_ref().and_then(|i| i.window)),
        max_output: model
            .max_output
            .or(info.as_ref().and_then(|i| i.max_output)),
        sees,
        levels,
        effort,
        price,
        temperature: model.temperature.filter(|&t| {
            info.as_ref().and_then(|i| i.temperature) != Some(false)
                && t <= temperature_ceiling(driver)
        }),
        compat,
    }
}

/// 列 `id` 这一家的模型（T20，同旧程序 `providers/probe.rs` 的列模型：`GET <地址>/models`，Anthropic 是 `/models?limit=1000`，
/// 带这一家的 key；回的是 `{"data":[{"id":…},…]}`）：等 `wait` 为止。流式读，只留模型名。
///
/// # Errors
///
/// 配置里没有这一家、推不出地址；连不上、不是 2xx、回的不是列表：原话。
pub fn list(
    paths: &Paths,
    doc: &toml::Doc,
    id: &str,
    wait: std::time::Duration,
) -> Result<Vec<String>, String> {
    let base = match doc.str(&["providers", id, "base_url"]) {
        Some(url) => url.to_owned(),
        None => profile(id)
            .1
            .ok_or_else(|| format!("provider {id} has no base_url"))?,
    };
    let driver = doc
        .str(&["providers", id, "driver"])
        .and_then(Driver::parse)
        .or(profile(id).0)
        .unwrap_or_default();
    let url = lm2_net::Url::parse(&base)
        .map_err(|e| e.to_string())?
        .join(driver.models_path());
    let mut headers = driver.auth(key(paths, doc, id).value.as_deref());
    headers.push(("User-Agent", crate::drivers::USER_AGENT.to_owned()));
    let headers: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let proxies = if on_this_machine(&base) {
        lm2_net::Proxies::none()
    } else {
        lm2_net::Proxies::from_env()
    };
    let client = lm2_net::Client::new(crate::setup::tls()?, proxies)
        .connect_timeout(wait)
        .read_timeout(wait);
    let request = lm2_net::Request {
        method: "GET",
        url: &url,
        headers: &headers,
        body: None,
    };
    let mut response = client
        // 跟跳转（C-405，同旧程序：取模型列表由 reqwest 照默认跟）。
        .send_following(request, &lm2_net::Cancel::new(), None)
        .map_err(|e| e.to_string())?;
    if response.status / 100 != 2 {
        return Err(format!("HTTP {}", response.status));
    }
    let mut names = Vec::new();
    let mut reader = std::io::BufReader::with_capacity(8 * 1024, &mut response);
    let mut r = lm2_json::Reader::new(&mut reader);
    let mut listed = false;
    r.object(&mut |k, r| {
        if k != "data" {
            return r.skip();
        }
        listed = true;
        r.array(&mut |r| {
            r.object(&mut |k, r| {
                if k == "id" {
                    names.push(r.string()?);
                    Ok(())
                } else {
                    r.skip()
                }
            })
        })
    })
    .map_err(|e| e.to_string())?;
    if !listed {
        return Err("the reply is not a model list".to_owned());
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 温度照驱动的上限查（同旧程序 `temperature::usable`）：Anthropic 收 0 到 1，另两种收 0 到 2，超过的不带。
    #[test]
    fn the_temperature_is_dropped_above_the_drivers_ceiling() {
        let cache = Path::new("/nonexistent-lm2-test-cache");
        let of = |driver, t| {
            let m = Model {
                provider: "p".into(),
                name: "m".into(),
                base_url: "http://127.0.0.1:9".into(),
                driver: Some(driver),
                temperature: Some(t),
                ..Model::default()
            };
            facts(cache, &m).temperature
        };
        assert_eq!(of(Driver::Anthropic, 1.0), Some(1.0));
        assert_eq!(of(Driver::Anthropic, 1.5), None);
        assert_eq!(of(Driver::Chat, 1.5), Some(1.5));
        assert_eq!(of(Driver::Responses, 2.0), Some(2.0));
    }

    #[test]
    fn profiles_and_npm_name_the_driver() {
        assert_eq!(profile("anthropic").0, Some(Driver::Anthropic));
        assert_eq!(
            profile("openai").1.as_deref(),
            Some("https://api.openai.com/v1")
        );
        assert_eq!(npm_driver("@ai-sdk/openai"), Some(Driver::Responses));
        assert_eq!(npm_driver("@ai-sdk/google"), None);
        assert!(on_this_machine("http://127.0.0.1:8080/v1"));
        assert!(on_this_machine("http://[::1]:1/"));
        assert!(!on_this_machine("https://api.deepseek.com"));
    }

    #[test]
    fn providers_and_models_come_from_the_config() {
        let doc = toml::parse(
            "[providers.b]\nbase_url = \"x\"\n[providers.a.models.\"m2\"]\nwindow = 1\n\
             [providers.a.models.\"m1\"]\nwindow = 2\n",
        )
        .expect("读得懂");
        assert_eq!(providers(&doc), ["a", "b"]);
        assert_eq!(written_models(&doc, "a"), ["m1", "m2"]);
        assert_eq!(
            levels(&["none".into(), "low".into(), "off".into()]),
            ["off", "low"]
        );
    }
}
