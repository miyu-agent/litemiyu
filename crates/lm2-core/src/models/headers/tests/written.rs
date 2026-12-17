//! 施工 PH-1（同 Miyu `provider/tests/written.rs`）：配置里手写的 `providers.<编号>.headers`。

use super::*;

fn doc(text: &str) -> crate::toml::Doc {
    crate::toml::parse(text).expect("写法对")
}

/// 每一条 `名字: 值`：两头的空白去掉，同名的后写的算，照写的先后。
#[test]
fn lines_are_trimmed_and_the_last_of_a_name_counts() {
    let doc = doc(
        "[providers.relay]\nheaders = [\"  X-Model :  {model}  \", \"x-a: 1\", \"X-A: 2\", \"Authorization: Bearer {secret:relay}\"]\n",
    );
    assert_eq!(
        written(&doc, "relay"),
        Ok(vec![
            ("X-Model".to_owned(), "{model}".to_owned()),
            ("X-A".to_owned(), "2".to_owned()),
            (
                "Authorization".to_owned(),
                "Bearer {secret:relay}".to_owned()
            ),
        ])
    );
    assert_eq!(written(&doc, "other"), Ok(Vec::new()), "没写的是空的");
}

/// 发请求的一方自己写的那几个头（不分大小写）、不是 HTTP 头名字的、值里有控制字符的、模板认不出的、不是字的列表的，都算写错；
/// 原话带供应商和头名，不带值。
#[test]
fn reserved_names_bad_names_and_bad_templates_are_errors_without_the_value() {
    let token = "sk-live-0123456789abcdef";
    for reserved in RESERVED {
        let upper = reserved.to_ascii_uppercase();
        let error = line(&format!("{upper}: {token}")).expect_err(reserved);
        assert!(error.contains("cannot be written"), "{error}");
        assert!(!error.contains("sk-live"), "{error}");
    }
    for bad in [
        format!("X Bad: {token}"),
        format!("X-Ok {token}"),
        format!("X-Ok: {token}\u{7}"),
        format!("X-Ok: {token} {{models}}"),
        format!("X-Ok: {token} {{model"),
        format!(": {token}"),
    ] {
        let error = line(&bad).expect_err(&bad);
        assert!(!error.contains("sk-live"), "{error}");
    }
    let error = written(
        &doc(&format!(
            "[providers.relay]\nheaders = [\"X-Ok: {token} {{nope}}\"]\n"
        )),
        "relay",
    )
    .expect_err("认不出的占位");
    assert!(
        error.starts_with("provider \"relay\": header \"X-Ok\""),
        "{error}"
    );
    assert!(error.contains("{model}"), "列出能写的：{error}");
    assert!(!error.contains("sk-live"), "{error}");
    assert!(written(&doc("[providers.relay]\nheaders = \"X-A: 1\"\n"), "relay").is_err());
    assert!(written(&doc("[providers.relay]\nheaders = [1]\n"), "relay").is_err());
    // 写成一张表的不是这一种写法：核心不收（界面照「已忽略」列它，`lm2-ui` 的 `problems.rs`）。
    assert_eq!(
        written(&doc("[providers.relay.headers]\nX-A = \"1\"\n"), "relay"),
        Ok(Vec::new())
    );
}

/// 一条最多 8192 个字符：放得下长的 JWT，再长的算写错。
#[test]
fn a_long_token_fits() {
    let jwt = "e".repeat(MAX_CHARS - "Authorization: Bearer ".len());
    assert!(line(&format!("Authorization: Bearer {jwt}")).is_ok());
    assert!(line(&format!("Authorization: Bearer {jwt}e")).is_err());
}

/// 拼供应商时取好引用：取不到的原话同 Miyu（`provider "<编号>" header "<名字>" has no usable {secret:<名字>}`），不带值；
/// 写错了的整个不收、不算取不到。
#[test]
fn resolving_names_the_missing_reference_and_skips_a_wrong_list() {
    let text =
        "[providers.relay]\nheaders = [\"X-Token: Bearer {secret:relay}\", \"X-Model: {model}\"]\n";
    let none = |_: &Ref| None;
    assert_eq!(
        resolved(&doc(text), "relay", &none).map(|h| h.len()),
        Err(r#"provider "relay" header "X-Token" has no usable {secret:relay}"#.to_owned())
    );
    let found = |_: &Ref| Some("tok-1".to_owned());
    let got = resolved(&doc(text), "relay", &found).expect("取得到");
    let values: Vec<(&str, Option<String>)> = got
        .iter()
        .map(|(name, template)| (name.as_str(), template.finish("s", None)))
        .collect();
    assert_eq!(
        values,
        [
            ("X-Token", Some("Bearer tok-1".to_owned())),
            ("X-Model", None)
        ]
    );
    let wrong = "[providers.relay]\nheaders = [\"Host: x\", \"X-Token: {secret:relay}\"]\n";
    assert_eq!(
        resolved(&doc(wrong), "relay", &none).map(|h| h.len()),
        Ok(0)
    );
}

/// 手写的同名（不分大小写）盖过档案的，接在后面；别的档案的头照旧，一个字节不变。
#[test]
fn written_headers_replace_the_profiles_of_the_same_name() {
    let profile = [
        ("User-Agent".to_owned(), "opencode/2.0.21".to_owned()),
        (
            "x-opencode-session".to_owned(),
            "ses_{session_digest}".to_owned(),
        ),
    ];
    let mine = [(
        "user-agent".to_owned(),
        resolve("relay-ua", &|_| None).expect("没有引用"),
    )];
    let all = with_written(&profile, &mine);
    let shown: Vec<(&str, Option<String>)> = all
        .iter()
        .map(|(name, template)| (name.as_str(), template.finish("ses-1", None)))
        .collect();
    assert_eq!(
        shown,
        [
            (
                "x-opencode-session",
                Some("ses_4892557fffff09df36791e54c5".to_owned())
            ),
            ("user-agent", Some("relay-ua".to_owned())),
        ]
    );
}

/// 出厂的档案里每一条头的模板都查得过（查不过的那一条读档案时会被悄悄挑掉）。
#[test]
fn every_profile_header_passes_the_check() {
    let profiles = crate::toml::parse(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../resources/models/profiles.toml"
    )))
    .expect("读得懂");
    let mut seen = 0;
    for (path, value) in &profiles.entries {
        if let ([top, _, headers, name], crate::toml::Value::Str(template)) =
            (path.as_slice(), value)
            && top == "providers"
            && headers == "headers"
        {
            assert_eq!(check(template), Ok(()), "{name}");
            assert!(references(template).is_empty(), "出厂的不引用密钥：{name}");
            seen += 1;
        }
    }
    assert!(seen >= 5, "opencode、opencode-go 的头都在：{seen}");
}
