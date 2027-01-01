//! 帮手那一头：核心起它，跟着核心的程序运行。标准输出是通往那边的连接，命令的连接从那里整条交过来（`core/session/aide.rs`）。
//!
//! 服务头一次用到才起，留着，直到主程序没了、服务被关掉、配置改了。每个服务自成一个会话，和 AI 的命令一样收拾，用的是同一套（[`sys::Child`]、[`guard`]）：
//! - 主程序没了，这边读到头：先关上每个服务的标准输入，过 [`GRACE`] 还不退出的，强行结束它那一组；
//! - 服务自己退出了，回收它以前结束它那一组里剩下的；
//! - 这边自己被强行结束，由看门的结束每一组。
//!
//! 只列过工具、没有调用过的，闲了 [`idle`] 那么久就停；一个服务都没有了，再过那么久这边自己退出。
//!
//! 服务另开了会话起的程序（替人打开的浏览器）不归这里管：不找，也不结束。
use std::path::PathBuf;
use std::sync::Arc;

use super::conf::{self, Spec};
use super::serve::{self, News, Serve, T_CLOSE, T_PROBE};
use super::{GUARD, LINE, book, net, place, renew};
use crate::base::ev::{Event, LANDED, Loop, READ, SIGNAL, WRITE};
use crate::base::fmt::{Arg::{N, S}, fill};
use crate::base::json::{self, Raw};
use crate::base::split::{self, lean};
use crate::base::{disk, door, fsx, guard, rpc, sys};

/// 事件的 token。
const MAIN: u32 = 1;
const CALLER: u32 = 1 << 24;
const T_LIMIT: u32 = 7 << 24;
/// 哪个服务闲了 [`idle`] 那么久；编号是 0 的是这边自己。
pub const T_IDLE: u32 = 11 << 24;
const KIND: u32 = 0xFF << 24;

/// 关上标准输入以后等多久，毫秒。
const GRACE: u64 = 5000;
/// 它不说话了，等它退出多久。
const LINGER: u64 = 500;
/// 手上没有事多久算闲着，毫秒。
#[cold]
fn idle() -> u64 {
    #[cfg(test)]
    if let Some(ms) = std::env::var("YUJIAN_TEST_IDLE").ok().and_then(|v| v.parse().ok()) {
        return ms;
    }
    600_000
}
/// 同一次调用至多照服务说的再说几遍。
const AGAIN: u32 = 8;

/// 一条命令的连接。
struct Caller {
    id: u32,
    line: sys::Pipe,
    lines: rpc::Lines,
    /// 它的会话的目录、预设。
    dir: PathBuf,
    worn: String,
    /// 编辑器带来的服务的原文，和带来它们的会话的目录；没有的是空的。
    given: String,
    from: PathBuf,
    /// 要什么；还没有说的是空的。`tool` 是空的只要目录。
    server: String,
    tool: String,
    args: String,
    /// 照参数格式要抄进请求头的几条，网址的服务才用。命令那一头写好的：它手上就有格式，这边不用为每次调用再读一遍目录。
    head: String,
    /// 归哪个服务办，0 是还没有交给谁。
    on: u32,
    limit: u64,
    again: u32,
    /// 答它的，`sent` 是已经写了多少。
    out: Vec<u8>,
    sent: usize,
}

/// 从主程序那一头正在收的一行，和跟着它来的连接。
#[derive(Default)]
pub struct Heard {
    part: Vec<u8>,
    came: Option<sys::Pipe>,
}

impl Heard {
    /// 又读到一段 `buf`，`new` 是跟着这一段来的连接，一段里至多一条。交回收齐了的几行，和各自的连接。
    ///
    /// 连接是和一行的开头一起交来的，一段里可能还有别的行，它跟着的是哪一个 [`door::HEAD`]，两种系统正好相反：Linux 读到带着连接的那一截就停，前面的
    /// 可以接在一起，所以是最后一个；macOS 上带着连接的另起一条记录，一次只读一条，后面没有连接的几行接在它末尾，所以是头一个（`first`）。
    ///
    /// 只写了一半的那一行，由下一行的开头收尾，连同它的连接丢掉：要的人已经听说没有交成，会再来要。
    #[lean]
    pub fn feed(&mut self, buf: &[u8], mut new: Option<sys::Pipe>, first: bool) -> Vec<(String, Option<sys::Pipe>)> {
        let head = #[cold] |b: &u8| *b == door::HEAD;
        let own = if first { buf.iter().position(head) } else { buf.iter().rposition(head) };
        // 开头不在这一段里的，算正在收的那一行的。
        if own.is_none() && new.is_some() {
            self.came = new.take();
        }
        let mut all = Vec::new();
        for (at, &b) in buf.iter().enumerate() {
            match b {
                door::HEAD => {
                    self.part.clear();
                    self.came = if own == Some(at) { new.take() } else { None };
                }
                b'\n' => {
                    let (said, came) = (String::from_utf8(core::mem::take(&mut self.part)), self.came.take());
                    all.extend(said.ok().map(#[cold] |said| (said, came)));
                }
                _ => self.part.push(b),
            }
        }
        all
    }
}

struct Aide {
    lp: Loop,
    main: sys::Fd,
    heard: Heard,
    callers: Vec<Caller>,
    all: Vec<Serve>,
    line: Option<Arc<guard::Line>>,
    next: u32,
    /// 问一句 `server/discover` 就退出了的几个：以后不问。
    shy: Vec<u64>,
    /// 哪个服务重新起过了，哪个会话还不知道：它下一次调用时说一句。末尾是不是编辑器带来的。
    fell: Vec<(String, PathBuf, bool)>,
    /// 配置重新读过以后，没有哪个服务要留着了：停完了，命令也都走了，就退出。
    last: bool,
    /// 主程序没了，或者该退出了。
    over: bool,
}

/// 跟着 `main` 那一头运行，直到它断开。
#[lean]
pub fn run() -> i32 {
    if sys::tty(sys::STDOUT) {
        sys::write_all(sys::STDERR, concat!(own!(), "-mcp is started by ", own!(), ". Do not run it directly.\n").as_bytes());
        return 2;
    }
    // 配置里的密钥、主程序的环境变量都在内存里。
    sys::no_dump();
    serve(sys::STDOUT);
    disk::wait();
    0
}

// 一直在里面等着的，所以在平常的那一段：放在少用的里面，每次放掉又马上带回一片。
pub fn serve(main: sys::Fd) {
    let mut lp = Loop::new();
    #[cfg(any(target_os = "macos", target_os = "android"))]
    crate::head::heap::mind(&mut lp);
    lp.signals(&[sys::SIGCHLD]);
    lp.set(main, MAIN, READ);
    let mut a = Aide { lp, main, heard: Heard::default(), callers: Vec::new(), all: Vec::new(), line: None, next: 0, shy: Vec::new(), fell: Vec::new(), last: false, over: false };
    let mut events = Vec::new();
    while !(a.over && a.all.is_empty()) {
        a.lp.wait(&mut events);
        // 安静了一阵，什么都没有。
        if events.is_empty() {
            split::doze();
        }
        for e in events.drain(..) {
            a.on(e);
        }
        if a.last && a.all.is_empty() && a.callers.is_empty() {
            a.quit();
        }
    }
}

impl Aide {
    #[lean]
    fn on(&mut self, e: Event) {
        let id = e.token & !KIND;
        let (kind, at) = (e.token & KIND, self.all.iter().position(#[cold] |s| s.id == id));
        match (kind, at) {
            _ if e.token == MAIN => self.take(),
            _ if e.token == SIGNAL | sys::SIGCHLD as u32 => self.dead(),
            // 域名解析完了。
            _ if e.token == LANDED => {
                let all: Vec<u32> = self.all.iter().filter_map(#[cold] |s| Some(s.net.as_ref()?.asking())).flatten().collect();
                all.into_iter().for_each(#[cold] |p| self.turn(p));
            }
            (net::POST, _) => self.turn(id),
            (net::KEPT | net::T_KEPT, Some(i)) => {
                if let Some(net) = &mut self.all[i].net {
                    if kind == net::KEPT { net.stir(&mut self.lp) } else { _ = net.unkeep(&mut self.lp) }
                }
            }
            (CALLER, _) => self.caller(id),
            (T_LIMIT, _) => {
                // 已经在答的写完它，不在中间插一句。
                if let Some(k) = self.find(id).filter(#[cold] |&k| self.callers[k].on != u32::MAX) {
                    let c = &self.callers[k];
                    let said = fill("% did not answer within % seconds. It may have been partly done.", &[S(&[&c.server, ".", &c.tool].concat()), N(c.limit.div_ceil(1000))]);
                    let on = c.on;
                    self.all.iter_mut().filter(#[cold] |s| s.id == on).for_each(#[cold] |s| s.cancel(id, &mut self.lp));
                    self.say(k, &said);
                }
            }
            (serve::FROM, Some(i)) => {
                let mut news = Vec::new();
                self.all[i].hear(false, &mut self.lp, &mut news);
                self.told(id, news);
            }
            (serve::ERR, Some(i)) => self.all[i].grumble(false, &mut self.lp),
            (serve::RENEW, Some(i)) => {
                let mut news = Vec::new();
                self.all[i].renewed(&mut self.lp, &mut news);
                self.told(id, news);
            }
            (serve::T_LOOK, Some(i)) => self.all[i].peek(&mut self.lp),
            (serve::TO, Some(i)) => self.all[i].flush(&mut self.lp),
            (T_PROBE, Some(i)) => {
                let news = self.all[i].late(&mut self.lp);
                self.told(id, news.into_iter().collect());
            }
            (T_CLOSE, Some(i)) => self.lose(i),
            // 只列过工具的，和两次调用之间没有要留的，不一直留着；用过的留到主程序退出。
            (T_IDLE, Some(i)) => {
                let s = &self.all[i];
                if !s.closing && (s.used.is_empty() || !s.keeps()) && !self.callers.iter().any(#[cold] |c| c.on == id) {
                    self.stop(i);
                }
            }
            (T_IDLE, _) if id == 0 && self.all.is_empty() && self.callers.is_empty() => self.quit(),
            _ => {}
        }
    }

    /// 网址的服务的第 `post` 条连接有动静。
    #[lean]
    fn turn(&mut self, post: u32) {
        let Some(s) = self.all.iter_mut().find(#[cold] |s| s.net.as_ref().is_some_and(#[cold] |n| n.has(post))) else { return };
        let mut news = Vec::new();
        s.turn(post, &mut self.lp, &mut news);
        let id = s.id;
        self.told(id, news);
    }

    #[cold]
    fn find(&self, caller: u32) -> Option<usize> {
        self.callers.iter().position(#[cold] |c| c.id == caller)
    }

    /// 编号，从 1 起，用过的隔很久才再用。
    #[cold]
    fn id(&mut self) -> u32 {
        self.next = self.next % (CALLER - 1) + 1;
        self.next
    }

    /// 主程序交来一条连接，或者没了。描述符和一行的头几个字一起到；前一行的末尾可能和后一行连在一起读到。
    #[lean]
    fn take(&mut self) {
        let mut buf = [0; 4096];
        let (n, came) = door::receive(self.main, &mut buf);
        if n < 0 && matches!(fsx::errno(), sys::EAGAIN) {
            return;
        }
        if n <= 0 {
            return self.leave();
        }
        for (said, line) in self.heard.feed(&buf[..n as usize], came, cfg!(target_os = "macos")) {
            match line {
                _ if json::get(&said, &["config"]).is_some() => self.reread(),
                _ if json::get(&said, &["gone"]).is_some() => self.gone(book::text(json::get(&said, &["gone"])).as_ref()),
                Some(line) => self.meet(line, &said),
                None => {}
            }
        }
    }

    /// 核心说配置重新读过了：关了、删了、改过的几个马上停下，正在用它们的命令答一句。只在预设里关掉的不停，别的会话可能还在用。
    #[lean]
    fn reread(&mut self) {
        let root = self.all.first().map(#[cold] |s| s.root()).or_else(#[cold] || place(&self.fell.first()?.1, ""));
        let Some(root) = root else { return self.last = true };
        let (all, off) = match std::fs::read_to_string(root.join("config/config.toml")) {
            Ok(text) => conf::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
            // 这时读不了的，不知道关了没有，不动它们。
            Err(_) => return,
        };
        self.prune(&all, &off, &#[cold] |s, c| c.bad.is_none() && c.key() == s.key);
        // 只是改了起法的还会再起，那时要对用过它的会话说以前的状态没有了：记着这件事的只有这里，不退。已经停完了的也是。
        let back = #[cold] |name: &str, given: bool| if given { !conf::listed(&off, name) } else { all.iter().any(#[cold] |c| c.on && c.name == name) };
        self.last = self.all.iter().all(#[cold] |s| s.closing && !back(&s.name, s.given.is_some())) && !self.fell.iter().any(#[cold] |f| back(&f.0, f.2));
    }

    /// 没有事了，退出：下一条命令来要时，核心另起一个。续来的登录还存不下的不退，它只在这里有。
    #[cold]
    fn quit(&mut self) {
        self.last = false;
        self.over = renew::leave();
        if !self.over {
            self.lp.timer(idle(), T_IDLE);
        }
    }

    /// 会话 `from` 换了、没有了编辑器给的服务。它的命令里，正在用的照停下的答；等着同名的停完再起的、还没有说要什么的，不再给它们起：起了没有会话带着，没有人会停它。
    #[lean]
    fn gone(&mut self, from: &std::path::Path) {
        self.release(from, None);
        let mut all = Vec::new();
        for c in self.callers.iter_mut().filter(#[cold] |c| c.from == from) {
            c.given = String::new();
            if c.on == 0 && !c.server.is_empty() {
                all.push(c.id);
            }
        }
        // 要的是配置里的，接着等。
        for id in all {
            self.find(id).into_iter().for_each(#[cold] |k| self.want(k));
        }
    }

    /// 会话 `from` 不再带着编辑器给的服务；`but` 是只算叫这个名字的，除了正好是这个数的。没有别的会话带着的，停下。
    #[lean]
    fn release(&mut self, from: &std::path::Path, but: Option<(&str, u64)>) {
        let mut off = Vec::new();
        for s in self.all.iter_mut().filter(#[cold] |s| but.is_none_or(#[cold] |(name, key)| s.name == name && s.key != key)) {
            let Some(held) = &mut s.given else { continue };
            let had = held.len();
            held.retain(#[cold] |d| d != from);
            if held.is_empty() && had > 0 && !s.closing {
                off.push(s.id);
            }
        }
        self.halt(off);
    }

    /// 停下配置 `all` 里没有开着的几个，和开着、可是 `fits` 说不对的。编辑器带来的，关了的、配置里也有了的停。
    #[lean]
    fn prune(&mut self, all: &[Spec], off: &str, fits: &dyn Fn(&Serve, &Spec) -> bool) {
        let over = #[cold] |s: &Serve| match s.given {
            Some(_) => conf::listed(off, &s.name) || all.iter().any(#[cold] |c| c.name == s.name),
            None => !all.iter().any(#[cold] |c| c.on && c.name == s.name && fits(s, c)),
        };
        let off = self.all.iter().filter(#[cold] |s| !s.closing && over(s)).map(#[cold] |s| s.id).collect();
        self.halt(off);
    }

    #[cold]
    fn halt(&mut self, off: Vec<u32>) {
        for id in off {
            self.all.iter().position(#[cold] |s| s.id == id).into_iter().for_each(#[cold] |i| self.stop(i));
        }
    }

    /// 新来的一条连接：先说自己是哪一版。
    #[lean]
    fn meet(&mut self, line: sys::Pipe, said: &str) {
        let id = self.id();
        self.last = false;
        self.lp.timer_del(T_IDLE);
        self.lp.set(sys::raw(&line), CALLER | id, READ);
        let worn = json::get(said, &["preset"]).map_or("", #[cold] |p| p.0).to_owned();
        self.callers.push(Caller {
            id,
            line,
            lines: rpc::Lines::new(LINE),
            dir: book::text(json::get(said, &["dir"])).into(),
            worn,
            given: json::get(said, &["given"]).map_or("", #[cold] |g| g.0).to_owned(),
            from: book::text(json::get(said, &["from"])).into(),
            server: String::new(),
            tool: String::new(),
            args: String::new(),
            head: String::new(),
            on: 0,
            limit: 0,
            again: 0,
            out: Vec::from(concat!("{\"version\":\"", env!("CARGO_PKG_VERSION"), "\"}\n")),
            sent: 0,
        });
        self.flush(self.callers.len() - 1);
    }

    /// 主程序没了：不再办事，每个服务都停下。
    #[lean]
    fn leave(&mut self) {
        self.over = true;
        self.lp.del(self.main);
        while let Some(c) = self.callers.pop() {
            self.lp.del(sys::raw(&c.line));
        }
        (0..self.all.len()).for_each(#[cold] |i| self.stop(i));
        _ = renew::leave();
    }

    /// 命令那一头有动静：说了要什么，收得下回答了，或者走了。
    #[lean]
    fn caller(&mut self, id: u32) {
        let Some(k) = self.find(id) else { return };
        let c = &mut self.callers[k];
        if !c.out.is_empty() {
            return self.flush(k);
        }
        let open = c.lines.fill(sys::raw(&c.line));
        let line = c.lines.line();
        if let (Some(Ok(line)), true) = (&line, c.server.is_empty())
            && json::valid(line)
        {
            let root = json::root(line).unwrap_or(Raw(""));
            if root.child("all").is_some() {
                return self.show(k);
            }
            (c.server, c.tool) = (book::text(root.child("server")), book::text(root.child("tool")));
            c.head = book::text(root.child("head"));
            c.args = root.child("args").map_or("{}", #[cold] |a| a.0).into();
            return self.want(k);
        }
        if !open || line.is_some() {
            self.drop(k);
        }
    }

    /// 命令走了，或者答完了。还欠着它的，告诉服务不用做了。
    #[lean]
    fn drop(&mut self, k: usize) {
        let c = self.callers.swap_remove(k);
        self.lp.del(sys::raw(&c.line));
        self.lp.timer_del(T_LIMIT | c.id);
        // 要目录的没有别人了，也不用再列。
        let list = c.tool.is_empty() && !self.callers.iter().any(#[cold] |o| o.on == c.on && o.tool.is_empty());
        for s in self.all.iter_mut().filter(#[cold] |s| s.id == c.on) {
            if list { s.cancel(0, &mut self.lp) } else { s.cancel(c.id, &mut self.lp) }
        }
        self.rest(c.on);
    }

    /// 服务 `on` 办完了一件，从这时起算它闲着；什么都没有了的，这边自己也算。
    #[cold]
    fn rest(&mut self, on: u32) {
        if self.all.iter().any(#[cold] |s| s.id == on) {
            self.lp.timer(idle(), T_IDLE | on);
        } else if self.all.is_empty() && self.callers.is_empty() {
            self.lp.timer(idle(), T_IDLE);
        }
    }

    /// 服务 `i` 要从头来了：用过它的几个会话，以前的状态没有了。
    #[lean]
    fn fall(&mut self, i: usize) {
        let s = &mut self.all[i];
        for dir in s.used.drain(..) {
            if !self.fell.iter().any(#[cold] |f| f.0 == s.name && f.1 == dir) {
                self.fell.push((s.name.clone(), dir, s.given.is_some()));
            }
        }
    }

    /// 写给命令；写完了的，它要的已经答了就断开。
    #[lean]
    fn flush(&mut self, k: usize) {
        let c = &mut self.callers[k];
        let fd = sys::raw(&c.line);
        while c.sent < c.out.len() {
            match sys::send(fd, &c.out[c.sent..]) {
                n @ 1.. => c.sent += n as usize,
                _ if fsx::errno() == sys::EAGAIN => break,
                _ => return self.drop(k),
            }
        }
        if c.sent == c.out.len() {
            (c.out, c.sent) = (Vec::new(), 0);
        }
        self.lp.set(fd, CALLER | c.id, if c.out.is_empty() { READ } else { WRITE });
        if c.out.is_empty() && c.on == u32::MAX {
            self.drop(k);
        }
    }

    /// 答它，`line` 是一份 JSON。服务可能把它写成几行：字符串里不会有没转义的控制字符，有的只会是格式用的空白，换成空格就是一行。
    #[cold]
    fn answer(&mut self, k: usize, line: String) {
        let c = &mut self.callers[k];
        let on = core::mem::replace(&mut c.on, u32::MAX);
        self.lp.timer_del(T_LIMIT | c.id);
        (c.out, c.sent) = (line.into_bytes(), 0);
        c.out.iter_mut().filter(#[cold] |b| **b < b' ').for_each(#[cold] |b| *b = b' ');
        c.out.push(b'\n');
        self.rest(on);
        self.flush(k);
    }

    /// 没有办成，说一句。
    #[cold]
    fn say(&mut self, k: usize, said: &str) {
        self.answer(k, fill("{\"said\":\"@\"}", &[S(said)]));
    }

    /// 编辑器带来的有哪几个。命令那一头不用知道的（怎么起、环境变量、请求头）不说。
    #[lean]
    fn show(&mut self, k: usize) {
        let (own, _, all) = self.known(k).unwrap_or_default();
        let all: Vec<String> = all[own..].iter().map(Spec::show).collect();
        self.answer(k, fill("{\"all\":[%]}", &[S(&all.join(","))]));
    }

    /// 命令 `k` 的会话有哪几个服务：配置里有几个，关了的，都有哪几个（编辑器带来的在后面）。配置读不了的是为什么。
    #[lean]
    fn known(&self, k: usize) -> Result<(usize, String, Vec<Spec>), String> {
        let c = &self.callers[k];
        let text = super::cli::text(&c.dir)?;
        let (mut all, off) = conf::parse(&text);
        let own = all.len();
        conf::given(&c.given, &off, &mut all);
        Ok((own, off, all))
    }

    /// 办它要的：每次都照现在的配置。服务没有起的起一个，正在停的等它停完。
    #[lean]
    fn want(&mut self, k: usize) {
        let c = &self.callers[k];
        let (id, dir, name) = (c.id, c.dir.clone(), c.server.clone());
        let (own, off, all) = match self.known(k) {
            Ok(all) => all,
            // 这时读不了的，不知道改了没有，不动它们。
            Err(why) => return self.say(k, &fill("The MCP server % cannot be used now: config.toml cannot be read: %. The user has to correct this.", &[S(&name), S(&why)])),
        };
        // 关了、删了的几个，也在这时停下：直接改了文件的，核心还不知道。
        self.prune(&all[..own], &off, &#[cold] |_, _| true);
        let Some(k) = self.find(id) else { return };
        let c = &self.callers[k];
        let spec = all.into_iter().find(#[cold] |s| s.name == name);
        // 编辑器带来的，几个会话可以各有一个同名的，起法一样的才共用；这个会话以前带来的换掉了。
        let given = spec.as_ref().filter(#[cold] |s| s.given != 0).map(Spec::key);
        if !c.given.is_empty() {
            let from = c.from.clone();
            self.release(&from, Some((&name, given.unwrap_or(0))));
        }
        let run = self.all.iter().position(#[cold] |s| s.name == name && !s.closing && s.given.is_some() == given.is_some() && given.is_none_or(#[cold] |k| k == s.key));
        let Some(k) = self.find(id) else { return };
        let c = &self.callers[k];
        let refuse = match &spec {
            // 见 [`Aide::gone`]。
            None if c.given.is_empty() && !c.from.as_os_str().is_empty() => "The MCP servers in the settings of the user's editor changed before this call was made. Nothing was done. Run the command again.".into(),
            None => fill("There is no MCP server named % in config.toml.", &[S(&name)]),
            Some(s) if !s.on => fill("The MCP server % is turned off in the configuration.", &[S(&name)]),
            Some(s) if let Some(why) = s.fault() => fill("The MCP server % cannot be used: %.", &[S(&name), S(&why)]),
            Some(_) if !super::lets(&c.worn, &name) => String::new(),
            Some(s) => {
                let old = run.filter(#[cold] |&i| self.all[i].key != s.key());
                let run = if old.is_some() { None } else { run };
                old.into_iter().for_each(#[cold] |i| self.stop(i));
                return self.assign(id, s, run, &dir);
            }
        };
        if refuse.is_empty() {
            return self.say(k, &fill("The MCP server % is turned off in the preset of this session.", &[S(&name)]));
        }
        // 关了、删了、改坏了的，不留着它。
        run.into_iter().for_each(#[cold] |i| self.stop(i));
        if let Some(k) = self.find(id) {
            self.say(k, &refuse);
        }
    }

    /// 命令 `id` 交给 `spec` 的服务，`run` 是正在运行的那一个。
    #[lean]
    fn assign(&mut self, id: u32, spec: &Spec, run: Option<usize>, dir: &std::path::Path) {
        let Some(k) = self.find(id) else { return };
        // 同名的正在停：等它停完，见 [`Aide::lose`]。
        if run.is_none() && self.all.iter().any(#[cold] |s| s.closing && s.name == spec.name) {
            return;
        }
        if spec.limit > 0 && self.callers[k].limit == 0 && !self.callers[k].tool.is_empty() {
            self.callers[k].limit = spec.limit;
            self.lp.timer(spec.limit, T_LIMIT | id);
        }
        let i = match run {
            Some(i) => {
                self.all[i].sync(&mut self.lp);
                i
            }
            None => {
                let new = self.id();
                match Serve::start(new, spec, dir, self.shy.contains(&spec.key()), &mut self.lp) {
                    Ok(s) => {
                        self.all.push(s);
                        self.watch();
                        self.all.len() - 1
                    }
                    Err(why) => return self.say(k, &fill("The MCP server % could not be started: %.", &[S(&spec.name), S(&why)])),
                }
            }
        };
        self.callers[k].on = self.all[i].id;
        let from = &self.callers[k].from;
        if let Some(held) = self.all[i].given.as_mut().filter(#[cold] |held| !held.contains(from)) {
            held.push(from.clone());
        }
        if self.all[i].ready {
            self.go(i, k, "");
        }
    }

    /// 服务 `i` 起好了，替命令 `k` 说。
    #[lean]
    fn go(&mut self, i: usize, k: usize, state: &str) {
        let (s, c) = (&mut self.all[i], &self.callers[k]);
        if !c.tool.is_empty() && !s.used.contains(&c.dir) {
            s.used.push(c.dir.clone());
        }
        if c.tool.is_empty() { s.list(&mut self.lp) } else { s.call(c.id, [&c.tool, &c.args, &c.head], state, &mut self.lp) }
    }

    /// 服务 `id` 说了这几样。
    #[lean]
    fn told(&mut self, id: u32, news: Vec<News>) {
        for one in news {
            let Some(i) = self.all.iter().position(#[cold] |s| s.id == id) else { return };
            let lp = &mut self.lp;
            match one {
                News::Ready => {
                    lp.timer_del(T_PROBE | id);
                    self.all[i].list(lp);
                    let all: Vec<u32> = self.callers.iter().filter(#[cold] |c| c.on == id && !c.tool.is_empty() && !self.all[i].busy(c.id)).map(#[cold] |c| c.id).collect();
                    for c in all {
                        self.find(c).into_iter().for_each(#[cold] |k| self.go(i, k, ""));
                    }
                }
                News::Changed => self.all[i].changed(),
                News::Listed(got) => {
                    let line = match &got {
                        Ok(whole) => fill("{\"book\":%}", &[S(whole)]),
                        Err(why) => fill("{\"said\":\"The MCP server % could not list its tools: @\"}", &[S(&self.all[i].name), S(why)]),
                    };
                    let all: Vec<u32> = self.callers.iter().filter(#[cold] |c| c.on == id && c.tool.is_empty()).map(#[cold] |c| c.id).collect();
                    if let Ok(whole) = &got {
                        self.all[i].save(whole);
                    }
                    for c in all {
                        self.find(c).into_iter().for_each(#[cold] |k| self.answer(k, line.clone()));
                    }
                }
                News::Fell => self.fall(i),
                News::Answer(c, mut line) => {
                    if let Some(k) = self.find(c) {
                        let mut note = core::mem::take(&mut self.all[i].warn);
                        if let Some(at) = self.fell.iter().position(#[cold] |f| f.0 == self.all[i].name && f.1 == self.callers[k].dir) {
                            let form = if self.all[i].net.is_some() {
                                "The session with the MCP server % was started over since your last call to it. Its earlier state may be gone."
                            } else {
                                "The MCP server % was started again since your last call to it. Its earlier state is gone."
                            };
                            let sep = if note.is_empty() { "" } else { "\n" };
                            note += &[sep, &*fill(form, &[S(&self.fell.swap_remove(at).0)])].concat();
                        }
                        if !note.is_empty() {
                            line.replace_range(..1, &fill("{\"note\":\"@\",", &[S(&note)]));
                        }
                        self.answer(k, line);
                    }
                }
                News::Again(c, state) => {
                    let Some(k) = self.find(c) else { continue };
                    self.callers[k].again += 1;
                    if self.callers[k].again > AGAIN { self.say(k, "The tool kept asking to be called again and did not finish.") } else { self.go(i, k, &state) }
                }
                News::Dead(why) => {
                    // 关上了标准输出的，多半正在退出：等一等，就说得出它是怎么退出的。不再听它说，头一处的算数。
                    if let Some(from) = &self.all[i].from {
                        lp.del(sys::raw(from));
                    }
                    self.all[i].mute.get_or_insert(why);
                    // 网址的没有谁要等。
                    if self.all[i].child.as_mut().is_none_or(#[cold] |c| c.try_wait().is_some()) {
                        self.lose(i);
                    } else if !self.all[i].closing {
                        lp.timer(LINGER, T_CLOSE | id);
                    }
                    return;
                }
            }
        }
    }

    /// 停下服务 `i`：关上它的标准输入，等它自己退出。等着它的命令都答一句。
    #[lean]
    fn stop(&mut self, i: usize) {
        let s = &mut self.all[i];
        s.close(&mut self.lp);
        self.lp.timer(if s.child.is_some() { GRACE } else { 1 }, T_CLOSE | s.id);
        let (id, name) = (s.id, s.name.clone());
        self.dismiss(id, &fill("The MCP server % was stopped because its configuration changed. The call may have been partly done.", &[S(&name)]));
    }

    /// 归服务 `id` 办的几条命令，都说这一句。
    #[cold]
    fn dismiss(&mut self, id: u32, said: &str) {
        while let Some(k) = self.callers.iter().position(#[cold] |c| c.on == id) {
            self.callers[k].on = 0;
            self.say(k, said);
        }
    }

    /// 有孩子退出了：是服务的，回收它（连带结束它那一组里剩下的），把它最后说的听完，收拾掉。看门的没了的，另起一个。
    #[lean]
    fn dead(&mut self) {
        let gone: Vec<u32> = self.all.iter_mut().filter_map(#[cold] |s| s.child.as_mut()?.try_wait().map(#[cold] |_| s.id)).collect();
        for id in gone {
            let mut news = Vec::new();
            if let Some(s) = self.all.iter_mut().find(#[cold] |s| s.id == id && s.mute.is_none()) {
                s.hear(true, &mut self.lp, &mut news);
            }
            self.told(id, news);
            self.all.iter().position(#[cold] |s| s.id == id).into_iter().for_each(#[cold] |i| self.lose(i));
        }
        sys::reap();
        if self.line.as_ref().is_some_and(#[cold] |l| !guard::on(l)) {
            self.line = None;
        }
        self.watch();
    }

    /// 服务 `i` 不要了：还没有退出的，丢掉它就结束它那一组；等着它的命令说一句，等它停完的接着办。
    #[lean]
    fn lose(&mut self, i: usize) {
        if self.all[i].keeps() {
            self.fall(i);
        }
        let mut s = self.all.remove(i);
        let closing = s.closing;
        s.forget(&mut self.lp);
        let how = s.child.as_mut().and_then(#[cold] |c| c.try_wait());
        // 没有答过 `server/discover` 就退出了：多半是旧的服务，一句没有听说过的就退出。再起一次，直接说 `initialize`。起得慢的，`initialize` 已经
        // 跟着说出去了，它读到的头一句还是那一句。
        if how.is_some() && !s.ready && s.unanswered() && !closing {
            self.shy.push(s.key);
            self.callers.iter_mut().filter(#[cold] |c| c.on == s.id).for_each(#[cold] |c| c.on = 0);
        } else if !s.ready {
            // 直接说也不成：不记着，不然没有网时起不来过一次的新服务，以后一直被当成旧的。
            self.shy.retain(#[cold] |k| *k != s.key);
        }
        let mut why = s.mute.take().unwrap_or_default();
        if why.is_empty() {
            why = match (how.and_then(#[cold] |h| h.code()), how.and_then(sys::exit_signal)) {
                (Some(code), _) => fill("it exited with status %", &[N(code as u64)]),
                (_, Some(n)) => fill("it was ended by signal %", &[N(n as u64)]),
                _ => "it closed its standard output".into(),
            };
        }
        let form = match (s.ready, s.net.is_some()) {
            (true, false) => "The MCP server % stopped before it answered: %. The call may have been partly done.",
            (true, true) => "The connection to the MCP server % was lost before it answered: %. The call may have been partly done.",
            (false, false) => "The MCP server % could not be started: %.",
            (false, true) => "The MCP server % could not be reached: %.",
        };
        let mut said = fill(form, &[S(&s.name), S(why.trim_end_matches('.'))]);
        if !s.ready && !s.missing.is_empty() {
            said += &fill(" These values in its configuration are not set: %.", &[S(&s.missing)]);
        }
        let last = if s.net.is_none() { s.last() } else { String::new() };
        if !last.is_empty() {
            said += &["\nThe end of its standard error:\n", last.trim_end()].concat();
        }
        self.dismiss(s.id, &s.hide(&said));
        drop(s);
        let wait: Vec<u32> = self.callers.iter().filter(#[cold] |c| c.on == 0 && !c.server.is_empty() && c.out.is_empty()).map(#[cold] |c| c.id).collect();
        for c in wait {
            self.find(c).into_iter().for_each(#[cold] |k| self.want(k));
        }
        self.rest(0);
    }

    /// 几个服务都在看门的手上；没有看门的、它没了的，起一个。
    #[lean]
    fn watch(&mut self) {
        // 测试里 `/proc/self/exe` 不会看门。
        if cfg!(test) {
            return;
        }
        for _ in 0..2 {
            if self.line.is_none() && self.all.iter().any(#[cold] |s| s.child.is_some()) {
                self.line = guard::start(GUARD);
            }
            let Some(line) = &self.line else { return };
            if self.all.iter_mut().filter_map(#[cold] |s| s.child.as_mut()).all(#[cold] |c| c.guard(line, false)) {
                return;
            }
            self.line = None;
        }
    }
}
