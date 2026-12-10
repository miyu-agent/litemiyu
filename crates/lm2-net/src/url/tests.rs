use super::*;

fn url(text: &str) -> Url {
    Url::parse(text).unwrap_or_else(|e| panic!("{text} 该读得出：{e}"))
}

#[test]
fn hosts_ports_and_paths() {
    assert_eq!(
        url("https://api.example.com/v1/chat?x=1&y=2"),
        Url {
            https: true,
            host: "api.example.com".into(),
            port: 443,
            path: "/v1/chat?x=1&y=2".into()
        }
    );
    assert_eq!(url("http://example.com").port, 80);
    assert_eq!(url("http://example.com").path, "/");
    assert_eq!(url("http://example.com?q=1").path, "/?q=1");
    assert_eq!(url("http://example.com/a#frag").path, "/a");
    assert_eq!(url("http://example.com:8080/").port, 8080);
    assert_eq!(url("http://example.com:/").port, 80);
    assert_eq!(url("HTTPS://Example.COM/A").host, "example.com");
    assert_eq!(url("HTTPS://Example.COM/A").path, "/A");
    assert_eq!(url("  http://a.b/  ").host, "a.b");
    let v4 = url("http://127.0.0.1:1234/v1");
    assert_eq!((v4.host.as_str(), v4.port), ("127.0.0.1", 1234));
}

#[test]
fn ipv6_in_brackets() {
    let v6 = url("https://[::1]:8443/x");
    assert_eq!(
        (v6.host.as_str(), v6.port, v6.path.as_str()),
        ("::1", 8443, "/x")
    );
    let v6 = url("http://[2001:DB8::1]");
    assert_eq!(
        (v6.host.as_str(), v6.port, v6.path.as_str()),
        ("2001:db8::1", 80, "/")
    );
}

#[test]
fn bad_urls_are_refused() {
    for text in [
        "",
        "example.com",
        "ftp://example.com/",
        "http://",
        "http:///path",
        "http://:80/",
        "http://user:pass@example.com/",
        "http://example.com:0/",
        "http://example.com:65536/",
        "http://example.com:+80/",
        "http://example.com:8a/",
        "http://::1/",
        "http://[::1/",
        "http://[::1]x/",
        "http://[nothex]/",
        "http://exa mple.com/",
        "http://example.com/a b",
        "http://example.com/a\r\nX: y",
        "http://example.com/中文",
    ] {
        assert!(
            matches!(Url::parse(text), Err(Error::Url(_))),
            "{text:?} 该读不出"
        );
    }
}

#[test]
fn join_does_not_double_slashes() {
    let base = url("https://a/v1");
    assert_eq!(base.join("/chat/completions").path, "/v1/chat/completions");
    assert_eq!(url("https://a/v1/").join("/chat").path, "/v1/chat");
    assert_eq!(url("https://a/v1/").join("chat").path, "/v1/chat");
    assert_eq!(url("https://a").join("/models").path, "/models");
    assert_eq!(
        url("https://a/d?api-version=1").join("/chat").path,
        "/d/chat?api-version=1"
    );
    let joined = base.join("/x");
    assert_eq!(
        (joined.https, joined.host.as_str(), joined.port),
        (true, "a", 443)
    );
}

#[test]
fn host_header_carries_port_and_brackets() {
    assert_eq!(url("https://a.b/").host_header(), "a.b");
    assert_eq!(url("http://a.b/").host_header(), "a.b");
    assert_eq!(url("https://a.b:80/").host_header(), "a.b:80");
    assert_eq!(url("http://a.b:443/").host_header(), "a.b:443");
    assert_eq!(url("http://[::1]:8080/").host_header(), "[::1]:8080");
    assert_eq!(url("https://[::1]/").host_header(), "[::1]");
    assert_eq!(authority("::1", 443, None), "[::1]:443");
    assert_eq!(authority("a.b", 443, None), "a.b:443");
}
