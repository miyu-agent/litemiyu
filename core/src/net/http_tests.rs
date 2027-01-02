use std::net::{SocketAddr, TcpListener};

use super::super::dns;
use super::*;
use crate::base::ev::{Event, Loop};
use crate::testkit::{self, Reply, SPARE, body_of, serve};

struct Src {
    data: Vec<u8>,
    at: usize,
    step: usize,
}

impl BodySource for Src {
    fn fill(&mut self, _: &mut [u8], buf: &mut Vec<u8>) -> bool {
        let n = self.step.min(self.data.len() - self.at).min(room(buf));
        buf.extend_from_slice(&self.data[self.at..self.at + n]);
        self.at += n;
        self.at < self.data.len()
    }
}

/// 跑完一个请求：交回结局、收到的各行、报错。
fn run(port: u16, body: &str, step: usize) -> (Step, Vec<String>, String, u16) {
    run_with(port, body, step, 2048)
}

fn run_with(port: u16, body: &str, step: usize, err_max: u32) -> (Step, Vec<String>, String, u16) {
    match Conn::open(&parse_url(&format!("http://127.0.0.1:{port}")).unwrap(), 8, Default::default()) {
        Ok(conn) => finish(*conn, body, step, err_max),
        Err(e) => (Step::Failed, Vec::new(), e.0, 0),
    }
}

/// 解析出来的是这几个地址的连接。
fn open_on(addrs: &[&str]) -> Conn {
    let addrs = addrs.iter().map(|a| a.parse().unwrap()).collect::<Vec<SocketAddr>>().into_iter();
    Conn { fd: -1, st: State::Asking, at: "中文.test".into(), out: Vec::new(), sent: 0, more: false, status: 0, dec: Dec::UntilClose, line: Vec::new(), err: String::new(), first: 0, err_max: 0, name: Some(dns::fake::known(addrs)), layer: None, trust: Default::default(), via: None, stays: false, was: Some(u64::MAX), cut: false, broken: false, fatal: false, again: false, after: None, said: String::new(), want: None }
}

/// 发送缓冲向系统要得多，写到的只有那么多；发完了马上放掉。
#[test]
fn the_send_buffer_is_filled_only_so_far_and_goes_away_afterwards() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut c = open_on(&[&l.local_addr().unwrap().to_string()]);
    let mut src = Src { data: "中文😀".repeat(100_000).into_bytes(), at: 0, step: usize::MAX };
    c.request("/", "", src.data.len() as u64, 9);
    assert!(room(&c.out) < SEND && c.out.capacity() >= sys::ALONE);
    assert!(src.fill(&mut [], &mut c.out) && c.out.len() == SEND && room(&c.out) == 0);
    c.out.resize(SEND + 100, 0);
    assert_eq!(room(&c.out), 0);
}

/// 连上了、话说到一半就断的一层。
struct Cut(bool);

impl Layer for Cut {
    fn send(&mut self, fd: sys::Fd, _: &[u8]) -> isize {
        if sys::send(fd, b"x") < 0 {
            return -1;
        }
        self.0 = true;
        fsx::fail(sys::ECONNRESET)
    }

    fn recv(&mut self, fd: sys::Fd, buf: &mut [u8]) -> isize {
        sys::recv(fd, buf)
    }

    fn now(&self) -> u8 {
        BEGUN * self.0 as u8
    }

    fn why(&mut self) -> (String, bool) {
        Default::default()
    }
}

/// 头一个地址连不上，第二个连上了、握手时断的：说的是后一个的原因。
#[test]
fn a_handshake_cut_short_is_not_blamed_on_the_address_before() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut c = open_on(&["127.0.0.1:1", &l.local_addr().unwrap().to_string()]);
    c.layer = Some(Box::new(Cut(false)));
    assert_eq!(finish(c, "{}", 9, 2048).2, "cannot connect to the provider: Connection reset by peer");
}

/// 要先和对面说好的一层：叫它几次才说好。还没说好就有人拿正文来的，记下来。
struct Shy(u8, bool);

impl Layer for Shy {
    fn send(&mut self, fd: sys::Fd, bytes: &[u8]) -> isize {
        if self.0 == 0 {
            return if self.1 { fsx::fail(sys::ECONNRESET) } else { sys::send(fd, bytes) };
        }
        self.0 -= 1;
        self.1 |= !bytes.is_empty();
        if self.0 > 0 { fsx::fail(sys::EAGAIN) } else { 0 }
    }

    fn recv(&mut self, fd: sys::Fd, buf: &mut [u8]) -> isize {
        sys::recv(fd, buf)
    }

    fn now(&self) -> u8 {
        SHAKES * (self.0 > 0) as u8
    }

    fn why(&mut self) -> (String, bool) {
        Default::default()
    }
}

/// 加密的连接握手时不填正文：说好了再填，和请求头一起发。
#[test]
fn the_body_is_not_made_until_the_other_side_is_agreed_with() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut c = open_on(&[&l.local_addr().unwrap().to_string()]);
    c.layer = Some(Box::new(Shy(3, false)));
    let mut src = Src { data: "结尾是中文".into(), at: 0, step: 99 };
    c.request("/", "", src.data.len() as u64, 99);
    // 头一次只挑地址；连上了再走一步。
    for left in [3, 2, 1] {
        assert!(c.drive(&mut [0; 99], &mut src, &mut |_| ()) == Step::Pending && src.at == 0, "{left}");
        if left == 3 {
            assert_eq!(sys::ready(c.fd(), true, 10_000), 1);
        }
    }
    assert!(c.drive(&mut [0; 99], &mut src, &mut |_| ()) == Step::Pending && c.asked());
    let (mut s, mut got) = (l.accept().unwrap().0, [0; 999]);
    let n = std::io::Read::read(&mut s, &mut got).unwrap();
    assert!(got[..n].ends_with("\r\n\r\n结尾是中文".as_bytes()), "{}", String::from_utf8_lossy(&got[..n]));
}

/// 中间的一层：已经解开、还没有交出去的字，和有没有人来读过。
struct Early(&'static [u8], bool);

impl Layer for Early {
    fn send(&mut self, fd: sys::Fd, bytes: &[u8]) -> isize {
        sys::send(fd, bytes)
    }

    fn recv(&mut self, fd: sys::Fd, buf: &mut [u8]) -> isize {
        assert!(!self.0.is_empty() || self.1, "请求刚发完，没有回过事件循环就来读了");
        if self.0.is_empty() {
            return sys::recv(fd, buf);
        }
        buf[..self.0.len()].copy_from_slice(self.0);
        core::mem::take(&mut self.0).len() as isize
    }

    fn now(&self) -> u8 {
        LEFT * !self.0.is_empty() as u8
    }

    fn why(&mut self) -> (String, bool) {
        Default::default()
    }
}

/// 请求发完了先回一趟事件循环，生成正文用过的代码在那里放掉，再读回应，对面答得再早也一样。中间那一层已经解开了的循环看不见，当场就读。
#[test]
fn the_answer_is_read_only_after_going_back_to_the_loop() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let answer = "HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\n😀\r\n".as_bytes();
    for early in [&b""[..], answer] {
        let mut c = open_on(&[&l.local_addr().unwrap().to_string()]);
        c.layer = Some(Box::new(Early(early, !early.is_empty())));
        let (mut src, mut got) = (Src { data: "结尾是中文".into(), at: 0, step: 99 }, Vec::new());
        c.request("/", "", src.data.len() as u64, 99);
        assert!(c.drive(&mut [0; 99], &mut src, &mut |_| ()) == Step::Pending);
        assert_eq!(sys::ready(c.fd(), true, 10_000), 1);
        let mut other = l.accept().unwrap().0;
        if early.is_empty() {
            std::io::Write::write_all(&mut other, answer).unwrap();
            assert_eq!(sys::ready(c.fd(), false, 10_000), 1);
        }
        let step = c.drive(&mut [0; 99], &mut src, &mut |part| got.extend_from_slice(part));
        assert!(src.at == src.data.len());
        if early.is_empty() {
            assert!(step == Step::Pending && c.asked() && c.interest() == ev::READ);
            c.layer = Some(Box::new(Early(b"", true)));
            assert!(c.drive(&mut [0; 99], &mut src, &mut |part| got.extend_from_slice(part)) == Step::Done);
        } else {
            assert!(step == Step::Done);
        }
        assert_eq!(got, "😀\r\n".as_bytes());
    }
}

/// 同 [`run`]，照先后试这几个地址。
fn run_on(addrs: &[&str], body: &str, step: usize) -> (Step, Vec<String>, String, u16) {
    finish(open_on(addrs), body, step, 2048)
}

fn finish(mut conn: Conn, body: &str, step: usize, err_max: u32) -> (Step, Vec<String>, String, u16) {
    let (step, lines) = talk(&mut conn, body, step, err_max);
    (step, lines, conn.error().to_owned(), conn.status())
}

/// 在这条连接上说一个请求，跑到完。
fn talk(conn: &mut Conn, body: &str, step: usize, err_max: u32) -> (Step, Vec<String>) {
    let mut src = Src { data: body.as_bytes().to_vec(), at: 0, step };
    conn.request("/v1/chat/completions", "Content-Type: application/json\r\n", src.data.len() as u64, err_max);
    let mut lp = Loop::new();
    let mut got = Vec::new();
    let mut scratch = vec![0u8; 8192];
    let mut evs: Vec<Event> = Vec::new();
    // 还没有套接字的先叫它一次，同核心收到「解析完了」。
    if conn.fd() < 0 && conn.drive(&mut scratch, &mut src, &mut |_| ()) == Step::Failed {
        return (Step::Failed, Vec::new());
    }
    let fd = conn.fd();
    loop {
        lp.set(conn.fd(), 1, conn.interest());
        evs.clear();
        lp.wait(&mut evs);
        let had = got.len();
        let step = conn.drive(&mut scratch, &mut src, &mut |part| got.extend_from_slice(part));
        assert!(got.len() - had <= 8192, "一次只读一块：对面攒了再多，也先回事件循环");
        assert!(conn.fd() == fd && (matches!(conn.st, State::Connecting | State::Failed) || conn.name.is_none()), "编号一直是那个；连上了就不留着别的地址");
        if step != Step::Pending {
            // 正文是一段一段交的，这里接起来照行切开看。
            let text = String::from_utf8_lossy(&got).into_owned();
            let lines = text.strip_suffix('\n').unwrap_or(&text).split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_owned()).collect();
            return (step, if text.is_empty() { Vec::new() } else { lines });
        }
    }
}

const BODY: &str = "data: 第一行\r\ndata: {\"x\":\"中文😀\"}\n\ndata: 结尾是表情😀\n";

fn expect_lines() -> Vec<String> {
    ["data: 第一行", "data: {\"x\":\"中文😀\"}", "", "data: 结尾是表情😀"].map(String::from).to_vec()
}

fn with_length(body: &str) -> Vec<u8> {
    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nX-Other: 1\r\n\r\n{body}", body.len()).into_bytes()
}

fn chunked(body: &[u8], sizes: &[usize]) -> Vec<u8> {
    let mut out = b"HTTP/1.1 200 OK\r\ntransfer-encoding:  Chunked\r\n\r\n".to_vec();
    let (mut at, mut k) = (0, 0);
    while at < body.len() {
        let n = sizes[k % sizes.len()].min(body.len() - at);
        k += 1;
        out.extend_from_slice(format!("{n:X};ext=1\r\n").as_bytes());
        out.extend_from_slice(&body[at..at + n]);
        out.extend_from_slice(b"\r\n");
        at += n;
    }
    out.extend_from_slice(b"0\r\nTrailer: x\r\n\r\n");
    out
}

#[test]
fn content_length_in_any_fragments() {
    for n in [1, 2, 3, 5, 7, 64, 100_000] {
        let resp = with_length(BODY);
        let fake = serve(move |_, _| Reply::pieces(&resp, n));
        let (step, lines, err, status) = run(fake.port, "{}", 4096);
        assert!(step == Step::Done, "n={n} err={err}");
        assert_eq!(status, 200);
        assert_eq!(lines, expect_lines(), "n={n}");
    }
}

#[test]
fn chunked_in_any_fragments() {
    for sizes in [&[1usize][..], &[2, 3], &[5], &[1000], &[7, 1, 13]] {
        for n in [1, 3, 11, 100_000] {
            let resp = chunked(BODY.as_bytes(), sizes);
            let fake = serve(move |_, _| Reply::pieces(&resp, n));
            let (step, lines, err, _) = run(fake.port, "{}", 4096);
            assert!(step == Step::Done, "sizes={sizes:?} n={n} err={err}");
            assert_eq!(lines, expect_lines(), "sizes={sizes:?} n={n}");
        }
    }
}

#[test]
fn body_until_close_and_a_last_line_without_newline() {
    let fake = serve(|_, _| Reply::pieces("HTTP/1.1 200 OK\r\n\r\na\nb中😀".as_bytes(), 3));
    let (step, lines, _, _) = run(fake.port, "{}", 4096);
    assert!(step == Step::Done);
    assert_eq!(lines, ["a", "b中😀"]);
}

#[test]
fn non_200_keeps_the_first_2k_of_the_body() {
    let long = "错".repeat(2000);
    let resp = format!("HTTP/1.1 429 Too Many Requests\r\nContent-Length: {}\r\n\r\n{long}", long.len()).into_bytes();
    let fake = serve(move |_, _| Reply::pieces(&resp, 700));
    let (step, lines, err, status) = run(fake.port, "{}", 4096);
    assert!(step == Step::Failed);
    assert_eq!(status, 429);
    assert!(lines.is_empty());
    assert!(err.starts_with("HTTP 429: 错错"), "{err}");
    // 2048 字节切在一个字中间：前 682 个整字，后面是替换字符。
    assert!(err.len() <= 10 + 2048 + 3, "{}", err.len());
    assert_eq!(err.matches('错').count(), 682);
    for (max, whole) in [(300, 100), (4096, 1365), (65_536, 2000)] {
        let (_, _, err, _) = run_with(fake.port, "{}", 4096, max);
        assert_eq!(err.matches('错').count(), whole, "{max}");
    }

    let fake = serve(|_, _| Reply::whole(chunked("{\"error\":\"坏了😀\"}".as_bytes(), &[4])));
    let fake2 = serve(move |_, _| Reply::whole(b"HTTP/1.1 500 X\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nboom!\r\n0\r\n\r\n".to_vec()));
    assert!(run(fake.port, "{}", 10).0 == Step::Done);
    let (step, _, err, status) = run(fake2.port, "{}", 10);
    assert!(step == Step::Failed && status == 500);
    assert_eq!(err, "HTTP 500: boom!");
}

#[test]
fn the_reason_is_taken_out_of_the_error_body() {
    let said = |head: &str, raw: &str| {
        let mut out = String::from("HTTP 500: ");
        let code = reason(head.as_bytes(), raw.as_bytes(), &mut out, &mut String::new()).0;
        (out["HTTP 500: ".len()..].to_owned(), code)
    };
    for (raw, want, code) in [
        (r#"{"error":{"message":"额度用完了\n😀","type":"x","code":429}}"#, "额度用完了\n😀", 429),
        (r#"{"error":"慢一点"}"#, "慢一点", 0),
        (r#"{"message":"顶上的","code":7}"#, "顶上的", 7),
        (r#"{"code":1302,"msg":"并发太高😀"}"#, "并发太高😀", 999),
        (r#"{"error":{"message":"慢","code":"429"}}"#, "慢", 429),
        (r#"{"code":402,"error":{"message":"慢","code":500}}"#, "慢", 402),
        (r#"{"error":{"message":"慢","code":"rate_limited","details":[{"code":400,"message":"里面的"}]}}"#, "慢", 0),
        (r#"{"detail":"细节"}"#, "细节", 0),
        // 几样都有：照 `error.message`、`error`、`message`、`detail` 的先后，和它们在正文里的先后无关。
        (r#"{"detail":"丁","message":"丙","error":{"type":"x","message":"甲"}}"#, "甲", 0),
        (r#"{"detail":"丁","message":"丙","error":{"type":"x"}}"#, "丙", 0),
        (r#"{"error":"乙","message":"丙","detail":"丁"}"#, "乙", 0),
        // 里面几层的、数组里的也认，外面的先算；空的、不是字符串的跳过去。
        (r#"{"data":{"message":"里面的"},"message":"外面的"}"#, "外面的", 0),
        (r#"{"data":{"message":"里面的"}}"#, "里面的", 0),
        (r#"[{"error":{"code":400,"message":"数组里的，结尾是中文","status":"X"}}]"#, "数组里的，结尾是中文", 400),
        (r#"{"errors":[{"message":"头一个"},{"message":"第二个"}]}"#, "头一个", 0),
        (r#"{"detail":[{"loc":["body","model"],"msg":"field required"}]}"#, "field required", 0),
        (r#"{"choices":[{"error":{"code":502,"message":"上游坏了"}}]}"#, "上游坏了", 502),
        (r#"{"error":{"code":7},"tags":["不是错误"]}"#, r#"{"error":{"code":7},"tags":["不是错误"]}"#, 7),
        // 转述别家的：别家说的接在后面。
        (r#"{"error":{"message":"Provider returned error","code":429,"metadata":{"raw":"{\"error\":{\"message\":\"慢一点😀\"}}","provider_name":"x"}}}"#, "Provider returned error: 慢一点😀", 429),
        (r#"{"error":{"message":"Provider returned error","metadata":{"raw":"busy"}}}"#, "Provider returned error: busy", 0),
        (r#"{"error":{"message":"Provider returned error","metadata":{"raw":" "}}}"#, "Provider returned error", 0),
        (r#"{"error":{"message":" "},"message":null,"detail":"细节😀"}"#, "细节😀", 0),
        // 都没有的用原文，去掉两头的空白。
        ("  upstream timed out，结尾是中文\r\n", "upstream timed out，结尾是中文", 0),
        (r#"{"detail":[{"loc":["body"]}]}"#, r#"{"detail":[{"loc":["body"]}]}"#, 0),
        // 网页只要标题。
        ("<html><body>502 Bad Gateway</body></html>", "", 0),
        ("\r\n<!DOCTYPE html><HTML><head><Title lang=\"zh\">\n 502 坏网关😀 </TITLE></head><body>很长</body>", "502 坏网关😀", 0),
        ("<html><title>说到一半", "说到一半", 0),
        ("<html><title", "", 0),
        // 不是网页的照原样。
        ("<Error><Message>没有这个桶</Message></Error>", "<Error><Message>没有这个桶</Message></Error>", 0),
        ("", "", 0),
        // 只有开头的一截：读到哪算哪，半个转义不要。
        (r#"{"error":{"message":"说到一半\ud83d\ude00就没\u4e"#, "说到一半😀就没", 0),
        (r#"{"error":{"message":"说完了","param"#, "说完了", 0),
        (r#"{"error":{"type":"半截"#, r#"{"error":{"type":"半截"#, 0),
    ] {
        assert_eq!(said("", raw), (want.to_owned(), code), "{raw}");
    }
    // 前面的 `{"error":` 已经读掉了的：原文里不带它。
    for (raw, want) in [(r#"{"code":503,"message":"忙"}"#, ("忙", 503)), (r#""忙""#, ("忙", 0)), ("7", ("7", 0)), (r#"{"type":"x"}"#, (r#"{"type":"x"}"#, 0))] {
        assert_eq!(said("{\"error\":", raw), (want.0.to_owned(), want.1), "{raw}");
    }
}

#[test]
fn a_json_error_body_cut_short_still_gives_its_reason() {
    // 原话在前、后面跟着一大串别的；原话本身就比留下的长。
    let long = "错😀".repeat(1000);
    for body in [format!(r#"{{"error":{{"message":"原话😀","trace":"{long}"}}}}"#), format!(r#"{{"error":{{"message":"{long}"}}}}"#)] {
        let resp = format!("HTTP/1.1 500 X\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes();
        let fake = serve(move |_, _| Reply::pieces(&resp, 700));
        for most in [256, 2048, 5000] {
            let (_, _, err, _) = run_with(fake.port, "{}", 10, most);
            assert!(err == "HTTP 500: 原话😀" || long.starts_with(&err["HTTP 500: ".len()..]) && err.len() > most as usize - 40, "{most}：{err}");
        }
    }
}

#[test]
fn request_body_streams_out_with_the_right_length() {
    // 比发送缓冲大得多的请求体，每次只给一小段，结尾是表情。
    let body = "请求体里有中文和表情😀".repeat(3000) + "结尾😀";
    for step in [1usize, 7, 1000, 4096, 100_000] {
        if step == 1 && body.len() > 20_000 {
            // 一次一个字节太慢，只拿前一小段试。
            let short: String = body.chars().take(300).collect();
            let fake = serve(|_, _| Reply::whole(with_length("ok\n")));
            assert!(run(fake.port, &short, 1).0 == Step::Done);
            assert_eq!(fake.texts()[0], short);
            continue;
        }
        let fake = serve(|_, _| Reply::whole(with_length("ok\n")));
        let (st, lines, err, _) = run(fake.port, &body, step);
        assert!(st == Step::Done, "{err}");
        assert_eq!(lines, ["ok"]);
        let req = fake.requests.lock().unwrap()[0].clone();
        let head = String::from_utf8_lossy(&req[..req.windows(4).position(|w| w == b"\r\n\r\n").unwrap()]).into_owned();
        assert!(head.starts_with("POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:"), "{head}");
        assert!(head.contains(&format!("\r\nContent-Length: {}", body.len())));
        assert!(!head.contains("Connection:"), "{head}");
        assert_eq!(body_of(&req), body);
    }
}

#[test]
fn a_url_is_taken_apart_however_it_is_written() {
    for (url, at, host, port, path, query) in [
        ("http://192.168.1.10:8080/v1/", "192.168.1.10:8080", "192.168.1.10", 8080, "/v1", ""),
        ("http://localhost", "localhost", "localhost", 80, "", ""),
        (" \tHTTP://中文.test/v1 \n", "中文.test", "中文.test", 80, "/v1", ""),
        ("http://a:81/v1/?api-version=2024-10-21&x=/y/#z?", "a:81", "a", 81, "/v1", "?api-version=2024-10-21&x=/y/"),
        ("http://a?x=b@c:9/", "a", "a", 80, "", "?x=b@c:9/"),
        ("http://a#b/c", "a", "a", 80, "", ""),
        ("http://a/@b/v1", "a", "a", 80, "/@b/v1", ""),
        ("http://[::1]:8080/v1", "[::1]:8080", "::1", 8080, "/v1", ""),
        ("http://[::1]", "[::1]", "::1", 80, "", ""),
        ("https://api.example.com/v1", "api.example.com", "api.example.com", 443, "/v1", ""),
        ("HTTPS://a:80", "a:80", "a", 80, "", ""),
    ] {
        let u = parse_url(url).unwrap_or_else(|e| panic!("{url}：{e}"));
        assert_eq!((u.at, u.host, u.port, u.path, u.query), (at, host, port, path, query), "{url}");
        assert_eq!(u.tls, url.to_lowercase().starts_with("https"), "{url}");
    }
    let login = "the url must not contain a user name or password";
    for (url, why) in [
        ("HTTPS://口令@x", login),
        ("ftp://x", "the url must start with http:// or https://"),
        ("127.0.0.1:80/v1", "the url must start with http:// or https://"),
        ("", "the url must start with http:// or https://"),
        ("http://", "the url has no host name"),
        ("http:///v1", "the url has no host name"),
        ("http://a:0", "the port in the url must be an integer from 1 to 65535"),
        ("http://用户:口令😀@a:80/v1", login),
        ("http://sk-中文@a", login),
        ("http://用户:口/令@a/v1", "the port in the url must be an integer from 1 to 65535"),
    ] {
        assert_eq!(parse_url(url).err(), Some(why), "{url}");
    }
}

/// 跳转的说去了哪里，不带可能有口令的几截。
#[test]
fn a_redirect_says_where_to() {
    let page = "<html><title>308 Permanent Redirect</title></html>";
    for (code, head, want) in [
        (308, "Location: https://新家.test/v1/chat/completions", "HTTP 308: redirected to https://新家.test/v1/chat/completions"),
        (302, "location:  /login?token=口令#中文", "HTTP 302: redirected to /login"),
        (301, "Location: https://a/#口令", "HTTP 301: redirected to https://a/"),
        (307, "Location: https://用户:口令@a/v1", "HTTP 307"),
        (307, "Location: https://用户:口?令@a/v1", "HTTP 307"),
        (400, "Location: https://a/v1", "HTTP 400: 308 Permanent Redirect"),
    ] {
        let fake = serve(move |_, _| Reply::whole(format!("HTTP/1.1 {code} X\r\n{head}\r\nContent-Length: {}\r\nX-Content-Length: 1\r\n\r\n{page}", page.len()).into_bytes()));
        let (step, lines, err, _) = run(fake.port, "{}", 10);
        assert!(step == Step::Failed && lines.is_empty());
        assert_eq!(err, want);
    }
}

#[test]
fn failures_are_reported() {
    // 没人听的端口
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let (step, _, err, _) = run(port, "{}", 10);
    assert!(step == Step::Failed);
    assert_eq!(err, "cannot connect to the provider: Connection refused");
    // 头没发完就关
    let fake = serve(|_, _| Reply::whole(b"HTTP/1.1 200 OK\r\nContent-Le".to_vec()));
    let (step, _, err, _) = run(fake.port, "{}", 10);
    assert!(step == Step::Failed, "{err}");
    assert_eq!(err, "connection closed before the response");
    // 正文没发完就关
    let fake = serve(|_, _| Reply::whole(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nabc\n".to_vec()));
    let (step, lines, err, _) = run(fake.port, "{}", 10);
    assert!(step == Step::Failed);
    assert_eq!(lines, ["abc"]);
    assert_eq!(err, "connection closed in the middle of the response");
}

/// 有几个连接来过。
fn visits(l: &TcpListener) -> usize {
    l.set_nonblocking(true).unwrap();
    core::iter::from_fn(|| l.accept().ok()).count()
}

#[test]
fn addresses_are_tried_in_turn_and_the_one_that_answers_gets_the_whole_request_once() {
    let body = "请求体，结尾是表情😀".repeat(5000);
    let fake = serve(|_, _| Reply::pieces(&with_length(BODY), 7));
    let on = |ip: &str| testkit::on(ip, fake.port);
    // 等到了才知道连不上的、当场就连不上的、另一族的；后面那个通的轮不到。
    let (refused, unreachable, v6, good) = (on(SPARE[0]), on("255.255.255.255"), on("::1"), on("127.0.0.1"));
    let spare = TcpListener::bind(on(SPARE[2])).unwrap();
    let last = on(SPARE[2]);
    let lists = [&[&*good, &last][..], &[&refused, &good, &last], &[&unreachable, &good], &[&refused, &refused, &unreachable, &refused, &good, &last], &[&v6, &good, &last], &[&unreachable, &unreachable, &v6, &refused, &good]];
    for (n, addrs) in lists.iter().enumerate() {
        let (step, lines, err, status) = run_on(addrs, &body, 3000);
        assert!(step == Step::Done, "{addrs:?} {err}");
        assert_eq!((lines, err.as_str(), status), (expect_lines(), "", 200), "{addrs:?}");
        let requests = fake.requests.lock().unwrap();
        assert!(requests.len() == n + 1 && body_of(&requests[n]) == body, "{addrs:?}");
    }
    assert_eq!(visits(&spare), 0);
    // 都不行：说头一个的原因。服务没开、这台机器又没有 IPv6 的（倒数第二条，去不了的排在后面），说的是没人听，不是网络不通。
    let no_v6 = on("ff02::1");
    let no_way = &*format!("cannot connect to the provider: {}", crate::base::fsx::unreachable());
    for (addrs, why) in [
        (&[&*refused][..], "cannot connect to the provider: Connection refused"),
        (&[&unreachable], no_way),
        (&[&refused, &unreachable], "cannot connect to the provider: Connection refused"),
        (&[&unreachable, &refused], no_way),
        (&[&refused, &no_v6], "cannot connect to the provider: Connection refused"),
        (&[&unreachable, &refused, &refused, &no_v6], no_way),
    ] {
        let (step, lines, err, status) = run_on(addrs, &body, 3000);
        assert!(step == Step::Failed && lines.is_empty() && status == 0);
        assert_eq!(err, why, "{addrs:?}");
    }
    assert_eq!(fake.requests.lock().unwrap().len(), lists.len());
    // 连上以后才坏的不换：请求可能已经收到了。前一个地址的原因也不算数了。
    let bad = serve(|_, _| Reply::whole(Vec::new()));
    let on = |ip: &str| testkit::on(ip, bad.port);
    let spare = TcpListener::bind(on(SPARE[2])).unwrap();
    let (step, _, err, _) = run_on(&[&on(SPARE[0]), &on("127.0.0.1"), &on(SPARE[2])], "{}", 10);
    assert!(step == Step::Failed);
    assert_eq!((err.as_str(), visits(&spare)), ("connection closed before the response", 0));
}

#[test]
fn an_address_that_keeps_connecting_is_waited_for_without_waking() {
    let body = "请求体，结尾是中文".repeat(3000);
    // 回了以后读到那边关上为止：交回收到的全部。
    let live = TcpListener::bind("127.0.0.1:0").unwrap();
    let good = live.local_addr().unwrap().to_string();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        let (mut s, _) = live.accept().unwrap();
        s.write_all(&with_length(BODY)).unwrap();
        let mut all = Vec::new();
        s.read_to_end(&mut all).unwrap();
        tx.send(all).unwrap();
    });
    // 单占一个地址：别的测试都用 `127.0.0.1`，这边放掉的端口马上就可能被它们拿去听。
    let stuck = TcpListener::bind((SPARE[3], 0)).unwrap();
    let held = sys::fill_queue(&stuck);
    let at = stuck.local_addr().unwrap().to_string();
    let mut conn = open_on(&[&at, &good]);
    let mut src = Src { data: body.as_bytes().to_vec(), at: 0, step: 1000 };
    conn.request("/", "", body.len() as u64, 2048);
    let (mut lp, mut evs, mut scratch, mut got) = (Loop::new(), Vec::new(), vec![0u8; 8192], Vec::new());
    // 头一次是「解析完了」，开始连；后面的是还没连上就来叫它（别的连接留下的一件事），也不当成连上了。
    for _ in 0..3 {
        assert!(conn.drive(&mut scratch, &mut src, &mut |_| ()) == Step::Pending && conn.st == State::Connecting);
    }
    lp.set(conn.fd(), 1, conn.interest());
    lp.timer(100, 2);
    lp.wait(&mut evs);
    assert!(evs.len() == 1 && evs[0].token == 2, "等的时候不醒");
    // 那边不听了：系统下一次去敲门才知道，然后换下一个。
    drop((stuck, held));
    let step = loop {
        lp.set(conn.fd(), 1, conn.interest());
        lp.wait(&mut evs);
        match conn.drive(&mut scratch, &mut src, &mut |part| got.extend_from_slice(part)) {
            Step::Pending => assert!(lp.wakes < 100),
            step => break step,
        }
    };
    assert!(step == Step::Done && got == BODY.as_bytes(), "{}", conn.error());
    // 换上来的也不阻塞、不传给子进程；放掉连接那边就看得到，没有多留一份。
    assert!(crate::base::peek::set_up(conn.fd()));
    drop(conn);
    assert_eq!(body_of(&rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap()), body);
}

#[test]
fn malformed_responses_are_reported() {
    // 块长度不是十六进制的、大得装不下的。
    for size in ["zz", "1g", "fffffffffffffffff", "-1"] {
        let resp = format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nab\n\r\n{size}\r\nxx\r\n0\r\n\r\n").into_bytes();
        for step in [1, 7, 4096] {
            let resp = resp.clone();
            let fake = serve(move |_, _| Reply::pieces(&resp, step));
            let (step, lines, err, _) = run(fake.port, "{}", 10);
            assert!(step == Step::Failed, "{size}");
            assert_eq!((lines, err.as_str()), (vec!["ab".to_owned()], "the provider's response has a bad chunk size"), "{size}");
        }
    }
    // 响应头没完没了：攒到上限就报错，不接着攒。
    let mut resp = b"HTTP/1.1 200 OK\r\n".to_vec();
    for _ in 0..3000 {
        resp.extend_from_slice("X-Filler: 一行没什么用的头😀\r\n".as_bytes());
    }
    assert!(resp.len() > HEAD_MAX + 8192);
    let fake = serve(move |_, _| Reply::pieces(&resp, 5000));
    let (step, lines, err, _) = run(fake.port, "{}", 10);
    assert!(step == Step::Failed && lines.is_empty());
    assert_eq!(err, "the provider's response header is too large");
    // 不是 HTTP 的回应。
    let fake = serve(|_, _| Reply::whole(b"SSH-2.0-OpenSSH_9.9\r\n\r\n".to_vec()));
    let (step, _, err, _) = run(fake.port, "{}", 10);
    assert!(step == Step::Failed);
    assert_eq!(err, "the provider's response is not HTTP");
}

#[test]
fn a_refusal_sent_while_the_request_is_still_going_out_ends_the_request() {
    // 请求体还没发完，对面（没读完）就回了错误、关了连接。
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        use std::io::{Read, Write};
        let (mut s, _) = listener.accept().unwrap();
        let mut buf = [0u8; 1024];
        s.read_exact(&mut buf).unwrap();
        s.write_all("HTTP/1.1 413 Payload Too Large\r\nContent-Length: 13\r\n\r\n太大了😀\n".as_bytes()).unwrap();
    });
    let body = "很长的请求体😀".repeat(400_000);
    let (step, lines, err, status) = run(port, &body, 8192);
    server.join().unwrap();
    assert!(step == Step::Failed && lines.is_empty());
    assert_eq!((status, err.as_str()), (413, "HTTP 413: 太大了😀"));
    // 什么都没回就关了的：报发送的错。
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        use std::io::Read;
        let (mut s, _) = listener.accept().unwrap();
        s.read_exact(&mut [0u8; 1024]).unwrap();
    });
    let (step, _, err, _) = run(port, &body, 8192);
    server.join().unwrap();
    assert!(step == Step::Failed);
    assert!(err == "cannot send the request: Connection reset by peer" || err == "cannot send the request: Broken pipe", "{err}");
}

/// 一条连接接着说几个请求；正文的收尾来得晚也一样。
#[test]
fn one_connection_carries_one_request_after_another() {
    let reply = |n: usize| if n % 2 == 0 { with_length(BODY) } else { chunked(BODY.as_bytes(), &[7, 100]) };
    for piece in [1, 9, 100_000] {
        let fake = serve(move |_, n| Reply { hold: true, ..Reply::pieces(&reply(n), piece) });
        let mut conn = Conn::open(&parse_url(&fake.url()).unwrap(), 8, Default::default()).unwrap();
        let mut scratch = vec![0; 8192];
        for n in 0..4 {
            let body = format!("第{n}个请求😀");
            let (step, lines) = talk(&mut conn, &body, 4096, 2048);
            assert!(step == Step::Done, "第 {n} 个：{}", conn.error());
            assert_eq!((lines, conn.status()), (expect_lines(), 200));
            assert!(conn.rest() && conn.rested(&mut scratch) == (true, true), "第 {n} 个");
            assert_eq!(body_of(&fake.requests.lock().unwrap()[n]), body);
        }
        assert_eq!(fake.conns.load(std::sync::atomic::Ordering::Relaxed), 1);
        for (url, same) in [(fake.url(), true), (fake.url().replace("http:", "HTTPS:"), false), (format!("http://localhost:{}/v1", fake.port), false), ("http://127.0.0.1/v1".into(), false)] {
            assert_eq!(conn.fits(&parse_url(&url).unwrap()), same, "{url}");
        }
    }
}

/// 对方说不要再来的（`x-should-retry: false`）只管这一个请求，要等多久也是。成了的回应不看这几条头。
#[test]
fn what_one_response_says_about_trying_again_does_not_reach_the_next() {
    let heads = ["429 X\r\nx-should-retry: false\r\nRetry-After: 3", "429 X", "503 X\r\nX-Should-Retry: FALSE", "503 X\r\nx-should-retry: true", "200 OK\r\nx-should-retry: false\r\nRetry-After: 3"];
    let fake = serve(move |_, n| Reply { hold: true, ..Reply::whole(format!("HTTP/1.1 {}\r\nContent-Length: 9\r\n\r\n等等。", heads[n]).into_bytes()) });
    let mut conn = Conn::open(&parse_url(&fake.url()).unwrap(), 8, Default::default()).unwrap();
    for want in [(true, false, Some(3000)), (false, false, None), (true, false, None), (false, true, None), (false, false, None)] {
        talk(&mut conn, "问", 99, 2048);
        assert_eq!((conn.fatal, conn.again, conn.after), want, "{}", conn.status());
    }
}

/// 自己当对面：连上来，读走 `take` 个字节的请求，写 `say`。
fn meet(l: &TcpListener, conn: &mut Conn, src: &mut Src, take: usize, say: &[u8]) -> std::net::TcpStream {
    use std::io::{Read, Write};
    let mut scratch = vec![0; 8192];
    let _ = conn.drive(&mut scratch, src, &mut |_| ());
    let (mut s, _) = l.accept().unwrap();
    while conn.st != State::Head {
        assert!(conn.drive(&mut scratch, src, &mut |_| ()) == Step::Pending);
    }
    s.read_exact(&mut vec![0; take]).unwrap();
    s.write_all(say).unwrap();
    s
}

fn asking(conn: &mut Conn, body: &str) -> (Src, usize) {
    conn.request("/", "", body.len() as u64, 2048);
    (Src { data: body.as_bytes().to_vec(), at: 0, step: 8192 }, conn.out.len() + body.len())
}

fn settle(conn: &mut Conn, src: &mut Src) -> Step {
    let mut scratch = vec![0; 8192];
    for _ in 0..2000 {
        match conn.drive(&mut scratch, src, &mut |_| ()) {
            Step::Pending => std::thread::sleep(std::time::Duration::from_millis(2)),
            step => return step,
        }
    }
    panic!("一直没有结果")
}

/// 收尾没到的先等着；对面说了要关、正文读到关才算完、不是 200 的，都不留。
#[test]
fn only_a_connection_the_other_side_still_listens_on_is_kept() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let mut scratch = vec![0; 8192];
    for (head, rest, kept) in [
        ("HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\n", "好了", true),
        ("HTTP/1.1 200 OK\r\nConnection: Keep-Alive\r\nTransfer-Encoding: chunked\r\n\r\n6\r\n好了\r\n", "0\r\n\r\n", true),
        ("HTTP/1.1 200 OK\r\nConnection: Close\r\nContent-Length: 6\r\n\r\n", "好了", false),
        ("HTTP/1.0 200 OK\r\nContent-Length: 6\r\n\r\n", "好了", false),
        ("HTTP/1.1 200 OK\r\n\r\n", "好了", false),
        ("HTTP/1.1 503 X\r\nContent-Length: 6\r\n\r\n", "好了", false),
    ] {
        let mut conn = Conn::open(&parse_url(&url).unwrap(), 8, Default::default()).unwrap();
        let (mut src, len) = asking(&mut conn, "问");
        let mut s = meet(&l, &mut conn, &mut src, len, head.as_bytes());
        while conn.status() == 0 {
            conn.drive(&mut scratch, &mut src, &mut |_| ());
        }
        // 回答说完了，正文的收尾还没到。
        assert_eq!(conn.rest(), kept, "{head}");
        if kept {
            assert!(conn.rested(&mut scratch) == (true, false), "{head}");
            std::io::Write::write_all(&mut s, rest.as_bytes()).unwrap();
            while conn.rested(&mut scratch) != (true, true) {}
            // 对面关了、没问就说话：都不能再用。
            std::io::Write::write_all(&mut s, b"HTTP/1.1 408 Request Timeout\r\n").unwrap();
            while conn.rested(&mut scratch).0 {}
        }
    }
}

/// 正文完了后面还有字的，下一个请求会把它们当成回应：不留。
#[test]
fn a_connection_with_something_left_over_is_not_kept() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    for say in ["HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\n好了", "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n6\r\n好了\r\n0\r\n\r\n"] {
        for (more, kept) in [("", true), ("多", false)] {
            let mut conn = Conn::open(&parse_url(&url).unwrap(), 8, Default::default()).unwrap();
            let (mut src, len) = asking(&mut conn, "问");
            let _s = meet(&l, &mut conn, &mut src, len, (say.to_owned() + more).as_bytes());
            assert!(settle(&mut conn, &mut src) == Step::Done);
            assert_eq!(conn.rest(), kept, "{say}{more}");
        }
    }
}

/// 用留下来的连接发出去没成的，哪些对面一定没有办过。
#[test]
fn a_request_the_other_side_never_took_is_told_from_one_it_may_have() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let mut scratch = vec![0; 8192];
    let ok = "HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\n好了".as_bytes();
    let used = || {
        let mut conn = Conn::open(&parse_url(&url).unwrap(), 8, Default::default()).unwrap();
        let (mut src, len) = asking(&mut conn, "头一个");
        let s = meet(&l, &mut conn, &mut src, len, ok);
        assert!(settle(&mut conn, &mut src) == Step::Done && conn.rest() && !conn.unseen());
        (conn, s)
    };
    // 对面早就关了，我们还没有看见：一个字节都没有收下。
    let (mut conn, s) = used();
    drop(s);
    // 别的测试正起子进程的那一瞬间，子进程手里也有这条连接，丢掉了不算关，发去的还收得下：等到真的关了。
    assert!(sys::ready(conn.fd, false, 60_000) > 0);
    let (mut src, _) = asking(&mut conn, "第二个😀");
    assert!(settle(&mut conn, &mut src) == Step::Failed);
    assert!(conn.unseen(), "{}", conn.error());
    // 请求很长，发到一半对面不收了：它办不了。
    let (mut conn, mut s) = used();
    let (mut src, _) = asking(&mut conn, &"很长的请求😀".repeat(1_000_000));
    assert!(conn.drive(&mut scratch, &mut src, &mut |_| ()) == Step::Pending);
    std::io::Read::read_exact(&mut s, &mut [0; 1000]).unwrap();
    drop(s);
    assert!(settle(&mut conn, &mut src) == Step::Failed);
    assert!(conn.cut && conn.unseen(), "{}", conn.error());
    // 整个收下了才关的：说不准，不算。读没读都一样，系统都确认过。
    for read in [true, false] {
        let (mut conn, mut s) = used();
        let (mut src, len) = asking(&mut conn, "第二个😀");
        while conn.st != State::Head {
            conn.drive(&mut scratch, &mut src, &mut |_| ());
        }
        while sys::acked(conn.fd) == conn.was {}
        if read {
            std::io::Read::read_exact(&mut s, &mut vec![0; len]).unwrap();
        }
        drop(s);
        assert!(settle(&mut conn, &mut src) == Step::Failed);
        assert!(!conn.unseen(), "读过：{read}");
    }
    // 回了一半的、回的不是 HTTP 的，都是收到过的。
    for say in ["HTTP/1.1 200", "SSH-2.0-x\r\n\r\n"] {
        let (mut conn, mut s) = used();
        let (mut src, len) = asking(&mut conn, "第二个😀");
        while conn.st != State::Head {
            conn.drive(&mut scratch, &mut src, &mut |_| ());
        }
        std::io::Read::read_exact(&mut s, &mut vec![0; len]).unwrap();
        std::io::Write::write_all(&mut s, say.as_bytes()).unwrap();
        drop(s);
        assert!(settle(&mut conn, &mut src) == Step::Failed && !conn.unseen(), "{say}");
    }
    // 新开的连接：照平常的重试来。
    let mut conn = Conn::open(&parse_url(&url).unwrap(), 8, Default::default()).unwrap();
    let (mut src, len) = asking(&mut conn, "头一个");
    drop(meet(&l, &mut conn, &mut src, len, b""));
    assert!(settle(&mut conn, &mut src) == Step::Failed && !conn.unseen());
}

/// 明文的请求经代理走：网址写全，给代理的认证只在这时候带。
#[test]
fn a_plain_request_through_a_proxy_names_the_whole_address() {
    let mut conn = open_on(&["127.0.0.1:1"]);
    conn.via = Some("Proxy-Authorization: Basic YTpi\r\n".into());
    conn.request("/v1/x?y=1", "Authorization: Bearer 密钥\r\n", 9, 0);
    let head = String::from_utf8(conn.out.clone()).unwrap();
    assert_eq!(head, "POST http://中文.test/v1/x?y=1 HTTP/1.1\r\nHost: 中文.test\r\nProxy-Authorization: Basic YTpi\r\nAuthorization: Bearer 密钥\r\nContent-Length: 9\r\n\r\n");
    conn.via = None;
    // 没有正文的是 GET。
    conn.request("/v1/x", "", 0, 0);
    assert_eq!(String::from_utf8_lossy(&conn.out), "GET /v1/x HTTP/1.1\r\nHost: 中文.test\r\n\r\n");
}
