use std::collections::HashMap;

use super::*;

fn proxies(vars: &[(&str, &str)]) -> Proxies {
    let vars: HashMap<String, String> = vars
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    Proxies::from_lookup(&|name| vars.get(name).cloned())
}

fn url(text: &str) -> Url {
    Url::parse(text).expect("网址读得出")
}

/// `url` 走的代理：`主机:端口`，直连的是 `None`。
fn via(p: &Proxies, target: &str) -> Option<String> {
    p.pick(&url(target))
        .expect("能选")
        .map(|p| format!("{}:{}", p.host, p.port))
}

#[test]
fn which_variable_wins() {
    let p = proxies(&[
        ("HTTPS_PROXY", "http://s:1"),
        ("HTTP_PROXY", "http://h:2"),
        ("ALL_PROXY", "http://a:3"),
    ]);
    assert_eq!(via(&p, "https://x.com/").as_deref(), Some("s:1"));
    assert_eq!(via(&p, "http://x.com/").as_deref(), Some("h:2"));

    let p = proxies(&[("ALL_PROXY", "a:3")]);
    assert_eq!(via(&p, "https://x.com/").as_deref(), Some("a:3"));
    assert_eq!(via(&p, "http://x.com/").as_deref(), Some("a:3"));

    let p = proxies(&[
        ("https_proxy", "http://lower:1"),
        ("HTTPS_PROXY", "http://UPPER:2"),
    ]);
    assert_eq!(via(&p, "https://x.com/").as_deref(), Some("upper:2"));
    let p = proxies(&[
        ("https_proxy", "http://lower:1"),
        ("all_proxy", "http://all:9"),
    ]);
    assert_eq!(via(&p, "https://x.com/").as_deref(), Some("lower:1"));
    assert_eq!(via(&p, "http://x.com/").as_deref(), Some("all:9"));

    assert_eq!(via(&proxies(&[]), "https://x.com/"), None);
    assert_eq!(
        via(&proxies(&[("HTTPS_PROXY", "")]), "https://x.com/"),
        None
    );
    assert_eq!(
        via(
            &proxies(&[("HTTPS_PROXY", "http://[bad/")]),
            "https://x.com/"
        ),
        None
    );
    // 默认端口 80，路径不要。
    assert_eq!(
        via(
            &proxies(&[("HTTPS_PROXY", "http://p.example/x")]),
            "https://x.com/"
        )
        .as_deref(),
        Some("p.example:80")
    );
    // 在 CGI 里（设了 REQUEST_METHOD）不走代理。
    let p = proxies(&[("HTTPS_PROXY", "http://s:1"), ("REQUEST_METHOD", "GET")]);
    assert_eq!(via(&p, "https://x.com/"), None);
}

#[test]
fn unsupported_proxy_is_an_error_not_direct() {
    for value in ["socks5://s:1080", "https://s:443"] {
        let p = proxies(&[("ALL_PROXY", value)]);
        assert!(
            matches!(p.pick(&url("https://x.com/")), Err(Error::Connect(_))),
            "{value}"
        );
        // 回环、NO_PROXY 照旧直连。
        assert!(matches!(p.pick(&url("https://127.0.0.1/")), Ok(None)));
    }
}

#[test]
fn basic_auth_is_encoded_and_hidden_from_debug() {
    let p = proxies(&[("HTTPS_PROXY", "http://user:pa%40ss@p:8")]);
    let chosen = p
        .pick(&url("https://x.com/"))
        .expect("能选")
        .expect("走代理");
    // base64("user:pa@ss")
    assert_eq!(chosen.auth.as_deref(), Some("Basic dXNlcjpwYUBzcw=="));
    assert_eq!((chosen.host.as_str(), chosen.port), ("p", 8));
    let shown = format!("{p:?}");
    assert!(
        !shown.contains("dXNlcjpwYUBzcw") && !shown.contains("pa%40ss"),
        "{shown}"
    );

    let p = proxies(&[("HTTPS_PROXY", "http://onlyuser@p:8")]);
    let chosen = p
        .pick(&url("https://x.com/"))
        .expect("能选")
        .expect("走代理");
    assert_eq!(chosen.auth.as_deref(), Some("Basic b25seXVzZXI6"));
}

#[test]
fn base64_matches_the_standard() {
    for (raw, coded) in [
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg=="),
        ("fooba", "Zm9vYmE="),
    ] {
        let mut out = String::new();
        base64(raw.as_bytes(), &mut out);
        assert_eq!(out, coded);
    }
    let mut out = String::new();
    base64(&[0xff, 0xfe, 0xfd], &mut out);
    assert_eq!(out, "//79");
}

#[test]
fn loopback_is_always_direct() {
    let p = proxies(&[("ALL_PROXY", "http://p:1")]);
    for target in [
        "http://localhost/",
        "https://LOCALHOST:8443/",
        "http://foo.localhost/",
        "http://127.0.0.1/",
        "http://127.255.0.9:9/",
        "https://[::1]/",
        "https://[::ffff:127.0.0.1]/",
    ] {
        assert_eq!(via(&p, target), None, "{target}");
    }
    for target in [
        "http://10.0.0.1/",
        "http://localhost.example.com/",
        "http://localhosts/",
        "https://[::2]/",
    ] {
        assert_eq!(via(&p, target).as_deref(), Some("p:1"), "{target}");
    }
}

#[test]
fn no_proxy_forms() {
    let cases: &[(&str, &str, bool)] = &[
        // 逗号隔开，空白不算
        ("a.com, b.com ,c.com", "http://b.com/", true),
        ("a.com,,c.com", "http://b.com/", false),
        // 域名连同子域名，前面带 `.`、`*.` 的一样
        ("example.com", "http://example.com/", true),
        ("example.com", "http://api.example.com/", true),
        ("example.com", "http://badexample.com/", false),
        (".example.com", "http://example.com/", true),
        (".example.com", "http://api.example.com/", true),
        (".example.com", "http://badexample.com/", false),
        ("*.example.com", "http://api.example.com/", true),
        ("EXAMPLE.com", "http://api.example.com/", true),
        // `*` 是全部
        ("*", "https://anything.org/", true),
        // IP、网段
        ("10.1.2.3", "http://10.1.2.3/", true),
        ("10.1.2.3", "http://10.1.2.4/", false),
        ("10.0.0.0/8", "http://10.200.1.1/", true),
        ("10.0.0.0/8", "http://11.0.0.1/", false),
        ("0.0.0.0/0", "http://11.0.0.1/", true),
        ("2001:db8::/32", "http://[2001:db8::5]/", true),
        ("2001:db8::/32", "http://[2001:db9::5]/", false),
        ("2001:db8::5", "http://[2001:db8::5]/", true),
        ("[2001:db8::5]", "http://[2001:db8::5]/", true),
        // IP 的主机不和域名比，域名的主机不和 IP 比
        ("example.com", "http://10.0.0.1/", false),
        ("10.0.0.1", "http://example.com/", false),
        // 带端口的只管那个端口
        ("example.com:8080", "http://example.com:8080/", true),
        ("example.com:8080", "http://example.com/", false),
        ("example.com:443", "https://example.com/", true),
        ("10.0.0.1:80", "http://10.0.0.1/", true),
        ("10.0.0.1:80", "http://10.0.0.1:81/", false),
        ("[2001:db8::5]:8443", "https://[2001:db8::5]:8443/", true),
        ("[2001:db8::5]:8443", "https://[2001:db8::5]/", false),
        ("example.com:bad", "http://example.com/", false),
    ];
    for &(no, target, direct) in cases {
        let p = proxies(&[("ALL_PROXY", "http://p:1"), ("NO_PROXY", no)]);
        assert_eq!(
            via(&p, target).is_none(),
            direct,
            "NO_PROXY={no:?} 目标 {target}"
        );
    }
    // 小写的也认
    let p = proxies(&[("ALL_PROXY", "http://p:1"), ("no_proxy", "example.com")]);
    assert_eq!(via(&p, "http://example.com/"), None);
}
