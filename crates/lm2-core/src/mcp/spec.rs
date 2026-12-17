//! 服务列出来的工具怎么交给模型（照旧程序 `mcp/spec.rs`、`mcp/content.rs` 的 `Tool::read`、旧内核 `policy/tools.rs` 的
//! `with_tools`、旧驱动 `openai_chat/wire.rs` 的 `tools`）：
//!
//! - 名字 `mcp__<服务名>__<工具名>`：工具名里不合 `[A-Za-z0-9_-]` 的字换成 `_`，整个超过 64 个字符的截到 64 个；截断后撞名
//!   的后一件不要。
//! - 说明照原文截到 2048 个字符，没给的是空的；参数格式照服务给的原样，但经旧程序读成 `serde_json::Value` 再写出来的那一下
//!   （键照字节序排，[`J::canonical`]）。没名字的、参数格式不是对象的、参数格式写不回去的不要。
//! - 写成 OpenAI Chat 的一项 `{"type":"function","function":{"name":…,"description":…,"parameters":…}}`，和自带的工具合在一起
//!   照名字的字节序排（旧程序的工具面照名字排），另两种接口照它换成自己的写法（同自带的）。

use super::json::J;

/// 工具名最长几个字符（各家供应商对函数名的限制）。
const NAME_LIMIT: usize = 64;

/// 说明最长几个字符（同 Claude Code）。
const DESCRIPTION_LIMIT: usize = 2048;

/// MCP 服务的工具名的开头。
pub const PREFIX: &str = "mcp__";

/// 服务 `service` 的工具名的开头：`mcp__<服务名>__`。
#[optimize(size)]
pub fn prefix(service: &str) -> String {
    format!("{PREFIX}{service}__")
}

/// 工具名属于哪个服务：`mcp__<服务名>__<工具名>` 里的服务名（服务名里没有 `_`，`__` 后面的都是工具名）。
#[optimize(size)]
pub fn service_of(name: &str) -> Option<&str> {
    let rest = name.strip_prefix(PREFIX)?;
    let (service, tool) = rest.split_once("__")?;
    (!service.is_empty() && !tool.is_empty()).then_some(service)
}

/// 服务 `service` 的工具 `tool` 在请求里叫什么。
#[optimize(size)]
pub fn name(service: &str, tool: &str) -> String {
    let cleaned: String = tool
        .chars()
        .map(
            |c| match c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                true => c,
                false => '_',
            },
        )
        .collect();
    let mut name = format!("{}{cleaned}", prefix(service));
    name.truncate(NAME_LIMIT);
    name
}

/// 说明：服务给的原文，超过 [`DESCRIPTION_LIMIT`] 个字符的截掉后面。
#[optimize(size)]
pub fn description(text: Option<&str>) -> String {
    let text = text.unwrap_or_default();
    match text.char_indices().nth(DESCRIPTION_LIMIT) {
        Some((at, _)) => text[..at].to_owned(),
        None => text.to_owned(),
    }
}

/// 一件交给模型的工具：请求里的名字、服务给的原名、给人看的名字、请求里那一项的原文（OpenAI Chat 的写法）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub name: String,
    pub original: String,
    pub title: Option<String>,
    pub entry: String,
}

/// 服务 `service` 列出来的 `tools`（每一项的原文）换成交给模型的几件，照服务给的先后。
#[optimize(size)]
pub fn specs(service: &str, tools: &[J]) -> Vec<Spec> {
    let mut built: Vec<Spec> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for tool in tools {
        let Some(original) = tool.text("name").filter(|n| !n.is_empty()) else {
            continue;
        };
        let Some(schema) = tool.get("inputSchema").filter(|s| s.is_object()) else {
            continue;
        };
        let name = name(service, original);
        // 同旧程序：先记名字再看参数格式写不写得回去，写不回去的那一件也占着名字。
        if seen.contains(&name) {
            continue;
        }
        seen.push(name.clone());
        let mut parameters = Vec::new();
        if !schema.canonical(&mut parameters) {
            continue;
        }
        let mut entry = Vec::with_capacity(parameters.len() + 128);
        entry.extend_from_slice(br#"{"type":"function","function":{"name":"#);
        lm2_json::quote_bytes(&mut entry, &name);
        entry.extend_from_slice(br#","description":"#);
        lm2_json::quote_bytes(&mut entry, &description(tool.text("description")));
        entry.extend_from_slice(br#","parameters":"#);
        entry.extend_from_slice(&parameters);
        entry.extend_from_slice(b"}}");
        built.push(Spec {
            title: tool
                .text("title")
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned),
            original: original.to_owned(),
            entry: String::from_utf8(entry).unwrap_or_default(),
            name,
        });
    }
    built
}

/// 自带的工具（`builtin`：OpenAI Chat 的写法的一个数组）加上 `extra`，照名字的字节序排成一个数组。没有 `extra` 的原样交回。
#[optimize(size)]
pub fn merged(builtin: &str, extra: &[&Spec]) -> String {
    if extra.is_empty() {
        return builtin.to_owned();
    }
    let mut all: Vec<(String, &str)> = Vec::new();
    let read = lm2_json::raw::elements(builtin.as_bytes(), &mut |raw| {
        let text = std::str::from_utf8(raw).unwrap_or_default();
        let name = J::parse(raw)
            .ok()
            .and_then(|t| {
                t.get("function")
                    .and_then(|f| f.text("name"))
                    .map(str::to_owned)
            })
            .unwrap_or_default();
        all.push((name, text));
        Ok(())
    });
    if read.is_err() {
        return builtin.to_owned();
    }
    all.extend(
        extra
            .iter()
            .map(|spec| (spec.name.clone(), spec.entry.as_str())),
    );
    all.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut out = String::with_capacity(
        builtin.len() + extra.iter().map(|s| s.entry.len() + 1).sum::<usize>(),
    );
    out.push('[');
    for (i, (_, text)) in all.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(text);
    }
    out.push(']');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_name_is_prefixed_cleaned_and_cut() {
        assert_eq!(name("files", "read file.v2"), "mcp__files__read_file_v2");
        assert_eq!(name("files", "列出"), "mcp__files____");
        let long = name("files", &"x".repeat(100));
        assert_eq!(long.len(), 64);
        assert_eq!(service_of("mcp__my-files__read"), Some("my-files"));
        assert_eq!(service_of("read"), None);
        assert_eq!(service_of("mcp__x__"), None);
    }

    #[test]
    fn tools_become_entries_and_sort_in_among_the_shipped_ones() {
        let tools = J::parse(
            br#"[{"name":"echo","title":" Echo ","description":"Says it back.","inputSchema":{"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}},
                {"name":"echo","inputSchema":{"type":"object"}},
                {"name":"bad","inputSchema":[]},
                {"inputSchema":{"type":"object"}},
                {"name":"bare","inputSchema":{"type":"object"}}]"#,
        )
        .unwrap();
        let specs = specs("svc", tools.as_array().unwrap());
        assert_eq!(
            specs.len(),
            2,
            "重名的后一件、没名字的、参数格式不是对象的不要"
        );
        assert_eq!(specs[0].title.as_deref(), Some("Echo"));
        assert_eq!(
            specs[0].entry,
            r#"{"type":"function","function":{"name":"mcp__svc__echo","description":"Says it back.","parameters":{"properties":{"text":{"type":"string"}},"required":["text"],"type":"object"}}}"#
        );
        assert!(specs[1].entry.contains(r#""description":"""#));
        let builtin = r#"[{"type":"function","function":{"name":"jobs"}},{"type":"function","function":{"name":"read"}}]"#;
        let refs: Vec<&Spec> = specs.iter().collect();
        let all = merged(builtin, &refs);
        let names: Vec<String> = J::parse(all.as_bytes())
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t.get("function").unwrap().text("name").unwrap().to_owned())
            .collect();
        assert_eq!(names, ["jobs", "mcp__svc__bare", "mcp__svc__echo", "read"]);
        assert_eq!(merged(builtin, &[]), builtin);
    }

    #[test]
    fn descriptions_are_cut() {
        assert_eq!(description(None), "");
        assert_eq!(description(Some(&"字".repeat(3000))).chars().count(), 2048);
    }
}
