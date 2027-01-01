//! `mi acp`：编辑器把这个程序当子进程起，双方在标准输入、标准输出上一行一句地说 JSON-RPC 2.0（Agent Client Protocol 第 1 版，
//! <https://agentclientprotocol.com/protocol/v1/overview>）。方法、字段、错误码照旧版的。属于 head 层。
//!
//! 标准输出上只有协议的行，给人看的写在标准错误上，编辑器收进它的日志。一个循环，一个线程：来的行先收进队列，一行办完再办下一行；打开、列出、
//! 关闭、删除要等的（[`Wait`]），等完以前不取下一行。写的时候也收：对面可能正等着我们读它的。

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

use super::tui::{tx, words};
use super::cost::Spent;
use super::wire::text;
use super::{env, line, tool, wire};
use crate::base::ev::{self, Event, Loop};
use crate::base::fmt::{self, Arg::{N, S}};
use crate::base::json::Raw;
use crate::base::opt::index;
use crate::base::rpc::{self, kn, kv};
use crate::base::split::{self, apart, lean};
use crate::base::{fsx, sys};
use crate::core::acp::{ELSEWHERE, NOT_READ, Picture, Said, StopReason, ToolKind, ToolStatus, UNSENT, Update, class};
use crate::core::{Core, NO_SUCH, SessionId};

mod clerk;
pub mod jobs;
pub mod opt;
mod options;
mod pages;
pub mod phone;
mod replay;

use clerk::Clerk;
use jobs::{Job, More};

/// 标准输入有字了；收尾的期限到了。核心的几种编号都比它们小。
const INPUT: u32 = 13 << 24;
const LATE: u32 = 14 << 24;
/// 后面是管道的描述符。
const JOB: u32 = 15 << 24;
/// 配置程序那一头有动静；它闲够了。
const CLERK: u32 = 16 << 24;
const IDLE: u32 = 17 << 24;
/// 请了放手的那一头有回音、断开了，或者该再试一次。
const ASK: u32 = 18 << 24;

/// 编辑器开着的一个会话。
struct Chat {
    sid: SessionId,
    id: String,
    cwd: PathBuf,
    ask: Option<Ask>,
    /// 参数还没有写完的几次调用：编号、工具名。写完了才报给编辑器，见 [`Desk::update`]。
    calls: Vec<(String, String)>,
    /// 报了开始、还没有报结束的那一次压缩，见 [`Desk::fold`]；没有的是 0。
    fold: u32,
    /// 一轮、一条命令办完了，该报一次用量；上一次报的。
    due: bool,
    /// 刚从别的窗口移过来，读完日志把做到一半的接着做。
    moved: bool,
    told: Vec<u8>,
    /// 日志的前几行一共花了多少：每一轮接着加，不把整份日志再读一遍。
    spent: (usize, Spent),
    /// 是分段载入的：现场的更新也写上轮号。写的是日志有几行时算的、第几轮；日志没有变长就不重新数。
    paged: Option<(usize, usize)>,
    more: phone::Extra,
}

impl Chat {
    #[cold]
    fn opening(&self) -> bool {
        matches!(&self.ask, Some(Ask { of: Of::Open, .. }))
    }

    /// 编号是 `id` 的那次调用，参数还没有写完的，是第几个。
    #[cold]
    #[inline(never)]
    fn pending(&self, id: &str) -> Option<usize> {
        self.calls.iter().position(#[cold] |x| x.0 == id)
    }
}

/// 问的是什么。
enum Of {
    Say,
    /// 打开会话。读不了日志的，核心也当一轮的错报出来。
    Open,
    /// `/compact`、`/clear`，会话自己在忙，还没有办；里面的见 [`options::command`]。
    Later(Option<String>),
    /// `/compact`，正在压。
    Fold,
    /// 会话自己开了一轮（后台回报叫起来的），这一句等它完了再说：自己开一轮，才有自己的轮号。
    Hold(Box<Said>),
    /// `/loop` 后面写的，会话空了就办，见 [`phone`] 的 `loops`。
    Loop(String),
}

/// 一个会话至多用编辑器带来的几个 MCP 服务。
const SERVERS: usize = 100;

/// 用不用得了编辑器带来的 MCP 服务：旁边有没有连它们的那个程序。
#[cold]
fn able() -> bool {
    fsx::program(&env::aide())
}

/// 还没有办的。
#[inline(always)]
fn waits(of: &Of) -> bool {
    if matches!(of, Of::Hold(_) | Of::Loop(_)) {
        return true;
    }
    matches!(of, Of::Later(_))
}

/// 等着我们回答的一句。
struct Ask {
    /// 请求的编号，照原文。
    id: String,
    /// 这一句进了日志。以前结束的那一轮不是它的。
    sent: bool,
    /// 还没有进日志，那一轮就结束了：是不是它的，看核心退没退回来。
    end: Option<Vec<u8>>,
    of: Of,
}

/// 有编号的几种请求，次序就是 [`Server::line`] 里的号数。一个一个地比，每一个要多三十个字节的代码。
const ASKED: &str = "initialize\nsession/new\nsession/load\nsession/resume\nsession/close\nsession/delete\nsession/list\nsession/prompt\nsession/set_config_option\n_litemiyu/session/history\n_litemiyu/session/spoken\n";

/// 打开会话的三种请求。
#[derive(Clone, Copy, PartialEq)]
enum How {
    New,
    /// 只重放最近的一段的，要多少。
    Load(Option<pages::Want>),
    Resume,
}

/// 等着办完的一件。`id` 是请求的编号。
enum Wait {
    /// 要打开的会话留在别的窗口的后台，请了那边放手，等它的回音，见 [`Server::take_over`]。`p` 是请求的参数；`line` 没有的是没有人在听，过一会儿再试。
    Beg { id: String, p: String, how: How, until: u64, line: Option<sys::Pipe> },
    /// 日志读完。后面是编辑器带来的 MCP 服务用不了的几句，一行一句。
    Open(SessionId, How, String),
    /// 会话列好；只要这个目录里的。
    List { id: String, only: Option<PathBuf> },
    /// 会话停下、放开，要删的删掉。`asked` 是已经交给核心了。
    Gone { id: String, session: String, wipe: bool, asked: bool },
    /// 配置程序手上的办完。写着编号的是握手：它报了是哪一版再答。
    Clerk(String),
    /// 没有我们要答的一句，会话自己在忙，编辑器叫停：停下以前再说的话会一起被停掉。
    Quiet(SessionId),
}

/// 写给编辑器的和照它写的几样。
#[derive(Default)]
pub struct Desk {
    out: Vec<u8>,
    chats: Vec<Chat>,
    /// 编辑器说它会显示提示（`notice`）、压缩（`compaction_update`）。
    notices: bool,
    folds: bool,
    /// 报过几次压缩。
    count: u32,
    /// `out` 里到这里为止，该写轮号的都写了。
    tagged: usize,
}

struct Server {
    core: Core,
    lp: Loop,
    desk: Desk,
    lines: rpc::Lines,
    /// 收下了还没有办的几行，办到第几行。
    queue: Vec<Result<String, i32>>,
    at: usize,
    wait: Option<Wait>,
    /// 握过手了。
    ready: bool,
    /// 标准输入关了，或者要停下：办完手上的就收尾，至多到这一刻。
    until: Option<u64>,
    /// 写不出去了，后面的都不写。
    dead: bool,
    /// 上一次读的配置的样子。
    stamp: u64,
    /// 改配置的几种请求交给谁办；没有给的交给 `clerk`。
    more: Option<More>,
    clerk: Clerk,
    jobs: Vec<Job>,
}

/// `mi acp`。
#[lean]
pub fn run(rest: &[String], more: Option<More>) -> ! {
    line::only_help(rest, line::ACP, concat!(own!(), " acp"));
    let mut core = Core::open(&mut env::host, &mut line::item);
    if core.no_file() {
        line::left_behind(concat!(own!(), ": "));
    }
    phone::ask(false);
    line::tell_bad_config(&core);
    let mut lp = Loop::new();
    #[cfg(any(target_os = "macos", target_os = "android"))]
    super::heap::mind(&mut lp);
    // 和 `ask` 接的一样。用 `nohup` 起的，终端关了接着跑。
    let all = [sys::SIGINT, sys::SIGTERM, sys::SIGALRM, sys::SIGHUP];
    if !lp.signals(&[sys::SIGCHLD]) || !lp.signals(&all[..all.len() - sys::ignored(sys::SIGHUP) as usize]) {
        line::die(&[tx::NO_SIGNALS.get()]);
    }
    lp.set(sys::STDIN, INPUT, ev::READ);
    let (lines, stamp) = (rpc::Lines::new((opt::LINE_MAX_MB.get() as usize) << 20), core.stamp());
    (core.keeps, core.hosts) = (true, true);
    let mut s = Server { core, lp, desk: Desk::default(), lines, queue: Vec::new(), at: 0, wait: None, ready: false, until: None, dead: false, stamp, more, clerk: Clerk::default(), jobs: Vec::new() };
    s.serve();
    s.flush();
    s.dismiss();
    // 取模型资料的进程还没完的，不留下它。
    drop(s.core);
    line::leave(0, &[])
}

impl Server {
    #[lean]
    fn serve(&mut self) {
        let (mut events, mut closing): (Vec<Event>, _) = (Vec::new(), false);
        loop {
            while (self.wait.is_none() || self.urgent())
                && let Some(line) = self.queue.get_mut(self.at)
            {
                self.at += 1;
                match core::mem::replace(line, Err(0)) {
                    Ok(line) => self.line(&line),
                    Err(code) => self.garbled(code),
                }
                self.step();
                self.flush();
            }
            if self.wait.is_none() {
                let over = self.until.is_some();
                let (first, mut works) = (over && !core::mem::replace(&mut closing, over), !self.clerk.idle());
                // 来了信才打开的几个，编辑器没有打开它：有计划地停下，下次打开接着做。
                if first {
                    self.core.set_down(&mut self.lp);
                }
                for c in &self.desk.chats {
                    if first {
                        self.core.wind_down(c.sid, &mut self.lp);
                    }
                    works |= self.core.works(c.sid);
                }
                if !works {
                    if over {
                        return;
                    }
                    // 手上的都办完了：打开会话、回答请求走过的代码放掉，不等安静够了才放。
                    split::settled();
                    self.lp.spent();
                }
            }
            events.clear();
            self.lp.wait(&mut events);
            for &e in &events {
                match e.token {
                    INPUT => self.take(),
                    LATE => return,
                    CLERK => self.heard(),
                    IDLE => self.rested(),
                    ASK => self.answered(),
                    t if t & 0xFF00_0000 == JOB => self.job((t & 0xFF_FFFF) as sys::Fd),
                    t if t & 0xFF00_0000 == ev::SIGNAL && t != ev::LANDED && t & 0xFF != sys::SIGCHLD as u32 => self.quit(),
                    _ => heed(&mut self.core, e, &mut self.lp, Some(&mut self.desk)),
                }
                self.settle();
            }
            self.step();
            self.flush();
        }
    }

    /// 等着配置程序的时候，紧接着的一行是不是通知：停下这一轮、取消一件请求的不等它，它可能一直不回答。
    #[lean]
    fn urgent(&self) -> bool {
        matches!(&self.wait, Some(Wait::Clerk(id)) if id.is_empty())
            && self.queue.get(self.at).is_some_and(#[cold] |l| l.as_ref().is_ok_and(#[cold] |l| rpc::read(l).is_ok_and(#[cold] |c| c.id.is_empty())))
    }

    /// 读一次标准输入，收全了的行排进队列。
    #[lean]
    fn take(&mut self) {
        let open = self.lines.fill(sys::STDIN);
        if self.at == self.queue.len() {
            self.at = 0;
            self.queue.clear();
        }
        self.queue.extend(core::iter::from_fn(#[cold] || self.lines.line()));
        if !open {
            self.over();
        }
    }

    /// 不会再有新的行了：手上的办完就收尾。
    #[lean]
    fn over(&mut self) {
        self.drop_jobs();
        if self.until.is_none() {
            let ms = opt::EXIT_WAIT_S.get() as u64 * 1000;
            self.until = Some(fmt::mono_ms() + ms);
            self.lp.del(sys::STDIN);
            self.lp.timer(ms, LATE);
        }
    }

    /// 要停下，或者写不出去了：手上的也不办了。期限从这时重新算：等着写的时候可能已经用完了，会话还没有停，最后几行也就写不进日志。
    #[lean]
    fn quit(&mut self) {
        self.until = None;
        self.over();
        self.at = self.queue.len();
        self.wait = None;
        self.clerk.forget();
        self.dismiss();
    }

    /// 攒下的写出去。编辑器一直不读就一直等，它自己走了的写不出去；要收尾、要停下的不多等。
    #[lean]
    fn flush(&mut self) {
        self.mark();
        let (mut at, was) = (0, self.dead);
        while at < self.desk.out.len() && !self.dead {
            let from = if self.until.is_none() { sys::STDIN } else { -1 };
            let (n, more) = sys::pour(sys::STDOUT, &self.desk.out[at..], from, 1000);
            at += n.max(0) as usize;
            if more {
                self.take();
            }
            self.dead = n < 0 || n == 0 && (ev::stopping() != 0 || self.until.is_some_and(#[cold] |t| fmt::mono_ms() > t));
        }
        // 重放过一个长会话的，不留着那么大一块。
        (self.desk.out, self.desk.tagged) = (Vec::new(), 0);
        if self.dead && !was {
            self.quit();
        }
    }

    /// 不是一句请求。
    #[cold]
    fn garbled(&mut self, code: i32) {
        self.desk.fault("null", code, if code == rpc::PARSE { "Parse error" } else { "Invalid request" });
    }

    /// 收到的一行。
    #[lean]
    fn line(&mut self, line: &str) {
        let c = match rpc::read(line) {
            Ok(c) => c,
            Err(code) => return self.garbled(code),
        };
        // 没有编号的是通知，不回答，认不得的不理；没有方法的是对方回答我们的，我们没有问过。
        if c.id.is_empty() || c.method.is_empty() {
            return self.told(&c.method, c.params);
        }
        if !self.ready && c.method != "initialize" {
            return self.desk.deny(c.id, rpc::INVALID, tx::SAY_HELLO);
        }
        match index(ASKED, b'\n', &c.method) {
            Some(0) => self.hello(c.id, c.params),
            Some(1) => self.open(c.id, c.params, How::New, 0),
            Some(2) => match pages::wanted(c.params) {
                Ok(want) => self.open(c.id, c.params, How::Load(want), 0),
                Err(field) => self.refuse(c.id, field),
            },
            Some(3) => self.open(c.id, c.params, How::Resume, 0),
            Some(4) => self.part(c.id, c.params, false),
            Some(5) => self.part(c.id, c.params, true),
            Some(6) => self.list(c.id, c.params),
            Some(7) => self.prompt(c.id, c.params),
            Some(8) => self.choose(c.id, c.params),
            Some(9) => self.history(c.id, c.params),
            Some(10) => self.spoken(c.id, c.params),
            _ if self.session(c.id, &c.method, c.params) => {}
            _ if self.more(c.id, &c.method, c.params, None) => {
                // 后面的请求等它写好了再办，和在这里自己办的先后一样。
                if !self.clerk.idle() {
                    self.wait = Some(Wait::Clerk(String::new()));
                }
            }
            _ => self.desk.fault(c.id, rpc::NO_METHOD, apart!("cold", "Method not found")),
        }
    }

    /// 握手。编辑器报的版本更高的，也回我们会的这一版。`picture` 是图的两个上限，照它先缩好再发；超了的整句不发。
    #[lean]
    fn hello(&mut self, id: &str, p: Raw) {
        self.ready = true;
        let shows = #[cold] |what| p.child("clientCapabilities").and_then(#[cold] |c| c.child("session")?.child(what)).is_some_and(#[cold] |n| n.0 != "null");
        (self.desk.notices, self.desk.folds) = (shows("notices"), shows("compaction"));
        phone::ask(p.child("clientCapabilities").and_then(#[cold] |c| c.child("_meta")?.child("litemiyu")).is_some_and(#[cold] |m| m.is_object()));
        // 改不改得了配置要写在回答里：配置程序在不在，是不是同一版。
        if phone::on() && self.more.is_none() && self.meet() {
            self.wait = Some(Wait::Clerk(id.into()));
        } else {
            self.greet(id);
        }
    }

    /// 回答握手。
    #[lean]
    fn greet(&mut self, id: &str) {
        let lack = &self.clerk.lack;
        let out = &mut self.desk.out;
        rpc::reply(id, out);
        out.extend_from_slice(b"{\"protocolVersion\":1,\"agentCapabilities\":{\"loadSession\":true,\
            \"sessionCapabilities\":{\"list\":{},\"resume\":{},\"close\":{},\"delete\":{}},\
            \"promptCapabilities\":{\"image\":true,\"audio\":false,\"embeddedContext\":true},\
            \"mcpCapabilities\":{\"http\":");
        out.extend_from_slice(if able() { b"true" } else { b"false" });
        out.extend_from_slice(b",\"sse\":false},\"_meta\":{\"litemiyu\":{\"picture\":{");
        let (bytes, side) = Core::picture_limits();
        kn(out, apart!("cold", "maxBytes"), bytes);
        kn(out, "maxSide", side);
        out.extend_from_slice(b"},\"history\":1");
        phone::able(self.more.is_some() || lack.0.is_empty(), out);
        if phone::on() && !lack.0.is_empty() {
            line::note(concat!(own!(), ": "), &[&lack.1]);
            out.extend_from_slice(fmt::fill(",\"settingsError\":{\"reason\":\"%\",\"message\":\"@\"}", &[S(lack.0), S(&lack.1)]).as_bytes());
        }
        out.extend_from_slice(concat!("}}},\"agentInfo\":{\"name\":\"", home!(), "\",\"title\":\"", title!(), "\"").as_bytes());
        kv(out, "version", env!("CARGO_PKG_VERSION"));
        out.extend_from_slice(b"},\"authMethods\":[]}}\n");
    }

    /// 编辑器的一条通知。
    #[lean]
    fn told(&mut self, method: &str, p: Raw) {
        let sid = match method {
            "session/cancel" => {
                let Some(k) = self.find(p) else { return };
                let Desk { chats, out, .. } = &mut self.desk;
                let c = &mut chats[k];
                c.give_up(false, out);
                if c.ask.is_none() && self.core.busy(c.sid) {
                    self.wait = Some(Wait::Quiet(c.sid));
                }
                c.sid
            }
            _ if method == apart!("cold", "$/cancel_request") => {
                let Some(id) = p.child("requestId") else { return };
                if self.halt(id.0) {
                    return;
                }
                let Some(c) = self.desk.chats.iter_mut().find(#[cold] |c| c.ask.as_ref().is_some_and(#[cold] |a| a.id == id.0)) else { return };
                // 还排在别的一轮后面的，只有它不说了。
                if c.ask.as_ref().is_some_and(#[cold] |a| !a.sent && (waits(&a.of) || self.core.unsay(c.sid, 0).is_some())) {
                    c.ask = None;
                    return ended(id.0, "cancelled", &mut self.desk.out);
                }
                c.sid
            }
            _ => return,
        };
        self.core.cancel(sid, &mut self.lp);
    }

    /// 参数里 `sessionId` 说的是第几个会话。
    #[cold]
    fn find(&self, p: Raw) -> Option<usize> {
        self.desk.named(&text(p, "sessionId"))
    }

    /// 没有这个会话。
    #[lean]
    fn missing(&mut self, id: &str, p: Raw) {
        let data = fmt::fill("{\"sessionId\":%}", &[S(p.child("sessionId").map_or("null", #[cold] |s| s.0))]);
        rpc::fault(id, rpc::NOT_FOUND, &words::told(NO_SUCH), &data, &mut self.desk.out);
    }

    /// 新建、载入、接上。已经开着的不另打开：载入的照日志重放一遍，接上的直接回。`until` 是请过别的窗口放手的，
    /// 至多再等到什么时候；没有请过的是 0。
    #[lean]
    fn open(&mut self, id: &str, p: Raw, how: How, until: u64) {
        let k = match self.find(p).filter(#[cold] |_| how != How::New) {
            // `/compact` 刚算出来不用压的，会话已经空了，那一句还没有答。
            Some(k) if self.desk.chats[k].ask.is_some() || self.core.busy(self.desk.chats[k].sid) => return self.desk.deny(id, rpc::INVALID, tx::PROMPT_RUNNING),
            Some(k) => k,
            None if self.start(id, p, how, until) => self.desk.chats.len() - 1,
            None => return,
        };
        let servers = self.bring(self.desk.chats[k].sid, p.child("mcpServers").unwrap_or(Raw("")));
        let c = &mut self.desk.chats[k];
        c.ask = Some(Ask { id: id.into(), sent: true, end: None, of: Of::Open });
        self.wait = Some(Wait::Open(c.sid, how, servers));
    }

    /// 编辑器带来的 MCP 服务 `all`：原文交给会话，怎么连由 `mi-mcp` 看。交回要提醒的，一行一句：太长、太多的，和没有装它的、连接方式不支持的是哪几个。
    #[lean]
    fn bring(&mut self, sid: SessionId, all: Raw) -> String {
        let all = if all.0.starts_with('[') { all.0 } else { "[]" };
        // 只要前面的几个：到最后要的那一个为止，再合上。
        let (mut n, mut end) = (0, 1);
        Raw(all).each(&mut #[cold] |s| {
            n += 1;
            if n <= SERVERS {
                end = s.0.as_ptr() as usize - all.as_ptr() as usize + s.0.len();
            }
        });
        let cell = [&all[..end], "]"].concat();
        let taken = self.core.carry(sid, if n > 0 && able() { &cell } else { "" }, env::GIVEN) && able();
        let mut said = String::new();
        if able() && cell.len() > Core::GIVEN {
            tx::SERVERS_LONG.put(&[N(Core::GIVEN as u64 >> 10)], &mut said);
            return said;
        }
        if n > SERVERS {
            tx::SERVERS_MANY.put(&[N(SERVERS as u64), N(SERVERS as u64)], &mut said);
            said.push('\n');
        }
        let mut names = String::new();
        Raw(&cell).each(&mut #[cold] |s| {
            if !(taken && matches!(&*text(s, "type"), "" | "stdio" | "http")) {
                let sep = if names.is_empty() { "" } else { ", " };
                fmt::put(&mut names, &[sep, &text(s, "name").replace('\n', " ")]);
            }
        });
        if !names.is_empty() {
            tx::NO_SERVERS.put(&[S(&names)], &mut said);
        }
        said
    }

    /// 没有开着的，另开一个，排在最后；开不了的答了错，交回假。
    #[lean]
    fn start(&mut self, id: &str, p: Raw, how: How, until: u64) -> bool {
        let cwd = match place(&text(p, "cwd")) {
            Ok(cwd) => cwd,
            Err(why) => {
                self.desk.fault(id, rpc::PARAMS, &why);
                return false;
            }
        };
        self.reread();
        // 什么都没有配置的不开。配置了、只是没有默认模型的照样开：看得到以前的对话，说话时才报。
        let lack = if self.core.no_file() { self.core.unready(None) } else { String::new() };
        let Ok(fresh) = (if how == How::New { self.asked_preset(id, p) } else { Ok(None) }) else { return false };
        let made = match how {
            _ if !lack.is_empty() => Err(&*lack),
            How::New if fresh.is_some() => self.core.new_session_with(&cwd, &fresh.unwrap_or_default()).unwrap_or(Err(NO_SUCH)),
            How::New => self.core.new_session(&cwd),
            _ => self.core.load_session(&text(p, "sessionId"), &mut self.lp),
        };
        match made {
            Ok(sid) => {
                // 旧的会话也在编辑器说的目录里办事。
                self.core.work_in(sid, &cwd);
                // 多半只开一个；照平常的长法一次留四个的地方，多占两三页。
                self.desk.chats.reserve_exact(1);
                self.desk.chats.push(Chat { sid, id: self.core.id(sid).into(), cwd, ask: None, calls: Vec::new(), fold: 0, due: false, moved: until > 0, told: Vec::new(), spent: Default::default(), paged: None, more: Default::default() });
                return true;
            }
            Err(e) if e == NO_SUCH => self.missing(id, p),
            Err(e) if e == ELSEWHERE => self.take_over(id, p, how, if until > 0 { until } else { fmt::mono_ms() + words::handover_ms() }),
            Err(e) => self.desk.fault(id, rpc::INTERNAL, &words::told(e)),
        }
        false
    }

    /// 要打开的会话 `p` 开在别的窗口里：留在后台的，请那边放手，在这里接着做，和在界面里打开它一样；人正看着的那边不放，照旧说开在别的窗口里。至多等到 `until`。
    #[lean]
    fn take_over(&mut self, id: &str, p: Raw, how: How, until: u64) {
        let left = until.saturating_sub(fmt::mono_ms());
        let line = if left > 0 { self.core.beg(&text(p, "sessionId")) } else { Err(false) };
        if matches!(line, Err(false)) {
            return self.desk.fault(id, rpc::INTERNAL, &words::told(ELSEWHERE));
        }
        let line = line.ok();
        if let Some(line) = &line {
            self.lp.set(sys::raw(line), ASK, ev::READ);
        }
        // 没有人在听、日志却还锁着的正在退出，隔一会儿再试。
        self.lp.timer(if line.is_some() { left } else { left.min(50) }, ASK);
        self.wait = Some(Wait::Beg { id: id.into(), p: p.0.into(), how, until, line });
    }

    /// 等着放手的有动静了，或者等够了：再打开一次。
    #[lean]
    fn answered(&mut self) {
        let Some(Wait::Beg { id, p, how, mut until, line }) = self.wait.take_if(#[cold] |w| matches!(w, Wait::Beg { .. })) else { return };
        self.lp.timer_del(ASK);
        if let Some(line) = line {
            self.lp.del(sys::raw(&line));
            // 没有回音就断开：那边看到了，会话还留在那里。
            if sys::ready(sys::raw(&line), false, 0) <= 0 || matches!(Core::begged(&line), Err(false)) {
                until = 0;
            }
        }
        if until == 0 {
            return self.desk.fault(&id, rpc::INTERNAL, &words::told(ELSEWHERE));
        }
        self.open(&id, Raw(&p), how, until);
    }

    /// 配置改过的，重新读。
    #[lean]
    fn reread(&mut self) {
        let now = self.core.stamp();
        if core::mem::replace(&mut self.stamp, now) != now {
            self.core.reload(&mut env::host, &mut line::item);
            line::tell_bad_config(&self.core);
            if phone::on() {
                (0..self.desk.chats.len()).for_each(#[cold] |k| self.odd_config(k));
            }
            self.renew();
        }
    }

    /// 关掉、删掉一个会话：先停下。没有的也回办好了。
    #[lean]
    fn part(&mut self, id: &str, p: Raw, wipe: bool) {
        let session = text(p, "sessionId");
        match self.find(p) {
            Some(k) => {
                self.desk.chats[k].give_up(false, &mut self.desk.out);
                self.core.wind_down(self.desk.chats[k].sid, &mut self.lp);
                // 它派的，人直接说着话的也停，排着的那几句不说了：不停的话，关它的要等到它们自己做完。
                {
                    let Desk { chats, out, .. } = &mut self.desk;
                    chats.iter_mut().filter(#[cold] |c| self.core.under(&c.id, &session)).for_each(#[cold] |c| c.give_up(false, out));
                    self.core.below(&session, Some(&mut self.lp));
                }
            }
            // 编号写得不对的，核心说没有这个会话。
            None if wipe => {}
            None => return self.desk.done(id),
        }
        self.wait = Some(Wait::Gone { id: id.into(), session, wipe, asked: false });
    }

    /// 一页交完，从来不发翻页的记号，带着记号来的是写错了。
    #[lean]
    fn list(&mut self, id: &str, p: Raw) {
        if p.child("cursor").is_some_and(#[cold] |c| c.0 != "null") {
            return self.desk.deny(id, rpc::PARAMS, tx::BAD_CURSOR);
        }
        let mut only = String::new();
        let only = p.child("cwd").is_some_and(#[cold] |c| c.unescape_into(&mut only)).then(#[cold] || real(Path::new(&only)));
        self.core.list();
        self.wait = Some(Wait::List { id: id.into(), only });
    }

    /// 说一句。
    #[lean]
    fn prompt(&mut self, id: &str, p: Raw) {
        let Some(k) = self.find(p) else { return self.missing(id, p) };
        let (mut said, pics) = said(p);
        if said.trim().is_empty() {
            return self.desk.deny(id, rpc::PARAMS, tx::PROMPT_EMPTY);
        }
        if self.desk.chats[k].ask.is_some() {
            return self.desk.deny(id, rpc::INVALID, tx::PROMPT_RUNNING);
        }
        self.reread();
        let c = &mut self.desk.chats[k];
        if let Some(what) = options::command(&said).filter(#[cold] |_| pics.is_empty()) {
            c.ask = Some(Ask { id: id.into(), sent: false, end: None, of: Of::Later(what.map(str::to_owned)) });
            return self.settle();
        }
        let lack = self.core.unready(Some(c.sid));
        if let Some(words) = phone::typed(&said).filter(#[cold] |_| phone::on() && pics.is_empty() && self.core.loops(c.sid, "").is_ok()) {
            if !lack.is_empty() && self.core.loops(c.sid, words) == Ok(true) {
                return failed(id, &lack, false, &mut self.desk.out);
            }
            c.ask = Some(Ask { id: id.into(), sent: false, end: None, of: Of::Loop(words.into()) });
            return self.settle();
        }
        if !lack.is_empty() {
            return failed(id, &lack, false, &mut self.desk.out);
        }
        // 会话自己在忙（后台命令结束、到了点的）的，跟着它的下一次请求走。
        let sid = c.sid;
        let images = match self.pictures(sid, &mut said, &pics) {
            Ok(images) => images,
            Err((code, why)) => return self.desk.fault(id, code, &why),
        };
        if phone::on() {
            if !images.is_empty() && self.core.blind(sid) {
                self.desk.notice(k, "warning", tx::BLIND.get());
            }
            let said = Said { text: said, images, ..Said::default() };
            self.desk.chats[k].ask = Some(Ask { id: id.into(), sent: false, end: None, of: Of::Hold(Box::new(said)) });
            return self.settle();
        }
        self.desk.chats[k].ask = Some(Ask { id: id.into(), sent: !self.core.busy(sid), end: None, of: Of::Say });
        drop(self.core.take_back(sid));
        // 模型看不了，也没有别的模型替它看：只发得了名字，每一次都说。
        if !images.is_empty() && self.core.blind(sid) {
            self.desk.notice(k, "warning", tx::BLIND.get());
        }
        self.core.say(sid, Said { text: said, images, ..Said::default() }, &mut self.lp);
    }

    /// 一句话里的几张图（见 [`said`]）存好，名字填进话里，和界面里贴的一样写、一样编号；交回日志里那几项。有一张不行的，整句都不发。
    #[lean]
    fn pictures(&self, sid: SessionId, said: &mut String, pics: &[(usize, Raw)]) -> Result<String, (i32, String)> {
        let mut last = if pics.is_empty() { 0 } else { self.core.pictures(sid) };
        let (mut out, mut put) = (String::new(), 0);
        for &(at, b) in pics {
            let bytes = fmt::unbase64(&text(b, "data")).unwrap_or_default();
            if bytes.is_empty() {
                return Err((rpc::PARAMS, tx::BAD_BASE64.get().into()));
            }
            let got = self.core.attach(&bytes);
            if matches!(got, Picture::Unknown) {
                return Err((rpc::INTERNAL, tx::NOT_IMAGE.get().into()));
            }
            let (name, item) = words::pasted(got.into(), &mut last).map_err(#[cold] |why| (rpc::INTERNAL, why))?;
            let sep = if out.is_empty() { "" } else { "," };
            fmt::put(&mut out, &[sep, "{\"name\":\"", &name, "\"", &item]);
            // 前面填进了这么多，后面的位置跟着往后挪。
            said.insert_str(at + put, &name);
            put += name.len();
        }
        Ok(out)
    }

    /// 办完一件事以后：
    /// - 没进日志就结束了的那一句，核心退回来了的才是它的，照那样回答；不然它还排着，接着等。退回来的不留，下一句不跟它混在一起。
    /// - 等着办的命令，会话空了就办；停下来等着压缩的，报一声；一轮办完了的，报用量。
    #[lean]
    fn settle(&mut self) {
        // 在收尾了，等着的都不办了：办起来是新的一轮，会话又忙起来，退不出去。
        if self.until.is_some() {
            self.desk.chats.iter_mut().for_each(#[cold] |c| c.give_up(false, &mut self.desk.out));
        }
        if phone::on() {
            self.tend();
        }
        let Desk { out, chats, folds, count, .. } = &mut self.desk;
        for c in chats.iter_mut().filter(#[cold] |_| !phone::on()) {
            if let Some(a) = &mut c.ask {
                if let Some(end) = a.end.take()
                    && !self.core.take_back(c.sid).is_empty()
                {
                    out.extend_from_slice(&end);
                    c.ask = None;
                } else if let Of::Later(what) = &mut a.of
                    && !self.core.busy(c.sid)
                {
                    let done = match what.take() {
                        None => self.core.clear(c.sid, &mut self.lp).map_or_else(words::told, #[cold] |()| tx::CLEARED.get().into()),
                        Some(asked) if self.core.compact(c.sid, &asked, &mut self.lp) => String::new(),
                        _ => tx::NO_COMPACT.get().into(),
                    };
                    (a.sent, a.of) = (true, Of::Fold);
                    if !done.is_empty() {
                        c.answer(&done, out);
                    }
                }
            }
            if c.fold == 0 && *folds && self.core.folding(c.sid) {
                *count += 1;
                c.fold = *count;
                folding(&c.id, c.fold, "in_progress", "", out);
            }
            if core::mem::take(&mut c.due) {
                bill(&self.core, c, out);
            }
        }
        if let Some(why) = self.core.looked() {
            if why.is_empty() {
                self.renew();
            } else {
                line::note(concat!(own!(), ": "), &[&words::told(&why)]);
            }
        }
        self.mark();
    }

    /// 刚才写下的更新，分段载入的会话都写上现在这一轮的轮号。
    #[lean]
    fn mark(&mut self) {
        let from = self.desk.tagged;
        let Desk { out, chats, tagged, .. } = &mut self.desk;
        for c in chats {
            if let Some((len, turn)) = &mut c.paged
                && out.len() > from
            {
                let log = self.core.log(c.sid);
                if *len != log.len() {
                    (*len, *turn) = (log.len(), pages::turn(log));
                }
                pages::tag(out, from, &c.id, *turn, false);
            }
        }
        *tagged = out.len();
    }

    /// 等着的一件好了没有。
    #[lean]
    fn step(&mut self) {
        let Some(wait) = &mut self.wait else { return };
        match wait {
            Wait::Quiet(sid) if self.core.busy(*sid) => return,
            // 停下的时候还在等配置程序的，接着等它。
            Wait::Quiet(_) if !self.clerk.idle() => return *wait = Wait::Clerk(String::new()),
            Wait::Quiet(_) => {}
            Wait::Clerk(_) if !self.clerk.idle() => return,
            Wait::Beg { .. } => return,
            Wait::Clerk(id) if id.is_empty() => {}
            Wait::Clerk(id) => {
                let id = core::mem::take(id);
                self.greet(&id);
            }
            &mut Wait::Open(sid, how, ref mut servers) => {
                if self.core.loading(sid) && self.desk.of(sid).is_some_and(#[cold] |k| self.desk.chats[k].ask.is_some()) {
                    return;
                }
                let servers = core::mem::take(servers);
                return self.opened(sid, how, &servers);
            }
            Wait::List { id, only } => {
                let Some(all) = self.core.listed() else { return };
                rpc::reply(id, &mut self.desk.out);
                self.desk.out.extend_from_slice(b"{\"sessions\":[");
                for m in all {
                    // 没有写过盘的，目录照我们记着的。
                    let cwd = self.desk.named(&m.id).map_or(Path::new(&m.cwd), #[cold] |k| &self.desk.chats[k].cwd);
                    if only.as_ref().is_some_and(#[cold] |o| o.as_os_str() != real(cwd).as_os_str()) {
                        continue;
                    }
                    let out = &mut self.desk.out;
                    rpc::item(out);
                    kv(out, "sessionId", &m.id);
                    kv(out, "cwd", &cwd.to_string_lossy());
                    kv(out, "updatedAt", &stamp(m.updated));
                    if !m.title.is_empty() {
                        kv(out, "title", &m.title);
                    }
                    phone::mail(&self.core, &m.id, out);
                    out.extend_from_slice(b"}");
                }
                self.desk.out.extend_from_slice(apart!("cold", "]}}\n").as_bytes());
            }
            Wait::Gone { id, session, wipe, asked } => {
                let at = self.desk.named(session);
                if !*asked {
                    if self.core.running(session) && at.is_some() {
                        return;
                    }
                    // 还没有停完就交给核心，它回了还在忙，马上又问，一直转到停完。
                    if at.is_some() && self.core.below(session, None) {
                        return;
                    }
                    *asked = true;
                    if *wipe { self.core.erase(session, &mut self.lp) } else { self.core.put_away(session, &mut self.lp) }
                }
                let Some((_, how)) = self.core.erased().pop() else { return };
                match how {
                    // 它派的子代理还没有停下。
                    Err(e) if e.is_empty() && at.is_some() => return *asked = false,
                    Err(e) if e != NO_SUCH => {
                        let why = if e.is_empty() { tx::DELETE_RUNNING.get().into() } else { words::os(&words::told(&e)).to_owned() };
                        self.desk.fault(id, rpc::INTERNAL, &why);
                    }
                    _ => self.desk.done(id),
                }
                if let Some(k) = at {
                    self.desk.chats[k].leave(&mut self.desk.out);
                }
                // 正在压缩的停不下来，等不到它说完。
                at.map(#[cold] |k| self.desk.chats.swap_remove(k).give_up(true, &mut self.desk.out));
                self.gone_too();
            }
        }
        self.wait = None;
    }

    /// 日志读完了：要重放的重放，回答请求，再说有哪几条命令、哪些服务没有接。读不了的已经答过了，放开它。
    #[lean]
    fn opened(&mut self, sid: SessionId, how: How, servers: &str) {
        self.wait = None;
        let Some(k) = self.desk.of(sid) else { return };
        let Some(ask) = self.desk.chats[k].ask.take() else {
            let c = self.desk.chats.swap_remove(k);
            return self.core.drop_unread(&c.id, &mut self.lp);
        };
        let mut history = String::new();
        if let How::Load(want) = how {
            self.desk.chats[k].paged = want.map(#[cold] |_| (0, 0));
            history = if let Some(want) = want { self.latest(k, want) } else { self.replay(k) };
            self.desk.tagged = self.desk.out.len();
            if phone::on() {
                self.desk.chats[k].closed(&self.core, &mut self.desk.out);
            }
        }
        phone::wearing(&self.core, sid, &mut history);
        let (c, out) = (&self.desk.chats[k], &mut self.desk.out);
        rpc::reply(&ask.id, out);
        out.extend_from_slice(b"{");
        options::options(&self.core, sid, out);
        if how == How::New {
            kv(out, "sessionId", &c.id);
        }
        out.extend_from_slice(history.as_bytes());
        out.extend_from_slice(b"}}\n");
        if phone::on() {
            phone::commands(&self.core, c, out);
        } else {
            options::commands(&c.id, out);
        }
        for said in servers.lines() {
            self.desk.notice(k, "warning", said);
        }
        let from = self.core.replaced(sid);
        if !from.is_empty() {
            let said = line::replaced(&self.core, &from, sid);
            if phone::on() {
                phone::remark(&self.desk.chats[k].id, "core/model/replaced", &said, &mut self.desk.out);
            } else {
                self.desk.notice(k, "warning", &said);
            }
        }
        if phone::on() {
            self.odd_config(k);
            self.desk.chats[k].dated(how);
            // 再载入一次的，循环也再报一次。
            self.desk.chats[k].more.looped = None;
            // 会话的累计也是，和上一次一样也报。
            self.desk.chats[k].told.clear();
            self.desk.chats[k].due = true;
            self.desk.chats[k].joined();
            self.settle();
        }
        if self.core.busy(sid) {
            self.catch_up(sid);
        }
        // 那边做到一半的，在这里接着做，不等编辑器再说一句。
        if self.desk.chats[k].moved {
            self.core.carry_on(sid, &mut self.lp);
        }
        // 模型的资料没有取过、旧了的去取，取来了再报一次配置项。
        self.core.freshen(&mut self.lp);
    }
}

/// 会话 `sid` 正在收的这一条，日志里还没有的：已经到了的思考、回答，和参数还没有收全的几次调用（编号、名字）。
#[lean]
fn arrived(core: &mut Core, sid: SessionId) -> ([String; 2], Vec<[String; 2]>) {
    let (mut said, mut calls) = ([const { String::new() }; 2], Vec::new());
    core.replay(sid, &mut #[cold] |_, u| match u {
        Update::AgentThoughtChunk { text } => said[0] += text,
        Update::AgentMessageChunk { text } => said[1] += text,
        Update::ToolCall { id, name, .. } => calls.push([String::from(*id), String::from(*name)]),
        _ => {}
    });
    (said, calls)
}

impl Server {
    /// 打开的时候它正在回答（来了信，已经在后台做着）：日志里还没有的那一截，已经到了的思考、回答各一段，接着就是平常的流。已经在跑的命令前面照日志报过了。
    #[lean]
    fn catch_up(&mut self, sid: SessionId) {
        let (said, calls) = arrived(&mut self.core, sid);
        for (k, text) in said.iter().enumerate().filter(#[cold] |x| !x.1.is_empty()) {
            self.desk.update(sid, &if k == 0 { Update::AgentThoughtChunk { text } } else { Update::AgentMessageChunk { text } });
        }
        for [id, name] in &calls {
            self.desk.update(sid, &Update::ToolCall { id, name, title: "", kind: ToolKind::Other, raw_input: "" });
        }
    }
}

impl Chat {
    /// 还没有办的命令不办了，照停下回答；`all` 是不管问的是什么都不等了。
    #[lean]
    fn give_up(&mut self, all: bool, out: &mut Vec<u8>) {
        if let Some(a) = self.ask.take_if(#[cold] |a| all || waits(&a.of)) {
            ended(&a.id, "cancelled", out);
        }
    }

    /// 命令办完了：说一句，这一句就答完了。
    #[lean]
    fn answer(&mut self, said: &str, out: &mut Vec<u8>) {
        wire::write_json(&self.id, &Update::AgentMessageChunk { text: said }, out);
        self.ask.take().iter().for_each(#[cold] |a| ended(&a.id, "end_turn", out));
        self.due = true;
    }
}

impl Desk {
    /// 开着的会话里，编号是 `id` 的是第几个。
    #[cold]
    #[inline(never)]
    fn named(&self, id: &str) -> Option<usize> {
        self.chats.iter().position(#[cold] |c| c.id == id)
    }

    /// 同上，照核心的编号找。
    #[cold]
    #[inline(never)]
    fn of(&self, sid: SessionId) -> Option<usize> {
        self.chats.iter().position(#[cold] |c| c.sid == sid)
    }

    #[cold]
    fn fault(&mut self, id: &str, code: i32, why: &str) {
        rpc::fault(id, code, why, "", &mut self.out);
    }

    /// 同上，说的是界面文字里的一句。
    #[cold]
    #[inline(never)]
    fn deny(&mut self, id: &str, code: i32, why: tx::T) {
        self.fault(id, code, why.get());
    }

    /// 办好了，没有要说的。
    #[cold]
    fn done(&mut self, id: &str) {
        rpc::reply(id, &mut self.out);
        self.out.extend_from_slice(b"{}}\n");
    }

    /// 没有请求可以答的一句，给人看：编辑器会显示的发给它，标准错误上也写一份。
    #[lean]
    fn notice(&mut self, k: usize, severity: &str, why: &str) {
        line::note(concat!(own!(), ": "), &[why]);
        if self.notices {
            wire::notice(&self.chats[k].id, severity, why, &mut self.out);
        }
    }

    /// 核心的一条更新。
    ///
    /// 一次调用到了参数写完、要跑的时候才报，一次报全。运行中的输出、重试不报：协议里一条更新的内容把前面的整个换掉，一段一段地发就要每次都发全部。
    #[lean]
    fn update(&mut self, sid: SessionId, u: &Update) {
        // 子代理的，编辑器没有打开它。
        let Some(k) = self.of(sid) else {
            phone::flow(self, sid, u);
            return;
        };
        if phone::on() {
            return phone::update(self, k, u);
        }
        let (c, out) = (&mut self.chats[k], &mut self.out);
        // 压缩报过开始的，一定报一个结束：接着来了别的，就是没有压成。没有停下来等过就换好了的，只报这一条。
        let (how, why) = match u {
            Update::Compacted { .. } => ("completed", ""),
            Update::TurnEnd { stop: StopReason::Cancelled, .. } => ("cancelled", ""),
            Update::TurnEnd { error, .. } => ("failed", error.unwrap_or("")),
            Update::AgentMessageChunk { .. } | Update::AgentThoughtChunk { .. } | Update::ToolCall { .. } => ("failed", ""),
            _ => ("", ""),
        };
        if self.folds && how == "completed" && c.fold == 0 {
            self.count += 1;
            c.fold = self.count;
        }
        if c.fold > 0 && !how.is_empty() {
            folding(&c.id, core::mem::take(&mut c.fold), how, &words::told(why), out);
        }
        match u {
            Update::Compacted { before, after, .. } if matches!(&c.ask, Some(Ask { of: Of::Fold, .. })) => {
                let mut said = String::new();
                tx::COMPACTED.put(&[S(&words::short(*before)), S(&words::short(*after))], &mut said);
                c.answer(&said, out);
            }
            Update::UserMessageChunk { .. } => {
                if let Some(a) = c.ask.as_mut().filter(#[cold] |a| !a.sent && matches!(a.of, Of::Say)) {
                    (a.sent, a.end) = (true, None);
                }
            }
            Update::AgentMessageChunk { text } | Update::AgentThoughtChunk { text } if !text.is_empty() => wire::write_json(&c.id, u, out),
            Update::ToolCall { id, name, .. } => c.calls.push(((*id).into(), (*name).into())),
            Update::ToolCallUpdate { id, raw_input: Some(args), .. } => {
                if let Some(i) = c.pending(id) {
                    wire::started(&c.id, &c.cwd, (id, &c.calls.swap_remove(i).1, args), out);
                }
            }
            Update::ToolCallUpdate { id, status, text, .. } if *status != ToolStatus::InProgress => {
                // 还没有跑就停了的，编辑器没有见过它。
                if c.pending(id).is_none() {
                    wire::finished(&c.id, id, *status, text.unwrap_or_default(), out);
                }
            }
            Update::Unseen { message } => {
                let mut said = String::new();
                words::unseen(message, &mut said);
                self.notice(k, "warning", &said);
            }
            Update::TurnEnd { stop, error } => {
                c.calls.clear();
                c.due = !c.opening();
                let Some(a) = &mut c.ask else {
                    if let Some(e) = error {
                        self.notice(k, "error", &words::told(e));
                    }
                    return;
                };
                let mut end = Vec::new();
                match error {
                    Some(e) if matches!(a.of, Of::Fold) => return c.answer(&words::told(e), out),
                    Some(e) => failed(&a.id, e, matches!(a.of, Of::Open), &mut end),
                    None => ended(&a.id, wire::stopped(*stop), &mut end),
                }
                if a.sent {
                    out.extend_from_slice(&end);
                    c.ask = None;
                } else {
                    a.end = Some(end);
                }
            }
            _ => {}
        }
    }
}

/// 核心的一个事件，更新交给 `to`；没有人看的不交。`ask` 收尾时也从这里走：传给核心的闭包每写一处要一张指针表，每个进程都占着。
#[cold]
pub fn heed(core: &mut Core, e: Event, lp: &mut Loop, mut to: Option<&mut Desk>) {
    core.on_event(e, lp, &mut #[cold] |sid, u| {
        if let Some(to) = &mut to {
            to.update(sid, u);
        }
    });
}

/// 一句答完了。
#[lean]
fn ended(id: &str, why: &str, out: &mut Vec<u8>) {
    rpc::reply(id, out);
    out.extend_from_slice(b"{");
    kv(out, "stopReason", why);
    out.extend_from_slice(b"}}\n");
}

/// 压缩的进度，`n` 是这个进程里的第几次。编号在一个会话里不重，重开以后也是，所以带着进程号。
/// <https://agentclientprotocol.com/protocol/v1/prompt-turn#session-compaction>
#[lean]
fn folding(session: &str, n: u32, status: &str, why: &str, out: &mut Vec<u8>) {
    wire::update(session, "compaction_update", out);
    kv(out, "compactionId", &fmt::fill("compaction-%-%", &[N(std::process::id() as u64), N(n as u64)]));
    kv(out, "status", status);
    if !why.is_empty() {
        kv(out, "error", why);
    }
    out.extend_from_slice(wire::SHUT.as_bytes());
}

/// 上下文占了多少、一共花了多少。不知道窗口多大的不报：协议里两个数都要有；和上一次一样的也不报。
#[lean]
fn bill(core: &Core, c: &mut Chat, out: &mut Vec<u8>) {
    let (used, size, unit) = core.usage(c.sid);
    if size == 0 {
        return;
    }
    let from = out.len();
    wire::update(&c.id, "usage_update", out);
    kn(out, "used", used);
    kn(out, "size", size);
    let log = core.log(c.sid);
    tool::usage::totals(log, core::mem::replace(&mut c.spent.0, log.len()), &mut c.spent.1);
    if let Some((n, unit)) = c.spent.1.one(unit) {
        out.extend_from_slice(fmt::fill(",\"cost\":{\"amount\":%,\"currency\":\"%\"}", &[S(&n), S(&unit)]).as_bytes());
    }
    out.extend_from_slice(wire::SHUT.as_bytes());
    if out[from..] == c.told {
        out.truncate(from);
    } else {
        c.told = out[from..].into();
    }
}

/// 一句没有答成：是哪一类写在 `data.class`。打开会话（`plain`）的不写。
#[lean]
fn failed(id: &str, why: &str, plain: bool, out: &mut Vec<u8>) {
    let data = if plain { String::new() } else { fmt::fill("{\"class\":\"%\"}", &[S(class(why))]) };
    rpc::fault(id, rpc::INTERNAL, &words::told(why), &data, out);
}

/// 编辑器说的工作目录：得是绝对路径，真的在。交回解开链接的写法。
#[lean]
fn place(written: &str) -> Result<PathBuf, String> {
    if !Path::new(written).is_absolute() {
        return Err(tx::RELATIVE_CWD.get().into());
    }
    Path::new(written).canonicalize().map_err(#[cold] |e| {
        let mut said = String::new();
        tx::BAD_CWD.put(&[S(&line::cause(&e))], &mut said);
        said
    })
}

/// 比两个目录是不是同一个用的写法；已经没有了的照原样。
#[cold]
fn real(dir: &Path) -> PathBuf {
    dir.canonicalize().unwrap_or_else(#[cold] |_| dir.into())
}

/// 毫秒写成 RFC 3339 的 UTC；不到一秒的有才写，末尾的 0 不写。
#[lean]
pub fn stamp(ms: u64) -> String {
    let mut out = String::new();
    fmt::minute((ms / 1000) as i64, &mut out);
    let (day, time) = out.split_once(' ').unwrap_or_default();
    let mut out = fmt::fill("%T%:", &[S(day), S(time)]);
    fmt::two(ms / 1000 % 60, &mut out);
    out + &fmt::part(ms % 1000, 1000) + "Z"
}

/// `session/prompt` 里的几块凑成一句，中间换行：字照原样；链接写它指的路径或地址；带着内容的，地址下面接着内容；图是一对方括号，名字以后填，
/// 另外交回每一张填在第几个字节、是哪一块。
#[lean]
fn said(p: Raw) -> (String, Vec<(usize, Raw)>) {
    let (mut out, mut pics) = (String::new(), Vec::new());
    let mut put = #[cold] |parts: &[&str]| {
        let sep = if out.is_empty() || parts.iter().all(#[cold] |p| p.is_empty()) { "" } else { "\n" };
        out.push_str(sep);
        fmt::put(&mut out, parts);
        out.len()
    };
    p.child("prompt").unwrap_or(Raw("[]")).each(&mut #[cold] |b| match &*text(b, "type") {
        "text" => _ = put(&[&text(b, "text")]),
        t if t == "resource_link" || t == apart!("cold", "resource") => {
            // 链接的地址就写在这一块里。
            let r = b.child(t).unwrap_or(b);
            let (uri, inside) = (text(r, "uri"), text(r, "text"));
            let [open, shut] = if r.child("text").is_some() { ["\n```\n", apart!("cold", "\n```")] } else { [""; 2] };
            put(&[uri.strip_prefix("file://").unwrap_or(&uri), open, &inside, shut]);
        }
        t if t == apart!("cold", "image") => {
            let name = "[]";
            pics.push((put(&[name]) - 1, b));
        }
        _ => {}
    });
    (out, pics)
}

#[cfg(test)]
#[path = "acp_tests.rs"]
mod tests;
