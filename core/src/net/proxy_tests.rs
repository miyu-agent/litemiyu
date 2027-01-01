use std::io::{Read, Write};

use super::*;

#[test]
fn a_proxy_address_is_taken_apart() {
    for (at, host, port, user) in [
        ("http://127.0.0.1:7890", "127.0.0.1", 7890, ""),
        ("127.0.0.1:7890/", "127.0.0.1", 7890, ""),
        ("HTTP://代理.test", "代理.test", 80, ""),
        ("http://[::1]:3128", "::1", 3128, ""),
        ("http://名字:口@令@a:1", "a", 1, "名字:口@令"),
    ] {
        let p = read(at).unwrap_or_else(|e| panic!("{at}：{e}"));
        assert_eq!((p.host.as_str(), p.port, p.user.as_str()), (host, port, user), "{at}");
    }
    for (at, why) in [
        ("socks5://127.0.0.1:1080", "the proxy address must start with http://"),
        ("https://a:443", "the proxy address must start with http://"),
        ("http://", "the proxy address is not valid"),
        ("http://名字:口令@a:端口", "the proxy address is not valid"),
    ] {
        assert_eq!(read(at).err(), Some(why), "{at}");
    }
}

#[test]
fn local_and_listed_hosts_are_reached_directly() {
    for (host, list, want) in [
        ("localhost", "", true),
        ("LOCALHOST", "", true),
        ("127.8.9.1", "", true),
        ("::1", "", true),
        ("0.0.0.0", "", true),
        ("::", "", true),
        ("0.0.0.1", "", false),
        ("192.168.0.1", "", false),
        ("api.example.com", "*", true),
        ("api.example.com", "a.test, example.com", true),
        ("api.example.com", ".example.com", true),
        ("api.example.com", "*.Example.COM", true),
        ("example.com", ".example.com", true),
        ("badexample.com", "example.com", false),
        ("模型.中文.test", "中文.test", true),
        ("文.test", "中文.test", false),
        ("api.example.com", "10.0.0.0/8,com.cn", false),
        ("10.1.2.3", "10.0.0.0/8", true),
        ("11.1.2.3", "10.0.0.0/8", false),
        ("10.1.2.3", "10.1.2.3", true),
        ("10.1.2.3", "10.1.2.4", false),
        ("10.1.2.3", "10.1.2.4/31", false),
        ("10.1.2.5", "10.1.2.4/31", true),
        ("10.1.2.3", "0.0.0.0/0", true),
        ("10.1.2.3", "::/0", false),
        ("fd00::7", "fd00::/8", true),
        ("fe80::7", "fd00::/8", false),
        ("fe80::7", "::/0", true),
        ("10.1.2.3", "10.0.0.0/位,3", false),
        // 带端口的：对得上才算。连的都是 8000。
        ("api.example.com", "example.com:8000", true),
        ("api.example.com", "example.com:800", false),
        ("api.example.com", "example.com:443,.example.com:8000", true),
        ("模型.中文.test", "*.中文.test:8000", true),
        ("badexample.com", "example.com:8000", false),
        ("api.example.com", "example.com:", true),
        ("api.example.com", "example.com:端口", false),
        ("api.example.com", "*:8000", true),
        ("api.example.com", "*:1", false),
        ("10.1.2.3", "10.1.2.3:8000", true),
        ("10.1.2.3", "10.1.2.3:1", false),
        ("10.1.2.3", "10.0.0.0/8:8000", true),
        ("fd00::7", "[fd00::7]:8000", true),
        ("fd00::7", "[fd00::7]:1", false),
        ("fd00::7", "[fd00::7]", true),
        ("fd00::8000", "fd00::8000", true),
        ("fd00::7", "fd00::7:8000", false),
    ] {
        assert_eq!(direct(host, 8000, list), want, "{host} 和「{list}」");
    }
}

#[test]
fn the_name_and_password_go_to_the_proxy_decoded() {
    let auth = |user: &str| Proxy { host: String::new(), port: 0, user: user.into() }.auth();
    assert_eq!(auth(""), "");
    assert_eq!(auth("a:b"), "Proxy-Authorization: Basic YTpi\r\n");
    // `a@:%b 😀`，写不全的 `%` 原样。
    assert_eq!(auth("a%40:%b%20%F0%9f%98%80"), auth("a@:%b 😀"));
    assert_eq!(plain("%4"), b"%4");
}

/// 什么都不做的一层，代替 TLS。
struct Straight;

impl Layer for Straight {
    fn send(&mut self, fd: sys::Fd, bytes: &[u8]) -> isize {
        sys::send(fd, bytes)
    }

    fn recv(&mut self, fd: sys::Fd, buf: &mut [u8]) -> isize {
        sys::recv(fd, buf)
    }

    fn now(&self) -> u8 {
        0
    }

    fn why(&mut self) -> (String, bool) {
        Default::default()
    }
}

/// 请代理接通 `url`，代理回 `say`（一个字节一个字节地来）；交回它收到的、发成了没有、里面那一层收到的、没成的原因。
fn knock(url: &str, user: &str, say: &'static [u8]) -> (String, bool, String, (String, bool)) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let to = l.local_addr().unwrap();
    let there = std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let (mut got, mut b) = (Vec::new(), [0]);
        while !got.ends_with(b"\r\n\r\n") {
            s.read_exact(&mut b).unwrap();
            got.push(b[0]);
        }
        for c in say {
            s.write_all(&[*c]).unwrap();
            std::thread::sleep(std::time::Duration::from_micros(300));
        }
        let mut rest = Vec::new();
        if say.starts_with(b"HTTP/1.1 2") {
            s.read_to_end(&mut rest).unwrap();
        }
        (String::from_utf8(got).unwrap(), String::from_utf8(rest).unwrap())
    });
    let url = parse_url(url).unwrap();
    let mut t = Proxy { host: String::new(), port: 0, user: user.into() }.tunnel(&url, Box::new(Straight));
    assert_eq!(t.now(), SHAKES);
    let fd = sys::tcp_connect(&to).unwrap();
    let t0 = fmt::mono_ms();
    let sent = loop {
        let n = t.send(fd, "里面的话😀".as_bytes());
        let errno = fsx::errno();
        if n > 0 {
            // 答应过的只有这一条：里面那一层还没说话，也不能换到下一个地址去。
            assert_eq!(t.now(), BEGUN);
            break true;
        }
        if errno != sys::EAGAIN {
            assert!(errno == sys::EPROTO || errno == sys::ECONNRESET, "{errno}");
            break false;
        }
        // 说完了在等代理的，等的是读。
        assert!([SHAKES, SHAKES | BEGUN, SHAKES | BEGUN | WAITS].contains(&t.now()));
        assert!(fmt::mono_ms() - t0 < 60_000, "卡住了");
        std::thread::sleep(std::time::Duration::from_micros(200));
    };
    let why = if sent { Default::default() } else { t.why() };
    sys::close(fd);
    let (asked, rest) = there.join().unwrap();
    (asked, sent, rest, why)
}

#[test]
fn a_tunnel_opens_before_the_first_word_goes_through() {
    const OK: &[u8] = b"HTTP/1.1 200 Connection established\r\nX: 1\r\n\r\n";
    for (url, at) in [("https://a.test/v1", "a.test:443"), ("https://a.test:8443/v1", "a.test:8443"), ("https://[fd00::1]/v1", "[fd00::1]:443"), ("https://[fd00::1]:1/v1", "[fd00::1]:1")] {
        let (asked, sent, rest, _) = knock(url, "", OK);
        assert_eq!(asked, format!("CONNECT {at} HTTP/1.1\r\nHost: {at}\r\n\r\n"));
        assert!(sent && rest == "里面的话😀", "{rest}");
    }
    let (asked, ..) = knock("https://a.test", "a:b", OK);
    assert!(asked.contains("\r\nProxy-Authorization: Basic YTpi\r\n"), "{asked}");
    for (say, why, fatal) in [
        (&b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n"[..], "the proxy refused the connection: HTTP 407", true),
        (b"HTTP/1.1 502 Bad Gateway\r\nX: 1\r\n\r\n", "the proxy refused the connection: HTTP 502", false),
        // 把认证的头、口令抄回来的，不是 HTTP 的：一个字都不带出去。
        ("HTTP/1.1 403 Proxy-Authorization: Basic 5ZCN5a2XOuWPo+S7pA== 名字:口令\r\n\r\n".as_bytes(), "the proxy refused the connection: HTTP 403", true),
        ("口令😀口令\r\n\r\n".as_bytes(), "the proxy refused the connection: HTTP ?", true),
    ] {
        let (_, sent, _, got) = knock("https://a.test", "名字:口令", say);
        assert!(!sent);
        assert_eq!(got, (why.to_owned(), fatal));
    }
}
