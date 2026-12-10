//! 命令行给人看的字：`resources/tui/cli/<语言>.json`（只有 `cli` 一格），一句一个编号；本程序自己加的几句在
//! `resources/lm2/<语言>.json` 的同一格。只在命令行要说话时读。
//!
//! 构建时拆成两份（ZT-1，`crates/lm2-ui/build.rs`）：聊天的进程（`ask`、ACP、shell 集成里说话）会碰到的那些不压，[`Words::load`]
//! 读的就是它们；`--help` 的说明、用错参数时的报错、shell 集成的安装和检查印的字压成 gzip（[`lm2_ui::embedded::CLI_COLD`]），
//! 头一次要到那里面的一句时才解开（[`Words::get`]），解开的那一份跟着这个 `Words` 走。报错、警告、提示的写法照 litemiyu（Miyu 设计 47）：
//! `litemiyu: ` 打头，警告多「警告：」，建议另起一行「提示：」。
//!
//! 用哪种语言照 litemiyu（`language.rs`、`settings/startup.rs`）：配置里 `[ui] language` 选了 `zh`、`en` 的照它；没选、
//! 写的 `auto`、配置读不了的照 `LC_ALL`、`LC_MESSAGES`、`LANG` 里第一个不空的，`zh` 开头的是中文，别的是英文。

use std::io::Write;

use lm2_json::{Error, Reader};

use lm2_core::setup::{self, Paths};

macro_rules! tui_json {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/",
            $path
        ))
    };
}

/// 编进程序的字：语言、命令行那一份（和全屏界面编进去的是同一份去过空白的，[`lm2_ui::embedded::CLI`]）、本程序加的那一份。
const TEXTS: [(&str, &str, &str); 2] = [
    ("zh", lm2_ui::embedded::CLI[0].1, tui_json!("lm2/zh.json")),
    ("en", lm2_ui::embedded::CLI[1].1, tui_json!("lm2/en.json")),
];

/// 读好的一种语言的字。
pub struct Words {
    code: &'static str,
    /// 编号到那一句，照编号排好：不压的那一份和本程序加的。
    map: Vec<(String, String)>,
    /// 压起来的那一份（[`lm2_ui::embedded::CLI_COLD`]）：头一次要到时解开、读好，照编号排好。
    cold: std::sync::OnceLock<Vec<(String, String)>>,
    packed: &'static [u8],
}

/// 读一个「名字 → 字符串」的对象，追加进 `out`；值不是字符串的跳过。
pub fn pairs(r: &mut Reader<'_>, out: &mut Vec<(String, String)>) -> Result<(), Error> {
    r.object(&mut |k, r| {
        if r.peek()? == Some(lm2_json::Token::Str) {
            out.push((k.to_owned(), r.string()?));
            Ok(())
        } else {
            r.skip()
        }
    })
}

/// 读 `json` 里 `section` 那一格（一个「名字 → 字符串」的对象），追加进 `out`。编进程序的读不懂的（测试守着）当没有。
pub fn section(json: &str, section: &str, out: &mut Vec<(String, String)>) {
    let mut src = json.as_bytes();
    let mut r = Reader::new(&mut src);
    let _ = r.object(&mut |k, r| {
        if k == section {
            pairs(r, out)
        } else {
            r.skip()
        }
    });
}

/// 这一刻该用的语言：`zh` 或 `en`。
pub fn language() -> &'static str {
    let chosen = Paths::from_env()
        .ok()
        .and_then(|paths| setup::config(&paths).ok().flatten())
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
    /// 读 `code` 那一种；没有的照英文。
    pub fn load(code: &str) -> Words {
        let &(code, cli, ours) = TEXTS.iter().find(|(c, ..)| *c == code).unwrap_or(&TEXTS[1]);
        let mut map = Vec::new();
        section(cli, "cli", &mut map);
        section(ours, "cli", &mut map);
        map.sort();
        let packed = lm2_ui::embedded::CLI_COLD
            .iter()
            .find(|(c, _)| *c == code)
            .map_or(&[][..], |(_, packed)| packed);
        Words {
            code,
            map,
            cold: std::sync::OnceLock::new(),
            packed,
        }
    }

    /// 照这一刻的语言读（[`language`]）。
    pub fn current() -> Words {
        Words::load(language())
    }

    /// 语言的写法。
    pub fn code(&self) -> &'static str {
        self.code
    }

    /// 那一句；不压的那一份里没有的再找压起来的那一份（头一次要到时才解开），都没有的照编号原样（测试查每个编号两种语言都有）。
    pub fn get<'a>(&'a self, key: &'a str) -> &'a str {
        let find = |map: &'a [(String, String)]| {
            map.binary_search_by(|(k, _)| k.as_str().cmp(key))
                .ok()
                .map(|i| map[i].1.as_str())
        };
        find(&self.map)
            .or_else(|| {
                let cold = self.cold.get_or_init(|| {
                    let mut map = Vec::new();
                    section(&lm2_core::packed::unpack(self.packed), "cli", &mut map);
                    map.sort();
                    map
                });
                find(cold)
            })
            .unwrap_or(key)
    }

    /// 那一句，填上 `fields`（`{名字}` 换成值）。
    pub fn say(&self, key: &str, fields: &[(&str, &str)]) -> String {
        fill(self.get(key), fields)
    }

    /// 标准错误上报一句错：`litemiyu: <那一句>`，有建议的另起一行。
    pub fn error(&self, message: &str, hint: Option<&str>) {
        let mut text = format!("litemiyu: {}\n", clean(message));
        if let Some(hint) = hint {
            text.push_str(&format!("{}{}\n", self.get("hint"), clean(hint)));
        }
        // 标准错误写不进的没处可报。
        let _ = std::io::stderr().lock().write_all(text.as_bytes());
    }

    /// 标准错误上报一句警告：`litemiyu: 警告：<那一句>`（同 litemiyu `cli/words.rs` 的 `warn`）。
    pub fn warn(&self, message: &str, hint: Option<&str>) {
        let warning = format!("{}{}", self.get("warning"), message);
        self.error(&warning, hint);
    }
}

/// 照模板填字：`{名字}` 换成值。
pub fn fill(template: &str, fields: &[(&str, &str)]) -> String {
    let mut text = template.to_owned();
    for (name, value) in fields {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

/// 报错里控制字符换成 `�`：敲的参数可能混着终端的控制序列（Miyu `misuse`）；制表符照留。
pub fn clean(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\t' => c,
            c if c.is_control() => '\u{fffd}',
            c => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::Words;

    #[test]
    fn both_languages_read_and_have_the_same_keys() {
        let (zh, en) = (Words::load("zh"), Words::load("en"));
        assert!(zh.map.len() > 100, "读出了中文的字");
        let keys = |w: &Words| w.map.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>();
        assert_eq!(keys(&zh), keys(&en));
        assert_eq!(zh.get("missing"), "缺少参数");
        assert_eq!(en.get("no-such-key"), "no-such-key");
        assert_eq!(Words::load("fr").code(), "en");
        assert_eq!(
            zh.say("not_yet", &[("stage", "3")]),
            "这项功能还没有接上（阶段 3）"
        );
    }

    /// ZT-1：构建时拆成两份（不压的、压起来的）以后，原文的每一句照样取得到、一字不差；两份不重、不漏；`--help` 的说明在压起来的
    /// 那一份里，聊天的进程要的几句（出错的种类、等后台、ACP 的几句、shell 集成里说话的几句）在不压的那一份里。
    #[test]
    fn every_line_of_the_original_reads_the_same_after_the_split() {
        let originals = [
            ("zh", include_str!("../../../../resources/tui/cli/zh.json")),
            ("en", include_str!("../../../../resources/tui/cli/en.json")),
        ];
        for (code, original) in originals {
            let mut all = Vec::new();
            super::section(original, "cli", &mut all);
            let words = Words::load(code);
            let mut hot = Vec::new();
            super::section(
                lm2_ui::embedded::CLI
                    .iter()
                    .find(|(c, _)| *c == code)
                    .unwrap()
                    .1,
                "cli",
                &mut hot,
            );
            let mut cold = Vec::new();
            super::section(
                &lm2_core::packed::unpack(
                    lm2_ui::embedded::CLI_COLD
                        .iter()
                        .find(|(c, _)| *c == code)
                        .unwrap()
                        .1,
                ),
                "cli",
                &mut cold,
            );
            assert!(all.len() > 200 && !cold.is_empty(), "{code}");
            assert_eq!(hot.len() + cold.len(), all.len(), "{code}：两份不重、不漏");
            let mut both: Vec<_> = hot.iter().chain(&cold).cloned().collect();
            both.sort();
            let mut sorted = all.clone();
            sorted.sort();
            assert_eq!(both, sorted, "{code}：两份合起来就是原文");
            for (key, text) in &all {
                assert_eq!(words.get(key), text, "{code} {key}");
            }
            let is_hot = |key: &str| hot.iter().any(|(k, _)| k == key);
            for key in [
                "a.ask",
                "o.ask.model",
                "usage",
                "unknown_option",
                "shellhook.doctor.model",
            ] {
                assert!(!is_hot(key), "{code} {key} 压起来");
            }
            for key in [
                "class.other",
                "end.error",
                "wait",
                "acp.cleared",
                "shellhook.stale",
                "shellhook.slash.new",
                "session.you",
                "no_model",
                "hint",
                "warning",
            ] {
                assert!(is_hot(key), "{code} {key} 不压");
            }
        }
    }
}
