//! 配置里的 MCP 服务（照旧程序 `lm-kernel/src/config/mcp.rs`、`mcp/configured.rs`）：一个服务一张 `[mcp.<名字>]`，要么是本机拉起
//! 的一条命令（`command`，可以带 `env`），要么是一个网址（`url`，可以带 `bearer`、`headers`、`transport`），另可以写 `timeout_ms`。写错了的
//! 那一个不收、记一条问题（[`Problem`]），别的照收。整份不是 TOML 的一个都没有、也不另报（读配置的那一边报）。
//!
//! 行号照 [`toml::lines`]：服务的是它的名字头一次出现的那一行（表头 `[mcp.<名字>]`，或者点分键、行内表那一行），不认识的键
//! 是那个键的一行（同旧程序照 `toml_edit` 记下的位置）。

use std::fmt;

use crate::setup::Paths;
use crate::toml::{self, Value};

/// 服务名最多几个字符：工具名 `mcp__<服务名>__<工具名>` 最长 64 个，留给工具名的不能太少。
pub const NAME_CHARS: usize = 32;
/// 一次调用最少、最多、没写时等多久，毫秒。
pub const TIMEOUT_MIN: u64 = 1_000;
pub const TIMEOUT_MAX: u64 = 3_600_000;
pub const TIMEOUT_DEFAULT: u64 = 600_000;

/// 一个 MCP 服务。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServer {
    /// 服务名：小写字母开头，只有小写字母、数字、`-`，最多 32 个。
    pub name: String,
    pub reach: Reach,
    /// 一次调用等多久，毫秒。
    pub timeout_ms: u64,
    /// 表头写在第几行（交进来的服务没有）。
    pub line: Option<usize>,
}

impl McpServer {
    /// 它的开关的编号：`mcp-<服务名>`（配置的 `[features]`）。
    #[optimize(size)]
    pub fn feature_id(&self) -> String {
        format!("mcp-{}", self.name)
    }
}

/// 怎么到一个服务。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reach {
    /// 本机拉起的进程，经标准输入输出说 MCP：命令（第一项是程序，不经 shell）、另给的环境变量（照写的先后）。
    Command {
        command: Vec<String>,
        env: Vec<(String, EnvValue)>,
    },
    /// 一个网址，经 Streamable HTTP 说 MCP：令牌（发成 `Authorization: Bearer <值>`）、别的请求头。POST 被拒了的照规范再试
    /// 旧式的 HTTP+SSE。
    Url {
        url: String,
        bearer: Option<EnvValue>,
        headers: Vec<(String, EnvValue)>,
    },
    /// 一个网址，写明了只会旧式的 HTTP+SSE（`transport = "sse"`，MCP 2024-11-05）：GET 它开事件流。别的同 [`Reach::Url`]。
    Sse {
        url: String,
        bearer: Option<EnvValue>,
        headers: Vec<(String, EnvValue)>,
    },
}

/// 环境变量、令牌、请求头的值：照原样的字，或者起它的那一刻才取的引用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvValue {
    Text(String),
    Reference(Reference),
}

/// `{ secret = "名字" }`（`secrets.toml` 里的）、`{ env = "变量" }`（这个进程的环境变量）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reference {
    Secret(String),
    Env(String),
}

impl Reference {
    /// 配置里的写法：`{ secret = "名字" }`（目录缓存照它认服务，不取值）。
    #[optimize(size)]
    pub fn toml(&self) -> String {
        match self {
            Reference::Secret(name) => format!("{{ secret = {} }}", toml::quoted(name)),
            Reference::Env(name) => format!("{{ env = {} }}", toml::quoted(name)),
        }
    }
}

impl EnvValue {
    /// 这一刻的值：引用的照密钥文件、环境变量取；取不到的、空的是 `None`。
    #[optimize(size)]
    pub fn resolve(&self, paths: &Paths) -> Option<String> {
        let value = match self {
            EnvValue::Text(text) => return Some(text.clone()),
            EnvValue::Reference(Reference::Env(name)) => std::env::var(name).ok(),
            EnvValue::Reference(Reference::Secret(name)) => crate::secrets::get(paths, name),
        };
        value.filter(|v| !v.is_empty())
    }
}

/// 一处问题是哪一种。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// 表里不认识的键。
    UnknownKey,
    /// 服务写错了：服务名、命令、环境变量、网址、请求头、时限。
    BadMcp,
}

impl Code {
    #[optimize(size)]
    pub fn as_str(self) -> &'static str {
        match self {
            Code::UnknownKey => "unknown_key",
            Code::BadMcp => "bad_mcp",
        }
    }
}

/// 读不成的一处：第几行、哪一种、英文一句（日志、ACP 的标准错误用，不带值）、不收的是哪个服务（`mcp` 整个没写成表的是 `mcp`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub line: Option<usize>,
    pub code: Code,
    pub message: String,
    pub server: Option<String>,
}

impl fmt::Display for Problem {
    #[optimize(size)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "line {line}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

/// 一张表里认的键。
const FIELDS: [&str; 7] = [
    "command",
    "env",
    "url",
    "bearer",
    "headers",
    "transport",
    "timeout_ms",
];

/// 配置的字 `text` 里的服务（照写的先后）和写错了的几处。
#[optimize(size)]
pub fn configured(text: &str) -> (Vec<McpServer>, Vec<Problem>) {
    let text = text.trim_start_matches('\u{feff}');
    let Ok(doc) = toml::parse(text) else {
        return (Vec::new(), Vec::new());
    };
    let lines = toml::lines(text);
    let line_of = |path: &[&str]| {
        lines
            .iter()
            .find(|(p, _)| p.len() >= path.len() && p.iter().zip(path).all(|(a, b)| a == b))
            .map(|(_, line)| *line)
    };
    let mut names: Vec<&str> = Vec::new();
    for (path, _) in &doc.entries {
        match path.as_slice() {
            [mcp] if mcp == "mcp" => {
                let problem = Problem {
                    line: line_of(&["mcp"]),
                    code: Code::BadMcp,
                    message: "mcp is written as [mcp.<name>], one table per server".to_owned(),
                    server: Some("mcp".to_owned()),
                };
                return (Vec::new(), vec![problem]);
            }
            [mcp, name, ..] if mcp == "mcp" && !names.contains(&name.as_str()) => names.push(name),
            _ => {}
        }
    }
    let mut servers = Vec::new();
    let mut problems = Vec::new();
    for name in names {
        let line = line_of(&["mcp", name]);
        let fields: Vec<(&[String], &Value)> = doc
            .entries
            .iter()
            .filter(|(path, _)| path.len() >= 2 && path[0] == "mcp" && path[1] == name)
            .map(|(path, value)| (&path[2..], value))
            .collect();
        match one(name, &fields, line) {
            Ok(server) => servers.push(server),
            Err((code, message)) => problems.push(Problem {
                line: match &code {
                    Why::UnknownKey(key) => line_of(&["mcp", name, key]).or(line),
                    Why::BadMcp => line,
                },
                code: code.kind(),
                message,
                server: Some(name.to_owned()),
            }),
        }
    }
    (servers, problems)
}

/// 写错的一处：不认识的键带着那个键（照它找行号）。
enum Why {
    UnknownKey(String),
    BadMcp,
}

impl Why {
    #[optimize(size)]
    fn kind(&self) -> Code {
        match self {
            Why::UnknownKey(_) => Code::UnknownKey,
            Why::BadMcp => Code::BadMcp,
        }
    }
}

type Bad = (Why, String);

#[optimize(size)]
fn bad(message: String) -> Bad {
    (Why::BadMcp, message)
}

/// 叫 `name` 的一个服务：`fields` 是它表里的各格（路径去掉了 `mcp.<名字>`）。
#[optimize(size)]
fn one(name: &str, fields: &[(&[String], &Value)], line: Option<usize>) -> Result<McpServer, Bad> {
    let at = format!("mcp.{name}");
    if !valid_name(name) {
        return Err(bad(format!(
            "MCP server name {name:?} must start with a lowercase letter, use only lowercase letters, digits and -, at most {NAME_CHARS}"
        )));
    }
    for (path, _) in fields {
        match path.first() {
            None => return Err(bad(format!("{at} is written as a table: [{at}]"))),
            Some(key) if !FIELDS.contains(&key.as_str()) => {
                return Err((
                    Why::UnknownKey(key.clone()),
                    format!("{at}.{key} is not a known key"),
                ));
            }
            Some(_) => {}
        }
    }
    let of = |key: &str| -> Vec<(&[String], &Value)> {
        fields
            .iter()
            .filter(|(path, _)| path[0] == key)
            .map(|(path, value)| (&path[1..], *value))
            .collect()
    };
    let has = |key: &str| !of(key).is_empty();
    let wrong = |key: &str, what: &str| bad(format!("{at}.{key} {what}"));
    let values = "must be a table, each value text or { secret = … } or { env = … }";
    let reach = if !has("url") {
        for key in ["bearer", "headers", "transport"] {
            if has(key) {
                return Err(wrong(key, "goes with url, not command"));
            }
        }
        let command = match of("command").as_slice() {
            [(rest, Value::Array(parts))] if rest.is_empty() && !parts.is_empty() => parts
                .iter()
                .map(|part| match part {
                    Value::Str(text) if !text.is_empty() && !text.contains('\0') => Some(text.clone()),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>(),
            _ => None,
        }
        .ok_or_else(|| {
            wrong(
                "command",
                "must be a list of words, the program first, none of them empty; or write url instead",
            )
        })?;
        let env = named(&of("env"), valid_variable).ok_or_else(|| wrong("env", values))?;
        Reach::Command { command, env }
    } else {
        for key in ["command", "env"] {
            if has(key) {
                return Err(wrong(key, "goes with command, not url: write one of them"));
            }
        }
        let url = match of("url").as_slice() {
            [(rest, Value::Str(url))] if rest.is_empty() && valid_url(url) => url.clone(),
            _ => {
                return Err(wrong(
                    "url",
                    "must start with https:// (or http:// for this machine), no spaces",
                ));
            }
        };
        let bearer =
            match of("bearer").as_slice() {
                [] => None,
                given => Some(value(given).ok_or_else(|| {
                    wrong("bearer", "must be text or { secret = … } or { env = … }")
                })?),
            };
        let headers =
            named(&of("headers"), valid_header).ok_or_else(|| wrong("headers", values))?;
        let sse = match of("transport").as_slice() {
            [] => false,
            [([], Value::Str(transport))] if transport == "http" || transport == "sse" => {
                transport == "sse"
            }
            _ => return Err(wrong("transport", "must be \"http\" or \"sse\"")),
        };
        match sse {
            true => Reach::Sse {
                url,
                bearer,
                headers,
            },
            false => Reach::Url {
                url,
                bearer,
                headers,
            },
        }
    };
    let timeout_ms = match of("timeout_ms").as_slice() {
        [] => TIMEOUT_DEFAULT,
        [([], Value::Int(ms))] => u64::try_from(*ms)
            .ok()
            .filter(|ms| (TIMEOUT_MIN..=TIMEOUT_MAX).contains(ms))
            .ok_or_else(|| {
                wrong(
                    "timeout_ms",
                    &format!("must be a whole number from {TIMEOUT_MIN} to {TIMEOUT_MAX}"),
                )
            })?,
        _ => {
            return Err(wrong(
                "timeout_ms",
                &format!("must be a whole number from {TIMEOUT_MIN} to {TIMEOUT_MAX}"),
            ));
        }
    };
    Ok(McpServer {
        name: name.to_owned(),
        reach,
        timeout_ms,
        line,
    })
}

/// `env`、`headers`：一个名字一格，名字合 `valid` 的，值照 [`value`]；有一项不合的没有。照写的先后。
#[optimize(size)]
fn named(
    fields: &[(&[String], &Value)],
    valid: fn(&str) -> bool,
) -> Option<Vec<(String, EnvValue)>> {
    let mut names: Vec<&str> = Vec::new();
    for (path, _) in fields {
        let name = path.first()?;
        if !names.contains(&name.as_str()) {
            names.push(name);
        }
    }
    names
        .into_iter()
        .map(|name| {
            if !valid(name) {
                return None;
            }
            let own: Vec<(&[String], &Value)> = fields
                .iter()
                .filter(|(path, _)| path[0] == name)
                .map(|(path, v)| (&path[1..], *v))
                .collect();
            Some((name.to_owned(), value(&own)?))
        })
        .collect()
}

/// 一个值：字（没有 NUL），或者正好一格的引用 `{ secret = … }`、`{ env = … }`。
#[optimize(size)]
fn value(given: &[(&[String], &Value)]) -> Option<EnvValue> {
    match given {
        [([], Value::Str(text))] => (!text.contains('\0')).then(|| EnvValue::Text(text.clone())),
        [(rest, Value::Str(name))] if rest.len() == 1 => match rest[0].as_str() {
            "secret" => Some(EnvValue::Reference(Reference::Secret(name.clone()))),
            "env" => Some(EnvValue::Reference(Reference::Env(name.clone()))),
            _ => None,
        },
        _ => None,
    }
}

/// 网址的写法：`https://` 或 `http://` 开头，后面还有字，没有空白、控制字符。`http://` 只给本机地址，连的时候认。
#[optimize(size)]
fn valid_url(url: &str) -> bool {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"));
    rest.is_some_and(|rest| !rest.is_empty())
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// 环境变量名：不是空的，没有 `=` 和 NUL。
#[optimize(size)]
fn valid_variable(name: &str) -> bool {
    !name.is_empty() && !name.contains(['=', '\0'])
}

/// 请求头的名字：字母、数字、`-`，不是空的；`Authorization` 归 `bearer`，规范的几个标准请求头归客户端。
#[optimize(size)]
fn valid_header(name: &str) -> bool {
    !name.is_empty()
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && ![
            "authorization",
            "mcp-session-id",
            "mcp-protocol-version",
            "mcp-method",
            "mcp-name",
        ]
        .contains(&name.to_ascii_lowercase().as_str())
}

/// 服务名合不合写法。
#[optimize(size)]
pub fn valid_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.chars().count() <= NAME_CHARS
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// 配置里的开关：`features.mcp-<名字> = false` 的关着，别的（没写的）开着；`features."*"` 是没写的那一格（同旧程序
/// `skills/switches.rs`）。
#[optimize(size)]
pub fn switched_on(doc: &toml::Doc, feature: &str) -> bool {
    let at = |key: &str| match doc.get(&["features", key]) {
        Some(Value::Bool(on)) => Some(*on),
        _ => None,
    };
    at(feature).or_else(|| at("*")).unwrap_or(true)
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
