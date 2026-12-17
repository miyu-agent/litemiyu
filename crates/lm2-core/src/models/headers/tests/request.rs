//! 施工 PH-3（同 Miyu `headers/tests/request.rs`）：头模板里照这一次请求填的 `{model}`、`{context_window}`、`{max_output}`；
//! 施工 PH-1：`{secret:…}`、`{env:…}` 取好再填，报错不带值。

use super::*;

/// 一次请求：模型 `relay-m1`，窗口 200000，最大输出 8192。
fn sent() -> Sent<'static> {
    Sent {
        model: "relay-m1",
        context_window: Some(200_000),
        max_output: Some(8192),
    }
}

/// 引用照这几样取，别的取不到。
fn lookup(found: &'static [(&'static str, &'static str)]) -> impl Fn(&Ref) -> Option<String> {
    move |wanted: &Ref| {
        let name = match wanted {
            Ref::Secret(name) => format!("secret:{name}"),
            Ref::Env(name) => format!("env:{name}"),
        };
        found
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| (*v).to_owned())
    }
}

/// 取好引用，再照种子 `ses-1`、`sent` 填。
fn sent_with(template: &str, sent: Option<&Sent<'_>>) -> Option<String> {
    resolve(template, &|_| None)
        .expect("没有引用")
        .finish("ses-1", sent)
}

#[test]
fn each_field_is_filled_from_the_request() {
    let sent = sent();
    assert_eq!(
        sent_with("{model}", Some(&sent)).as_deref(),
        Some("relay-m1")
    );
    assert_eq!(
        sent_with("{context_window}", Some(&sent)).as_deref(),
        Some("200000")
    );
    assert_eq!(
        sent_with("{max_output}", Some(&sent)).as_deref(),
        Some("8192")
    );
    assert_eq!(
        sent_with(
            "m={model}; ctx={context_window}; out={max_output}; m={model}",
            Some(&sent)
        )
        .as_deref(),
        Some("m=relay-m1; ctx=200000; out=8192; m=relay-m1")
    );
}

/// 用到的哪一格这一次没有值，整条不发；不是模型请求的（`None`）用到哪一格都不发。
#[test]
fn a_missing_value_drops_the_whole_header() {
    let no_window = Sent {
        context_window: None,
        ..sent()
    };
    let no_output = Sent {
        max_output: None,
        ..sent()
    };
    assert_eq!(sent_with("ctx={context_window}", Some(&no_window)), None);
    assert_eq!(sent_with("{model}/{max_output}", Some(&no_output)), None);
    assert_eq!(
        sent_with("{model}/{max_output}", Some(&no_window)).as_deref(),
        Some("relay-m1/8192"),
        "没用到窗口的照发"
    );
    for template in ["{model}", "{context_window}", "{max_output}", "a {model} b"] {
        assert_eq!(sent_with(template, None), None, "{template}");
    }
}

/// 和 `{session_digest}`、`{secret:…}` 混写：密钥先取好，种子、请求那几格真发时再填；打印不带密钥。
#[test]
fn mixed_with_the_digest_and_secrets() {
    let sent = sent();
    let filled = resolve(
        "ses_{session_digest};{model};Bearer {secret:relay};{context_window}",
        &lookup(&[("secret:relay", "tok-1")]),
    )
    .expect("密钥取得到");
    assert_eq!(
        filled.finish("ses-1", Some(&sent)).as_deref(),
        Some("ses_4892557fffff09df36791e54c5;relay-m1;Bearer tok-1;200000")
    );
    assert_eq!(filled.finish("ses-1", None), None);
    assert!(
        !format!("{filled:?}").contains("tok-1"),
        "打印不带密钥：{filled:?}"
    );
}

/// 引用的密钥、环境变量照 `lookup` 取；取不到的、取到空的交回那个引用，不看这一次发不发它。
#[test]
fn secrets_and_env_are_taken_and_a_missing_one_is_returned() {
    let found = lookup(&[
        ("secret:relay", "tok-1"),
        ("env:TRACE", "t-9"),
        ("env:EMPTY", ""),
    ]);
    assert_eq!(
        resolve("Bearer {secret:relay} {env:TRACE}", &found)
            .expect("取得到")
            .finish("s", None)
            .as_deref(),
        Some("Bearer tok-1 t-9")
    );
    assert_eq!(
        resolve("{model} {secret:gone}", &found),
        Err(Ref::Secret("gone".to_owned()))
    );
    assert_eq!(
        resolve("{env:EMPTY}", &found),
        Err(Ref::Env("EMPTY".to_owned()))
    );
    assert_eq!(
        Ref::Secret("relay".to_owned()).to_string(),
        "{secret:relay}"
    );
    assert_eq!(Ref::Env("TRACE".to_owned()).to_string(), "{env:TRACE}");
    assert_eq!(
        references("{model} {secret:a} {env:B} {session_digest}"),
        [Ref::Secret("a".to_owned()), Ref::Env("B".to_owned())]
    );
}

/// 新的三格、引用读配置时认得；认不出的照旧报，报错列出能写的几种、不带值。
#[test]
fn the_new_fields_pass_the_check_and_others_still_fail() {
    for good in [
        "{model}",
        "{context_window}",
        "{max_output}",
        "{model}@{session_digest}/{env:A}",
        "Bearer {secret:relay-1}",
    ] {
        assert_eq!(check(good), Ok(()), "{good}");
    }
    assert!(references("{model} {context_window} {max_output}").is_empty());
    let token = "sk-live-0123456789abcdef";
    for bad in [
        format!("Bearer {token} {{models}}"),
        format!("Bearer {token} {{Model}}"),
        format!("Bearer {token} {{max_output"),
        format!("Bearer {token} {{model:x}}"),
        format!("Bearer {token} {{secret:Bad Name}}"),
        format!("Bearer {token} {{env:}}"),
    ] {
        let error = check(&bad).expect_err(&bad);
        assert!(!error.contains("sk-live"), "{error}");
        for known in ["{model}", "{context_window}", "{max_output}"] {
            assert!(error.contains(known), "{error}");
        }
    }
}

/// 没用到新格的模板：不管是不是模型请求，都和以前换出来的一个字节不差。
#[test]
fn templates_without_the_new_fields_are_unchanged() {
    let sent = sent();
    for (template, wanted) in [
        ("cli", "cli"),
        ("ses_{session_digest}", "ses_4892557fffff09df36791e54c5"),
        ("opencode/2.0.21", "opencode/2.0.21"),
    ] {
        let filled = resolve(template, &|_| None).expect("没有引用");
        assert_eq!(filled.finish("ses-1", None).as_deref(), Some(wanted));
        assert_eq!(filled.finish("ses-1", Some(&sent)).as_deref(), Some(wanted));
    }
}

/// 接到请求头后面：同名的（不分大小写）盖掉前面的；这一次不发的那一条不盖、不加，前面的照留。
#[test]
fn applying_replaces_the_same_name_and_skips_a_dropped_one() {
    let extra = with_written(
        &[("User-Agent".to_owned(), "opencode/2.0.21".to_owned())],
        &[
            (
                "x-out".to_owned(),
                resolve("{max_output}", &|_| None).expect("没有引用"),
            ),
            (
                "user-agent".to_owned(),
                resolve("relay/{model}", &|_| None).expect("没有引用"),
            ),
        ],
    );
    let base = || {
        vec![
            ("Content-Type".to_owned(), "application/json".to_owned()),
            ("User-Agent".to_owned(), "litemiyu/1".to_owned()),
        ]
    };
    let mut headers = base();
    apply(&mut headers, &extra, "s", Some(&sent()));
    assert_eq!(
        headers,
        [
            ("Content-Type".to_owned(), "application/json".to_owned()),
            ("x-out".to_owned(), "8192".to_owned()),
            ("user-agent".to_owned(), "relay/relay-m1".to_owned()),
        ]
    );
    let mut headers = base();
    apply(&mut headers, &extra, "s", None);
    assert_eq!(
        headers,
        base(),
        "试连接：两条都不发，自带的 User-Agent 照留"
    );
}
