//! 目录缓存：照旧程序 `mcp/cache/tests.rs` 的几条。

use super::super::config::Reference;
use super::*;

fn server(command: &[&str], env: Vec<(String, EnvValue)>) -> McpServer {
    McpServer {
        name: "web".to_owned(),
        reach: Reach::Command {
            command: command.iter().map(|part| (*part).to_owned()).collect(),
            env,
        },
        timeout_ms: 600_000,
        line: None,
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test"
    ))
    .join(format!("mcp-cache-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn remembered(tools: &str) -> Remembered {
    Remembered {
        era: Era::Legacy("2025-11-25".to_owned()),
        tools: J::parse(tools.as_bytes())
            .unwrap()
            .as_array()
            .unwrap()
            .to_vec(),
        instructions: Some("Use fetch for pages.".to_owned()),
    }
}

#[test]
fn a_cache_is_used_only_while_the_command_and_env_are_the_same() {
    let dir = scratch("same");
    let env = vec![
        ("A".to_owned(), EnvValue::Text("1".to_owned())),
        (
            "TOKEN".to_owned(),
            EnvValue::Reference(Reference::Secret("github".to_owned())),
        ),
    ];
    let old = server(&["npx", "server"], env.clone());
    let at = path(&dir, "web");
    write(
        &at,
        &old,
        &remembered(r#"[{"name":"fetch","inputSchema":{"type":"object"}},{"name":"broken"}]"#),
    );
    let got = read(&at, &old).expect("一样的用");
    assert_eq!(got.era, Era::Legacy("2025-11-25".to_owned()));
    assert_eq!(got.instructions.as_deref(), Some("Use fetch for pages."));
    let names: Vec<&str> = got.tools.iter().filter_map(|t| t.text("name")).collect();
    assert_eq!(names, ["fetch"], "认不出的那一件不要");
    assert!(
        read(&at, &server(&["npx", "other"], env.clone())).is_none(),
        "命令变了不用"
    );
    let mut changed = env.clone();
    changed[0].1 = EnvValue::Text("2".to_owned());
    assert!(
        read(&at, &server(&["npx", "server"], changed)).is_none(),
        "环境变量变了不用"
    );
    let text = std::fs::read_to_string(&at).unwrap();
    assert!(
        text.contains(r#""TOKEN={ secret = \"github\" }""#),
        "引用照写法记，不取值：{text}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_missing_or_broken_cache_is_not_used() {
    let dir = scratch("broken");
    let at = path(&dir, "web");
    let one = server(&["x"], Vec::new());
    assert!(read(&at, &one).is_none());
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(&at, "{not json").unwrap();
    assert!(read(&at, &one).is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_url_server_is_keyed_by_its_url_and_header_names_not_values() {
    let dir = scratch("url");
    let web = |token: &str, team: &str| McpServer {
        name: "web".to_owned(),
        reach: Reach::Url {
            url: "https://example.invalid/mcp".to_owned(),
            bearer: Some(EnvValue::Text(token.to_owned())),
            headers: vec![("X-Team".to_owned(), EnvValue::Text(team.to_owned()))],
        },
        timeout_ms: 600_000,
        line: None,
    };
    let at = path(&dir, "web");
    write(&at, &web("t0k", "core"), &remembered("[]"));
    assert!(read(&at, &web("other", "blue")).is_some(), "换了值照旧能用");
    let text = std::fs::read_to_string(&at).unwrap();
    assert!(!text.contains("t0k") && !text.contains("core"), "{text}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_older_cache_written_by_the_old_program_still_reads() {
    let dir = scratch("old");
    let at = path(&dir, "web");
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    // 旧程序写的（`serde_json::to_vec_pretty`），没有说明那一格。
    std::fs::write(
        &at,
        "{\n  \"command\": [\n    \"x\"\n  ],\n  \"env\": [],\n  \"era\": {\n    \"era\": \"modern\",\n    \"version\": \"2026-07-28\"\n  },\n  \"tools\": [\n    {\n      \"inputSchema\": {},\n      \"name\": \"a\"\n    }\n  ]\n}",
    )
    .unwrap();
    let got = read(&at, &server(&["x"], Vec::new())).expect("认得");
    assert_eq!(got.era, Era::Modern("2026-07-28".to_owned()));
    assert_eq!(got.tools.len(), 1);
    assert_eq!(got.instructions, None);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_handed_server_is_remembered_without_its_words() {
    let handed = McpServer {
        name: "fake".to_owned(),
        reach: Reach::Command {
            command: vec!["/tmp/fake-mcp".to_owned(), "hunter2-arg".to_owned()],
            env: vec![(
                "FAKE_TOKEN".to_owned(),
                EnvValue::Text("s3cret-value".to_owned()),
            )],
        },
        timeout_ms: 600_000,
        line: None,
    };
    let dir = scratch("handed");
    let at = path(&dir, "fake");
    let key = masked(&handed);
    write(&at, &key, &remembered("[]"));
    let text = std::fs::read_to_string(&at).unwrap();
    for word in ["fake-mcp", "hunter2-arg", "s3cret-value"] {
        assert!(!text.contains(word), "缓存里不该有 {word}：{text}");
    }
    assert!(text.contains("FAKE_TOKEN"), "名字留着：{text}");
    assert!(read(&at, &masked(&handed)).is_some(), "同样交进来的认得");
    let _ = std::fs::remove_dir_all(dir);
}

/// LM-36（2026-11-28 帮手八十四）：`env` 里直接写的令牌不落进缓存（只记摘要），缓存文件 0600、目录 0700；改之前写的、记着值本身的
/// 缓存读到时删掉。
#[test]
fn a_token_written_in_env_never_reaches_the_cache() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("token");
    let token = "ghp_令牌😀secret-0123456789";
    let with = server(
        &["npx", "server"],
        vec![("GITHUB_TOKEN".to_owned(), EnvValue::Text(token.to_owned()))],
    );
    let at = path(&dir.join("cache"), "web");
    write(
        &at,
        &with,
        &remembered(r#"[{"name":"fetch","inputSchema":{"type":"object"}}]"#),
    );
    let text = std::fs::read_to_string(&at).unwrap();
    assert!(!text.contains(token) && !text.contains("ghp_"), "{text}");
    assert!(read(&at, &with).is_some(), "照摘要认得出同一个服务");
    let other = server(
        &["npx", "server"],
        vec![(
            "GITHUB_TOKEN".to_owned(),
            EnvValue::Text("别的令牌".to_owned()),
        )],
    );
    assert!(read(&at, &other).is_none(), "令牌换了照旧算变了");
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(&at), mode(at.parent().unwrap())), (0o600, 0o700));
    // 改之前写的：值本身在里面。读到时删掉。
    let old = format!(
        r#"{{"command":["npx","server"],"env":["GITHUB_TOKEN={token}"],"era":{{"era":"legacy","version":"2025-11-25"}},"tools":[]}}"#
    );
    std::fs::write(&at, old).unwrap();
    assert!(read(&at, &with).is_none());
    assert!(!at.exists(), "记着值本身的旧缓存删掉了");
    let _ = std::fs::remove_dir_all(dir);
}
