//! `litemiyu-web`：在局域网上监听，把浏览器接到 `litemiyu acp` 上（验证用的最小转接程序）。
//!
//! - `GET /?token=…` 回网页（`web/index.html`，编进程序里）。
//! - `GET /acp?token=…` 升级成 WebSocket。口令要对，`Origin` 要和 `Host` 是同一个地方，不然直接拒。
//! - 每个 WebSocket 连接起一个自己的 `litemiyu acp` 子进程：收到的每条文本消息原样写进它的标准输入（末尾补换行），它的标准
//!   输出每一行原样发回去，标准错误印在这个程序的终端上。连接断了就关子进程的标准输入、等它自己退；子进程退了就关连接。
//!   不设任何超时。

mod ws;

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// 网页。`"__LITEMIYU_WEB_CWD__"` 在发出去之前换成工作目录（JSON 字符串）。
const PAGE: &str = include_str!("../web/index.html");
const CWD_MARK: &str = "\"__LITEMIYU_WEB_CWD__\"";

/// 请求头最多读多少字节。
const HEAD_LIMIT: u64 = 16 * 1024;

const USAGE: &str = "用法：litemiyu-web [--listen 地址:端口] [--litemiyu 程序路径] [--cwd 目录]

  --listen    监听的地址和端口，默认 0.0.0.0:7878（局域网上的设备都能连）；只给本机用写 127.0.0.1:7878
  --litemiyu  litemiyu 程序，默认从 PATH 里找
  --cwd       会话的工作目录，默认是当前目录
";

struct Config {
    listen: SocketAddr,
    litemiyu: PathBuf,
    cwd: PathBuf,
    token: String,
}

fn main() -> ExitCode {
    let config = match configure() {
        Ok(config) => config,
        Err(message) => {
            eprintln!("litemiyu-web：{message}");
            return ExitCode::from(2);
        }
    };
    let listener = match TcpListener::bind(config.listen) {
        Ok(listener) => listener,
        Err(e) => {
            eprintln!("litemiyu-web：监听 {} 失败：{e}", config.listen);
            return ExitCode::FAILURE;
        }
    };
    let port = listener.local_addr().map_or(config.listen.port(), |a| a.port());
    eprintln!("litemiyu-web 在 {} 上等着连接。", config.listen);
    eprintln!("子进程：{} acp，工作目录：{}", config.litemiyu.display(), config.cwd.display());
    eprintln!("在浏览器里打开：");
    for ip in shown_addresses(config.listen.ip()) {
        let host = match ip {
            IpAddr::V6(v6) => format!("[{v6}]"),
            IpAddr::V4(v4) => v4.to_string(),
        };
        eprintln!("  http://{host}:{port}/?token={}", config.token);
    }
    let config = Arc::new(config);
    let serial = AtomicU64::new(0);
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let number = serial.fetch_add(1, Ordering::Relaxed) + 1;
        let config = Arc::clone(&config);
        let spawned = std::thread::Builder::new()
            .name(format!("conn-{number}"))
            .stack_size(256 * 1024)
            .spawn(move || serve(stream, &config, number));
        if let Err(e) = spawned {
            eprintln!("[#{number}] 起不了线程：{e}");
        }
    }
    ExitCode::SUCCESS
}

/// 读命令行参数，找 litemiyu，生成口令。
fn configure() -> Result<Config, String> {
    let mut listen: SocketAddr = (Ipv4Addr::UNSPECIFIED, 7878).into();
    let mut litemiyu: Option<OsString> = None;
    let mut cwd: Option<OsString> = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} 后面要跟一个值\n\n{USAGE}"));
        match arg.to_str() {
            Some("--listen") => {
                let text = value("--listen")?;
                let text = text.to_string_lossy();
                listen = text.parse().map_err(|_| format!("--listen 要写成 地址:端口，例如 0.0.0.0:7878，不是「{text}」"))?;
            }
            Some("--litemiyu") => litemiyu = Some(value("--litemiyu")?),
            Some("--cwd") => cwd = Some(value("--cwd")?),
            Some("-h" | "--help") => {
                print!("{USAGE}");
                std::process::exit(0);
            }
            Some("-V" | "--version") => {
                println!("litemiyu-web {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            _ => return Err(format!("不认识的参数「{}」\n\n{USAGE}", arg.to_string_lossy())),
        }
    }
    let cwd = match cwd {
        Some(dir) => PathBuf::from(dir),
        None => std::env::current_dir().map_err(|e| format!("读不到当前目录：{e}"))?,
    };
    let cwd = cwd
        .canonicalize()
        .map_err(|e| format!("工作目录 {} 用不了：{e}", cwd.display()))?;
    if !cwd.is_dir() {
        return Err(format!("{} 不是目录", cwd.display()));
    }
    let litemiyu = find_program(&litemiyu.unwrap_or_else(|| "litemiyu".into()))?;
    Ok(Config {
        listen,
        litemiyu,
        cwd,
        token: token()?,
    })
}

/// 写了路径的照路径，只写了名字的在 PATH 里找。
fn find_program(name: &std::ffi::OsStr) -> Result<PathBuf, String> {
    let path = Path::new(name);
    if path.components().count() > 1 {
        return match path.is_file() {
            true => Ok(path.canonicalize().unwrap_or_else(|_| path.to_path_buf())),
            false => Err(format!("找不到 {}", path.display())),
        };
    }
    let dirs = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&dirs)
        .map(|dir| dir.join(path))
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| format!("PATH 里找不到 {}，用 --litemiyu 写完整路径", path.display()))
}

/// 16 字节随机数的十六进制。
fn token() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|e| format!("读不了 /dev/urandom：{e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// 印链接用的地址：监听的是具体地址就只印它；监听全部地址的印本机每个 IPv4 地址（回环地址放最后）。
fn shown_addresses(listen: IpAddr) -> Vec<IpAddr> {
    if !listen.is_unspecified() {
        return vec![listen];
    }
    let mut out: Vec<IpAddr> = local_ipv4().into_iter().map(IpAddr::V4).collect();
    out.push(IpAddr::V4(Ipv4Addr::LOCALHOST));
    out
}

/// 本机的 IPv4 地址（不含回环）。Linux 上读 `/proc/net/fib_trie` 里标着 `host LOCAL` 的；读不到的（别的系统）退回去问
/// 「往外连时用哪个地址」，只得到一个。
fn local_ipv4() -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    if let Ok(table) = std::fs::read_to_string("/proc/net/fib_trie") {
        let mut last: Option<Ipv4Addr> = None;
        for line in table.lines() {
            let line = line.trim_start();
            if let Some(ip) = line.strip_prefix("|-- ") {
                last = ip.trim().parse().ok();
            } else if line.starts_with("/32 host LOCAL")
                && let Some(ip) = last
                && !ip.is_loopback()
                && !out.contains(&ip)
            {
                out.push(ip);
            }
        }
    }
    if out.is_empty() {
        // 不发任何包：UDP 的 connect 只是选一条路由。
        let guessed = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
            .and_then(|s| s.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).map(|()| s))
            .and_then(|s| s.local_addr());
        if let Ok(SocketAddr::V4(addr)) = guessed
            && !addr.ip().is_unspecified()
        {
            out.push(*addr.ip());
        }
    }
    out
}

/// 一个请求的头。
struct Request {
    method: String,
    path: String,
    query: String,
    /// 名字都是小写。
    headers: Vec<(String, String)>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    fn param(&self, name: &str) -> Option<&str> {
        self.query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v)
    }
}

/// 读请求头（到空行为止）。
fn read_head(reader: &mut BufReader<TcpStream>) -> Option<Request> {
    let mut lines = Vec::new();
    let mut left = HEAD_LIMIT;
    loop {
        let mut line = Vec::new();
        let n = reader.by_ref().take(left).read_until(b'\n', &mut line).ok()?;
        if n == 0 || !line.ends_with(b"\n") {
            return None;
        }
        left -= n as u64;
        let line = String::from_utf8(line).ok()?;
        let line = line.trim_end_matches(['\r', '\n']).to_owned();
        if line.is_empty() {
            break;
        }
        lines.push(line);
    }
    let mut first = lines.first()?.split(' ');
    let method = first.next()?.to_owned();
    let target = first.next()?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let headers = lines[1..]
        .iter()
        .filter_map(|l| l.split_once(':'))
        .map(|(n, v)| (n.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    Some(Request {
        method,
        path: path.to_owned(),
        query: query.to_owned(),
        headers,
    })
}

/// 回一个普通的 HTTP 应答，然后关连接。
fn respond(stream: &mut TcpStream, status: &str, kind: &str, extra: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
         Referrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\nConnection: close\r\n{extra}\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Write);
}

fn refuse(stream: &mut TcpStream, number: u64, peer: &str, status: &str, why: &str) {
    eprintln!("[#{number}] 拒绝 {peer}：{why}");
    respond(stream, status, "text/plain; charset=utf-8", "", format!("{why}\n").as_bytes());
}

/// 两串口令比对（不因为前面几个字对上就早停）。
fn same_token(given: Option<&str>, token: &str) -> bool {
    let given = given.unwrap_or("").as_bytes();
    given.len() == token.len() && given.iter().zip(token.as_bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

/// 一条 TCP 连接。
fn serve(stream: TcpStream, config: &Config, number: u64) {
    let peer = stream.peer_addr().map_or_else(|_| "?".to_owned(), |a| a.to_string());
    let Ok(mut out) = stream.try_clone() else { return };
    let mut reader = BufReader::new(stream);
    let Some(request) = read_head(&mut reader) else {
        return refuse(&mut out, number, &peer, "400 Bad Request", "请求头读不懂");
    };
    if request.method != "GET" {
        return refuse(&mut out, number, &peer, "405 Method Not Allowed", "只收 GET");
    }
    match request.path.as_str() {
        "/" | "/acp" if !same_token(request.param("token"), &config.token) => {
            refuse(&mut out, number, &peer, "403 Forbidden", "口令不对（链接里的 token=… 要和 litemiyu-web 印出来的一样）")
        }
        "/" => {
            let page = PAGE.replace(CWD_MARK, &json_string(&config.cwd.to_string_lossy()));
            respond(&mut out, "200 OK", "text/html; charset=utf-8", "", page.as_bytes());
        }
        "/acp" => upgrade(reader, out, &request, config, number, &peer),
        _ => respond(&mut out, "404 Not Found", "text/plain; charset=utf-8", "", b"not found\n"),
    }
}

/// `/acp`：核对握手、起子进程、升级成 WebSocket、开始转。
fn upgrade(reader: BufReader<TcpStream>, mut out: TcpStream, request: &Request, config: &Config, number: u64, peer: &str) {
    let has_token = |name: &str, token: &str| {
        request
            .header(name)
            .is_some_and(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case(token)))
    };
    if !has_token("upgrade", "websocket") || !has_token("connection", "upgrade") {
        return refuse(&mut out, number, peer, "400 Bad Request", "这里只收 WebSocket");
    }
    if request.header("sec-websocket-version") != Some("13") {
        eprintln!("[#{number}] 拒绝 {peer}：WebSocket 版本不是 13");
        return respond(&mut out, "426 Upgrade Required", "text/plain; charset=utf-8", "Sec-WebSocket-Version: 13\r\n", b"");
    }
    let Some(key) = request.header("sec-websocket-key").filter(|k| !k.is_empty()) else {
        return refuse(&mut out, number, peer, "400 Bad Request", "没有 Sec-WebSocket-Key");
    };
    let host = request.header("host").unwrap_or("");
    let origin = request.header("origin").unwrap_or("");
    let same_place = !host.is_empty()
        && ["http://", "https://"].iter().any(|scheme| {
            origin.len() == scheme.len() + host.len()
                && origin[..scheme.len()].eq_ignore_ascii_case(scheme)
                && origin[scheme.len()..].eq_ignore_ascii_case(host)
        });
    if !same_place {
        let why = format!("Origin（{origin}）和 Host（{host}）不是同一个地方");
        return refuse(&mut out, number, peer, "403 Forbidden", &why);
    }
    let child = Command::new(&config.litemiyu)
        .arg("acp")
        .current_dir(&config.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let child = match child {
        Ok(child) => child,
        Err(e) => {
            eprintln!("[#{number}] 起不了 {} acp：{e}", config.litemiyu.display());
            return respond(&mut out, "502 Bad Gateway", "text/plain; charset=utf-8", "", b"litemiyu acp failed to start\n");
        }
    };
    let accept = ws::accept_key(key);
    let head = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    if out.write_all(head.as_bytes()).and_then(|()| out.flush()).is_err() {
        eprintln!("[#{number}] {peer} 在握手时断开");
    }
    eprintln!("[#{number}] {peer} 连上了，子进程 pid {}", child.id());
    relay(reader, out, child, number);
}

fn lock(writer: &Mutex<ws::Writer>) -> MutexGuard<'_, ws::Writer> {
    writer.lock().unwrap_or_else(|e| e.into_inner())
}

/// 在 WebSocket 和子进程之间来回转，直到两头都结束。
fn relay(reader: BufReader<TcpStream>, stream: TcpStream, mut child: Child, number: u64) {
    let (Some(mut stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
        return;
    };
    let Ok(socket) = stream.try_clone() else { return };
    let writer = Arc::new(Mutex::new(ws::Writer::new(stream)));

    // 标准错误：一行一行印在这个程序的终端上，前面标上是第几个连接。
    let _ = std::thread::Builder::new()
        .name(format!("err-{number}"))
        .stack_size(64 * 1024)
        .spawn(move || {
            for line in BufReader::new(stderr).split(b'\n') {
                let Ok(line) = line else { break };
                eprintln!("[#{number}] {}", String::from_utf8_lossy(&line));
            }
        });

    // 标准输出：一行一条消息发给浏览器。浏览器不在了也接着读完（不让子进程写不出去卡住），子进程退了就关连接。
    let to_browser = Arc::clone(&writer);
    let pump = std::thread::Builder::new()
        .name(format!("out-{number}"))
        .stack_size(64 * 1024)
        .spawn(move || {
            let mut lines = BufReader::new(stdout);
            let mut line = Vec::new();
            loop {
                line.clear();
                match lines.read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        while line.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
                            line.pop();
                        }
                        let _ = lock(&to_browser).text(&String::from_utf8_lossy(&line));
                    }
                }
            }
            let pid = child.id();
            match child.wait() {
                Ok(status) => eprintln!("[#{number}] 子进程 pid {pid} 退了（{status}），关连接"),
                Err(e) => eprintln!("[#{number}] 等子进程 pid {pid} 时出错：{e}"),
            }
            lock(&to_browser).close(Some(1000), "litemiyu acp exited");
            let _ = socket.shutdown(Shutdown::Both);
        });

    // 浏览器发来的：文本消息原样写进子进程的标准输入。
    let mut incoming = ws::Reader::new(reader);
    let mut open = true;
    loop {
        match incoming.next() {
            Ok(ws::Incoming::Text(text)) => {
                if open {
                    let written = stdin
                        .write_all(text.as_bytes())
                        .and_then(|()| stdin.write_all(b"\n"))
                        .and_then(|()| stdin.flush());
                    // 子进程不读了（多半是退了）：消息不再往里写，等标准输出那一头收尾。
                    open = written.is_ok();
                }
            }
            Ok(ws::Incoming::Ping(payload)) => {
                let _ = lock(&writer).pong(&payload);
            }
            Ok(ws::Incoming::Close(code)) => {
                let code = code.filter(|c| (1000..=4999).contains(c) && ![1004, 1005, 1006, 1015].contains(c));
                lock(&writer).close(code.or(Some(1000)), "");
                break;
            }
            Err(ws::Stop::Gone) => break,
            Err(ws::Stop::Broken(code, why)) => {
                eprintln!("[#{number}] 浏览器发来的不合协议（{why}），关连接");
                lock(&writer).close(Some(code), why);
                break;
            }
        }
    }
    drop(stdin);
    eprintln!("[#{number}] 浏览器那一头结束了，关了子进程的标准输入，等它自己退");
    if let Ok(pump) = pump {
        let _ = pump.join();
    }
}

/// 写成 JSON 字符串（放进网页的 `<script>` 里，`<` 也转义掉）。
fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '<' => out.push_str("\\u003c"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_compare_whole() {
        assert!(same_token(Some("abcd"), "abcd"));
        assert!(!same_token(Some("abc"), "abcd"));
        assert!(!same_token(Some("abce"), "abcd"));
        assert!(!same_token(None, "abcd"));
    }

    #[test]
    fn cwd_is_safe_inside_a_script() {
        assert_eq!(json_string("/a\"b\\</script>"), r#""/a\"b\\\u003c/script>""#);
    }
}
