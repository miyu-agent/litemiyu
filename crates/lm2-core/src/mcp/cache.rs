//! 目录缓存（照旧程序 `mcp/cache.rs`）：列完的写进缓存目录的 `mcp/<服务名>.json`，记着认这个服务的那两格（起它的命令、环境
//! 变量的写法；网址的是网址和请求头的名字）、认出来的时代、每件工具的原文、给模型的说明；一样的不写。开会话时那两格没变的
//! 照它先列上工具（调到时才起），连的时候照记着的时代直接说。派生的数据：读不成、写不成的当没有。
//!
//! 写法同旧程序（字段名、时代的写法 `{"era":"legacy","version":"…"}`），旧程序写的缓存这里认得；这里写成紧凑的一行（旧的是
//! 缩进的，旧程序照样认得）。交进来的服务（`litemiyu acp` 带来的）照遮过的一份认（[`masked`]）：命令、网址换成哈希，环境
//! 变量、令牌、请求头只留名字，值一个都不落盘。旧程序的哈希是 SHA-256，这里没有现成的，用两遍 FNV-1a 凑成 128 位：只用来认
//! 缓存，不防人猜。

use std::path::{Path, PathBuf};

use super::client::Era;
use super::config::{EnvValue, McpServer, Reach};
use super::json::J;

/// 缓存里记着的。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Remembered {
    pub era: Era,
    /// 每件工具的原文。
    pub tools: Vec<J>,
    pub instructions: Option<String>,
}

/// 服务 `service` 的缓存在哪：缓存目录 `cache` 下的 `mcp/<服务名>.json`。
#[optimize(size)]
pub(crate) fn path(cache: &Path, service: &str) -> PathBuf {
    cache.join("mcp").join(format!("{service}.json"))
}

/// 缓存照什么认这个服务：命令的是命令和环境变量的写法（引用的照引用写，不取值；直接写了值的记值的 SHA-256，不记值本身：
/// 配置里可以直接写令牌，2026-11-28 帮手八十四，审计 LM-36）；网址的是网址和请求头的名字（有令牌的另记一个 `Authorization`）。
/// 换了令牌，网址的目录照旧能用；命令的照旧算变了。
#[optimize(size)]
fn key(server: &McpServer) -> (Vec<String>, Vec<String>) {
    match &server.reach {
        Reach::Command { command, env } => (
            command.clone(),
            env.iter()
                .map(|(name, value)| match value {
                    EnvValue::Text(text) => {
                        format!(
                            "{name}={DIGEST}{}",
                            crate::drivers::media::sha256(text.as_bytes())
                        )
                    }
                    EnvValue::Reference(reference) => format!("{name}={}", reference.toml()),
                })
                .collect(),
        ),
        Reach::Url {
            url,
            bearer,
            headers,
        }
        | Reach::Sse {
            url,
            bearer,
            headers,
        } => (
            vec![url.clone()],
            bearer
                .as_ref()
                .map(|_| "Authorization".to_owned())
                .into_iter()
                .chain(headers.iter().map(|(name, _)| name.clone()))
                .collect(),
        ),
    }
}

/// 直接写了值的环境变量在缓存里记成这个开头接值的 SHA-256。
const DIGEST: &str = "sha256:";

/// 这一步以前写的缓存（直接写了值的环境变量记的是值本身，LM-36）：`名字=值`，值不是引用（`{` 开头）、也不是摘要。
#[optimize(size)]
fn plain(entry: &str) -> bool {
    entry
        .split_once('=')
        .is_some_and(|(_, value)| !value.starts_with('{') && !value.starts_with(DIGEST))
}

/// 交进来的服务照什么认缓存：遮过的一份。命令、网址换成哈希，环境变量、令牌、请求头只留名字。
#[optimize(size)]
pub(crate) fn masked(server: &McpServer) -> McpServer {
    let hidden = |parts: &[String]| format!("handed:{}", hash(parts.join("\0").as_bytes()));
    let names = |pairs: &[(String, EnvValue)]| {
        pairs
            .iter()
            .map(|(name, _)| (name.clone(), EnvValue::Text(String::new())))
            .collect()
    };
    let reach = match &server.reach {
        Reach::Command { command, env } => Reach::Command {
            command: vec![hidden(command)],
            env: names(env),
        },
        Reach::Url {
            url,
            bearer,
            headers,
        } => Reach::Url {
            url: hidden(std::slice::from_ref(url)),
            bearer: bearer.as_ref().map(|_| EnvValue::Text(String::new())),
            headers: names(headers),
        },
        Reach::Sse {
            url,
            bearer,
            headers,
        } => Reach::Sse {
            url: hidden(std::slice::from_ref(url)),
            bearer: bearer.as_ref().map(|_| EnvValue::Text(String::new())),
            headers: names(headers),
        },
    };
    McpServer {
        reach,
        ..server.clone()
    }
}

/// 两遍 FNV-1a（起点不同）凑成的 32 个十六进制字。
#[optimize(size)]
fn hash(bytes: &[u8]) -> String {
    let fnv = |mut h: u64| {
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h
    };
    format!(
        "{:016x}{:016x}",
        fnv(0xcbf2_9ce4_8422_2325),
        fnv(0x84222325_cbf29ce4)
    )
}

#[optimize(size)]
fn era_json(era: &Era) -> J {
    let (kind, version) = match era {
        Era::Modern(v) => ("modern", v),
        Era::Legacy(v) => ("legacy", v),
    };
    J::obj()
        .with("era", J::str_of(kind))
        .with("version", J::str_of(version))
}

/// 记下这一次认出来的时代、列出来的工具、给模型的说明，写在 `path`（`server` 是认服务的那一份）。一样的不写；写到旁边再改名。
#[optimize(size)]
pub(crate) fn write(path: &Path, server: &McpServer, remembered: &Remembered) {
    let (command, env) = key(server);
    let words = |list: Vec<String>| J::Arr(list.into_iter().map(J::Str).collect());
    let mut cached = J::obj()
        .with("command", words(command))
        .with("env", words(env))
        .with("era", era_json(&remembered.era))
        .with("tools", J::Arr(remembered.tools.clone()));
    if let Some(text) = &remembered.instructions {
        cached.set("instructions", J::str_of(text));
    }
    let mut bytes = Vec::new();
    cached.write(&mut bytes);
    if std::fs::read(path).is_ok_and(|had| had == bytes) {
        return;
    }
    let Some(dir) = path.parent() else {
        return;
    };
    let aside = dir.join(format!(
        ".{}.{}",
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        std::process::id()
    ));
    let written = crate::private::dirs(dir)
        .and_then(|()| crate::private::write(&aside, &bytes))
        .and_then(|()| std::fs::rename(&aside, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&aside);
    }
}

/// 服务 `server` 的缓存（在 `path`）：认服务的那两格和它记着的一样才算。没有的、对不上的、读不成的没有。
#[optimize(size)]
pub(crate) fn read(path: &Path, server: &McpServer) -> Option<Remembered> {
    let bytes = std::fs::read(path).ok()?;
    let mut cached = J::parse(&bytes).ok()?;
    let words = |value: Option<J>| -> Option<Vec<String>> {
        match value? {
            J::Arr(items) => items
                .into_iter()
                .map(|i| i.as_str().map(str::to_owned))
                .collect(),
            _ => None,
        }
    };
    let command = words(cached.take("command"))?;
    let env = words(cached.take("env"))?;
    // 这一步以前写的、记着值本身的：当场删掉（列完会照新的写法再写一份）。
    if env.iter().any(|e| plain(e)) {
        let _ = std::fs::remove_file(path);
        return None;
    }
    if (command, env) != key(server) {
        return None;
    }
    let era = cached.get("era")?;
    let version = era.text("version")?.to_owned();
    let era = match era.text("era")? {
        "modern" => Era::Modern(version),
        "legacy" => Era::Legacy(version),
        _ => return None,
    };
    // 读不成的那一件不要（同旧程序：要有名字、参数格式是对象）。
    let tools = match cached.take("tools")? {
        J::Arr(tools) => tools
            .into_iter()
            .filter(|t| {
                t.text("name").is_some_and(|n| !n.is_empty())
                    && t.get("inputSchema").is_some_and(J::is_object)
            })
            .collect(),
        _ => return None,
    };
    Some(Remembered {
        era,
        tools,
        instructions: cached.text("instructions").map(str::to_owned),
    })
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod tests;
