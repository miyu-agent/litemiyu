//! 跟跳转（C-405，`src/redirect.rs`）：307、308 照原样重发、跨主机不带密钥头；301、302、303 改成不带正文的 GET；最多十次。

use lm2_net::{Cancel, Error, Request, Response, Url};

use crate::support::{Server, client, text};

/// 照 `Client::send_following` 发一次。
fn follow(
    url: &Url,
    method: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Result<Response, Error> {
    let mut body = body;
    client().send_following(
        Request {
            method,
            url,
            headers,
            body: body.as_mut().map(|b| b as &mut dyn lm2_net::Body),
        },
        &Cancel::new(),
        None,
    )
}

/// 第一个请求回 `first`（连同关连接），后面的回 200 和收到的正文。
fn once_then_echo(
    first: String,
) -> impl Fn(&mut dyn crate::support::Rw, &crate::support::Ctx) + Send + Sync {
    move |s, ctx| {
        let Some(req) = ctx.request(s) else {
            return;
        };
        let answer = match ctx.index {
            0 => first.clone().into_bytes(),
            _ => {
                let mut out = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    req.body.len()
                )
                .into_bytes();
                out.extend_from_slice(&req.body);
                out
            }
        };
        if s.write_all(&answer).and_then(|()| s.flush()).is_err() {}
    }
}

const KEYS: [(&str, &str); 4] = [
    ("Authorization", "Bearer sk-秘密"),
    ("x-api-key", "sk-another"),
    ("Content-Type", "application/json"),
    ("User-Agent", "litemiyu/test"),
];

#[test]
fn a_307_on_the_same_host_is_sent_again_with_its_body_and_keys() {
    let body = "{\"messages\":\"你好😀\"}".as_bytes();
    let server = Server::plain(once_then_echo(
        "HTTP/1.1 307 Temporary Redirect\r\nLocation: /v2/chat?x=1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
    ));
    let response = follow(&server.url("/v1/chat"), "POST", &KEYS, Some(body)).expect("跟得过去");
    assert_eq!(response.status, 200);
    assert_eq!(text(response).expect("读得完").as_bytes(), body);
    let heads = server.heads();
    assert_eq!(heads.len(), 2, "{heads:?}");
    assert!(
        heads[1].starts_with("POST /v2/chat?x=1 HTTP/1.1\r\n"),
        "{}",
        heads[1]
    );
    assert!(
        heads[1].contains("Authorization: Bearer sk-秘密\r\n"),
        "同一台主机照带"
    );
    assert!(heads[1].contains("x-api-key: sk-another\r\n"));
}

#[test]
fn a_308_to_another_host_drops_every_key_header() {
    let body = b"{\"n\":1}";
    let other = Server::plain(once_then_echo(
        "HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\n{\"n\":1}".into(),
    ));
    let location = format!("http://{}/v1/chat", other.addr);
    let server = Server::plain(once_then_echo(format!(
        "HTTP/1.1 308 Permanent Redirect\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )));
    let response = follow(&server.url("/v1/chat"), "POST", &KEYS, Some(body)).expect("跟得过去");
    assert_eq!(response.status, 200);
    let heads = other.heads();
    assert_eq!(heads.len(), 1, "{heads:?}");
    let head = heads[0].to_ascii_lowercase();
    assert!(head.starts_with("post /v1/chat http/1.1\r\n"), "{head}");
    assert!(!head.contains("authorization"), "跨主机不带认证头：{head}");
    assert!(!head.contains("x-api-key"), "跨主机不带密钥头：{head}");
    assert!(!head.contains("referer"), "{head}");
    assert!(head.contains("content-type: application/json"), "{head}");
    assert!(head.contains("content-length: 7"), "正文照原样：{head}");
}

#[test]
fn a_302_after_a_post_becomes_a_get_without_the_body() {
    let server = Server::plain(once_then_echo(
        "HTTP/1.1 302 Found\r\nLocation: elsewhere\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
    ));
    let response = follow(
        &server.url("/v1/chat"),
        "POST",
        &KEYS,
        Some(b"{\"a\":\"\xe4\xb8\xad\"}"),
    )
    .expect("跟得过去");
    assert_eq!(response.status, 200);
    let heads = server.heads();
    assert!(
        heads[1].starts_with("GET /v1/elsewhere HTTP/1.1\r\n"),
        "{}",
        heads[1]
    );
    assert!(
        !heads[1].to_ascii_lowercase().contains("content-type"),
        "{}",
        heads[1]
    );
    assert!(
        !heads[1].to_ascii_lowercase().contains("content-length"),
        "{}",
        heads[1]
    );
}

#[test]
fn redirects_stop_after_ten_and_a_3xx_without_a_location_is_handed_back() {
    let server = Server::plain(|s, ctx| {
        if ctx.request(s).is_some() {
            let answer = "HTTP/1.1 307 Temporary Redirect\r\nLocation: /again\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            if s.write_all(answer.as_bytes()).is_err() {}
        }
    });
    let failed = follow(&server.url("/"), "GET", &[], None).map(|r| r.status);
    assert!(matches!(failed, Err(Error::Protocol(_))), "{failed:?}");
    assert_eq!(server.conns(), 11, "第一次加十次跳转");
    let bare = Server::plain(|s, ctx| {
        if ctx.request(s).is_some() {
            let answer = "HTTP/1.1 302 Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            if s.write_all(answer.as_bytes()).is_err() {}
        }
    });
    let response = follow(&bare.url("/"), "GET", &[], None).expect("交回 302");
    assert_eq!(response.status, 302);
}
