//! 出厂的档案（`resources/models/profiles.toml`）里各家不一样的几处（2026-11-27 帮手三十九，照 litemiyu
//! `lm-kernel/src/models/profile.rs` 的 `CompatSpec`、`models/provider.rs` 的 `provider`、`for_model`；帮手四十三补头和占位工具）：
//! 这一家的 `compat`、`headers`、`placeholder_tools`，和模型目录里这个模型的 `interleaved`。
//!
//! OpenAI Chat 这一种接口才有的两样（会改请求的形状）：
//!
//! - `toggle`：思考强度是 `on`、`off` 时在顶层写 `"<field>":<on 或 off>`（DeepSeek 的 `"thinking":{"type":"enabled"}`），
//!   这一家也就算「能照开关关思考」（目录里有开关的，档位多出 `off`）；没有的 `off` 写 `"reasoning_effort":"none"`。
//! - 思考怎么回传（`reasoning`）：档案写了 `{ replay, always }` 的照它；档案没写、目录说这个模型交错思考（`interleaved`）的，照
//!   目录写的字段、没有思考的也写（同旧程序 `for_model`）；都没有的照来路回传（[`Replay::Echo`]：回答里记着思考从哪一格来的）。
//!
//! 三种接口都有的两样（帮手四十三，同旧程序：头挂在端点上、占位工具补在统一的请求上）：
//!
//! - `headers`：请求另带的头，值是模板（[`super::headers`]），照会话换好；同名的盖掉自带的（opencode 的 `User-Agent`）。
//! - `placeholder_tools`：工具说明里缺这几件时补同名的占位（说明是 `resources/core/drivers/placeholder-tool.txt` 那一句），补了的照
//!   名字排（[`with_placeholders`]）。
//!
//! OpenAI Chat 还有一样 `continuation`（DeepSeek：回答写一半断了，接着请求时不带「回复被截断」那一句，半截那条 assistant 加
//! `"prefix":true`、发到 `/beta/chat/completions`，`turn/continuing.rs`）。
//!
//! 没搬的：`output_limit`（出厂的档案里没有一家写它，旧程序实际一律写 `max_tokens`）、
//! `stream_usage`（出厂没有一家关掉）、`image_tokens`（只影响估用量）。

use std::path::Path;

use crate::drivers::Driver;
use crate::setup::Model;
use crate::toml;

/// 思考怎么写回请求里的 assistant。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Replay {
    /// 照来路：记着思考的写回 `reasoning_content`（旧程序的 `Echo`）。
    #[default]
    Echo,
    /// 不回传（档案写 `"drop"`）。
    Drop,
    /// 写进这个字段；`always` 的没有思考也写空串（DeepSeek 要每条 assistant 都带）。
    Field { field: &'static str, always: bool },
}

/// 开关思考的字段：顶层的名字，开、关各写什么（JSON 的原文）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toggle {
    pub field: String,
    pub on: String,
    pub off: String,
}

/// 这一家、这个模型的几处不一样：`toggle`、`replay`、`continuation` 只有 OpenAI Chat 有（别的接口是默认的），`headers`、`placeholders` 三种接口都有。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Compat {
    pub toggle: Option<Toggle>,
    pub replay: Replay,
    /// 另带的头：名字、模板（还没换），照名字排。
    pub headers: Vec<(String, String)>,
    /// 工具说明里缺了要补占位的几件。
    pub placeholders: Vec<String>,
    /// 回答写一半断了、接着请求时怎么接着写（DeepSeek：`prefix`，[`Continuation`]）；没有的照「回复被截断」那一句接着说。
    pub continuation: Option<Continuation>,
}

/// 接着写（同旧程序 `Continuation::Prefix`）：不发最后那句「回复被截断」，半截那条 assistant 加上 `"<field>":true`，发到 `path`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Continuation {
    /// `prefix`（DeepSeek、Mistral）或者 `partial`（Kimi、通义）。
    pub field: &'static str,
    /// 这一次发到供应商地址后面的哪一截。
    pub path: String,
}

/// 照档案 `doc` 里 `key` 这一家（[`key_of`]）、走的接口 `driver`、目录里这个模型的 `interleaved` 定。
pub fn of(doc: &toml::Doc, key: &str, driver: Driver, interleaved: Option<&str>) -> Compat {
    let mut compat = match driver {
        Driver::Chat => from_profile(doc, key, interleaved),
        _ => Compat::default(),
    };
    compat.headers = headers_of(doc, key);
    compat.placeholders = placeholders_of(doc, key);
    compat
}

/// 照哪一家的档案：配置写了 `catalog` 的照它，没写的照编号；编号对不上档案、又没写 `catalog` 的，照模型目录认出来的那一家（同旧程序
/// `provider` 的 `recognized_profile`）。
pub(super) fn key_of(cache: &Path, model: &Model, doc: &toml::Doc) -> String {
    let mut key = model
        .catalog
        .clone()
        .unwrap_or_else(|| model.provider.clone());
    if model.catalog.is_none()
        && !known(doc, &key)
        && let Some(found) =
            crate::catalog::recognize(cache, &model.provider, Some(&model.base_url), None)
    {
        key = found.provider;
    }
    key
}

/// 档案里有没有 `key` 这一家。
pub(super) fn known(doc: &toml::Doc, key: &str) -> bool {
    doc.entries
        .iter()
        .any(|(p, _)| p.len() > 2 && p[0] == "providers" && p[1] == key)
}

/// 档案里 `key` 这一家另带的头（模板写得不对的那一个不带，同旧程序读档案时挑掉；出厂的每一条都查得过，测试
/// `every_profile_header_passes_the_check` 守着），照名字排。配置里手写的（施工 PH-1）不在这里，在 [`super::headers::with_written`] 并进来。
fn headers_of(doc: &toml::Doc, key: &str) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = doc
        .entries
        .iter()
        .filter_map(|(p, v)| match (p.as_slice(), v) {
            ([top, k, h, name], toml::Value::Str(template))
                if top == "providers" && k == key && h == "headers" =>
            {
                super::headers::check(template)
                    .is_ok()
                    .then(|| (name.clone(), template.clone()))
            }
            _ => None,
        })
        .collect();
    found.sort();
    found
}

/// 档案里 `key` 这一家要补占位的几件工具。
fn placeholders_of(doc: &toml::Doc, key: &str) -> Vec<String> {
    match doc.get(&["providers", key, "placeholder_tools"]) {
        Some(toml::Value::Array(items)) => items
            .iter()
            .filter_map(|v| match v {
                toml::Value::Str(s) => Some(s.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// 占位工具那一句说明。
const PLACEHOLDER: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/core/drivers/placeholder-tool.txt"
));

/// 工具说明（OpenAI Chat 的写法的数组）里缺 `names` 里的哪几件补哪几件（同旧程序 `route/placeholder.rs`）：参数是空对象，说明是
/// [`PLACEHOLDER`]（带着末尾的换行，同旧程序会话里补的那一份）；补了的整个数组照名字排。一件都不缺的交回 `None`（原样不动）。
pub fn with_placeholders(tools: &str, names: &[String]) -> Option<String> {
    let mut items: Vec<(String, String)> = Vec::new();
    lm2_json::raw::elements(tools.as_bytes(), &mut |raw| {
        let text = std::str::from_utf8(raw).unwrap_or_default().to_owned();
        let name = text
            .split_once("\"name\":\"")
            .and_then(|(_, rest)| rest.split_once('"'))
            .map_or_else(String::new, |(name, _)| name.to_owned());
        items.push((name, text));
        Ok(())
    })
    .ok()?;
    let missing: Vec<&String> = names
        .iter()
        .filter(|n| !items.iter().any(|(have, _)| have == *n))
        .collect();
    if missing.is_empty() {
        return None;
    }
    for name in missing {
        let mut text = Vec::new();
        let mut w = lm2_json::Writer::new(&mut text);
        let _ = (|| -> std::io::Result<()> {
            w.begin_object()?;
            w.key("type")?;
            w.string("function")?;
            w.key("function")?;
            w.begin_object()?;
            w.key("name")?;
            w.string(name)?;
            w.key("description")?;
            w.string(PLACEHOLDER)?;
            w.key("parameters")?;
            w.raw(r#"{"type":"object","properties":{}}"#)?;
            w.end_object()?;
            w.end_object()
        })();
        items.push((name.clone(), String::from_utf8_lossy(&text).into_owned()));
    }
    items.sort_by(|a, b| a.0.cmp(&b.0));
    let joined: Vec<&str> = items.iter().map(|(_, t)| t.as_str()).collect();
    Some(format!("[{}]", joined.join(",")))
}

/// 照档案 `doc` 里 `key` 这一家的 `compat` 定（[`of`] 拿出厂的档案调，测试拿写好的）。
fn from_profile(doc: &toml::Doc, key: &str, interleaved: Option<&str>) -> Compat {
    let at = |rest: &[&'static str]| -> Vec<&str> {
        let mut path = vec!["providers", key, "compat"];
        path.extend_from_slice(rest);
        path
    };
    let toggle = doc.str(&at(&["toggle", "field"])).and_then(|field| {
        Some(Toggle {
            field: field.to_owned(),
            on: json(doc, &at(&["toggle", "on"]))?,
            off: json(doc, &at(&["toggle", "off"]))?,
        })
    });
    let field = |name: &str| match name {
        "reasoning_content" => Some("reasoning_content"),
        "reasoning" => Some("reasoning"),
        _ => None,
    };
    let replay = match (
        doc.get(&at(&["reasoning"])),
        doc.str(&at(&["reasoning", "replay"])),
    ) {
        (Some(toml::Value::Str(word)), _) if word == "drop" => Replay::Drop,
        (_, Some(name)) => field(name).map_or(Replay::Echo, |field| Replay::Field {
            field,
            always: matches!(
                doc.get(&at(&["reasoning", "always"])),
                Some(toml::Value::Bool(true))
            ),
        }),
        _ => interleaved
            .and_then(field)
            .map_or(Replay::Echo, |field| Replay::Field {
                field,
                always: true,
            }),
    };
    // `"none"` 和写得不对的都是没有（同旧程序 `ContinuationSpec`：`field` 只认 `prefix`、`partial`）。
    let continuation = doc
        .str(&at(&["continuation", "field"]))
        .and_then(|field| match field {
            "prefix" => Some("prefix"),
            "partial" => Some("partial"),
            _ => None,
        })
        .zip(doc.str(&at(&["continuation", "path"])))
        .map(|(field, path)| Continuation {
            field,
            path: path.to_owned(),
        });
    Compat {
        toggle,
        replay,
        continuation,
        ..Compat::default()
    }
}

/// `path` 下面那一张表写成 JSON（键照字母排，同旧程序经 serde_json 写出来的）；只认字符串、整数、真假和套着的表。
fn json(doc: &toml::Doc, path: &[&str]) -> Option<String> {
    let mut out = Vec::new();
    write(doc, path, &mut lm2_json::Writer::new(&mut out))?;
    String::from_utf8(out).ok()
}

fn write(doc: &toml::Doc, path: &[&str], w: &mut lm2_json::Writer<'_>) -> Option<()> {
    if let Some(value) = doc.get(path) {
        return match value {
            toml::Value::Str(s) => w.string(s).ok(),
            toml::Value::Int(i) => w.i64(*i).ok(),
            toml::Value::Bool(b) => w.bool(*b).ok(),
            _ => None,
        };
    }
    let mut keys: Vec<&str> = doc
        .entries
        .iter()
        .filter(|(p, _)| p.len() > path.len() && p.iter().zip(path).all(|(a, b)| a == b))
        .map(|(p, _)| p[path.len()].as_str())
        .collect();
    if keys.is_empty() {
        return None;
    }
    keys.sort_unstable();
    keys.dedup();
    w.begin_object().ok()?;
    for key in keys {
        w.key(key).ok()?;
        let mut deeper = path.to_vec();
        deeper.push(key);
        write(doc, &deeper, w)?;
    }
    w.end_object().ok()
}

#[cfg(test)]
mod tests {
    use super::{Compat, Continuation, Replay, Toggle, from_profile};

    #[test]
    fn deepseek_toggles_thinking_and_always_replays_reasoning() {
        let doc = super::super::profiles();
        assert_eq!(
            from_profile(&doc, "deepseek", None),
            Compat {
                toggle: Some(Toggle {
                    field: "thinking".into(),
                    on: r#"{"type":"enabled"}"#.into(),
                    off: r#"{"type":"disabled"}"#.into(),
                }),
                replay: Replay::Field {
                    field: "reasoning_content",
                    always: true
                },
                continuation: Some(Continuation {
                    field: "prefix",
                    path: "/beta/chat/completions".into(),
                }),
                ..Compat::default()
            }
        );
        assert_eq!(from_profile(&doc, "openrouter", None), Compat::default());
        assert_eq!(
            from_profile(&doc, "openrouter", Some("reasoning_content")).replay,
            Replay::Field {
                field: "reasoning_content",
                always: true
            },
            "目录说交错思考的照目录"
        );
        assert_eq!(
            from_profile(&doc, "deepseek", Some("reasoning")).replay,
            Replay::Field {
                field: "reasoning_content",
                always: true
            },
            "档案写了的照档案"
        );
        assert_eq!(
            from_profile(&doc, "nobody", Some("weird")).replay,
            Replay::Echo
        );
    }

    #[test]
    fn other_written_forms() {
        let doc = crate::toml::parse(
            "[providers.a]\ncompat = { reasoning = \"drop\" }\n[providers.b]\ncompat = { reasoning = { replay = \"reasoning\", always = false }, toggle = { field = \"t\", on = { b = 1, a = { c = true } }, off = \"no\" } }\n",
        )
        .unwrap();
        assert_eq!(
            from_profile(&doc, "a", Some("reasoning_content")).replay,
            Replay::Drop
        );
        let b = from_profile(&doc, "b", None);
        assert_eq!(
            b.replay,
            Replay::Field {
                field: "reasoning",
                always: false
            }
        );
        let toggle = b.toggle.expect("有开关");
        assert_eq!(toggle.on, r#"{"a":{"c":true},"b":1}"#);
        assert_eq!(toggle.off, r#""no""#);
    }

    /// 档案的头、占位工具（2026-11-27 帮手四十三，照出厂的档案）：三种接口都带；补占位的照名字排，一件不缺的不动。
    #[test]
    fn opencode_headers_and_placeholder_tools() {
        let doc = super::super::profiles();
        let oc = super::of(&doc, "opencode", crate::drivers::Driver::Anthropic, None);
        let names: Vec<&str> = oc.headers.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            names,
            [
                "User-Agent",
                "x-opencode-client",
                "x-opencode-project",
                "x-opencode-session"
            ]
        );
        assert_eq!(oc.placeholders, ["read", "shell"]);
        let go = super::of(&doc, "opencode-go", crate::drivers::Driver::Chat, None);
        assert_eq!(
            go.headers,
            [(
                "x-opencode-session".to_owned(),
                "ses_{session_digest}".to_owned()
            )]
        );
        assert!(go.placeholders.is_empty());
        let cc = super::of(&doc, "commandcode", crate::drivers::Driver::Chat, None);
        assert_eq!(
            cc.headers,
            [(
                "CommandCode-Session-Id".to_owned(),
                "ses_{session_digest}".to_owned()
            )]
        );
        assert!(cc.placeholders.is_empty());
        assert!(
            super::of(&doc, "deepseek", crate::drivers::Driver::Chat, None)
                .headers
                .is_empty()
        );
        let names = ["read".to_owned(), "shell".to_owned()];
        assert_eq!(
            super::with_placeholders("[]", &names)
                .expect("补了")
                .matches("\"name\"")
                .count(),
            2
        );
        let some = r#"[{"type":"function","function":{"name":"edit","description":"e","parameters":{}}},{"type":"function","function":{"name":"read","description":"r","parameters":{}}}]"#;
        let filled = super::with_placeholders(some, &names).expect("补了 shell");
        let at = |n: &str| filled.find(&format!("\"name\":\"{n}\"")).expect("有");
        assert!(
            at("edit") < at("read") && at("read") < at("shell"),
            "{filled}"
        );
        assert!(filled.contains(r#""parameters":{"type":"object","properties":{}}"#));
        assert_eq!(
            super::with_placeholders(&filled, &names),
            None,
            "不缺的不动"
        );
    }
}
