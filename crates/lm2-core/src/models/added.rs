//! 手动加的模型（MM-1，2026-12-04 帮手一百三十九；项目主人定：手动加的模型在电脑上的模型列表里要列出来）。
//!
//! 报得出自己的模型列表的那一家只列它报的（LM-47、LM-50：配置里只写了资料、列表里没有的，多半是供应商已经下架的，不列）。
//! 人有意加的模型例外：设置页按 `n`（以后 Android 的 `models/add`）加的时候在那张表里写 `added = true`，带它的始终列，排在
//! 列表里的前面。没写 `added` 的（只写了资料的、旧的条目、手写没加这一行的）照 LM-50 不列。`/model`、设置页的「供应商和模型」、
//! ACP 的模型选项三处都照 [`reported`] 排。

use crate::toml;

/// `id` 这一家配置里标了 `added = true` 的模型，照名字排好。
pub fn added_models(doc: &toml::Doc, id: &str) -> Vec<String> {
    let mut names: Vec<String> = doc
        .entries
        .iter()
        .filter_map(|(path, value)| match (path.as_slice(), value) {
            ([top, p, models, name, leaf], toml::Value::Bool(true))
                if top == "providers" && p == id && models == "models" && leaf == "added" =>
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

/// 报得出列表（`list`）的那一家列哪几个：手动加的（`added`）里不在列表中的排前面、标 `true`；再照列表的先后列它报的、标
/// `false`。一个名字只列一次（手动加的后来供应商也报了，照列表里的列）。列表以外、没有手动加的标记的不列。
pub fn reported(list: &[String], added: Vec<String>) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = added
        .into_iter()
        .filter(|name| !list.contains(name))
        .map(|name| (name, true))
        .collect();
    for name in list {
        if !out.iter().any(|(have, _)| have == name) {
            out.push((name.clone(), false));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{added_models, reported};

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn only_models_marked_added_count() {
        let doc = crate::toml::parse(
            "[providers.a.models.\"中转😀\"]\nadded = true\n\n[providers.a.models.\"written-only\"]\nwindow = 64000\n\n\
             [providers.a.models.\"off\"]\nadded = false\n\n[providers.b.models.\"别家\"]\nadded = true\n",
        )
        .unwrap();
        assert_eq!(added_models(&doc, "a"), ["中转😀"]);
        assert_eq!(added_models(&doc, "b"), ["别家"]);
    }

    #[test]
    fn added_ones_come_first_withdrawn_ones_stay_out_and_nothing_repeats() {
        let list = names(&["m1", "m2"]);
        let got = reported(&list, names(&["手动加的🙂", "m2"]));
        assert_eq!(
            got,
            [
                ("手动加的🙂".to_owned(), true),
                ("m1".to_owned(), false),
                ("m2".to_owned(), false)
            ],
            "手动加的在前；供应商也报了的只列一次、照列表的"
        );
        // 只写了资料、没标 added 的（供应商已经下架的）不在 `added` 里，也就不列。
        let got = reported(&list, Vec::new());
        assert_eq!(got, [("m1".to_owned(), false), ("m2".to_owned(), false)]);
    }
}
