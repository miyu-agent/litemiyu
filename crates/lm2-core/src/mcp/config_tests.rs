//! 配置里的 `[mcp.<名字>]`：照旧程序 `lm-kernel/src/config/mcp/configured/tests.rs` 的断言（`detail` 那一格这里没有，换成看
//! 英文那一句里点名的键）。

use super::*;

/// 两个服务，夹着别的设置。
const SETTINGS: &str = r#"#:schema ../../state/config/settings.schema.json

[ui]
language = "zh"

[mcp.github]
command = ["npx", "-y", "@modelcontextprotocol/server-github"]
env = { GITHUB_TOKEN = { secret = "github" }, LOG = "quiet" }
timeout_ms = 120000

[mcp.fetch]
command = ["uvx", "mcp-server-fetch"]
"#;

#[test]
fn every_table_under_mcp_is_one_server_named_by_its_key() {
    let (servers, problems) = configured(SETTINGS);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(servers.len(), 2);
    let github = &servers[0];
    assert_eq!(github.name, "github");
    assert_eq!(
        github.reach,
        Reach::Command {
            command: ["npx", "-y", "@modelcontextprotocol/server-github"]
                .map(String::from)
                .to_vec(),
            env: vec![
                (
                    "GITHUB_TOKEN".to_string(),
                    EnvValue::Reference(Reference::Secret("github".to_string()))
                ),
                ("LOG".to_string(), EnvValue::Text("quiet".to_string())),
            ],
        }
    );
    assert_eq!(github.timeout_ms, 120_000);
    assert_eq!(github.line, Some(6));
    let fetch = &servers[1];
    assert_eq!(fetch.name, "fetch");
    assert_eq!(fetch.timeout_ms, TIMEOUT_DEFAULT);
    assert_eq!(fetch.line, Some(11));
}

#[test]
fn the_dotted_and_inline_ways_of_writing_read_the_same() {
    let text = "mcp.fetch.command = [\"uvx\", \"mcp-server-fetch\"]\nmcp.time = { command = [\"uvx\", \"mcp-server-time\"] }\n";
    let (servers, problems) = configured(text);
    assert!(problems.is_empty(), "{problems:?}");
    let names: Vec<&str> = servers.iter().map(|server| server.name.as_str()).collect();
    assert_eq!(names, ["fetch", "time"]);
    assert_eq!(servers[1].line, Some(2));
}

#[test]
fn a_wrong_server_is_left_out_and_reported_on_its_line() {
    let text = r#"[mcp.good]
command = ["uvx", "mcp-server-fetch"]

[mcp.Bad]
command = ["x"]

[mcp.empty]
command = []

[mcp.extra]
command = ["x"]
name = "extra"

[mcp.slow]
command = ["x"]
timeout_ms = 10
"#;
    let (servers, problems) = configured(text);
    let names: Vec<&str> = servers.iter().map(|server| server.name.as_str()).collect();
    assert_eq!(names, ["good"], "写错的那几个不收，别的照收");
    let found: Vec<(Option<usize>, Code, Option<&str>)> = problems
        .iter()
        .map(|p| (p.line, p.code, p.server.as_deref()))
        .collect();
    assert_eq!(
        found,
        [
            (Some(4), Code::BadMcp, Some("Bad")),
            (Some(7), Code::BadMcp, Some("empty")),
            (Some(12), Code::UnknownKey, Some("extra")),
            (Some(14), Code::BadMcp, Some("slow")),
        ]
    );
    assert!(problems[1].message.contains("mcp.empty.command"));
    assert!(problems[2].message.contains("mcp.extra.name"));
    assert!(problems[3].message.contains("mcp.slow.timeout_ms"));
}

#[test]
fn mcp_written_as_a_value_is_one_problem() {
    let (servers, problems) = configured("mcp = \"github\"\n");
    assert!(servers.is_empty());
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].code, Code::BadMcp);
    assert_eq!(problems[0].line, Some(1));
    assert_eq!(problems[0].server.as_deref(), Some("mcp"));
    let (servers, problems) = configured("[mcp]\ngithub = \"npx\"\n");
    assert!(servers.is_empty());
    assert_eq!(problems[0].server.as_deref(), Some("github"));
    assert_eq!(problems[0].line, Some(2));
}

#[test]
fn urls_tokens_and_headers() {
    let text = "[mcp.web]\nurl = \"https://example.invalid/mcp\"\nbearer = { env = \"TOKEN\" }\nheaders = { X-Team = \"core\" }\n\n\
                [mcp.mixed]\nurl = \"https://x\"\ncommand = [\"y\"]\n\n[mcp.plain]\nurl = \"ftp://x\"\n\n\
                [mcp.auth]\nurl = \"https://x\"\nheaders = { Authorization = \"Basic a\" }\n";
    let (servers, problems) = configured(text);
    assert_eq!(servers.len(), 1);
    assert_eq!(
        servers[0].reach,
        Reach::Url {
            url: "https://example.invalid/mcp".into(),
            bearer: Some(EnvValue::Reference(Reference::Env("TOKEN".into()))),
            headers: vec![("X-Team".into(), EnvValue::Text("core".into()))],
        }
    );
    let named: Vec<_> = problems.iter().map(|p| p.server.as_deref()).collect();
    assert_eq!(named, [Some("mixed"), Some("plain"), Some("auth")]);
}

#[test]
fn nothing_to_read_is_nothing() {
    assert_eq!(
        configured("[ui]\nlanguage = \"zh\"\n"),
        (Vec::new(), Vec::new())
    );
    assert_eq!(configured(""), (Vec::new(), Vec::new()));
    assert_eq!(configured("[mcp.x\n"), (Vec::new(), Vec::new()));
    let bom = format!("\u{FEFF}{SETTINGS}");
    assert_eq!(configured(&bom).0.len(), 2, "开头的 BOM 不碍事");
}

#[test]
fn switches_default_to_on() {
    let doc = toml::parse("[features]\nmcp-a = false\n").unwrap();
    assert!(!switched_on(&doc, "mcp-a"));
    assert!(switched_on(&doc, "mcp-b"));
    let doc = toml::parse("[features]\n\"*\" = false\nmcp-b = true\n").unwrap();
    assert!(!switched_on(&doc, "mcp-a"));
    assert!(switched_on(&doc, "mcp-b"));
}
