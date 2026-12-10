//! 编辑器在开会话时带来的 MCP 服务（`litemiyu acp` 的 `session/new`、`session/load`、`session/resume` 的 `mcpServers`）换成配置
//! 里的写法（照旧程序 `crates/litemiyu/src/cli/acp/servers.rs`）。
//!
//! 换的办法是拼成一小段配置的字、照读配置的那一个函数读（[`super::configured`]）：命令、网址、环境变量名、请求头名的规矩和配置
//! 里写的是同一套。一个服务拼一段、读一次，哪一个不合规矩只丢它自己。环境变量、请求头的值是凭据（规范：不记日志、不落盘）：
//! 只放在内存里交给 [`super::Servers::read`]（它不替交进来的服务写原文进目录缓存），这里的报错只说哪一格不对，不带值。
//!
//! 和旧程序不一样的一处：拼配置的字时照 TOML 的规矩转义（旧的照 JSON 的写法，删除符这类字 TOML 读不成，那个服务被丢掉）。

use super::config::{McpServer, NAME_CHARS, configured};
use super::json::J;
use crate::toml::quoted;

/// 编辑器带来的那一串（`given` 是 `mcpServers` 的原文；不是数组的照没带办）里收下的服务，和没收的几个：编辑器给的名字、原因。
#[optimize(size)]
pub fn read(given: &[u8]) -> (Vec<McpServer>, Vec<(String, String)>) {
    let value = J::parse(given).unwrap_or(J::Null);
    let mut taken: Vec<McpServer> = Vec::new();
    let mut refused = Vec::new();
    for entry in value.as_array().unwrap_or_default() {
        let shown = entry.text("name").unwrap_or_default();
        let read =
            one(entry).and_then(
                |server| match taken.iter().any(|had| had.name == server.name) {
                    true => Err(format!("another server is already named {}", server.name)),
                    false => Ok(server),
                },
            );
        match read {
            Ok(server) => taken.push(server),
            Err(why) => refused.push((shown.to_owned(), why)),
        }
    }
    (taken, refused)
}

/// 一个服务：拼成 `[mcp.<名字>]` 的一段，照配置的规矩读。
#[optimize(size)]
fn one(entry: &J) -> Result<McpServer, String> {
    let mut text = format!("[mcp.{}]\n", slug(entry.text("name").unwrap_or_default()));
    match entry.text("type") {
        // 没写哪一种的是标准输入输出的（规范里它不带 `type`）。
        None | Some("stdio") => {
            let command = entry.text("command").ok_or("command is missing")?;
            let args = match entry.get("args") {
                None | Some(J::Null) => &[][..],
                Some(J::Arr(args)) => args.as_slice(),
                Some(_) => return Err("args must be a list of words".to_owned()),
            };
            let mut words = vec![quoted(command)];
            for arg in args {
                words.push(quoted(arg.as_str().ok_or("args must be a list of words")?));
            }
            text.push_str(&format!("command = [{}]\n", words.join(", ")));
            let env = pairs(entry.get("env")).ok_or("env must be a list of name and value")?;
            if !env.is_empty() {
                text.push_str(&format!("env = {}\n", table(&env)));
            }
        }
        Some("http") => {
            let url = entry.text("url").ok_or("url is missing")?;
            text.push_str(&format!("url = {}\n", quoted(url)));
            let mut headers =
                pairs(entry.get("headers")).ok_or("headers must be a list of name and value")?;
            // 令牌在配置里另有一格（`bearer`）：`Bearer <令牌>` 的挪过去，别的写法留着，由下面照配置的规矩拒掉。
            let bearer = headers.iter().position(|(name, value)| {
                name.eq_ignore_ascii_case("authorization") && value.starts_with("Bearer ")
            });
            if let Some(at) = bearer {
                let (_, value) = headers.remove(at);
                let token = value.trim_start_matches("Bearer ").trim().to_owned();
                text.push_str(&format!("bearer = {}\n", quoted(&token)));
            }
            if !headers.is_empty() {
                text.push_str(&format!("headers = {}\n", table(&headers)));
            }
        }
        Some(_) => return Err("this transport is not supported (stdio and http are)".to_owned()),
    }
    let (mut servers, problems) = configured(&text);
    match (servers.pop(), problems.into_iter().next()) {
        (Some(mut server), None) => {
            server.line = None;
            Ok(server)
        }
        (_, Some(problem)) => Err(problem.message),
        (None, None) => {
            Err("it has a value that cannot be written in the configuration".to_owned())
        }
    }
}

/// 编辑器给的名字（给人看的，什么字都可能有）换成配置里的服务名：小写字母开头，只有小写字母、数字、`-`，最多 32 个。
#[optimize(size)]
fn slug(name: &str) -> String {
    let mut slug: String = name
        .chars()
        .map(|c| match c.is_ascii_alphanumeric() {
            true => c.to_ascii_lowercase(),
            false => '-',
        })
        .collect();
    if !slug.starts_with(|c: char| c.is_ascii_lowercase()) {
        slug.insert_str(0, "s-");
    }
    slug.truncate(NAME_CHARS);
    slug
}

/// `[{name, value}, …]` 读成一对对；没写的是空的，写得不对的没有。
#[optimize(size)]
fn pairs(given: Option<&J>) -> Option<Vec<(String, String)>> {
    match given {
        None | Some(J::Null) => Some(Vec::new()),
        Some(J::Arr(entries)) => entries
            .iter()
            .map(|entry| {
                Some((
                    entry.text("name")?.to_owned(),
                    entry.text("value")?.to_owned(),
                ))
            })
            .collect(),
        Some(_) => None,
    }
}

/// 一对对写成配置里的一张行内表。
#[optimize(size)]
fn table(pairs: &[(String, String)]) -> String {
    let written: Vec<String> = pairs
        .iter()
        .map(|(name, value)| format!("{} = {}", quoted(name), quoted(value)))
        .collect();
    format!("{{ {} }}", written.join(", "))
}

#[cfg(test)]
mod tests {
    use super::super::config::{EnvValue, Reach};
    use super::read;

    #[test]
    fn a_stdio_server_becomes_a_command_with_its_environment() {
        let (taken, refused) = read(
            br#"[{"name":"My Files 2","command":"/usr/bin/mcp-files","args":["--root","a \"quoted\" dir\n"],"env":[{"name":"TOKEN","value":"s3cr\\et"}]}]"#,
        );
        assert!(refused.is_empty(), "{refused:?}");
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0].name, "my-files-2");
        let Reach::Command { command, env } = &taken[0].reach else {
            panic!("是命令的：{:?}", taken[0].reach);
        };
        assert_eq!(
            command,
            &["/usr/bin/mcp-files", "--root", "a \"quoted\" dir\n"]
        );
        assert_eq!(
            env,
            &[("TOKEN".to_string(), EnvValue::Text("s3cr\\et".to_string()))]
        );
    }

    #[test]
    fn an_http_server_becomes_a_url_and_the_bearer_token_moves_to_its_own_field() {
        let (taken, refused) = read(
            br#"[{"type":"http","name":"web","url":"https://example.invalid/mcp","headers":[{"name":"Authorization","value":"Bearer abc"},{"name":"X-Team","value":"blue"}]}]"#,
        );
        assert!(refused.is_empty(), "{refused:?}");
        let Reach::Url {
            url,
            bearer,
            headers,
        } = &taken[0].reach
        else {
            panic!("是网址的：{:?}", taken[0].reach);
        };
        assert_eq!(url, "https://example.invalid/mcp");
        assert_eq!(bearer, &Some(EnvValue::Text("abc".to_string())));
        assert_eq!(
            headers,
            &[("X-Team".to_string(), EnvValue::Text("blue".to_string()))]
        );
    }

    #[test]
    fn names_are_made_to_fit_and_what_does_not_fit_the_rules_is_refused_alone() {
        let (taken, refused) = read(
            r#"[
            {"name": "9 lives", "command": "a", "args": []},
            {"name": "中文名字", "command": "b", "args": []},
            {"name": "9-lives", "command": "c", "args": []},
            {"type": "sse", "name": "old", "url": "https://example.invalid/sse", "headers": []},
            {"name": "empty", "command": "", "args": []},
            {"type": "http", "name": "basic", "url": "https://example.invalid/mcp",
             "headers": [{"name": "Authorization", "value": "Basic c2VjcmV0"}]},
            {"name": "bad-env", "command": "d", "args": [], "env": [{"name": "A=B", "value": "c2VjcmV0"}]},
            {"name": "fine", "command": "e"}
        ]"#
            .as_bytes(),
        );
        let names: Vec<&str> = taken.iter().map(|server| server.name.as_str()).collect();
        assert_eq!(names, ["s-9-lives", "s-----", "fine"]);
        let refused_names: Vec<&str> = refused.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            refused_names,
            ["9-lives", "old", "empty", "basic", "bad-env"]
        );
        assert!(
            refused.iter().all(|(_, why)| !why.contains("c2VjcmV0")),
            "{refused:?}"
        );
        assert_eq!(read(b"null").0.len(), 0);
        assert_eq!(read(br#""x""#).0.len(), 0);
    }
}
