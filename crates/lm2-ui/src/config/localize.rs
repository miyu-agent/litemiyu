//! 写了几种语言的资源（蓝图 `tui.md`「界面语言」）：界面上的字一种语言一份（`text/<代码>.json`），命令的说明、运行状态行
//! 的词在同一份 JSON 里每种语言各写一份，读的时候挑界面语言那一种，读出来和只写一种的一样。

use super::parts::Parts;
use crate::json::FromJson;

use crate::language::{Language, LanguageTable};

/// 每种语言界面上的字和它最外层的目录（`build.rs` 的 `index`），编译时带进来。加一种语言在这里加一行，代码和
/// `languages.json` 的对得上（测试查）。
pub(super) const PARTS: &[(&str, Parts)] = &[
    (
        "zh",
        Parts::new(
            "text/zh.json",
            tui_json!("text/zh.json"),
            include_bytes!(concat!(env!("OUT_DIR"), "/tui/text/zh.index")),
        ),
    ),
    (
        "en",
        Parts::new(
            "text/en.json",
            tui_json!("text/en.json"),
            include_bytes!(concat!(env!("OUT_DIR"), "/tui/text/en.index")),
        ),
    ),
];

/// `language` 那一份界面上的字（分好段的原文，[`Parts`]）。
///
/// # Errors
///
/// 这种语言没编进来。
pub(super) fn text(language: &Language) -> Result<Parts, String> {
    let code = language.code();
    PARTS
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, parts)| *parts)
        .ok_or_else(|| {
            format!("resources/text/{code}.json 没编进来（config/localize.rs 的 PARTS）")
        })
}

/// 写了几种语言的（只拿表里的语言代码做键的一格）挑 `language` 那一种，再照 `T` 读（命令的说明、运行状态行的词）。
pub(super) fn localized<T: FromJson>(
    name: &str,
    json: &str,
    language: &Language,
    table: &LanguageTable,
) -> Result<T, String> {
    let mut value: crate::json::Value =
        crate::json::from_str(json).map_err(|e| format!("resources/{name} 读不懂：{e}"))?;
    pick(&mut value, language.code(), table);
    crate::json::from_value(value).map_err(|e| format!("resources/{name} 读不懂：{e}"))
}

/// 一层层找只拿语言代码做键的对象，换成 `code` 那一种（没写的退回表里退回的那种）。
fn pick(value: &mut crate::json::Value, code: &str, table: &LanguageTable) {
    match value {
        crate::json::Value::Object(map) if is_localized(map, table) => {
            let chosen = map.get(code).or_else(|| map.get(&table.fallback)).cloned();
            if let Some(chosen) = chosen {
                *value = chosen;
            }
        }
        crate::json::Value::Object(map) => map.values_mut().for_each(|v| pick(v, code, table)),
        crate::json::Value::Array(list) => list.iter_mut().for_each(|v| pick(v, code, table)),
        _ => {}
    }
}

/// 只拿表里的语言代码做键。
fn is_localized(map: &crate::json::Map<String, crate::json::Value>, table: &LanguageTable) -> bool {
    let codes = table.codes();
    !map.is_empty() && map.keys().all(|k| codes.contains(&k.as_str()))
}

#[cfg(test)]
mod tests {
    use super::{PARTS, is_localized};
    use crate::config::Config;
    use crate::language::LanguageTable;

    fn keys(v: &crate::json::Value, at: &str, out: &mut Vec<String>) {
        if let Some(map) = v.as_object() {
            for (k, v) in map {
                let here = format!("{at}/{k}");
                out.push(here.clone());
                keys(v, &here, out);
            }
        }
    }

    fn tree(json: &str) -> Vec<String> {
        let mut out = Vec::new();
        keys(&crate::json::from_str(json).unwrap(), "", &mut out);
        out.sort();
        out
    }

    #[test]
    fn every_language_in_the_table_is_built_in_with_the_same_keys() {
        // 2026-09-30 项目主人定做英文界面，同一天加日文：每份界面文字的格一模一样。
        let table = LanguageTable::builtin().unwrap();
        let built: Vec<&str> = PARTS.iter().map(|(c, _)| *c).collect();
        assert_eq!(built, table.codes(), "表里的和编进来的对得上");
        let zh = tree(PARTS[0].1.json);
        for (code, parts) in PARTS {
            assert_eq!(tree(parts.json), zh, "text/{code}.json 的格和中文的不一样");
        }
    }

    #[test]
    fn every_localized_entry_is_written_in_every_language() {
        // 命令的说明、运行状态行的词：每处每种语言都写了，少写的当场报（加一种语言时漏了哪处一眼看得到）。
        let table = LanguageTable::builtin().unwrap();
        fn walk(
            v: &crate::json::Value,
            at: &str,
            table: &LanguageTable,
            missing: &mut Vec<String>,
        ) {
            match v {
                crate::json::Value::Object(map) if map.contains_key("zh") => {
                    assert!(is_localized(map, table), "{at} 有不在表里的键");
                    for code in table.codes() {
                        if !map.contains_key(code) {
                            missing.push(format!("{at}/{code}"));
                        }
                    }
                }
                crate::json::Value::Object(map) => {
                    for (k, v) in map {
                        walk(v, &format!("{at}/{k}"), table, missing);
                    }
                }
                crate::json::Value::Array(list) => {
                    for (i, v) in list.iter().enumerate() {
                        walk(v, &format!("{at}/{i}"), table, missing);
                    }
                }
                _ => {}
            }
        }
        let mut missing = Vec::new();
        for (name, json) in [
            (
                "commands.json",
                include_str!("../../../../resources/tui/commands.json"),
            ),
            (
                "pulse.json",
                include_str!("../../../../resources/tui/pulse.json"),
            ),
        ] {
            walk(
                &crate::json::from_str(json).unwrap(),
                name,
                &table,
                &mut missing,
            );
        }
        assert!(missing.is_empty(), "没写的：{missing:?}");
    }

    #[test]
    fn each_language_picks_its_own_words() {
        let table = LanguageTable::builtin().unwrap();
        let en = Config::load(&table.find("en").unwrap(), true).unwrap();
        let clear = en
            .commands
            .commands
            .iter()
            .find(|c| c.name == "clear")
            .unwrap();
        assert!(clear.summary.starts_with("Clear"), "{}", clear.summary);
        assert!(
            en.pulse.tiers[0].words.iter().all(|w| w.is_ascii()),
            "英文的词"
        );
        let zh = Config::load(&table.find("zh").unwrap(), true).unwrap();
        assert!(
            zh.commands
                .commands
                .iter()
                .any(|c| c.summary.contains("清空"))
        );
    }
}
