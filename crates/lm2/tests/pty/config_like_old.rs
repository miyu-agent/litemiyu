//! 配置的读法和报错、网络跳转照旧程序（2026-11-28 帮手九十三，第三轮功能核对的 C-309、D-9、C-311、D-10、C-302、C-405、A-1；期望照
//! 发行版 2026.11.3 同一个场景的输出写）。都不进全屏：`ask` 或者全屏在查参数时就退出。

use lm2_testkit::Reply;

use crate::cli::{Home, Input, config, json};
use crate::replies::says;
use crate::support::{served, served_replies};

/// 对话请求里的工具名，排好。
fn tool_names(body: &[u8]) -> Vec<String> {
    let value: serde_json::Value = serde_json::from_slice(body).expect("请求是 JSON");
    let mut names: Vec<String> = value["tools"]
        .as_array()
        .map(|tools| {
            tools
                .iter()
                .filter_map(|t| t["function"]["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    names.sort_unstable();
    names
}

/// C-309：预设里 `unlisted` 写了认不得的值，整份预设不算（`--preset` 报没有这一份；默认预设照全部功能），不悄悄只留列着的工具。
#[test]
fn a_preset_with_an_unknown_unlisted_value_is_no_preset() {
    let server = served(vec![says(&["好😀"])]);
    let home = Home::new(None);
    let preset = "\n[presets.x]\nunlisted = \"maybe\"\n\n[presets.x.features]\nread = true\n";
    home.write_config(&format!("{}{preset}", config(&server.base_url)));
    let out = home.run(&["ask", "--preset", "x", "只读一下"], Input::Null);
    assert_eq!(out.code, Some(2), "{out:?}");
    assert!(
        out.stderr.contains("'--preset' 的值无效：'x'"),
        "{}",
        out.stderr
    );
    assert!(server.requests().is_empty(), "什么都没发");
    home.write_config(&format!(
        "[sessions]\ndefault = \"x\"\n\n{}{preset}",
        config(&server.base_url)
    ));
    let out = home.run(&["ask", "默认预设写错了值"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let requests = server.requests();
    let tools = tool_names(&requests[0].body);
    assert!(
        tools.len() > 1 && tools.contains(&"shell".to_owned()),
        "照全部功能：{tools:?}"
    );
}

/// D-9：`config.toml` 超过 1 MiB 的不读、不是 UTF-8 的照旧程序说（不带完整路径、不露标准库的英文原话）、同一张表写两次指到后一次的
/// 表名。都以 1 退出，不发请求。
#[test]
fn an_unreadable_config_is_said_like_the_old_program() {
    let server = served(Vec::new());
    let home = Home::new(None);
    let base = config(&server.base_url);
    home.write_config(&base);
    let mut too_big = base.clone().into_bytes();
    too_big.extend_from_slice("\n# 注释😀".as_bytes());
    too_big.resize(too_big.len() + 2 * 1024 * 1024, b'x');
    too_big.push(b'\n');
    let mut not_utf8 = base.clone().into_bytes();
    not_utf8.extend_from_slice(b"\n# \xff\xfe bad\n");
    let dup = format!("{base}\n[models]\nchat = \"fake/m1\"\n");
    for (bytes, said) in [
        (
            too_big,
            "litemiyu: 无法读取配置：config.toml: over 1048576 bytes",
        ),
        (not_utf8, "litemiyu: 无法读取配置：config.toml: not UTF-8"),
        (
            dup.into_bytes(),
            "litemiyu: 无法读取配置：config.toml 第 11 行第 2 列有 TOML 语法错误",
        ),
    ] {
        std::fs::write(home.data.join("config").join("config.toml"), bytes).expect("写得进");
        let out = home.run(&["ask", "--format", "json", "hi"], Input::Null);
        assert_eq!(out.code, Some(1), "{out:?}");
        assert_eq!(out.stderr.trim_end(), said);
        assert_eq!(json(out.stdout.trim())["reason"], "failed");
    }
    assert!(server.requests().is_empty(), "什么都没发");
}

/// C-311、D-9：`secrets.toml` 写坏了，整个配置读不了，说哪一行哪一列（不管 key 是不是从它取）；不说成「没有可用的模型」，也不照常跑。
#[test]
fn a_broken_secrets_file_is_said_with_its_line() {
    let server = served(vec![says(&["不该答"])]);
    let home = Home::new(Some(&server.base_url));
    let secrets = home.data.join("config").join("secrets.toml");
    std::fs::write(&secrets, "a = \"x\n").expect("写得进");
    let out = home.run(&["ask", "hi"], Input::Null);
    assert_eq!(out.code, Some(1), "{out:?}");
    assert_eq!(
        out.stderr.trim_end(),
        "litemiyu: 无法读取配置：secrets.toml 第 1 行第 7 列有 TOML 语法错误"
    );
    // key 从它取的：同样指出坏在哪一行，不说没有模型。
    home.write_config(
        &config(&server.base_url).replace("{ env = \"LITEMIYU_TEST_KEY\" }", "{ secret = \"fk\" }"),
    );
    std::fs::write(&secrets, "fk = [broken\n").expect("写得进");
    let out = home.run(&["ask", "--format", "json", "hi"], Input::Null);
    assert_eq!(out.code, Some(1), "{out:?}");
    assert!(
        out.stderr.contains("无法读取配置：secrets.toml 第 1 行"),
        "{}",
        out.stderr
    );
    assert!(!out.stderr.contains("没有可用的模型"), "{}", out.stderr);
    assert!(
        !out.stderr.contains("broken"),
        "不印密钥文件的原文：{}",
        out.stderr
    );
    assert!(server.requests().is_empty(), "什么都没发");
}

/// D-10：配置里直接写明文 key，同旧程序不认（密钥只走 `secrets.toml` 和环境变量）：请求不带认证头。
#[test]
fn a_literal_key_in_the_config_is_not_used() {
    let server = served(vec![says(&["好"])]);
    let home = Home::new(None);
    home.write_config(
        &config(&server.base_url).replace("{ env = \"LITEMIYU_TEST_KEY\" }", "\"sk-明文😀\""),
    );
    let out = home.run(&["ask", "hi"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].header("authorization"), None, "不带明文 key");
}

/// C-302：XDG 的变量写成相对路径的不认（同旧程序），数据照家目录下的默认放，不落进当前目录。
#[test]
fn relative_xdg_directories_are_ignored() {
    let server = served(vec![says(&["好"])]);
    let home = Home::new(None);
    let config_dir = home.home.join("配置😀");
    std::fs::create_dir_all(config_dir.join("litemiyu")).expect("建得了");
    std::fs::write(
        config_dir.join("litemiyu").join("config.toml"),
        config(&server.base_url),
    )
    .expect("写得进");
    let mut command = home.command(&["ask", "hi"]);
    command
        .env_remove("LITEMIYU_HOME")
        .env("XDG_CONFIG_HOME", &config_dir)
        .env("XDG_DATA_HOME", "rel/data")
        .env("XDG_STATE_HOME", "rel/state")
        .env("XDG_CACHE_HOME", "rel/cache");
    let out = crate::cli::run(&mut command, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(!home.work.join("rel").exists(), "没落进当前目录");
    assert!(
        home.home.join(".local/share/litemiyu").is_dir(),
        "照家目录下的默认"
    );
}

/// A-1：全屏 `--bare --preset x -s y` 三个一起写错，报的第一句同旧程序（先查只管新会话）。
#[test]
fn three_conflicting_options_say_the_old_first_conflict() {
    let home = Home::new(None);
    let out = home.run(&["--bare", "--preset", "x", "-s", "y"], Input::Null);
    assert_eq!(out.code, Some(2), "{out:?}");
    assert!(
        out.stderr
            .starts_with("litemiyu: '--preset' 不能和 '--session' 同时使用"),
        "{}",
        out.stderr
    );
}

/// C-405：模型的请求碰上 307 照原样重发到新地址（正文、认证头都带）；308 跳到别的主机（端口不同）照原样重发，认证头不带。
#[test]
fn redirects_are_followed_and_keys_stay_on_the_host() {
    let moved = Reply::error(307, &[("Location", "/v2/moved/chat/completions")], "");
    let server = served_replies(vec![moved, crate::cli::stream(says(&["跟过去了😀"]))]);
    let home = Home::new(Some(&server.base_url));
    let out = home.run(&["ask", "hi"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(out.stdout, "跟过去了😀\n");
    let requests = server.requests();
    assert_eq!(requests.len(), 2, "{requests:?}");
    assert_eq!(requests[1].method, "POST");
    assert_eq!(requests[1].path, "/v2/moved/chat/completions");
    assert_eq!(requests[1].body, requests[0].body, "正文照原样");
    assert_eq!(requests[1].header("authorization"), Some("Bearer sk-test"));
    let other = served(vec![says(&["另一台"])]);
    let elsewhere = format!("{}/chat/completions", other.base_url);
    let server = served_replies(vec![Reply::error(
        308,
        &[("Location", elsewhere.as_str())],
        "",
    )]);
    let home = Home::new(Some(&server.base_url));
    let out = home.run(&["ask", "hi"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(out.stdout, "另一台\n");
    let there = other.requests();
    assert_eq!(there.len(), 1);
    assert_eq!(there[0].header("authorization"), None, "跨主机不带 key");
    assert_eq!(there[0].body, server.requests()[0].body);
}
