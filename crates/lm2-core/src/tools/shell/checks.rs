//! `shell` 跑以前、跑完以后照旧程序补的几样（帮手四十五）：参数照旧程序的 serde 读（`description` 必填、`timeout` 要是数，读不过的
//! 那一句带着 serde_json 的写法和位置，读法同文件工具，`common::Typed`），firefox 截图写相对路径时的提醒（旧程序 `results.rs` 的 `screenshot`）。

use super::super::common::{Kind, Want, serde_error, want};

/// 照旧程序 `basesystem/shell.rs` 的 `Args` 读参数：`command`、`description` 是必填的字符串，`timeout` 是不是负数的整数（可以是
/// `null`），`run_in_background`、`watch` 是布尔（可以不写）。读不过的交回 serde_json 那样的一句（`missing field `description`
/// at line 1 column 27`）。旧内核派以前先照参数格式修正（写成字符串的整数、布尔照修正以后的读），这里也先修正（同 `read`、`write`、
/// `edit`，读法是同一套 `common::Typed`，2026-11-27 帮手四十一并成一份）。参数不是一个 JSON 对象的到不了这里（`tools.rs` 先拦）。
pub(crate) fn bad_args(arguments: &str) -> Option<String> {
    serde_error("shell", arguments, &WANTS)
}

/// 参数的几格（旧程序的 `Args`），没有别名（[`super::super::shape`] 照它规整，规整不出什么）。
pub(in crate::tools) const WANTS: [Want; 5] = [
    want("command", Kind::Str, true),
    want("description", Kind::Str, true),
    want("timeout", Kind::U64, false),
    want("run_in_background", Kind::Bool, false),
    want("watch", Kind::Bool, false),
];

/// 命令里调了 firefox、`--screenshot` 写的是相对路径（同旧程序：firefox 起来先切到 `/`，相对路径悄悄写不出来、退出码照样 0）：
/// 路径跟在 `=` 后面或者是下一个词，去掉引号以后不以 `/`、`$`、`~` 开头的算相对。没写路径的（下一个词是网址、别的参数，或者没有
/// 了）是默认的 `screenshot.png`，也是相对的。
pub(super) fn relative_screenshot(command: &str) -> bool {
    let words: Vec<&str> = command.split_whitespace().collect();
    let firefox = words.iter().any(|word| {
        let name = word.rsplit('/').next().unwrap_or(word);
        name.starts_with("firefox")
    });
    if !firefox {
        return false;
    }
    let path =
        words
            .iter()
            .enumerate()
            .find_map(|(at, word)| match word.strip_prefix("--screenshot=") {
                Some(path) => Some(path),
                None => (*word == "--screenshot")
                    .then(|| words.get(at + 1).copied().unwrap_or_default()),
            });
    path.is_some_and(|path| {
        let path = path.trim_start_matches(['"', '\'']);
        !(path.starts_with('/') || path.starts_with('$') || path.starts_with('~'))
    })
}

#[cfg(test)]
mod tests {
    use super::{bad_args, relative_screenshot};

    /// 期望的字照发行版 2026.11.2 回给模型的（帮手四十二 `tools_batch.py` 的 `shell` 组 c02、c23、c26）。
    #[test]
    fn arguments_read_like_the_old_serde() {
        assert_eq!(
            bad_args(r#"{"command":"echo no title"}"#).as_deref(),
            Some("missing field `description` at line 1 column 27")
        );
        assert_eq!(
            bad_args(r#"{"description":"Test"}"#).as_deref(),
            Some("missing field `command` at line 1 column 22")
        );
        assert_eq!(
            bad_args(r#"{"command":"echo t","timeout":"abc","description":"T"}"#).as_deref(),
            Some(r#"invalid type: string "abc", expected u64 at line 1 column 35"#)
        );
        for (args, said) in [
            (
                r#"{"command":"echo t","description":3}"#,
                "invalid type: integer `3`, expected a string at line 1 column 35",
            ),
            (
                r#"{"command":"echo t","description":"T","timeout":1.5}"#,
                "invalid type: floating point `1.5`, expected u64 at line 1 column 51",
            ),
            (
                r#"{"command":"echo t","description":"T","timeout":-1}"#,
                "invalid value: integer `-1`, expected u64 at line 1 column 50",
            ),
            (
                r#"{"command":"echo t","description":"T","timeout":true}"#,
                "invalid type: boolean `true`, expected u64 at line 1 column 52",
            ),
            (
                r#"{"command":"echo t","description":"T","run_in_background":"yes"}"#,
                r#"invalid type: string "yes", expected a boolean at line 1 column 63"#,
            ),
            (
                r#"{"command":"echo t","description":null}"#,
                "invalid type: null, expected a string at line 1 column 38",
            ),
            (
                r#"{"command":["a"],"description":"T"}"#,
                "invalid type: sequence, expected a string at line 1 column 11",
            ),
            (
                r#"{"command":{"a":1},"description":"T"}"#,
                "invalid type: map, expected a string at line 1 column 11",
            ),
            (
                "{\n  \"command\": \"echo t\"\n}",
                "missing field `description` at line 3 column 1",
            ),
            (
                r#"{"command":"echo \u00e9","description":5}"#,
                "invalid type: integer `5`, expected a string at line 1 column 40",
            ),
        ] {
            assert_eq!(bad_args(args).as_deref(), Some(said), "{args}");
        }
        for fine in [
            r#"{"command":"echo t","description":"T"}"#,
            r#"{"command":"echo t","description":"T","timeout":"1000","run_in_background":"false"}"#,
            r#"{"command":"echo t","description":"T","timeout":null,"watch":true,"other":[1]}"#,
        ] {
            assert_eq!(bad_args(fine), None, "{fine}");
        }
    }

    /// 同旧程序 `shell/tests.rs` 的 `firefox_s_relative_screenshot_paths_get_a_hint`（例子原样搬来）。
    #[test]
    fn firefox_s_relative_screenshot_paths_get_a_hint() {
        let page = "https://example.com";
        for (command, wanted) in [
            (
                format!("firefox --headless --screenshot out.png {page}"),
                true,
            ),
            (
                format!("firefox --headless --screenshot=shots/out.png {page}"),
                true,
            ),
            (
                format!("firefox --headless --screenshot './out.png' {page}"),
                true,
            ),
            (
                format!("/usr/lib/firefox/firefox --headless --screenshot {page}"),
                true,
            ),
            (
                format!("cd /tmp && firefox-esr --screenshot out.png {page}"),
                true,
            ),
            (
                format!("firefox --headless --screenshot \"$PWD/out.png\" {page}"),
                false,
            ),
            (
                format!("firefox --headless --screenshot /tmp/out.png {page}"),
                false,
            ),
            (
                format!("firefox --headless --screenshot=~/out.png {page}"),
                false,
            ),
            (
                format!("chromium --headless --screenshot=out.png {page}"),
                false,
            ),
            (format!("firefox --headless {page}"), false),
        ] {
            assert_eq!(relative_screenshot(&command), wanted, "{command}");
        }
    }
}
