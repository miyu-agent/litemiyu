//! 一份配置里写得不对的那几项（替旧 `lm-kernel/src/config/parse.rs` 记问题的那一半，阶段 3 的 P15）：第一句话以后的「以下内容
//! 无效，已忽略」（`core/engine/checkup.rs`）、配置界面主菜单最下面那几行（`settings/extras.rs`）照它列。
//!
//! 旧的照 `toml_edit` 的树一层层往里走；新主干的读法把表摊平成「路径 → 值」，这里对每一格照它的路径从短到长一段段认，认法
//! 同旧的 `Reader::node`：
//!
//! 1. 对得上清单里的一项：写的值读不成、不合这一项（没进 [`super::read::Written`]）的记一条 [`Code::Bad`]（旧的
//!    `wrong_type` 等，都算「无效」）；不再往里认。值写成一张表的（`key = { secret = … }`）也在这里：合成了引用的不记。
//! 2. 是一组键的开头（`providers.<id>`）：往里认；路径到头了（一组键写成了一个值）记一条 [`Code::Bad`]。
//! 3. 人起的名字那一段写法不对（`providers."Bad Name"`）：记一条 [`Code::BadSegment`]，底下的不再认。
//! 4. 退役的键：不记，也不往里认。最上面的 `mcp` 那一张表另读，跳过。写着 `driver = "acp"` 的那一家（以前的「把别的 agent
//!    当模型」，RM-1 去掉了）另记一条 [`Code::Retired`]，这一家另有的 `command`、`args`、`env` 不另记。
//! 5. 别的：到头了记一条 [`Code::Unknown`]，没到头的往里认。
//!
//! 一项写成表、摊开有好几格的只记一条（照键去重）。问题照在文件里出现的先后排。

use lm2_core::toml;

use super::Item;
use super::key::{Start, fit, fit_start, join};
use super::read::Written;

/// 一条问题是哪一种。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// 清单里有这一项（或者这一组），写的不对：旧的 `wrong_type`、`out_of_range`、`not_an_option`、`bad_format` 这几种。
    Bad,
    /// 人起的名字那一段写法不对（旧 `BadSegment`）。
    BadSegment,
    /// 清单里没有的键（旧 `unknown_key`）。
    Unknown,
    /// `providers.<id>.driver` 写的是 `acp`：这个版本不再支持把别的 agent 当模型，这一家停用（RM-1）。
    Retired,
}

/// 一条问题：哪一种、哪个键（真的键的写法，[`join`]）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub code: Code,
    pub key: String,
}

/// 退役的键（旧 `config/retired.rs`）：以前登记过、现在拆掉了的。写过的照旧读得进，不进最终值，也不报。
const RETIRED: &[&str] = &[
    "providers.<id>.compat.strict_tools",
    "loading.tools.<name>",
    "loading.mcp.<id>",
    "memory.merge_sessions",
    "net.search.source",
    "net.search.exa.key",
    "net.search.deepseek.key",
    "net.search.tavily.key",
    "net.search.brave.key",
    "net.search.searxng.url",
    "pools",
    "models.cooldown",
    "providers.<id>.cache",
];

/// 系统配置里 MCP 服务的那一张表：不在清单里，另读。
const MCP: &str = "mcp";

/// 写着 `driver = "acp"` 的那一家另有的几格（以前照它们起对方 agent）：整家停用了，`driver` 那一条（[`Code::Retired`]）说清，
/// 这几格不另记成不认识的（RM-1）。
const AGENT_KEYS: [&str; 3] = ["command", "args", "env"];

/// 摊平的几格 `entries` 里写得不对的，照清单 `items` 认；`written` 是同一份照 [`super::read::parse`] 读出来、算数的那些。
#[optimize(size)]
pub fn problems(
    items: &[Item],
    entries: &[(Vec<String>, toml::Value)],
    written: &Written,
) -> Vec<Problem> {
    let mut found: Vec<Problem> = Vec::new();
    let agents: Vec<&str> = entries
        .iter()
        .filter_map(|(path, value)| match (path.as_slice(), value) {
            ([top, id, key], toml::Value::Str(driver))
                if top == "providers"
                    && key == "driver"
                    && driver == lm2_core::setup::usable::RETIRED_DRIVER =>
            {
                Some(id.as_str())
            }
            _ => None,
        })
        .collect();
    for (path, _) in entries {
        if path.first().is_some_and(|first| first == MCP) {
            continue;
        }
        let retired = match path.as_slice() {
            [top, id, key, ..] if top == "providers" && agents.contains(&id.as_str()) => {
                if AGENT_KEYS.contains(&key.as_str()) {
                    continue;
                }
                (key == "driver").then(|| Problem {
                    code: Code::Retired,
                    key: join(&path[..3]),
                })
            }
            _ => None,
        };
        let Some(problem) = retired.or_else(|| one(items, path, written)) else {
            continue;
        };
        if !found.contains(&problem) {
            found.push(problem);
        }
    }
    found
}

/// 一格（路径 `path`）照旧的一层层认法认出来的那一条问题；没问题的是 `None`。
#[optimize(size)]
fn one(items: &[Item], path: &[String], written: &Written) -> Option<Problem> {
    for end in 1..=path.len() {
        let prefix = &path[..end];
        let last = end == path.len();
        let problem = |code| {
            Some(Problem {
                code,
                key: join(prefix),
            })
        };
        if items.iter().any(|item| fit(item.key, prefix).is_some()) {
            return match written.contains_key(&join(prefix)) {
                true => None,
                false => problem(Code::Bad),
            };
        }
        let starts: Vec<Start> = items
            .iter()
            .map(|item| fit_start(item.key, prefix))
            .collect();
        if starts.contains(&Start::Yes) {
            match last {
                true => return problem(Code::Bad),
                false => continue,
            }
        }
        if starts.contains(&Start::BadName(end - 1)) {
            return problem(Code::BadSegment);
        }
        if RETIRED.iter().any(|pattern| fit(pattern, prefix).is_some()) {
            return None;
        }
        if last {
            return problem(Code::Unknown);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compat::config::ITEMS;

    fn of(text: &str) -> Vec<(Code, String)> {
        let doc = toml::parse(text).unwrap();
        let written = super::super::read::parse(ITEMS, text).unwrap();
        problems(ITEMS, &doc.entries, &written)
            .into_iter()
            .map(|p| (p.code, p.key))
            .collect()
    }

    #[test]
    fn wrong_values_bad_names_and_unknown_keys_are_told_apart() {
        let text = "[providers.typo]\nbase_url = \"http://x\"\nlocal = \"yes\"\nname = 3\nprice_multiplier = 2.0\n\n\
                    [providers.\"Bad Name\"]\nbase_url = \"http://y\"\n\n[providers.ok]\nkey = { secret = \"ok\" }\n\
                    name = { a = 1, b = 2 }\n\n[pools.daily]\nmodels = [\"x\"]\n\n[mcp.files]\ncommand = \"x\"\n\n\
                    [providers.ok.models]\n";
        assert_eq!(
            of(text),
            [
                (Code::Bad, "providers.typo.local".to_string()),
                (Code::Bad, "providers.typo.name".to_string()),
                (Code::Unknown, "providers.typo.price_multiplier".to_string()),
                (Code::BadSegment, "providers.\"Bad Name\"".to_string()),
                (Code::Bad, "providers.ok.name".to_string()),
            ]
        );
    }

    #[test]
    fn a_group_written_as_a_value_is_bad() {
        assert_eq!(
            of("[providers.ok]\nmodels = 3\n"),
            [(Code::Bad, "providers.ok.models".to_string())]
        );
    }

    /// 引擎实际读、实际起作用的配置项都不算写错（2026-11-30 帮手一百零五）：清单里登记的每一类各写一格（值照它的类型），连同
    /// 不登记、另读的几样（MCP 服务，预设，功能开关，用户身份），一条问题都没有。
    #[test]
    fn every_key_the_engine_reads_is_not_a_problem() {
        let text = "[providers.fake]\nname = \"假的😀\"\ndriver = \"openai-chat\"\nbase_url = { env = \"FAKE_URL\" }\n\
                    key = { secret = \"fake\" }\ncatalog = \"deepseek\"\nlocal = false\n\n\
                    [providers.fake.models.\"m1\"]\nwindow = 128000\ncatalog = \"deepseek-chat\"\nmax_output = 8192\n\
                    inputs = [\"text\", \"image\"]\ntools = true\nreasoning = [\"high\"]\neffort = \"high\"\ntemperature = 0.7\n\
                    price_multiplier = 1.5\nprice = { input = 1.0, output = 2, cache_read = 0.1, cache_write = 1.25, currency = \"CNY\" }\n\n\
                    [models]\nchat = \"fake/m1\"\nvision = \"fake/m1\"\ncatalog = { url = \"https://example.com/api.json\", every = \"24h\" }\n\n\
                    [compaction]\nline = 80\nprepare = true\n\n[jobs]\nmax_running = \"10m\"\n\n\
                    [ui]\nlanguage = \"zh\"\n\n[tui]\nkeys = \"vim\"\ntimeline_fold = true\ntheme_mode = \"dark\"\nicons = \"plain\"\n\
                    sidebar_sessions = 5\n\n[sessions]\ndefault = \"只读😀\"\n\n[profile]\nname = \"小林\"\nabout = \"第一行\\n第二行🐚\"\n\
                    preferred_reply_language = \"简体中文\"\n\n[features]\nshell = false\n\n[presets.\"只读😀\"]\nunlisted = \"off\"\n\n\
                    [presets.\"只读😀\".features]\nread = true\nenv-time = false\n\n[mcp.files]\ncommand = [\"mcp-files\"]\n";
        assert_eq!(of(text), Vec::new(), "引擎读的项一条都不算写错");
    }

    /// RM-1：写着 `driver = "acp"` 的那一家只记 `driver` 一条（[`Code::Retired`]），它另有的 `command`、`args`、`env` 不另记，
    /// 写了清单里没有的照旧算不认识；不是 acp 的那一家写 `command` 照旧算不认识。去掉了的确认时限 `permission.confirm.timeout`
    /// 照不认识的报（「以下内容无效，已忽略」），不当退役的悄悄收下；别的项照旧算数。
    #[test]
    fn an_acp_provider_is_one_retired_problem_and_the_old_timeout_is_unknown() {
        let text = "[providers.fake]\ndriver = \"openai-chat\"\ncommand = \"x\"\nname = \"假的😀\"\n\n\
                    [providers.claude]\nname = \"Claude 🐚\"\ndriver = \"acp\"\ncommand = [\"npx\", \"代理😀\"]\n\
                    args = [\"--flag\"]\nenv = { PLAIN = \"字\" }\nnope = 1\n\n\
                    [permission.confirm]\ntimeout = 60\n\n[ui]\nlanguage = \"zh\"\n";
        assert_eq!(
            of(text),
            [
                (Code::Unknown, "providers.fake.command".to_string()),
                (Code::Retired, "providers.claude.driver".to_string()),
                (Code::Unknown, "providers.claude.nope".to_string()),
                (Code::Unknown, "permission.confirm.timeout".to_string()),
            ]
        );
        let written = super::super::read::parse(ITEMS, text).unwrap();
        assert!(written.contains_key("ui.language"), "别的项照旧算数");
        assert!(written.contains_key("providers.fake.name"));
    }

    /// 施工 PH-1、PH-3：`providers.<id>.headers` 写对的不算问题；有一条写错（不许写的头、认不出的占位、不是 `名字: 值`、写成一张
    /// 表、不是字的列表）的整个算写错，照「已忽略」列这一项。
    #[test]
    fn written_headers_are_checked_like_the_core_reads_them() {
        let good = "[providers.relay]\nbase_url = \"http://x\"\nheaders = [\"X-Model: {model}\", \"X-Window: {context_window}\", \
                    \"X-Out: {max_output}\", \"Authorization: Bearer {secret:relay}\", \"X-Trace: {env:TRACE}\", \
                    \"x-opencode-session: ses_{session_digest}\"]\n";
        assert_eq!(of(good), Vec::new());
        for bad in [
            "headers = [\"Host: x\"]",
            "headers = [\"Content-Type: x\"]",
            "headers = [\"X-A: {models}\"]",
            "headers = [\"X-A: {model\"]",
            "headers = [\"X-A 1\"]",
            "headers = [\"X-Ok: 1\", 2]",
            "headers = \"X-A: 1\"",
        ] {
            let text = format!("[providers.relay]\nbase_url = \"http://x\"\n{bad}\n");
            assert_eq!(
                of(&text),
                [(Code::Bad, "providers.relay.headers".to_string())],
                "{bad}"
            );
            let written = super::super::read::parse(ITEMS, &text).unwrap();
            assert!(!written.contains_key("providers.relay.headers"), "{bad}");
        }
        assert_eq!(
            of("[providers.relay.headers]\nX-A = \"1\"\n"),
            [(Code::Bad, "providers.relay.headers".to_string())],
            "写成一张表的也算写错"
        );
    }
}
