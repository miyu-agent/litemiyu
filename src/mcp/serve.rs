//! 一个服务：在本机运行的，起它、一行一句地和它说；网址的，经 [`net`] 发。握手、列工具、调用两种都一样，收到的由 [`Serve::heard`] 认，要帮手接着办的交回 [`News`]。
//!
//! 协议有两个时代，规范 2026-07-28 起不握手，每句请求自己带着版本（<https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio>
//! 的 “Backward Compatibility”）：先问一句 `server/discover`，答得出的是新的；报别的错、过了 [`PROBE`] 还不答的，再说 `initialize`。不答不算失败，两句谁有了
//! 结果听谁的。
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::book::{self, Pile, text};
use super::conf::{Spec, Val, value};
use super::net::{self, Net};
use super::aide::T_IDLE;
use super::renew::{self, End, Held};
use super::login::shown;
use super::{LINE, oauth, place};
use crate::base::disk::Out;
use crate::base::ev::{self, Loop, READ, WRITE};
use crate::base::fmt::{self, Arg::{N, S}, fill};
use crate::base::json::{self, Raw};
use crate::base::split::lean;
use crate::base::{fsx, rpc, sys};
use crate::core::conf;
use crate::head::env;

/// 问了 `server/discover`，这么久没有回音就再说 `initialize`，毫秒。
pub const PROBE: u64 = 5000;
const NEW: &str = "2026-07-28";
/// 头一个是说 `initialize` 时要的。
const OLD: &str = "2025-11-25\n2025-06-18\n2025-03-26\n2024-11-05\n";
/// 版本不对。<https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning>
const VERSIONS: &str = "-32022";
/// 配置里的一个值取得到、放不进请求头的，当作没有。
const AUTH: &str = "Authorization: Bearer ";
/// 说给 AI 听的：没有登录；登录作废了；存着登录的文件读不了；没有续成；管得不够宽；续来的存不下。`%` 是为什么、命令、服务的名称。
const NEEDS: &str = "%. It needs the user to log in. Ask the user to run `% mcp login %` in a terminal, then make the call again; nothing has to be restarted. If it takes a fixed token instead, the user can set mcp.%.bearer in config.toml";
const ENDED: &str = "The login is no longer valid: %. Ask the user to run `% mcp login %` in a terminal, then make the call again; nothing has to be restarted";
const UNREAD: &str = "The file that keeps the logins to MCP servers has a problem: %. Tell the user about this file; the login cannot be used or renewed until it is fixed. After that make the call again; nothing has to be restarted";
const LATER: &str = "The login has expired and could not be renewed now: %. The login is still kept: make the call again later. If it keeps failing, ask the user to run `% mcp login %` in a terminal";
const NARROW: &str = "%. The login does not allow this; it needs the scope \"%\". Ask the user to run `% mcp login %` in a terminal and approve it. Calling again before that will not help";
const CLOSED: &str = "%. The login may not be allowed to use this server. The user can run `% mcp login %` in a terminal to log in again";
const LOOSE: &str = "The login to the MCP server % was renewed but could not be saved: %. It works until % exits, and saving is tried again on every call. Tell the user, or they may have to log in again.";
const LENT: &str = "%. It may need a token. This server comes from the settings of the user's editor: the user can set the token there, or write the server in config.toml as [mcp.%] and run `% mcp login %` in a terminal";
/// 工具的目录最多几页。
const PAGES: u32 = 1000;
/// 标准错误的文件超过这么大就换一个，旧的叫 `.old`。
const LOG: u64 = 1 << 20;

/// 事件的 token：哪一种，后面是编号。
pub const FROM: u32 = 2 << 24;
pub const ERR: u32 = 3 << 24;
pub const TO: u32 = 4 << 24;
pub const T_PROBE: u32 = 5 << 24;
pub const T_CLOSE: u32 = 6 << 24;
pub const RENEW: u32 = 12 << 24;
/// 续登录的时候，隔一会儿看一眼存着的。
pub const T_LOOK: u32 = 13 << 24;

/// 说出去的一句请求，等着回答。
enum Ask {
    Probe,
    Init,
    List(Pile, u32),
    /// 哪一条命令要的。
    Call(u32),
}

/// 收到的一句，要帮手接着办的。
pub enum News {
    /// 握手完了。
    Ready,
    /// 工具的目录；列不出来的是为什么。
    Listed(Result<String, String>),
    /// 答哪一条命令：写成一行的回答，没有换行。
    Answer(u32, String),
    /// 还要再说一遍，带着它给的这一格。
    Again(u32, String),
    /// 会话过期了，从头握手：以前的状态没有了。
    Fell,
    /// 它有哪些工具变了。
    Changed,
    /// 说不下去了。
    Dead(String),
}

pub struct Serve {
    pub id: u32,
    pub name: String,
    pub key: u64,
    /// 见 [`Spec::mark`]。
    mark: u64,
    /// 编辑器带来的，还有哪几个会话带着它，照它们的目录。都没有了就停。
    pub given: Option<Vec<PathBuf>>,
    /// 在本机运行的才有，下面几样也是。
    pub child: Option<sys::Child>,
    /// 它的标准输入，和它的编号。
    to: Option<(File, sys::Fd)>,
    /// 要写给它的，`sent` 是已经写了多少。
    out: Vec<u8>,
    sent: usize,
    pub from: Option<sys::Pipe>,
    lines: rpc::Lines,
    err: Option<sys::Pipe>,
    log: Option<Arc<Out>>,
    log_at: PathBuf,
    /// 这一次的从文件的哪里起。
    since: u64,
    /// 网址的才有。
    pub net: Option<Box<Net>>,
    /// 用着的登录，见 [`Serve::sync`]。
    pub login: Option<Box<Held>>,
    /// 上一次看的时候，存着登录的文件是什么样子。
    seen: Option<fsx::Stamp>,
    /// 要在下一次回答里告诉 AI 的一句。
    pub warn: String,
    /// 旧的时代说好的是哪一版。
    version: String,
    /// 缓存目录。
    pub cache: PathBuf,
    /// 照旧的时代说。
    old: bool,
    pub ready: bool,
    /// 说过 `initialize` 了；问 `server/discover` 有了结果。
    begun: bool,
    found: bool,
    /// `initialize` 不成，还在等 `server/discover` 的：为什么。
    refused: String,
    /// 哪几个会话调用过，照它们的目录。
    pub used: Vec<PathBuf>,
    /// 连着几次说会话过期了。
    expired: u32,
    seq: u32,
    asks: Vec<(u32, Ask)>,
    about: String,
    /// 它的密钥现在的值，长的在前：它说的话里有的换成 `***`。
    secret: Vec<String>,
    /// 存着的工具目录旧了：下一次用到时再列。
    stale: bool,
    /// 配置里点了名、现在取不到的几个值，起不来时要说。
    pub missing: String,
    /// 正在停它：不再要它办事。
    pub closing: bool,
    /// [`Serve::secret`] 里哪几个是登录的，旧的在前。
    signed: Vec<String>,
    /// 不说话了，等它退出。
    pub mute: Option<String>,
}

/// 在本机运行的服务 `name` 的工作目录，`dir` 是会话的目录。
#[cold]
pub fn home(dir: &Path, name: &str) -> PathBuf {
    place(dir, "state/mcp").unwrap_or_default().join(name)
}

/// `name` 在 `path`（写法同 `PATH`）里的哪里；写着路径的就是它。
#[lean]
pub fn which(name: &str, path: &str) -> Option<PathBuf> {
    if name.contains('/') {
        return Some(name.into());
    }
    std::env::split_paths(path).map(#[cold] |d| d.join(name)).find(#[cold] |p| p.is_absolute() && fsx::program(p))
}

/// 环境变量 `name` 的值 `val` 是不是密钥。`secrets.toml` 里来的都是，别的照名字认：取它的那个变量的名字也算。
#[cold]
fn secret(name: &str, val: &Val) -> bool {
    let like = #[cold] |name: &str| ["KEY", "SECRET", "TOKEN", "PASS", "AUTH"].iter().any(#[cold] |w| name.to_ascii_uppercase().contains(w));
    like(name) || match val {
        Val::Text(_) => false,
        Val::Secret(_) => true,
        Val::Env(from) => like(from),
    }
}

/// 编辑器带来的值里，不当成密钥的：太短的，和硬盘上确实有的路径，换掉它们，报错就看不懂了。别的都当成密钥：编辑器没有说哪个是，照名字认会漏。
#[cold]
fn plain(val: &str) -> bool {
    val.len() < 8 || val.starts_with('/') && Path::new(val).exists()
}

/// 接到用逗号隔开的一串后面。
#[cold]
fn comma(all: &mut String, one: &str) {
    let sep = if all.is_empty() { "" } else { ", " };
    fmt::put(all, &[sep, one]);
}

#[cold]
fn c(s: &str) -> CString {
    CString::new(s).unwrap_or_default()
}

/// 说 `initialize` 的几格。
#[cold]
fn greeting() -> String {
    fill("\"protocolVersion\":\"%\",\"capabilities\":{},\"clientInfo\":%", &[S(OLD.split('\n').next().unwrap_or("")), S(WHO)])
}

/// 整句的 `initialize`：登录以前拿它去问，看服务怎么回绝。
#[cold]
pub fn hello() -> String {
    fill("{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{%}}", &[S(&greeting())])
}

impl Serve {
    /// 起 `spec`，`dir` 是要它的那个会话的目录。`old` 是不问，直接说 `initialize`。起不来的交回为什么。
    #[lean]
    pub fn start(id: u32, spec: &Spec, dir: &Path, old: bool, lp: &mut Loop) -> Result<Serve, String> {
        // 供应商从哪几个环境变量取密钥，要读过整份配置才知道，见 `Conf::hidden_env`。
        let conf = conf::read(&mut env::alone, String::new(), None, &mut #[cold] |_, _, _| Ok(()));
        let secrets = conf.file("secrets.toml").unwrap_or_default();
        let state = place(dir, "state").unwrap_or_default();
        let mut s = Serve {
            id,
            name: spec.name.clone(),
            key: spec.key(),
            mark: spec.mark(),
            given: (spec.given != 0).then(Vec::new),
            child: None,
            to: None,
            out: Vec::new(),
            sent: 0,
            from: None,
            lines: rpc::Lines::new(LINE),
            err: None,
            log: None,
            log_at: state.join("logs").join(["mcp-", &spec.name, ".stderr"].concat()),
            since: 0,
            net: None,
            login: None,
            seen: None,
            warn: String::new(),
            version: String::new(),
            cache: place(dir, "cache").unwrap_or_default(),
            old: false,
            ready: false,
            begun: false,
            found: false,
            refused: String::new(),
            used: Vec::new(),
            expired: 0,
            seq: 0,
            asks: Vec::new(),
            about: String::new(),
            secret: Vec::new(),
            stale: false,
            missing: String::new(),
            closing: false,
            signed: Vec::new(),
            mute: None,
        };
        if !spec.url.is_empty() {
            s.reach(spec, &secrets, old, lp);
            return Ok(s);
        }
        let (mut set, mut missing) = (Vec::new(), String::new());
        let mut path = env::var("PATH");
        for (name, val) in &spec.env {
            match value(val, &secrets) {
                Some(v) => {
                    if name == "PATH" {
                        path.clone_from(&v);
                    }
                    set.push(c(&[name, "=", &v].concat()));
                    if secret(name, val) || spec.given != 0 && !plain(&v) {
                        s.keep(v);
                    }
                }
                None => comma(&mut missing, name),
            }
        }
        let prog = which(&spec.command[0], &path).ok_or_else(#[cold] || fill("% was not found in PATH", &[S(shown(&spec.command[0]))]))?;
        let cwd = home(dir, &spec.name);
        let said = #[cold] |at: &Path, e: std::io::Error| fill("%: %", &[S(&at.to_string_lossy()), S(&fsx::strerror(e.raw_os_error().unwrap_or(0)))]);
        fsx::mkdir_p(&cwd).map_err(#[cold] |e| said(&cwd, e))?;
        let pipes = #[cold] || -> std::io::Result<_> { Ok((std::io::pipe()?, std::io::pipe()?, std::io::pipe()?)) };
        let ((their_in, to), (from, their_out), (err, their_err)) = pipes().map_err(#[cold] |e| said("pipe".as_ref(), e))?;
        let [their_in, from, err] = [their_in, from, err].map(sys::Pipe::from);
        let [to, their_out, their_err] = [to, their_out, their_err].map(sys::Pipe::from);
        let at_in = sys::raw(&to);
        for p in [&to, &from, &err] {
            ev::nonblock(sys::raw(p));
        }
        let words: Vec<CString> = spec.command.iter().map(#[cold] |w| c(w)).collect();
        let args: Vec<&CStr> = words[1..].iter().map(#[cold] |w| &**w).collect();
        let set: Vec<&CStr> = set.iter().map(#[cold] |w| &**w).collect();
        // 本程序自己的（里面有临时的密钥）、供应商点名取密钥的，不给。
        let keep = #[cold] |name: &[u8]| !name.starts_with(own!("").as_bytes()) && !conf.hidden_env.split(' ').any(#[cold] |w| w.strip_prefix('=').is_some_and(#[cold] |w| name.eq_ignore_ascii_case(w.as_bytes())));
        let at = prog.as_os_str().as_encoded_bytes();
        let three = [&their_in, &their_out, &their_err].map(sys::raw);
        let child = sys::spawn(&CString::new(at).unwrap_or_default(), &args, &keep, &set, Some((&c(&cwd.to_string_lossy()), three))).map_err(#[cold] |e| fill("%: %", &[S(shown(&prog.to_string_lossy())), S(&fsx::strerror(e))]))?;
        (s.child, s.to, s.from, s.err, s.missing) = (Some(child), Some((File::from(to), at_in)), Some(from), Some(err), missing);
        s.open();
        lp.set(s.from.as_ref().map_or(-1, sys::raw), FROM | id, READ);
        lp.set(s.err.as_ref().map_or(-1, sys::raw), ERR | id, READ);
        s.greet(old, lp);
        Ok(s)
    }

    /// 记下一个密钥的值；太短的不管，换掉它会把平常的字弄乱。
    #[cold]
    fn keep(&mut self, val: String) {
        // 它说的先去掉控制字符再找，换行可能是 `\r\n` 的（例如证书）也要认得。
        let bare = super::clean(&val);
        for val in [val, bare].into_iter().filter(#[cold] |v| v.len() > 3) {
            if !self.secret.contains(&val) {
                let at = self.secret.iter().position(#[cold] |v| v.len() < val.len()).unwrap_or(self.secret.len());
                self.secret.insert(at, val);
            }
        }
    }

    /// `said` 是它说的，里面的密钥换成 `***`：有的服务报错时把收到的原样说回来。
    #[cold]
    pub fn hide(&self, said: &str) -> String {
        self.secret.iter().fold(said.into(), #[cold] |s: String, v| s.replace(&**v, "***"))
    }

    /// 同 [`Serve::hide`]，`raw` 是一份 JSON：每个字符串各自解开了再找，有的换掉，别的原样。
    #[lean]
    pub fn cover(&self, raw: &str) -> String {
        if self.secret.is_empty() {
            return raw.into();
        }
        let (mut out, mut rest) = (String::with_capacity(raw.len()), raw);
        while let Some(at) = rest.find('"') {
            out += &rest[..at];
            rest = &rest[at..];
            let (mut end, mut slash) = (rest.len(), false);
            for (k, b) in rest.bytes().enumerate().skip(1) {
                if b == b'"' && !slash {
                    end = k + 1;
                    break;
                }
                slash = b == b'\\' && !slash;
            }
            let said = super::clean(&text(Some(Raw(&rest[..end]))));
            let kept = self.hide(&said);
            if kept == said { out += &rest[..end] } else { out += &fill("\"@\"", &[S(&kept)]) }
            rest = &rest[end..];
        }
        out + rest
    }

    /// 头一句：`old` 是直接说 `initialize`。
    #[cold]
    fn greet(&mut self, old: bool, lp: &mut Loop) {
        if old {
            return self.begin(lp);
        }
        self.ask(Ask::Probe, "server/discover", "", lp);
        lp.timer(PROBE, T_PROBE | self.id);
    }

    /// 连网址的 `spec`。
    #[lean]
    fn reach(&mut self, spec: &Spec, secrets: &str, old: bool, lp: &mut Loop) {
        let mut head = String::new();
        for (name, val) in spec.bearer.iter().chain(&spec.headers) {
            let (lead, called) = if name.is_empty() { (AUTH.into(), "bearer") } else { ([name, ": "].concat(), &**name) };
            match value(val, secrets).map(#[cold] |v| v.trim().to_owned()).filter(#[cold] |v| !v.is_empty() && net::fits(v)) {
                Some(v) => {
                    fmt::put(&mut head, &[&lead, &v, "\r\n"]);
                    if spec.given != 0 && !secret(name, val) && plain(&v) {
                        continue;
                    }
                    // `Basic …`、`token …`：对面可能只把后半截说回来。
                    if let Some((_, last)) = v.rsplit_once(' ') {
                        self.keep(last.into());
                    }
                    self.keep(v);
                }
                None => comma(&mut self.missing, called),
            }
        }
        // 编辑器带来的，令牌归编辑器管。
        let open = spec.given == 0 && spec.bearer.is_empty() && !spec.headers.iter().any(#[cold] |h| h.0.eq_ignore_ascii_case("authorization"));
        self.net = Some(Box::new(Net::new(self.id, &spec.url, head, spec.sse, open)));
        self.sync(lp);
        if spec.sse { self.listen(lp) } else { self.greet(old, lp) }
    }

    /// 照旧式的连：先开一条事件流，它说往哪里发。
    #[cold]
    fn listen(&mut self, lp: &mut Loop) {
        self.asks.clear();
        lp.timer_del(T_PROBE | self.id);
        if let Some(net) = &mut self.net {
            net.close(lp);
            net.sse = true;
            net.post(0, "", String::new(), lp);
        }
    }

    /// 说一句 `line`：是第 `ask` 句请求，或者是 0；`head` 是它在网上要带的几条头。
    #[lean]
    fn say(&mut self, ask: u32, head: &str, line: String, lp: &mut Loop) {
        if self.login.as_ref().is_some_and(#[cold] |h| h.due()) {
            // 起不来的照样发：对面收不收，下面再说。
            let _ = self.renew_login(lp);
        }
        match &mut self.net {
            Some(net) => net.post(ask, head, line.trim_end().into(), lp),
            None => {
                self.out.extend_from_slice(line.as_bytes());
                self.flush(lp);
            }
        }
    }

    /// 答它反过来问的、通知它：旧的时代才有，带着说好的那一版。
    #[cold]
    fn tell(&mut self, line: Vec<u8>, lp: &mut Loop) {
        let head = self.era();
        self.say(0, &head, String::from_utf8(line).unwrap_or_default(), lp);
    }

    /// 说的是哪一版：握手以前不知道。
    #[cold]
    fn era(&self) -> String {
        if self.version.is_empty() { String::new() } else { net::header("MCP-Protocol-Version", &self.version) }
    }

    /// 打开标准错误的文件，太大的先挪走；开不成的不记。
    #[lean]
    fn open(&mut self) {
        let _ = fsx::mkdir_p(self.log_at.parent().unwrap_or(&self.log_at));
        if fsx::stat(&self.log_at).is_ok_and(#[cold] |s| s.size > LOG) {
            let mut old = self.log_at.clone().into_os_string();
            old.push(".old");
            let _ = std::fs::rename(&self.log_at, old);
        }
        self.log = fsx::open_append(&self.log_at).and_then(Out::new).ok();
        self.since = self.log.as_ref().map_or(0, #[cold] |l| l.size());
    }

    #[cold]
    fn note(&mut self, bytes: Vec<u8>) {
        // 网址的平常没有要记的，头一回记时才开。
        if self.log.is_none() && self.net.is_some() {
            self.open();
        }
        if let Some(log) = &self.log {
            log.append(bytes);
            if log.size() > LOG {
                self.open();
            }
        }
    }

    /// 标准错误有字了；`whole` 是读到没有为止。
    #[lean]
    pub fn grumble(&mut self, whole: bool, lp: &mut Loop) {
        while let Some(fd) = self.err.as_ref().map(sys::raw) {
            let mut buf = [0; 4096];
            match sys::read(fd, &mut buf) {
                n @ 1.. => self.note(buf[..n as usize].to_vec()),
                n if n < 0 && matches!(fsx::errno(), sys::EAGAIN) => return,
                _ => {
                    lp.del(fd);
                    self.err = None;
                }
            }
            if !whole {
                return;
            }
        }
    }

    /// 这一次的标准错误的最后几行，密钥已经换掉；没有的是空的。
    #[lean]
    pub fn last(&self) -> String {
        let mut buf = Vec::new();
        let long = self.log.as_ref().map_or(0, #[cold] |l| l.size().saturating_sub(self.since));
        let _ = self.log.as_ref().map(#[cold] |l| l.tail(long.min(2048), &mut buf));
        let all = self.hide(&super::clean(&String::from_utf8_lossy(&buf)));
        let mut all = &*all;
        if long > 2048 {
            // 截开的地方可能是半个密钥，换不掉：最长的有多长就去掉多少个字，再从下一行起。
            let skip = self.secret.first().map_or(0, #[cold] |s| s.len());
            all = all.char_indices().nth(skip).map_or("", #[cold] |(at, _)| &all[at..]);
            all = all.trim_end().split_once('\n').map_or(all, #[cold] |l| l.1);
        }
        let lines: Vec<&str> = all.trim_end().lines().rev().take(8).collect();
        let mut out = String::new();
        lines.iter().rev().for_each(#[cold] |l| fmt::put(&mut out, &[l, "\n"]));
        out
    }

    /// 关上它的标准输入：照规范，它读到头自己退出。
    #[cold]
    pub fn close(&mut self, lp: &mut Loop) {
        self.closing = true;
        if let Some((_, fd)) = self.to.take() {
            lp.del(fd);
        }
    }

    /// 一个也不再看着：要丢掉它了。
    #[lean]
    pub fn forget(&mut self, lp: &mut Loop) {
        self.close(lp);
        if let Some(net) = &mut self.net {
            net.close(lp);
        }
        if let Some(from) = self.login.take().and_then(#[cold] |h| h.from) {
            lp.del(sys::raw(&from));
        }
        lp.timer_del(T_LOOK | self.id);
        if let Some(from) = &self.from {
            lp.del(sys::raw(from));
        }
        self.grumble(true, lp);
        if let Some(err) = self.err.take() {
            lp.del(sys::raw(&err));
        }
        lp.timer_del(T_PROBE | self.id);
        lp.timer_del(T_CLOSE | self.id);
        lp.timer_del(T_IDLE | self.id);
    }

    /// 能写了，接着写。写不进去的不管：它没了，读的那一头会知道。
    #[lean]
    pub fn flush(&mut self, lp: &mut Loop) {
        let Some((to, fd)) = &mut self.to else { return };
        while self.sent < self.out.len() {
            match to.write(&self.out[self.sent..]) {
                Ok(k) if k > 0 => self.sent += k,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                _ => self.sent = self.out.len(),
            }
        }
        if self.sent == self.out.len() {
            (self.out, self.sent) = (Vec::new(), 0);
        }
        lp.set(*fd, TO | self.id, if self.out.is_empty() { 0 } else { WRITE });
    }

    /// 说一句请求；`params` 是里面的几格。新的时代每一句都带着版本、是谁说的。
    #[lean]
    fn ask(&mut self, what: Ask, method: &str, params: &str, lp: &mut Loop) {
        self.put(what, method, params, "", lp);
    }

    /// 同 [`Serve::ask`]；`more` 是网址的多带的几条头。
    #[lean]
    fn put(&mut self, what: Ask, method: &str, params: &str, more: &str, lp: &mut Loop) {
        self.seq += 1;
        if let (Ask::Init, Some(net)) = (&what, &mut self.net) {
            net.first = self.seq;
        }
        let (mut meta, mut head) = (String::new(), String::new());
        if matches!(what, Ask::Init) || self.old {
            head = self.era();
        } else {
            head += &(net::header("MCP-Protocol-Version", NEW) + &net::header("Mcp-Method", method) + more);
            let form = "%\"_meta\":{\"io.modelcontextprotocol/protocolVersion\":\"%\",\"io.modelcontextprotocol/clientInfo\":%,\"io.modelcontextprotocol/clientCapabilities\":{}}";
            meta = fill(form, &[S(if params.is_empty() { "" } else { "," }), S(NEW), S(WHO)]);
        }
        let line = fill("{\"jsonrpc\":\"2.0\",\"id\":%,\"method\":\"%\",\"params\":{%%}}\n", &[N(self.seq as u64), S(method), S(params), S(&meta)]);
        self.asks.push((self.seq, what));
        self.say(self.seq, &head, line, lp);
    }

    /// 说 `initialize`。
    #[cold]
    fn begin(&mut self, lp: &mut Loop) {
        self.begun = true;
        self.ask(Ask::Init, "initialize", &greeting(), lp);
    }

    /// 问了还没有回音：头一回再说 `initialize`；说过了的，是 `server/discover` 答了、`initialize` 不答，照新的说。
    #[cold]
    pub fn late(&mut self, lp: &mut Loop) -> Option<News> {
        // 那一句还等着续登录，没有发出去。
        if self.net.as_ref().is_some_and(#[cold] |n| n.wait) {
            lp.timer(PROBE, T_PROBE | self.id);
            return None;
        }
        if !self.begun {
            self.begin(lp);
        } else if self.found && !self.ready {
            return Some(self.settle(false));
        }
        None
    }

    #[cold]
    fn settle(&mut self, old: bool) -> News {
        (self.old, self.ready) = (old, true);
        News::Ready
    }

    /// 问了 `server/discover`，还没有答过。
    #[cold]
    pub fn unanswered(&self) -> bool {
        self.asks.iter().any(#[cold] |a| matches!(a.1, Ask::Probe))
    }

    /// 它说工具变了：存着的目录不算数了，头一回听说时清掉它。不马上再列：有的服务每列一遍就说一次。
    #[cold]
    pub fn changed(&mut self) {
        if !core::mem::replace(&mut self.stale, true) {
            book::save(&self.cache, &self.name, "");
        }
    }

    /// 列出来的存下来；列到一半说变了的不存。
    #[cold]
    pub fn save(&self, whole: &str) {
        if !self.stale {
            book::save(&self.cache, &self.name, whole);
        }
    }

    /// 要工具的目录；正在列的不再要。
    #[cold]
    pub fn list(&mut self, lp: &mut Loop) {
        if !self.asks.iter().any(#[cold] |a| matches!(a.1, Ask::List(..))) {
            self.stale = false;
            self.ask(Ask::List(Pile::default(), 0), "tools/list", "", lp);
        }
    }

    /// 替命令 `caller` 调用 `tool`；`marked` 是照参数格式要带的几条头，`state` 是 [`News::Again`] 给的，头一遍是空的。
    #[lean]
    pub fn call(&mut self, caller: u32, [tool, args, marked]: [&str; 3], state: &str, lp: &mut Loop) {
        let more = if state.is_empty() { "" } else { ",\"requestState\":" };
        let mut head = String::new();
        if self.net.is_some() && !self.old {
            head = net::header("Mcp-Name", tool) + marked;
        }
        self.put(Ask::Call(caller), "tools/call", &fill("\"name\":\"@\",\"arguments\":%%%", &[S(tool), S(args), S(more), S(state)]), &head, lp);
    }

    /// 两次调用之间可能留着什么：在本机运行的一个进程，网址的给了会话编号的、靠一条连接的。
    #[cold]
    pub fn keeps(&self) -> bool {
        self.net.as_ref().is_none_or(#[cold] |n| n.sse || !n.session.is_empty())
    }

    /// 替命令 `caller` 说的调用还没有答。
    #[cold]
    pub fn busy(&self, caller: u32) -> bool {
        self.asks.iter().any(#[cold] |a| matches!(a.1, Ask::Call(c) if c == caller))
    }

    /// 命令 `caller` 不等了：告诉它。没有说出去过的不用说。0 是没有人等着要工具的目录了。
    #[lean]
    pub fn cancel(&mut self, caller: u32, lp: &mut Loop) {
        let Some(k) = self.asks.iter().position(#[cold] |a| match a.1 {
            Ask::Call(c) => c == caller,
            Ask::List(..) => caller == 0,
            _ => false,
        }) else { return };
        let (id, _) = self.asks.swap_remove(k);
        if let Some(net) = &mut self.net {
            let sent = net.finish(id, true, lp);
            // 新的时代，断开就是取消。
            if !self.old || !sent {
                return;
            }
        }
        let mut line = Vec::new();
        rpc::note("notifications/cancelled", &mut line);
        line.extend_from_slice(fill("{\"requestId\":%,\"reason\":\"the caller stopped waiting\"}}\n", &[N(id as u64)]).as_bytes());
        self.tell(line, lp);
    }

    /// 网址的第 `id` 条连接有动静。
    #[lean]
    pub fn turn(&mut self, id: u32, lp: &mut Loop, news: &mut Vec<News>) {
        let mut got = Vec::new();
        let Some(net) = &mut self.net else { return };
        let over = net.turn(id, lp, &mut got);
        for one in got {
            if one.event == "endpoint" {
                match &mut self.net {
                    Some(net) if net.sse && net.to.is_empty() => {
                        if !net.point(&one.data) {
                            return news.push(News::Dead("its event stream names an address that cannot be used".into()));
                        }
                        self.begin(lp);
                    }
                    _ => {}
                }
            } else if json::valid(&one.data) {
                self.heard(json::root(&one.data).unwrap_or(Raw("")), lp, news);
            }
        }
        match over {
            Some(over) if over.status == 401 => self.refused(over, lp, news),
            Some(over) => self.done(over, lp, news),
            None => {}
        }
    }

    /// 一次 POST 说完了，照它的状态码办。
    #[lean]
    fn done(&mut self, over: net::Over, lp: &mut Loop, news: &mut Vec<News>) {
        let ask = over.post.ask;
        let why = self.hide(&over.why);
        if over.post.stream {
            return news.push(News::Dead(if why.is_empty() { "its event stream ended".into() } else { why }));
        }
        let Some(k) = self.asks.iter().position(#[cold] |a| a.0 == ask) else { return };
        let fine = matches!(over.status, 200..300) && !over.post.events_over();
        // 旧式的，回答从事件流来。
        if fine && self.net.as_ref().is_some_and(#[cold] |n| n.sse) {
            return;
        }
        self.failed(over, k, fine, why, lp, news);
    }

    /// 第 `k` 句没有办成。平常走不到，收在少用的一段里。
    #[lean]
    fn failed(&mut self, over: net::Over, k: usize, fine: bool, why: String, lp: &mut Loop, news: &mut Vec<News>) {
        // 会话过期了：照规范从头握手，这一句服务没有办过，见 [`News::Ready`]。
        if over.status == 404 && !over.post.session.is_empty() && self.expired < 3 {
            let (_, ask) = self.asks.remove(k);
            let same = self.net.as_ref().is_some_and(#[cold] |n| n.session == over.post.session);
            match (ask, same) {
                (_, true) => {
                    news.push(News::Fell);
                    self.renew(lp);
                }
                (Ask::Call(c), _) if self.ready => news.push(News::Again(c, String::new())),
                (Ask::List(..), _) if self.ready => self.list(lp),
                _ => {}
            }
            return;
        }
        // 错误写在正文里的，和答在 200 里的一样看；不让进的下面说，要多说一句怎么办。
        if let Some(e) = Some(&*over.raw).filter(#[cold] |r| !matches!(over.status, 401 | 403) && json::valid(r)).and_then(json::root).and_then(#[cold] |r| r.child("error")).filter(#[cold] |e| e.child("code").is_some()) {
            let (_, ask) = self.asks.remove(k);
            let e = self.wrong(Some(e));
            return self.settled(ask, Err(e), lp, news);
        }
        let why = match over.status {
            200..300 if fine => fill("HTTP % without an answer", &[N(over.status as u64)]),
            // 登录的事 [`Serve::refused`] 说过了。
            401 if self.net.as_ref().is_some_and(#[cold] |n| n.open) => why,
            403 if self.login.is_some() => self.narrow(&why, &over.asks),
            401 | 403 if self.given.is_some() => fill(LENT, &[S(&why), S(&self.name), S(own!()), S(&self.name)]),
            401 | 403 => fill("%. It may need a token: the user can set mcp.%.bearer in config.toml", &[S(&why), S(&self.name)]),
            _ => why,
        };
        let first = matches!(self.asks[k].1, Ask::Probe | Ask::Init);
        // 规范的向后兼容：旧式的服务不收 POST。
        if matches!((over.status, &self.asks[k].1), (400 | 404 | 405, Ask::Init)) && !self.found {
            return self.listen(lp);
        }
        // 连不上、不让进的，换一种说法也一样。
        if first && matches!(over.status, 0 | 401 | 403 | 407) {
            return news.push(News::Dead(why));
        }
        match self.asks.remove(k).1 {
            Ask::Call(c) => {
                let none = matches!(over.status, 400..500) || ["cannot connect", "cannot resolve"].iter().any(#[cold] |w| why.starts_with(w));
                let form = if none { "The call to the MCP server % failed: %." } else { "The call to the MCP server % failed: %. It may have been partly done." };
                news.push(News::Answer(c, fill("{\"said\":\"@\"}", &[S(&fill(form, &[S(&self.name), S(why.trim_end_matches('.'))]))])));
            }
            ask => self.settled(ask, Err(("0", super::clean(&why), None)), lp, news),
        }
    }

    /// 数据目录。
    #[cold]
    pub fn root(&self) -> PathBuf {
        self.cache.parent().unwrap_or(&self.cache).into()
    }

    /// 照存着的换上：别处登录了、续过了、退出了的都在这时知道。起来时、每次调用以前叫一次，有登录就每一句都带，照规范，不等服务拒绝：有的服务不登录也
    /// 能用，登录以后工具更多。没有登录过的，只多一次打不开的文件；在本机运行的、自己写了令牌的不看。
    ///
    /// 没有登录、存着的文件也没有变过的，看一眼文件就走，不用载入登录的那些代码：不要登录的服务每次调用也走这里。
    #[cold]
    pub fn sync(&mut self, lp: &mut Loop) {
        if self.net.as_ref().is_some_and(#[cold] |n| n.open) {
            let now = fsx::stat(&self.root().join(renew::FILE)).ok();
            if self.login.is_some() || now != self.seen {
                self.seen = now;
                self.resync(lp);
            }
        }
    }

    /// 正在续的也看：登录服务可以一直不答，这中间重新登录了、退出了的，不等它，等着的请求照新的发。存着的读不了的，手上的照旧。
    #[lean]
    fn resync(&mut self, lp: &mut Loop) {
        let url = self.net.as_ref().map(#[cold] |n| n.url().to_owned()).unwrap_or_default();
        let (root, mut freed) = (self.root(), Vec::new());
        if let Some(h) = &mut self.login
            && let Some(from) = &h.from
        {
            let same = renew::stored(&root, &self.name, &url).map_or(true, #[cold] |now| now.is_some_and(#[cold] |now| now.round == h.base || now.round == h.l.round));
            if same {
                // 要接着等的，隔一会儿再看。
                return lp.timer(renew::LOOK, T_LOOK | self.id);
            }
            lp.del(sys::raw(from));
            h.from = None;
            lp.timer_del(T_LOOK | self.id);
            freed = self.net.as_mut().map(#[cold] |n| n.release()).unwrap_or_default();
        }
        match (renew::look(&root, &self.name, &url).ok(), &mut self.login) {
            // 只是改好了权限的，文件的样子不变：下一次还要看。
            (None, _) => self.seen = None,
            // 上次存不下的，这时可能已经存好了。
            (Some(Some(now)), Some(h)) if now.0.round == h.l.round => {
                h.base = now.1;
                if core::mem::take(&mut h.again) {
                    h.dead.clear();
                }
            }
            (Some(None), None) => {}
            (Some(now), _) => {
                self.login = now.map(#[cold] |n| Box::new(Held::new(n)));
                self.sign();
            }
        }
        self.resume(freed, lp);
    }

    /// 等着登录的几句，照现在的从头发。
    #[cold]
    fn resume(&mut self, freed: Vec<net::Post>, lp: &mut Loop) {
        if !freed.is_empty() && self.unanswered() {
            lp.timer(PROBE, T_PROBE | self.id);
        }
        for mut p in freed {
            if let Some(net) = &mut self.net {
                p.renewed = false;
                net.again(p, lp);
            }
        }
    }

    /// 续登录的时候隔一会儿一次，见 [`Serve::sync`]。没有谁在等了就不再看：下一次调用以前本来就要看。
    #[cold]
    pub fn peek(&mut self, lp: &mut Loop) {
        if self.net.as_ref().is_some_and(#[cold] |n| n.waits()) {
            self.sync(lp);
        }
    }

    /// 以后的请求都带现在这一次登录的令牌。
    #[lean]
    fn sign(&mut self) {
        let (access, refresh, round) = self.login.as_ref().map_or_else(Default::default, #[cold] |h| (h.l.access.clone(), h.l.refresh.clone(), h.l.round.clone()));
        if let Some(net) = &mut self.net {
            net.sign(&access, if self.login.is_some() { &round } else { net::NONE });
        }
        // 服务、登录服务都可能把它说回来。原来的也留着几个：迟到的回答里还会有。
        for one in [access, refresh] {
            if !one.is_empty() && !self.secret.contains(&one) {
                self.keep(one.clone());
                self.signed.push(one);
            }
        }
        while self.signed.len() > 6 {
            let old = self.signed.remove(0);
            self.secret.retain(#[cold] |s| *s != old);
        }
    }

    /// 去续登录，续好以前要发的都等着。
    #[cold]
    fn renew_login(&mut self, lp: &mut Loop) -> Result<(), String> {
        let root = self.root();
        let (Some(net), Some(h)) = (&mut self.net, &mut self.login) else { return Ok(()) };
        if h.from.is_none() {
            let fd = h.start(&root)?;
            net.wait = true;
            lp.set(fd, RENEW | self.id, READ);
            lp.timer(renew::LOOK, T_LOOK | self.id);
        }
        Ok(())
    }

    /// 续登录的那一份有动静。
    #[lean]
    pub fn renewed(&mut self, lp: &mut Loop, news: &mut Vec<News>) {
        let root = self.root();
        let Some(h) = &mut self.login else { return };
        let fd = h.from.as_ref().map(sys::raw);
        let Some(end) = h.hear(&root) else { return };
        // 描述符已经关了，编号还没有别人用。
        fd.into_iter().for_each(#[cold] |fd| lp.del(fd));
        lp.timer_del(T_LOOK | self.id);
        let fresh = !fmt::parse_u64(&h.l.until).is_some_and(#[cold] |t| t <= fmt::now_ms());
        let why = match end {
            End::Good(unsaved) => {
                if !unsaved.is_empty() {
                    self.warn = fill(LOOSE, &[S(&self.name), S(&unsaved), S(own!())]);
                }
                self.sign();
                String::new()
            }
            End::Bad(why) => why,
        };
        if self.unanswered() {
            lp.timer(PROBE, T_PROBE | self.id);
        }
        let all = self.net.as_mut().map(#[cold] |n| n.release()).unwrap_or_default();
        for p in all {
            // 没有续成、令牌也还没有过期的，照样发。
            if why.is_empty() || fresh && !p.renewed {
                if let Some(net) = &mut self.net {
                    net.again(p, lp);
                }
                continue;
            }
            let why = self.lapsed(&why);
            self.done(net::Over { status: 401, why, raw: String::new(), asks: String::new(), post: p }, lp, news);
            if matches!(news.last(), Some(News::Dead(_))) {
                return;
            }
        }
    }

    /// 存着的登录读不读得了。
    #[cold]
    fn kept(&self) -> Result<(), String> {
        renew::stored(&self.root(), "", "").map(drop)
    }

    /// 登录续不了时说的：存着登录的文件读不了的，先说文件，它修好以前重新登录也没有用；作废了的要人重新登录，别的过一会儿再试。
    #[cold]
    fn lapsed(&self, why: &str) -> String {
        if let Err(e) = self.kept() {
            return fill(UNREAD, &[S(e.trim_end_matches('.'))]);
        }
        let over = self.login.as_ref().is_none_or(#[cold] |h| !h.renews());
        fill(if over { ENDED } else { LATER }, &[S(why.trim_end_matches('.')), S(own!()), S(&self.name)])
    }

    /// 服务说没有让进（401）：带的不是最新的登录，换上再发；是最新的，续一次再发。都不行的说怎么办。
    #[lean]
    fn refused(&mut self, mut over: net::Over, lp: &mut Loop, news: &mut Vec<News>) {
        if self.net.as_ref().is_some_and(#[cold] |n| n.open) {
            self.sync(lp);
            let why = self.hide(&over.why);
            let round = self.net.as_ref().map_or_else(String::new, #[cold] |n| n.round.clone());
            match &self.login {
                None if self.kept().is_err() => over.why = self.lapsed(""),
                None => over.why = fill(NEEDS, &[S(why.trim_end_matches('.')), S(own!()), S(&self.name), S(&self.name)]),
                Some(_) if over.post.round != round && over.post.tries < 4 => return self.net.as_mut().into_iter().for_each(#[cold] |n| n.again(core::mem::take(&mut over.post), lp)),
                Some(h) if h.renews() && !over.post.renewed => match self.renew_login(lp) {
                    Ok(()) => {
                        over.post.renewed = true;
                        return self.net.as_mut().into_iter().for_each(#[cold] |n| n.again(core::mem::take(&mut over.post), lp));
                    }
                    Err(e) => over.why = self.lapsed(&e),
                },
                Some(_) if self.kept().is_err() => over.why = self.lapsed(""),
                Some(h) => over.why = fill(ENDED, &[S(if h.dead.is_empty() { why.trim_end_matches('.') } else { &h.dead }), S(own!()), S(&self.name)]),
            }
        }
        self.done(over, lp, news);
    }

    /// 403：登录管不到这里的（RFC 6750 的 `insufficient_scope`），把还要的范围记下来，重新登录时一起要。不自己再试。
    #[lean]
    fn narrow(&mut self, why: &str, asks: &str) -> String {
        if oauth::param(asks, "error") != "insufficient_scope" {
            // 起它的那一句留的是会话编号，不知道服务要什么。
            return if self.ready { why.into() } else { fill(CLOSED, &[S(why.trim_end_matches('.')), S(own!()), S(&self.name)]) };
        }
        let scope = self.hide(&oauth::one(&oauth::param(asks, "scope")));
        let url = self.net.as_ref().map(#[cold] |n| n.url().to_owned()).unwrap_or_default();
        // 记不下来的，重新登录时照服务的说明要。
        let _ = oauth::rewrite(&renew::file(&self.root()), &mut #[cold] |all| {
            all.iter_mut().filter(#[cold] |l| l.name == self.name && l.url == url).for_each(#[cold] |l| oauth::join(&mut l.wanted, &scope));
        });
        fill(NARROW, &[S(why.trim_end_matches('.')), S(&scope), S(own!()), S(&self.name)])
    }

    /// 从头握手。
    #[cold]
    fn renew(&mut self, lp: &mut Loop) {
        (self.ready, self.old, self.expired) = (false, true, self.expired + 1);
        self.version.clear();
        if let Some(net) = &mut self.net {
            net.session.clear();
        }
        self.begin(lp);
    }

    /// 标准输出能读了；`whole` 是它已经退出了，把剩下的读完。
    #[lean]
    pub fn hear(&mut self, whole: bool, lp: &mut Loop, news: &mut Vec<News>) {
        let Some(fd) = self.from.as_ref().map(sys::raw) else { return };
        loop {
            let open = self.lines.fill(fd);
            while let Some(line) = self.lines.line() {
                match line {
                    Ok(line) if json::valid(&line) => self.heard(json::root(&line).unwrap_or(Raw("")), lp, news),
                    // 有的服务把别的字也印在这里：当作标准错误。
                    Ok(line) => self.note(line.into_bytes()),
                    Err(rpc::INVALID) => return news.push(News::Dead(fill("it sent a line longer than % bytes", &[N(LINE as u64)]))),
                    Err(_) => {}
                }
            }
            if !open {
                lp.del(fd);
                return news.push(News::Dead(String::new()));
            }
            if !whole || sys::readable(fd) == 0 {
                return;
            }
        }
    }

    /// 它说的一句。2025-03-26 的可以几句合成一个数组。
    #[lean]
    fn heard(&mut self, line: Raw, lp: &mut Loop, news: &mut Vec<News>) {
        if line.0.starts_with('[') {
            return line.each(&mut #[cold] |one| self.heard(one, lp, news));
        }
        let Ok(call) = rpc::read(line.0) else { return };
        if !call.method.is_empty() {
            match &*call.method {
                "notifications/tools/list_changed" => news.push(News::Changed),
                // 反过来问我们的：只有 `ping` 答得了。
                "ping" if !call.id.is_empty() => {
                    let mut line = Vec::new();
                    rpc::reply(call.id, &mut line);
                    line.extend_from_slice(b"{}}\n");
                    self.tell(line, lp);
                }
                _ if !call.id.is_empty() => {
                    let mut line = Vec::new();
                    rpc::fault(call.id, rpc::NO_METHOD, "Method not found", "", &mut line);
                    self.tell(line, lp);
                }
                _ => {}
            }
            return;
        }
        let id = fmt::parse_u64(call.id.trim_matches('"')).unwrap_or(0);
        // 不等了的、不是我们问的，当作没有。
        let Some(k) = self.asks.iter().position(#[cold] |a| a.0 as u64 == id) else { return };
        let (seq, ask) = self.asks.remove(k);
        if let Some(net) = &mut self.net {
            net.finish(seq, false, lp);
        }
        let got = line.child("result").filter(#[cold] |r| r.is_object()).ok_or_else(#[cold] || self.wrong(line.child("error")));
        self.settled(ask, got, lp, news);
    }

    /// 一句请求有了结果。
    #[lean]
    fn settled(&mut self, ask: Ask, got: Result<Raw, (&str, String, Option<Raw>)>, lp: &mut Loop, news: &mut Vec<News>) {
        match ask {
            Ask::Probe => self.probed(got, lp, news),
            Ask::Init => self.met(got, lp, news),
            Ask::List(pile, pages) => self.listed(pile, pages, got, lp, news),
            Ask::Call(caller) => {
                self.expired = 0;
                news.push(match got {
                Ok(r) if text(r.child("resultType")) == "input_required" => match (r.child("inputRequests").is_some_and(#[cold] |q| q.item(1).is_some()), r.child("requestState")) {
                    (false, Some(state)) => News::Again(caller, state.0.into()),
                    _ => News::Answer(caller, "{\"said\":\"The tool asked for input from the user, which cannot be given here. Nothing more was done.\"}".into()),
                },
                Ok(r) if r.child("isError").is_some_and(#[cold] |v| v.0 == "true") => News::Answer(caller, fill("{\"result\":%}", &[S(&self.cover(r.0))])),
                Ok(r) => News::Answer(caller, fill("{\"result\":%}", &[S(r.0)])),
                Err((code, said, _)) => News::Answer(caller, fill("{\"code\":%,\"message\":\"@\"}", &[S(code), S(&said)])),
            })
            }
        }
    }

    /// `server/discover` 有回音了。
    #[lean]
    fn probed(&mut self, got: Result<Raw, (&str, String, Option<Raw>)>, lp: &mut Loop, news: &mut Vec<News>) {
        if self.ready {
            return;
        }
        let of = #[cold] |v: Option<Raw>| {
            let mut all = String::new();
            v.unwrap_or(Raw("[]")).each(&mut #[cold] |v| comma(&mut all, &text(Some(v))));
            all
        };
        let versions = match got {
            Ok(r) => {
                self.about = text(r.child("instructions"));
                of(r.child("supportedVersions"))
            }
            Err((VERSIONS, _, data)) => of(data.and_then(#[cold] |d| d.child("supported"))),
            // 旧的：各说各的错。
            Err(_) if !self.begun => return self.begin(lp),
            // `initialize` 也不成的，没有别的说法了。
            Err(_) if self.asks.iter().any(#[cold] |a| matches!(a.1, Ask::Init)) => return,
            Err(_) => return news.push(News::Dead(core::mem::take(&mut self.refused))),
        };
        if !versions.split(", ").any(#[cold] |v| v == NEW) {
            return news.push(News::Dead(fill("it speaks MCP %, which is not supported here", &[S(&super::clean(&versions))])));
        }
        self.found = true;
        // `initialize` 已经说出去了：它答了就照旧的说，再等一会儿。
        if self.begun {
            return lp.timer(PROBE, T_PROBE | self.id);
        }
        news.push(self.settle(false));
    }

    /// `initialize` 有回音了。
    #[lean]
    fn met(&mut self, got: Result<Raw, (&str, String, Option<Raw>)>, lp: &mut Loop, news: &mut Vec<News>) {
        match got {
            _ if self.ready => {}
            Ok(r) => {
                let version = text(r.child("protocolVersion"));
                if !OLD.lines().any(#[cold] |v| v == version) {
                    return news.push(News::Dead(fill("it speaks MCP %, which is not supported here", &[S(&super::clean(&version))])));
                }
                self.about = text(r.child("instructions"));
                self.version = version;
                self.tell(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n".to_vec(), lp);
                news.push(self.settle(true));
            }
            Err(_) if self.found => news.push(self.settle(false)),
            // `server/discover` 还没有答的，等它。
            Err((_, said, _)) => {
                let why = fill("it refused to start: %", &[S(&said)]);
                if self.unanswered() { self.refused = why } else { news.push(News::Dead(why)) }
            }
        }
    }

    #[lean]
    fn listed(&mut self, mut pile: Pile, pages: u32, got: Result<Raw, (&str, String, Option<Raw>)>, lp: &mut Loop, news: &mut Vec<News>) {
        match got {
            Ok(r) => {
                // 要抄进请求头的写错了的，照规范整件不要。
                let left = pile.add(r, self.net.is_some() && !self.old);
                if !left.is_empty() {
                    self.note(left.into_bytes());
                }
                let next = r.child("nextCursor").filter(#[cold] |c| c.0.len() > 2 && c.0.starts_with('"'));
                match next {
                    Some(at) if pages + 1 < PAGES => self.ask(Ask::List(pile, pages + 1), "tools/list", &["\"cursor\":", at.0].concat(), lp),
                    _ => news.push(News::Listed(Ok(pile.whole(self.mark, self.about.trim())))),
                }
            }
            // 没有这个方法：它一件工具都没有。
            Err(("-32601", ..)) => news.push(News::Listed(Ok(pile.whole(self.mark, self.about.trim())))),
            Err((_, said, _)) => news.push(News::Listed(Err(said))),
        }
    }

    /// 一份 JSON-RPC 的错误：码、说的、另带的。
    #[cold]
    fn wrong<'a>(&self, e: Option<Raw<'a>>) -> (&'a str, String, Option<Raw<'a>>) {
        let of = #[cold] |key: &str| e.and_then(#[cold] |e| e.child(key));
        (of("code").map_or("0", #[cold] |c| c.0), book::head(&self.hide(&super::clean(&text(of("message")))), 100_000).to_owned(), of("data"))
    }
}

/// 说自己是谁。
const WHO: &str = concat!("{\"name\":\"", home!(), "\",\"version\":\"", env!("CARGO_PKG_VERSION"), "\"}");
