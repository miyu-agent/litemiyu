//! 测试用的假服务器（只在测试里编；这里可以用线程）。

/// 头的测试也要像核心那样数一行日志，用的是真的这一份。
pub use crate::core::Enc;
pub use crate::core::opt::IMAGE_MAX_MB;
use crate::base::json;
pub use crate::base::json::legal;
pub use crate::base::peek;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

pub struct Reply {
    /// 响应的原始字节，分成几段写。
    pub parts: Vec<Vec<u8>>,
    /// 两段之间停多少毫秒。
    pub gap_ms: u64,
    /// 写完以后不关连接，等对方关；对方又发来请求的，接着答。分块的回答说完整了的一律这样，和真的服务器一样。
    pub hold: bool,
}

impl Reply {
    pub fn whole(bytes: Vec<u8>) -> Reply {
        Reply { parts: vec![bytes], gap_ms: 0, hold: false }
    }

    /// 切成每段 `n` 字节。
    pub fn pieces(bytes: &[u8], n: usize) -> Reply {
        Reply { parts: bytes.chunks(n).map(<[u8]>::to_vec).collect(), gap_ms: 0, hold: false }
    }
}

thread_local! {
    /// 单元测试里写给模型的是这一刻（Unix 秒），它停着：前后两次请求差在哪里，和跑到哪一分钟没有关系。要它走的测试自己拨。
    pub static CLOCK: std::cell::Cell<i64> = const { std::cell::Cell::new(1_768_478_600) };
}

/// 读记忆的线程先等它：拿着它，就是盘很慢。
pub static HOLD: Mutex<()> = Mutex::new(());

#[derive(Default)]
pub struct Fake {
    pub port: u16,
    /// 说过话的连接一共几条。
    pub conns: Arc<AtomicUsize>,
    /// 收到的每个请求（头和正文）。
    pub requests: Arc<Mutex<Vec<Vec<u8>>>>,
    /// 接下来的几个连接，一接上就先各写一份回答（空的是不写），再去读请求：对面发完请求的那一圈里，回答已经整个到了。写好一份少一份。
    pub hasty: Arc<Mutex<VecDeque<Vec<u8>>>>,
    pub _ears: Option<Ears>,
}

/// 假服务器没人要了就不再听：连上去叫醒它。几百个测试在一个进程里跑，都听着的话句柄会用光。
pub struct Ears(u16, Arc<AtomicBool>);

impl Drop for Ears {
    fn drop(&mut self) {
        self.1.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(("127.0.0.1", self.0));
    }
}

impl Fake {
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }

    /// 每个请求的正文。
    pub fn texts(&self) -> Vec<String> {
        self.requests.lock().unwrap().iter().map(|r| body_of(r)).collect()
    }

    /// 同上，每一个都得是真的服务收得下的。
    pub fn bodies(&self) -> Vec<String> {
        let all = self.texts();
        all.iter().for_each(|b| assert!(b.is_empty() || legal(b) && paired(b), "对方会拒掉的请求：{b}"));
        all
    }
}

/// 一个请求里每个工具结果都跟在有它那个调用的回答后面，每个调用都有一个结果。字符串里的引号都转义过，所以照原文找就行。
pub fn paired(body: &str) -> bool {
    let between = |s: &str, from: &str, to: &str| s.split_once(from).and_then(|s| s.1.split_once(to)).map(|s| s.0.to_owned());
    let mut wait: Vec<String> = Vec::new();
    for m in body.split(r#"{"role":""#).skip(1).chain([""]) {
        if m.starts_with("tool\"") {
            let id = between(m, r#""tool_call_id":""#, r#"","content":"#);
            let Some(k) = wait.iter().position(|w| Some(w) == id.as_ref()) else { return false };
            wait.remove(k);
        } else if !wait.is_empty() {
            return false;
        } else if m.starts_with("assistant\"") {
            wait = m.match_indices(r#"{"id":""#).filter_map(|(k, _)| between(&m[k..], r#"{"id":""#, r#"","type":"function""#)).collect();
        }
    }
    for m in body.split(r#"{"type":""#).skip(1).chain(["message\""]) {
        let id = between(m, r#""call_id":""#, r#"","#);
        if m.starts_with("function_call\"") {
            wait.extend(id);
        } else if m.starts_with("function_call_output\"") {
            let Some(k) = wait.iter().position(|w| Some(w) == id.as_ref()) else { return false };
            wait.remove(k);
        } else if (m.starts_with("message\"") || m.starts_with("reasoning\"")) && !wait.is_empty() {
            return false;
        }
        // 人的话、回答不写 `type`，跟在前一项的后面。
        if m.contains(r#"{"role":""#) && !wait.is_empty() {
            return false;
        }
    }
    // anthropic：一条回答里的几个调用，结果都在下一条里，排在别的块前面。
    for m in body.split(r#"{"role":""#).skip(1).chain([""]) {
        let ids = |open: &str| {
            let mut all: Vec<String> = m.match_indices(open).filter_map(|(k, _)| between(&m[k..], open, "\"")).collect();
            all.sort();
            all
        };
        let got = ids(r#""tool_use_id":""#);
        if got != wait || !(got.is_empty() || m.starts_with(r#"user","content":[{"type":"tool_result","#)) {
            return false;
        }
        wait = ids(r#"{"type":"tool_use","id":""#);
    }
    // 也不能夹在中间：一条里说过话以后，不再有结果。
    let mut split = false;
    if let Some(all) = json::root(body).and_then(|b| b.child("messages")) {
        all.each(&mut |m| {
            let (mut said, blocks) = (false, m.child("content"));
            blocks.into_iter().for_each(|c| c.each(&mut |b| {
                let result = b.child("type").and_then(|t| t.as_str_raw()) == Some("tool_result");
                split |= result && said;
                said |= !result;
            }));
        });
    }
    !split
}

/// 请求的正文。日志写不下的那一次是用空格补满长度的，可能断在一个字中间。
pub fn body_of(req: &[u8]) -> String {
    let at = req.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    String::from_utf8_lossy(&req[at..]).into_owned()
}

fn read_request(s: &mut TcpStream) -> Vec<u8> {
    let mut req = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        if let Some(at) = req.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&req[..at]).to_ascii_lowercase();
            let len: usize = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .map_or(0, |v| v.trim().parse().unwrap());
            if req.len() >= at + 4 + len {
                return req;
            }
        }
        match s.read(&mut buf) {
            Ok(0) | Err(_) => return req,
            Ok(n) => req.extend_from_slice(&buf[..n]),
        }
    }
}

/// 每来一个连接，照请求的原文和它是第几个来决定回什么。
pub fn serve(decide: impl Fn(&[u8], usize) -> Reply + Send + Sync + 'static) -> Fake {
    serve_held(|| (), decide)
}

/// 同 [`serve`]；一段写完，等 `held` 回来才写下一段：测试把事做完再放行，不靠间隔去赶。
pub fn serve_held(held: impl Fn() + Send + Sync + 'static, decide: impl Fn(&[u8], usize) -> Reply + Send + Sync + 'static) -> Fake {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (requests, hasty) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(VecDeque::<Vec<u8>>::new())));
    let (reqs, both, conns) = (requests.clone(), Arc::new((held, decide)), Arc::new(AtomicUsize::new(0)));
    let (count, over, early) = (conns.clone(), Arc::new(AtomicBool::new(false)), hasty.clone());
    let ears = Some(Ears(port, over.clone()));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { return };
            if over.load(Ordering::Relaxed) {
                return;
            }
            let (reqs, both, count) = (reqs.clone(), both.clone(), count.clone());
            // 写完了才少一份。
            let mut first = early.lock().unwrap();
            s.write_all(first.front().map_or(&[], |r| r)).unwrap();
            first.pop_front();
            drop(first);
            std::thread::spawn(move || for k in 0.. {
                let req = read_request(&mut s);
                if req.is_empty() {
                    return; // 连上以后一个字没说就走了，不算一次请求。
                }
                count.fetch_add((k == 0) as usize, Ordering::Relaxed);
                let n = {
                    let mut all = reqs.lock().unwrap();
                    all.push(req.clone());
                    all.len() - 1
                };
                let (held, decide) = &*both;
                let reply = decide(&req, n);
                for (i, part) in reply.parts.iter().enumerate() {
                    if i > 0 {
                        held();
                    }
                    if s.write_all(part).is_err() {
                        return;
                    }
                    let _ = s.flush();
                    if reply.gap_ms > 0 {
                        std::thread::sleep(std::time::Duration::from_millis(reply.gap_ms));
                    }
                }
                if !reply.hold && !reply.parts.concat().ends_with(b"\r\n0\r\n\r\n") {
                    return;
                }
            });
        }
    });
    Fake { port, conns, requests, hasty, _ears: ears }
}

/// 测试里的宿主叫这个名字。
pub const WORDS: &str = crate::__words!("TESTHOST_", "TestHost", "testhost", env!("CARGO_PKG_VERSION"));

/// 没有设置的时候用的 shell 叫什么：Android 上（Termux 以外）只有 `sh`。
pub const BASH: &str = if cfg!(target_os = "android") { "sh" } else { "bash" };

/// 测试进程自己的环境变量。
pub const ENV: Option<crate::base::fsx::Var> = Some(|name| std::env::var_os(name));

/// 命令里的 `tool 名字 参数…`，见 `head/tool_tests.rs` 的 `as_a_command`；`$VIA` 是套在外面的那一层。macOS 上照命令带着的那个 `…_BIN` 找这个测试程序：
/// 没有 `/proc`，`ps` 带着 setuid，在 `sandbox-exec` 里起不来。
pub const TOOL: &str = if cfg!(target_os = "macos") {
    r#"VIA=; tool() { YUJIAN_TEST_TOOL=$(printf '%s\037' "$@") $VIA "${EXE:-$(env | sed -n 's/^[A-Z]*_BIN=//p')}" --exact head::tool::tests::as_a_command --nocapture --test-threads=1 2>&1 > /dev/null; }; "#
} else {
    r#"VIA=; tool() { YUJIAN_TEST_TOOL=$(printf '%s\037' "$@") $VIA "${EXE:-/proc/$PPID/exe}" --exact head::tool::tests::as_a_command --nocapture --test-threads=1 2>&1 > /dev/null; }; "#
};

/// 这台机器自己的、平常没有人听的几个地址。macOS 只认 `127.0.0.1`、`::1` 和 `lo0` 上的那一个，前两个就是同一个；`127.0.0.2` 这样的一直不回话。
pub const SPARE: [&str; 4] = if cfg!(target_os = "macos") { ["::1", "::1", "fe80::1%1", "::1"] } else { ["127.0.0.2", "127.0.0.3", "127.0.0.4", "127.0.0.5"] };

/// 带上端口的写法。
pub fn on(ip: &str, port: u16) -> String {
    if ip.contains(':') { format!("[{ip}]:{port}") } else { format!("{ip}:{port}") }
}

/// 自己另起一个会话去跑后面的那个程序：`-w` 等它跑完。macOS 没有它，在 `dir` 里放一个一样的。
pub fn setsid(dir: &Path) -> String {
    if !cfg!(target_os = "macos") {
        return "setsid".into();
    }
    let at = dir.join("setsid").to_str().unwrap().to_owned();
    let script = "#!/usr/bin/perl\nuse POSIX;\nmy $w = $ARGV[0] eq '-w' && shift;\nif (getpgrp == $$ && (my $kid = fork)) { exit 0 unless $w; waitpid $kid, 0; exit $? >> 8; }\nsetsid; exec @ARGV;\n";
    std::fs::write(&at, script).unwrap();
    // 新写的脚本，系统头一次运行它要先查一阵。
    assert!(std::process::Command::new("sh").args(["-c", "chmod 755 \"$0\" && \"$0\" -w true", &at]).status().unwrap().success());
    at
}

/// 命令里的一段：等工作目录里出现 `file`。测试进程半路被强行结束的话，没有人再来放行，它也不等了。
pub fn wait_for(file: &str) -> String {
    format!("until [ -e {file} ] || ! kill -0 $PPID 2>&-; do sleep 0.02; done")
}

/// 一段 SSE 的 200 响应（chunked，每个事件一块）。
pub fn sse(events: &[&str]) -> Vec<u8> {
    let mut out = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
    for e in events {
        let chunk = format!("data: {e}\n\n");
        out.extend_from_slice(format!("{:x}\r\n", chunk.len()).as_bytes());
        out.extend_from_slice(chunk.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"0\r\n\r\n");
    out
}

/// 数据目录 `data` 里放一个假的 `wl-paste`（读剪贴板的程序测试里都从那里找，见头里的 `clip.rs`），剪贴板里是 `kinds` 这几种。有 `data/stuck`
/// 这个文件的时候它不回话，有 `data/half` 的时候说得出有哪几种、要内容的时候不回话；叫过它几次，`data/clip/asked` 里就有几行；每次用 `head` 截到多少，记在 `data/clip/cut` 里。有 `data/full` 的时候文件里只写得下十个字节。
pub fn clipboard(data: &Path, kinds: &[(&str, &[u8])]) {
    let (bin, clip) = (data.join("bin"), data.join("clip"));
    let _ = std::fs::remove_dir_all(&clip);
    for dir in [&bin, &clip] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let types: String = kinds.iter().map(|k| format!("{}\n", k.0)).collect();
    for (name, bytes) in kinds.iter().copied().chain([("types", types.as_bytes())]) {
        std::fs::create_dir_all(clip.join(name).parent().unwrap()).unwrap();
        std::fs::write(clip.join(name), bytes).unwrap();
    }
    // 这几个程序和剪贴板里是什么无关，只写一次：上一次的可能还没退干净，正在跑的改写不了。
    if bin.join("head").exists() {
        return;
    }
    let paste = format!("cd '{}' || exit\necho \"$*\" >>asked\ni=0\nhold=../stuck\n[ \"$1\" != -l ] && [ -e ../half ] && hold=../half\nwhile [ -e $hold ] && [ $((i += 1)) -lt 6000 ]; do sleep 0.01; done\n[ \"$1\" = -l ] && exec cat types\nexec cat \"$3\"\n", clip.to_str().unwrap());
    // `printf` 在 Android 的 shell 里也是单另一个程序。
    let real = |name: &str| format!("PATH=/usr/bin:/bin\nexec {name} \"$@\"\n");
    let mut all = vec![("wl-paste", paste), ("cat", real("cat")), ("head", format!("PATH=/usr/bin:/bin\necho \"$*\" >>'{0}/clip/cut'\nif [ -e '{0}/full' ] && [ -f /dev/fd/1 ]; then head -c 10; exit 1; fi\nexec head \"$@\"\n", data.to_str().unwrap())), ("sleep", real("sleep")), ("mkdir", real("mkdir")), ("printf", real("printf"))];
    // macOS 上是另外几个程序：图交来的是一串十六进制，复制的文件只说得出头一个。`types` 里没有认得的，就是空的。
    if cfg!(target_os = "macos") {
        let head = format!("PATH=/usr/bin:/bin\ncd '{}' || exit\necho \"$*\" >>asked\ni=0\nwait() {{ while [ -e $1 ] && [ $((i += 1)) -lt 6000 ]; do sleep 0.01; done; }}\nwait ../stuck\n", clip.to_str().unwrap());
        let ask = r#"files() { grep -m 1 ^file:// text/uri-list | tr -d '\r'; }
case $2 in
"clipboard info") [ "$(files)" ] && echo '«class furl», 60, «class icns», 3000'; grep -q ^image/ types && echo '«class PNGf», 9, TIFF picture, 99'; grep -q 'text\|STRING' types && echo 'Unicode text, 9';;
*PNGf*) wait ../half; printf '«data PNGf'; xxd -p image/png | tr -d '\n' | tr a-f A-F; echo '»';;
*furl*) at=$(files | sed 's/^file:..//; s/%/\\x/g'); printf '%b\n' "$at";;
esac
"#;
        let words = "wait ../half\nfor t in 'text/plain;charset=utf-8' UTF8_STRING text/plain STRING text/uri-list; do [ -e \"$t\" ] && exec cat \"$t\"; done\n";
        all[0] = ("osascript", [&*head, ask].concat());
        all.retain(|t| ["osascript", "head"].contains(&t.0));
        all.push(("pbpaste", [&*head, words].concat()));
        // 新写的脚本，系统头一次运行它要先查一阵：别的直接用系统的那几个，这几个先运行一次。
        let _ = std::process::Command::new("ln").arg("-s").args(["/bin/cat", "/bin/sleep", "/bin/mkdir", "/usr/bin/printf", "/usr/bin/tr", "/usr/bin/sed", "/usr/bin/xxd"]).arg(&bin).status();
    }
    for (name, body) in &all {
        std::fs::write(bin.join(name), format!("#!/bin/sh\n{body}")).unwrap();
    }
    assert!(std::process::Command::new("chmod").arg("755").args(all.iter().map(|t| bin.join(t.0))).status().unwrap().success());
    if cfg!(target_os = "macos") {
        for (name, _) in &all {
            assert!(std::process::Command::new(bin.join(name)).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok());
        }
        ["asked", "cut"].iter().for_each(|name| _ = std::fs::remove_file(clip.join(name)));
    }
}

/// 一张 PNG，一共 `len` 个字节（至少 57 个）：几段的种类和长度是对的，内容和校验是随便写的。
pub fn png(w: u32, h: u32, len: usize) -> Vec<u8> {
    let mut all = [&b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..], &w.to_be_bytes(), &h.to_be_bytes(), &[8, 2, 0, 0, 0, 1, 2, 3, 4], &(len as u32 - 57).to_be_bytes(), b"IDAT"].concat();
    all.extend((all.len()..len - 12).map(|i| (i * 31 % 251) as u8));
    all.extend(b"\0\0\0\0IEND\xaeB`\x82");
    all
}
