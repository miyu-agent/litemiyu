//! 给人看的字：`words/<语言>.json`（编进程序），一句一个编号，`{名字}` 换成值。用哪种语言同主程序（`crates/lm2/src/cli/words.rs`）：
//! 配置里 `[ui] language` 选了 `zh`、`en` 的照它；没选、写的 `auto`、配置读不了的照 `LC_ALL`、`LC_MESSAGES`、`LANG` 里第一个不空的，
//! `zh` 开头的是中文，别的是英文。

use lm2_core::setup::{self, Paths};
use lm2_json::{Reader, Token};

const ZH: &str = include_str!("../words/zh.json");
const EN: &str = include_str!("../words/en.json");

/// 读好的一种语言。
pub struct Words {
    map: Vec<(String, String)>,
}

/// 这一刻该用的语言：`zh` 或 `en`。
pub fn language(paths: Option<&Paths>) -> &'static str {
    let chosen = paths
        .and_then(|p| setup::config(p).ok().flatten())
        .and_then(|doc| match doc.str(&["ui", "language"]) {
            Some("zh") => Some("zh"),
            Some("en") => Some("en"),
            _ => None,
        });
    if let Some(code) = chosen {
        return code;
    }
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|name| std::env::var(name).ok().filter(|v| !v.trim().is_empty()));
    match locale {
        Some(l) if l.to_ascii_lowercase().starts_with("zh") => "zh",
        _ => "en",
    }
}

impl Words {
    pub fn load(code: &str) -> Words {
        let json = if code == "zh" { ZH } else { EN };
        let mut map = Vec::new();
        let mut src = json.as_bytes();
        let _ = Reader::new(&mut src).object(&mut |k, r| {
            if r.peek()? == Some(Token::Str) {
                map.push((k.to_owned(), r.string()?));
                Ok(())
            } else {
                r.skip()
            }
        });
        Words { map }
    }

    /// 编号 `key` 那一句，`fields` 换进去。没有这一句的交回编号本身（测试守着两份字的编号一样）。
    pub fn say(&self, key: &str, fields: &[(&str, &str)]) -> String {
        let mut out = self
            .map
            .iter()
            .find(|(k, _)| k == key)
            .map_or_else(|| key.to_owned(), |(_, v)| v.clone());
        for (k, v) in fields {
            out = out.replace(&format!("{{{k}}}"), v);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_languages_have_the_same_sentences() {
        let keys = |w: &Words| {
            let mut k: Vec<String> = w
                .map
                .iter()
                .map(|(k, _)| k.clone())
                .filter(|k| !k.starts_with('_'))
                .collect();
            k.sort();
            k
        };
        let (zh, en) = (Words::load("zh"), Words::load("en"));
        assert!(keys(&zh).len() > 10);
        assert_eq!(keys(&zh), keys(&en));
        assert_eq!(zh.say("skip", &[("id", "abc")]), "已经转换过，跳过：abc");
    }
}
