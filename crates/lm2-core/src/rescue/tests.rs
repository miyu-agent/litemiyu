//! 应急模式进界面以前：给了什么、缺什么，配置读不了照样起（照旧程序 `rescue/tests.rs` 搬，断言没改；`prepare` 多交回一份配置、
//! 数据那几处由调的一方给）。环境一律是测试给的一份，数据那几处在临时目录里。

use std::collections::HashMap;

use super::{API, API_KEY, Args, BASE_URL, MODEL, NotReady, prepare};
use crate::setup::Paths;

/// 假 key。
const KEY: &str = "sk-FAKE-rescue-not-real";

/// 命令行读好的三个带值的。
fn args(list: &[&str]) -> Args {
    let mut values: HashMap<&str, String> = HashMap::new();
    let mut rest = list.iter();
    while let Some(arg) = rest.next() {
        if let Some(name) = arg.strip_prefix("--").filter(|name| *name != "rescue") {
            values.insert(name, rest.next().expect("带值").to_string());
        }
    }
    Args {
        base_url: values.remove("base-url"),
        model: values.remove("model"),
        api: values.remove("api"),
    }
}

fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    move |name: &str| map.get(name).cloned()
}

fn scratch(name: &str) -> std::path::PathBuf {
    let base = std::env::var_os("CARGO_TARGET_TMPDIR")
        .map_or_else(std::env::temp_dir, std::path::PathBuf::from);
    let dir = base.join(format!("lm2-rescue-{name}-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    dir
}

#[test]
fn nothing_given_and_no_config_says_what_is_missing() {
    let home = scratch("nothing");
    let paths = Paths::under(&home);
    let missing = prepare(&args(&["--rescue"]), env(&[]), &paths);
    assert_eq!(
        missing.err(),
        Some(NotReady::Missing(vec![BASE_URL, MODEL], None))
    );
    let only_url = prepare(
        &args(&["--rescue"]),
        env(&[(BASE_URL, "http://127.0.0.1:9/v1")]),
        &paths,
    );
    assert_eq!(only_url.err(), Some(NotReady::Missing(vec![MODEL], None)));
    let only_key = prepare(&args(&["--rescue"]), env(&[(API_KEY, KEY)]), &paths);
    assert_eq!(
        only_key.err(),
        Some(NotReady::Missing(vec![BASE_URL, MODEL], None))
    );
    assert!(!home.exists(), "一个目录都不建");
}

#[test]
fn the_command_line_beats_the_environment_and_a_key_is_optional() {
    let home = scratch("given");
    let given = env(&[
        (BASE_URL, "http://wrong.invalid"),
        (MODEL, "m-env"),
        (API, "anthropic"),
    ]);
    let read = args(&["--rescue", "--base-url", "http://127.0.0.1:9/v1"]);
    let (doc, prepared) = prepare(&read, given, &Paths::under(&home)).expect("给齐了");
    assert!(prepared.keyless, "没给 key");
    assert_eq!(prepared.chat.as_deref(), Some("rescue/m-env"));
    assert_eq!(doc.str(&["models", "chat"]), Some("rescue/m-env"));
    assert_eq!(
        doc.str(&["providers", "rescue", "base_url"]),
        Some("http://127.0.0.1:9/v1")
    );
    assert_eq!(
        doc.str(&["providers", "rescue", "driver"]),
        Some("anthropic")
    );
    assert!(!home.exists());
}

#[test]
fn a_broken_config_still_starts_and_a_bad_value_is_named() {
    let home = scratch("broken");
    let paths = Paths::under(&home);
    let config = home.join("config");
    std::fs::create_dir_all(&config).expect("建得了");
    std::fs::write(config.join("config.toml"), "[[[").expect("写得进");
    let given = env(&[
        (BASE_URL, "http://127.0.0.1:9/v1"),
        (MODEL, "m"),
        (API_KEY, KEY),
    ]);
    let (doc, prepared) = prepare(&args(&["--rescue"]), given, &paths).expect("配置坏了照样起");
    let why = prepared.unreadable.expect("说了配置读不了");
    assert!(why.contains("config.toml"), "{why}");
    assert!(!prepared.keyless);
    assert_eq!(doc.str(&["providers", "rescue", "key"]), Some(KEY));

    let alone = prepare(&args(&["--rescue"]), env(&[]), &paths);
    assert!(
        matches!(&alone, Err(NotReady::Missing(_, Some(why))) if why.contains("config.toml")),
        "没给、配置又坏了：照实说两样"
    );
    let bad = prepare(
        &args(&["--rescue", "--api", "gpt"]),
        env(&[(BASE_URL, "http://127.0.0.1:9/v1"), (MODEL, "m")]),
        &paths,
    );
    assert_eq!(bad.err(), Some(NotReady::Bad(API)));
    let bad = prepare(
        &args(&["--rescue", "--base-url", "nowhere"]),
        env(&[(MODEL, "m")]),
        &paths,
    );
    assert_eq!(bad.err(), Some(NotReady::Bad(BASE_URL)));
    std::fs::remove_dir_all(&home).expect("删得掉");
}

/// 配置读得了：给的那一家盖在上面（配置里原来的 `rescue` 那一家的几项去掉），别的几家照旧。
#[test]
fn the_given_provider_sits_on_top_of_a_readable_config() {
    let home = scratch("ontop");
    let paths = Paths::under(&home);
    std::fs::create_dir_all(&paths.config).expect("建得了");
    let config = "[providers.deepseek]\ndriver = \"openai-chat\"\nkey = { secret = \"deepseek\" }\n\n\
                  [providers.rescue]\ncatalog = \"openai\"\n\n[models]\nchat = \"deepseek/deepseek-chat\"\n";
    std::fs::write(paths.config_file(), config).expect("写得进");
    let (alone, prepared) = prepare(&args(&["--rescue"]), env(&[]), &paths).expect("配置里有");
    assert_eq!(prepared.chat.as_deref(), Some("deepseek/deepseek-chat"));
    assert!(!prepared.keyless, "没给供应商，不说没给 key");
    assert_eq!(
        alone.str(&["providers", "rescue", "catalog"]),
        Some("openai")
    );
    let given = env(&[(BASE_URL, "http://127.0.0.1:9/v1"), (MODEL, "m-1")]);
    let (doc, _) = prepare(&args(&["--rescue"]), given, &paths).expect("给齐了");
    assert_eq!(doc.str(&["models", "chat"]), Some("rescue/m-1"));
    assert_eq!(doc.str(&["providers", "rescue", "catalog"]), None);
    assert_eq!(
        doc.str(&["providers", "deepseek", "driver"]),
        Some("openai-chat")
    );
    std::fs::remove_dir_all(&home).expect("删得掉");
}
