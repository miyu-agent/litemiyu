//! 会话和 [`Core`]：同一个事件循环里跑 N 个会话，各自的网络 fd、子进程管道都登记在调用方给的 `Loop` 里。
//!
//! 一个会话的状态机：`(Load →) Idle (→ Read → Idle) → Start → Req → (Tool → Start → Req)* → Idle`。所有会发更新的事都在 [`Core::on_event`] 里做
//! （`prompt`、`cancel` 只改状态、排一个零延时的定时器），所以更新只从一个口子出去。
//!
//! 别处交进会话的话（`schedule_wakeup` 到点的那一句、后台命令结束的回报）排进 `notes`：会话空闲就由它开一个回合；正忙就跟着下一次
//! 请求进日志，不掐断正在做的事，这一回合没有下一次请求了的，回合结束时再开一个。
//!
//! 请求出了能重试的错（[`tries`]）：会话回到 `Start`，隔一会儿再发（[`Core::retry`]）。等的时候日志里什么都不加，所以这时停下、
//! 程序没了，留下的和平常被打断的一样；断在半路的那半截已经记下了，里面有字的，真的再发的时候才在它后面记一句让模型接着说。
//! 只有思考的不记这一句，也不带给模型：请求和上一次一字不差（见 [`super::body`]）。写到了输出上限的回答不是错：里面的调用一个都不跑，
//! 记一句让模型接着做，马上再发，几次都行。

use crate::base::split::lean;
use std::process::ExitStatus;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use crate::base::disk;
use crate::base::ev::{self, Event, Loop};
use crate::base::json::Tok;
use crate::base::opt::Bad;
use crate::base::split::{apart, boot};
use crate::base::{fmt, fsx, guard, json, sys};
use crate::net::http::{self, Conn, Step};
use crate::net::trust::Trust;

use super::acp::{self, ELSEWHERE, NO_CONTEXT, NO_FOLD, NO_LOG, NOT_READ, POOR_FOLD, Said, StopReason, ToolKind, ToolStatus, Update};
use super::body::{self, Body, Plan, Recount};
use super::api::{self, chat, responses, Api, Call, Piece, Reply};
use super::conf::{self, Conf, Host};
use super::door::{self, Door, Letter};
use super::fault;
use super::jobs::{self, Job};
use super::learned;
use super::list::{self, Aim, Fold, List};
use super::log::{self, Log};
use super::skills;
use super::meta::{self, Ask, Asked, Listing, Live, Meta, Page};
use super::opt;
use super::pics;
use super::preset;
use super::price;
use super::prompt;
use super::recent;
use super::route::{self, Image, Route};
use super::tools::wakeup::{self, Pace, Wake};
use super::tools::{self, Done, Outcome, shell};
use super::watch::{self, Watch};

mod aide;
mod bang;
mod crew;
mod erase;
mod fold;
mod handover;
mod kids;
mod mail;
mod memo;
mod phone;
mod pick;
mod presets;
mod resume;
mod sight;

pub use crew::{Doing, Mate};
use fold::Hand;
use kids::{Kid, Report, TIRED};
use mail::K_DOOR;

/// 对话太长的，报错以这一句开头，后面是对方的原话：头看见它就告诉人怎么办。
const TOO_LONG: &str = "the conversation no longer fits in the model's context window: ";

/// 回答是空的；写满了输出上限还是空的，再发也一样，不重试。
const EMPTY: &str = "the reply was empty";
const NO_ROOM: &str = apart!("cold", "the reply hit the output limit before any text");
/// 接着要了 [`opt::FULL_REPLIES`] 次，还是写到上限。
const NO_END: &str = "the replies keep hitting the output limit";

/// 要等很久才能再来的，报错以这一句和 `5 min)`、`17 h)` 收尾：头照自己的说法告诉人。
pub const ASKED: &str = " (asked to wait ";

/// 要读的一直不来，隔多久再看一次，最久这么多毫秒。
const NAP_MAX_MS: u64 = 8;

const KIND: u32 = 0xFF00_0000;
const K_NET: u32 = 1 << 24;
const K_PIPE: u32 = 2 << 24;
const K_TIME: u32 = 3 << 24;
const K_KICK: u32 = 4 << 24;
/// 这个会话挂着的 `schedule_wakeup`、`/loop` 到点了。
const K_WAKE: u32 = 5 << 24;
/// 取模型资料的那个进程（见 [`Core::look_up`]）说了什么，或者完了。
const K_MODELS: u32 = 9 << 24;
/// 一条后台命令的管道里有东西了、它到了最长时间。低位是它的进程号，不是会话的编号（进程号在 64 位的 Linux 上也不到 2^22）。
const K_JOB: u32 = 6 << 24;
const K_LIMIT: u32 = 7 << 24;
/// 这个会话留着的连接到时间了。
const K_KEEP: u32 = 8 << 24;
/// 在后台写摘要的那条连接（见 [`fold`]）。
const K_GIST: u32 = 10 << 24;
/// 替看不了图的模型看图的那条连接（见 [`sight`]）。
const K_SIGHT: u32 = 12 << 24;
/// 别的窗口说它那边的会话怎么样了（见 [`Core::listen_in`]）。
const K_NEWS: u32 = 13 << 24;

/// 别处交进会话、还没进日志的一句话；`tail` 是它在日志那一行里多记的几格（见 [`log::user`]），谁交进来谁写好。
/// `quiet` 的不自己开回合，跟着下一次请求走。`kept` 的重开以后照日志还会有：退出时不用再写（见 [`Core::quell`]）。
struct Note {
    words: Words,
    tail: String,
    quiet: bool,
    kept: bool,
}

/// 那句话在哪里。
enum Words {
    Here(String),
    /// 一封信：还在它自己的文件里，写进日志时读到哪写到哪。
    Letter(Box<Letter>),
    /// 子代理的一份报告：还在它的日志里，写进来的时候才读。
    Report(Box<Report>),
}

/// 会话在 [`Core`] 里的编号（进程内的，不是磁盘上的会话编号）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionId(pub u32);

struct Req {
    /// 发的时候用的是哪一家的哪个模型：人可能在它回来以前又换了。
    route: Rc<Route>,
    conn: Box<Conn>,
    plan: Plan,
    sse: api::Sse,
    reply: Reply,
    /// 这次回答的记录，一边收一边写进日志。
    rec: log::Streamed,
    t0: u64,
    first: Option<u64>,
    /// 这次回答会写在日志的第几行（调用的编号用它）。
    line: u32,
}

struct Run {
    calls: Vec<Call>,
    cur: usize,
    line: u32,
    /// 是子代理的，正在跑的命令的开头，见 [`crew::brief`]。
    said: Box<str>,
    sh: Option<Box<shell::Shell>>,
    /// 这一批里头一次要看的，那以前是什么样子，见 [`conf::Watch`]。
    was: Option<String>,
    /// 这一批里有一条命令发现会话的目录没有了：为什么不运行，见 [`shell::gone`]。后面的几条也不运行，它们是还不知道的时候写的。
    gone: Option<String>,
    /// 正在存的图。
    pic: Option<Arc<Mutex<tools::Image>>>,
    /// 跑着的 `sh` 是人自己运行的：哪条命令，什么时候开始的。这时 `calls` 是空的。
    bang: Option<(String, u64)>,
}

/// 请求为什么没成。
struct Fault {
    why: String,
    /// 这一种错最多重试几次；0 是不重试。
    most: u32,
    /// 对面要求过多少毫秒再来。
    after: Option<u64>,
    /// 写着的最大输出压小了：马上再发一次，不算重试。
    again: bool,
    /// 不认带回去的思考。
    seal: bool,
    /// 回了 400，又看不出是为了什么，见 [`Core::guess`]。
    vague: bool,
    /// 可能是模型不收图，见 [`fault::unclear`]。
    image: bool,
}

/// 正在重试的这次请求：重试了几次，最近一次出的错最多重试几次、是什么。收完一条回答、回合结束就清掉。
#[derive(Default)]
struct Retry {
    n: u32,
    most: u16,
    /// 去掉了图在试（[`Core::strip`]）：另外两样是去掉以前的。
    bare: bool,
    /// 认不出的 400 当成太长、压了一次在试（[`Core::guess`]）。
    guessed: bool,
    why: String,
}

enum St {
    /// 日志还没扫完（[`Core::load`]）：这时说的话排在 `pending` 里。里面是数行的那一个，它可能数到一行的一半。
    Load(Box<api::Enc>),
    Idle,
    /// 正在读记忆（[`Core::gate`]），读好了才开这一回合：说的话排在 `pending` 里。
    Read(Arc<memo::Reading>),
    /// 话已经进了日志，请求等下一次事件（`K_KICK`）发；出错以后等着重试的也是。
    Start,
    Req(Box<Req>),
    Tool(Box<Run>),
    /// 正在数检查点有多长，一圈读一块（[`Core::fold`]）：打算压、压缩的那一行还没写的，或者写了、请求在等这个长度。
    Fold(Box<List>),
    /// 正在写压缩的那一行，写进盘一块再接一块（[`Core::copy`]）。
    Copy(Box<fold::Copy>),
    /// 换了接口、换了一家，正在重数日志（[`Core::recount`]）；数完了请求接着发。
    Count(Box<Recount>),
    /// 模型看不了图，正在请默认多模态模型看一张（[`Core::look`]）；看完了请求接着发。
    Look(Box<sight::Eye>),
}

/// 读写都借用的那一块（`Core::io`）。比两页少一点：连着分配器记的几个字节正好放得进两页，多一点就占三页。
const IO: usize = 8160;

struct Session {
    /// 命令行上另外给了模型、系统提示的：这个会话照这一份配置，它以前派出去、现在又叫起来的也是，别的会话都不看它，见 [`Session::conf`]。
    mine: Option<&'static Conf>,
    /// 自己选过模型、思考强度的，照它们找出来的；没有选过的用默认的，见 [`Session::route`]。
    own: Option<Rc<Route>>,
    /// 人在这个会话里选的思考强度；空的是没有选过。`=` 后面的不是选的，是原来就用着的，见 [`Conf::open`]。
    effort: String,
    /// 人在这个会话里设的上下文窗口，见 [`Core::set_window`]；0 是没有设。
    cap: u32,
    /// 选过、还没有记进日志的，见 [`pick::note`]。
    due: u8,
    /// 见 [`Core::replaced`]；前面带着 `=` 的，是这一次运行点名用着别的、会话原来的那个。
    gone: String,
    /// 上一次请求用过的连接，留给下一次：不用重新连、重新握手。空了 [`opt::KEEP_S`] 秒就关。
    kept: Option<Box<Conn>>,
    id: String,
    dir: PathBuf,
    cwd: PathBuf,
    log: Log,
    /// 日志里最近一次压缩，数过多长了；日志重建了、它变了就不作数（见 [`Core::start_request`]）。
    fold: Option<Box<Fold>>,
    /// 上一次请求里排在对话前面的（[`front`]，加上不带哪几样、看不看得了图），那时撤回、压缩到了哪里；缓存断了，还没有记进用量里。
    face: (u64, u64),
    broke: bool,
    /// 在后台写、写好了还没换上的摘要；连着没写成几次了。
    gist: Option<Box<fold::Gist>>,
    flops: u32,
    /// 摘要一直没有写成、只换了标题：以后每一次只试一份，写成了才回到平常的次数。
    dud: bool,
    /// 刚压过，还没看历史是不是太长（[`Core::merge`]）。
    fresh: bool,
    /// 对方报太长了，还没压小（[`Core::shrink`]）。
    over: bool,
    /// 光把前面这么多行换成标题省不下百分之 `scant`（0 是一点都不短），数过了；和那时的窗口异或在一起，窗口变了的重新数（见 [`fold`] 的 `lengthy`）。
    flat: u32,
    scant: u8,
    /// 换掉前面这么多行省得太少，请模型合最早的几轮，这样做过一次了：没有合成的不再试。同样和窗口异或在一起。后一个是连着几次没有合成。
    tried: u32,
    missed: u8,
    /// 说完就退出的那种运行只剩最早几轮的摘要没有写完：1；别的窗口要打开这个会话，请它让开：2。见 [`Core::linger`]。
    stays: u8,
    /// 人输入了 `/compact`，还没压完。
    hand: Option<Box<Hand>>,
    st: St,
    /// 待送：回合进行中又说的话，一句一条。只存在这里；只有 `start_request` 把它们接成一句（[`joined`]）写进日志。
    pending: Vec<Said>,
    /// 回合停下（被打断、出错）时没送出去的待送的话：等头取走，见 [`Core::take_back`]。
    back: Vec<Said>,
    /// 人说的、还不知道写进了文件没有的话，各是日志的第几行（已经知道没写进去的是 `usize::MAX`）：没写成的，回合停下时还给人；
    /// 停下时还在写的，写完了再说（[`Core::landed`]）。空的一句记的是停下时别的还在写的那几行。
    unsaved: Vec<(usize, Said)>,
    cancel: bool,
    /// 打断以后待送的不还给人，马上发，见 [`Core::send_now`]。
    now: bool,
    retry: Retry,
    /// 上次带给模型的几样事实。
    facts: [String; prompt::FACTS],
    /// 模型看得到的历史里，教学讲过哪几样，见 [`prompt::GUIDE`]。
    taught: u8,
    /// 模型看得到的历史里带着的记忆、技能的列表是哪一份（[`super::memory::print`]），没有带过的是 0；带的记忆在检查点里，下一回合要再读一遍看变了没有；读好了、还没有
    /// 写进日志的那两份。
    told: [u64; 2],
    stale: bool,
    shelf: memo::Shelf,
    /// 标题，写法见 [`Meta::title`]。
    preview: String,
    /// 见 [`Meta::updated`]；还没有说过话的是新开的时刻。
    moved: u64,
    /// 换过模型：日志有几行时（加一）、检查点和看图是怎样时算过，那时照本地历史估的用量（见 [`Core::reckon`]）。0 是没有换过，或者新的已经报过了；
    /// `u32::MAX` 是还没有算。
    stray: std::cell::Cell<(u32, u32, u64)>,
    /// 用掉了多少，写 `meta.json` 以前接着加上新的几行。
    paid: log::Paid,
    /// 见 [`Meta::rest`]、[`Meta::cut`]；全部功能的不记预设。
    rest: String,
    cut: usize,
    /// 关了哪几样（见 [`preset::off`]）。模型硬要调用关掉的工具也不执行。
    off: u32,
    /// 索引里的长度照谁数的；和现在这一家不一样的，发请求以前重数（[`Core::recount`]）。
    how: api::How,
    /// 这一回合里连着几条回答写到了输出上限。
    full: u8,
    /// 这一回合里请默认多模态模型看图看到了哪里，见 [`sight::mark`]：没有看成的不再试。
    eyed: u32,
    /// 这一回合里有一行没写成（[`refresh`] 看出来的）：到发下一次请求、停下的时候报出来。
    fault: bool,
    /// 挂着的 `schedule_wakeup`、`/loop`（一个会话至多一个，定时器是事件循环里的 `K_WAKE`）、这一次运行里挂过几次；日志里可能还有
    /// 模型以为在等的（见 [`awaited`]）。
    wake: Option<Wake>,
    woken: u32,
    awaits: bool,
    /// 人停了它，还没有记进日志，见 [`Core::unwake`]。
    unwoken: bool,
    /// 撤回的那一行写进了文件没有，还不知道，见 [`Core::unkept`]。
    recant: bool,
    /// 别处交进来、还没进日志的话。
    notes: Vec<Note>,
    /// 用过的最大的后台命令编号（这一次运行里的）。
    jobs: u32,
    /// 头在这一回合结束后就退出：挂不了 `schedule_wakeup`，不能在后台跑命令。里面是一回合至多请求几次，0 是不限。
    single: Option<u32>,
    /// 见 [`Session::nap`]。
    nap: u64,
    /// 会话目录里的套接字；还没有写过日志的、不留在硬盘上的是 0。
    ear: sys::Fd,
    /// 收件目录，有过信才有，见 [`super::door`]。
    door: Option<Arc<Door>>,
    /// 会话间的消息转到第几手了，见 [`mail`]。
    hops: u32,
    /// 是一个子代理的会话，见 [`kids`]。
    sub: bool,
    /// 人打开过：它是子代理的，做完了也不放开。
    opened: bool,
    /// 有人给它发信才在这里打开的，人还没有在这里打开过，见 [`Core::welcome`]。
    called: bool,
    /// 见 [`Meta::unseen`]。
    unseen: u8,
    /// 上次告诉别的窗口它怎么样了，见 [`Core::publish`]；没有说过的是 0。
    aired: u8,
}

impl Session {
    /// 只在日志里记一行给模型看的：不带那几样事实，也不开回合。写不成的不管。
    #[lean]
    fn jot(&mut self, pen: &mut log::Pen, text: &str, tail: &str) {
        let _ = self.log.append(pen, &mut meter(), &mut #[cold] |o| log::user_with(o, "", text, None, &[tail]));
    }

    /// 排着的循环的话都不交了，人开循环的那一句也是。
    #[lean]
    fn unloop(&mut self) {
        self.notes.retain(#[cold] |n| !n.looped() && !n.tail.starts_with(TYPED));
    }

    /// 会话有过动静了：在最近用过的里面排到最前面（见 [`recent`]），交给写盘的线程。子代理的、不留在硬盘上的不记。
    #[inline(never)]
    fn stir(&mut self, top: &Arc<Mutex<recent::Top>>) {
        self.moved = fmt::now_ms();
        if !self.sub && !self.dir.as_os_str().is_empty() {
            recent::note(top, &self.dir, self.moved, false);
        }
    }

    /// 正在跑的命令交给看门的，见 [`sys::Child::guard`]；没有在跑的不用交。
    #[cold]
    fn guard(&mut self, line: &Arc<guard::Line>) -> bool {
        let St::Tool(run) = &mut self.st else { return true };
        run.sh.as_mut().is_none_or(#[cold] |sh| sh.guard(line, true))
    }

    #[boot]
    fn new(id: &str, dir: PathBuf, cwd: PathBuf, preview: String, log: Log, st: St) -> Session {
        Session {
            mine: None,
            own: None,
            effort: String::new(),
            cap: 0,
            due: 0,
            gone: String::new(),
            kept: None,
            id: id.into(),
            dir,
            cwd,
            log,
            fold: None,
            face: (0, 0),
            broke: false,
            gist: None,
            flops: 0,
            dud: false,
            fresh: false,
            over: false,
            flat: 0,
            scant: 0,
            tried: 0,
            missed: 0,
            stays: 0,
            stray: Default::default(),
            hand: None,
            st,
            pending: Vec::new(),
            back: Vec::new(),
            unsaved: Vec::new(),
            cancel: false,
            now: false,
            retry: Retry::default(),
            facts: Default::default(),
            taught: 0,
            told: [0; 2],
            stale: false,
            shelf: Default::default(),
            preview,
            moved: fmt::now_ms(),
            paid: log::Paid::default(),
            rest: String::new(),
            cut: 0,
            off: 0,
            how: api::How::default(),
            full: 0,
            eyed: 0,
            fault: false,
            wake: None,
            woken: 0,
            awaits: false,
            unwoken: false,
            recant: false,
            notes: Vec::new(),
            jobs: 0,
            single: None,
            nap: 0,
            door: None,
            ear: 0,
            hops: 0,
            sub: false,
            opened: false,
            called: false,
            unseen: 0,
            aired: 0,
        }
    }

    /// 这个会话照哪一份配置：`c` 是整个进程的。
    #[inline]
    fn conf<'a>(&'a self, c: &'a Conf) -> &'a Conf {
        self.mine.unwrap_or(c)
    }

    /// 只照 `mine` 这一份办，还没有选过模型的就用它写的那个。
    #[lean]
    fn heed(&mut self, mine: &'static Conf) {
        self.own.get_or_insert_with(#[cold] || mine.route.clone());
        self.how = mine.route.how();
        self.mine = Some(mine);
    }

    /// 这个会话用哪一家的哪个模型。
    fn route<'a>(&'a self, c: &'a Conf) -> &'a Rc<Route> {
        self.own.as_ref().unwrap_or(&c.route)
    }

    /// 要读的还在硬盘上，过几毫秒再来：上一次有进展（`moved`）的马上，一直没有的从 1 毫秒起一次比一次久。
    fn nap(&mut self, moved: bool) -> u64 {
        self.nap = if moved { 0 } else { (self.nap * 2).clamp(1, NAP_MAX_MS) };
        self.nap
    }

    /// 请求里不带的几样，见 [`Session::off`]。不留在硬盘上的没有套接字，在 `shell` 里用的几件也就没有。
    fn shut(&self) -> u32 {
        self.off | if self.dir.as_os_str().is_empty() { preset::TYPED } else { 0 }
    }

    /// 教学（[`prompt::GUIDE`]）这时该讲哪几样：运行不了命令、预设里关了它的，一样都不讲；用不上的那一样不提。
    #[cold]
    fn lessons(&self) -> u8 {
        let off = self.barred();
        let on = |bits| (off & bits != bits) as u8;
        let all = on(preset::GUIDE) * on(preset::SHELL) * (self.single.is_none() as u8 * prompt::JOBS | on(preset::SUBAGENT) * prompt::AGENTS | on(preset::TYPED) * prompt::FIND);
        // 宿主自己的那一段讲的不一定是命令，运行不了命令的也讲。
        #[cfg(feature = "agent")]
        let all = all | on(preset::GUIDE) * !prompt::word(prompt::word::OWN).is_empty() as u8 * prompt::OWN;
        all
    }

    /// 说完这一轮就退出的：接一句 [`prompt::ONE_TURN`]。关了教学的、两件工具都关了的不说。
    #[cold]
    #[inline(never)]
    fn brief(&self, context: &mut String) {
        let on = |bits| self.off & bits != bits;
        if on(preset::GUIDE) && (on(preset::SHELL) || on(1 << preset::TOOL)) {
            context.push_str(prompt::ONE_TURN);
        }
    }

    /// 该讲的几样里还没有讲过的，接在这一句的事实后面。平常的会话头一句走一次，什么都没有关，不去碰少用的代码。
    fn teach(&mut self, context: &mut String) {
        let plain = !cfg!(feature = "agent") && self.shut() == 0 && self.rest.is_empty() && self.single.is_none() && opt::AGENT_DEPTH.get() > 0;
        let all = if plain { prompt::ALL_TAUGHT } else { self.lessons() };
        prompt::guide(all & !self.taught, context);
        self.taught |= all;
    }

    /// 没有回合在跑。`/compact` 只有等摘要的时候算在跑：别的几步一眨眼就过了。
    fn idle(&self) -> bool {
        matches!(self.st, St::Idle | St::Load(_)) || self.hand.is_some() && !matches!(self.st, St::Start)
    }

    /// 回合停下了：没有做完的，没送出去的话还给人。人打断是为了马上发的（[`Core::send_now`]），留着接着发；自己先停下的也不用再打断，不然打断的是由
    /// 它们开的下一轮。
    fn leave(&mut self, reason: &str) {
        let now = core::mem::take(&mut self.now);
        self.cancel &= !now;
        if !self.pending.is_empty() && (reason == "error" || !now && reason != "completed") {
            self.give_back();
        }
    }

    /// 记下还不知道写进了文件没有的一句，见 [`Session::unsaved`]。多数时候只有一句：不多留。
    #[inline(never)]
    fn owe(&mut self, at: usize, said: Said) {
        self.unsaved.reserve_exact(1);
        self.unsaved.push((at, said));
    }

    /// 人要停掉挂着的定时、循环，见 [`Core::unwake`]。
    #[cold]
    #[inline(never)]
    fn stilled(&mut self) {
        self.unwoken |= self.wake.is_some() || self.notes.iter().any(#[cold] |n| n.waking() && !n.quiet);
    }

    /// 等着的不送了，还给人。
    #[cold]
    fn give_back(&mut self) {
        self.pending.iter_mut().for_each(#[cold] |p| p.row = acp::UNSENT);
        self.back.append(&mut self.pending);
    }

    /// 排着的话里有要自己开回合的。
    fn roused(&self) -> bool {
        self.notes.iter().any(|n| !n.quiet)
    }
}

/// 会话的日志开不了，因为什么。
#[cold]
fn unborn(e: std::io::Error) -> &'static str {
    // 只有不留在硬盘上的会遇到：内核太老，或者被沙箱拦着。
    match e.raw_os_error() {
        Some(sys::ENOSYS | sys::EPERM) => apart!("cold", "cannot create a session: the system does not allow memfd_create"),
        _ => "cannot create a session",
    }
}

/// 要打开的会话不存在；要接着最近的，一个都没有。
pub const NO_SUCH: &str = "the session does not exist";
pub const NO_LAST: &str = "there is no session to continue";
/// 只写了编号的末尾几位，这样结尾的不止一个。
const MANY: &str = apart!("cold", "the id matches more than one session; write more of its digits");
/// 旧版在 2026.11 以前的一种存法：一段一个文件，没有 `log.jsonl`。不当成没有这个会话：照这个编号新开一个，两种日志就混在一起了。
const SEGMENTS: &str = apart!("cold", "the session is in an old format that is no longer supported");
/// 旧版的 `fork` 子代理：前面的对话不在它自己的日志里，只记着接到派它的会话的第几行（`fork`），撤回、压缩记的行号也都连着那几行数。
/// 照它自己的日志读，对话缺了前面，撤回过的又发出去。
const FORKED: &str = apart!("cold", "the forked subagent session of an older version cannot be opened");
/// 里面有旧版记的撤回，没有转换过，见 [`log::Log::step`]。
pub const UNDONE: &str = apart!("cold", "the session has undone turns that are not migrated from an older version");

/// 空着的一格写的编号。
const NOBODY: &str = "-";

/// 磁盘上的会话为什么开不了、删不了；`None` 是别的原因。
#[cold]
fn closed(e: std::io::ErrorKind) -> Option<&'static str> {
    match e {
        std::io::ErrorKind::WouldBlock => Some(ELSEWHERE),
        std::io::ErrorKind::NotFound => Some(NO_SUCH),
        std::io::ErrorKind::InvalidData => Some(UNDONE),
        _ => None,
    }
}

/// 过 `ms` 毫秒叫醒会话。已经要叫了的不改：人说的话、打断是马上叫的，不推迟；到点的话、后台命令的回报不提前等着的重试。
#[cold]
fn kick(lp: &mut Loop, i: usize, ms: u64) {
    if !lp.armed(K_KICK | i as u32) {
        lp.timer(ms, K_KICK | i as u32);
    }
}

pub struct Core {
    pub(super) conf: Conf,
    sessions: Vec<Session>,
    /// 在后台跑着的命令，照启动的先后。
    jobs: Vec<Job>,
    /// 写给看门的那一头，见 [`Core::guard`]。它们各拿着一份，最后一条收了就关上。
    line: Weak<guard::Line>,
    /// 共用的读缓冲（网络、子进程管道）。
    io: Vec<u8>,
    /// 正在往日志里写的那条记录还没交去写的一小块。
    pen: log::Pen,
    /// 共用的小缓冲：取跑着的命令最近的一截输出。
    rec: Vec<u8>,
    /// 流过来的一段字解掉转义放在这里。
    tmp: String,
    os: String,
    /// 用户身份给模型看的那一块，见 [`introduce`]。
    who: String,
    listing: Option<Arc<Listing>>,
    top: Arc<Mutex<recent::Top>>,
    prog: Option<shell::Prog>,
    /// 宿主自己的工具。
    #[cfg(feature = "agent")]
    pub(crate) kit: tools::kit::Kit,
    /// 一秒算多少毫秒（`schedule_wakeup` 用）：平常是 1000，测试里换小的，不用真等（见 [`wakeup::run`]）。
    second_ms: u64,
    /// 头没有输入框，打断时还没有写进日志的话没有地方还：写下来，照平常打断。只管等着读记忆、技能的那一句，它后面又说的、别的照旧用 [`Core::take_back`] 取。
    pub keeps: bool,
    /// 读不成的技能，见 [`Core::take_odd`]；没有读到过的是 `None`。
    odd: Option<String>,
    /// 取着的、没有取来的模型资料，一家一条。
    looks: Vec<Look>,
    /// 取完了，头还没有拿走的：出了什么错。后一个是上一次的。
    looked: Option<String>,
    lost: String,
    /// 哪个会话换了哪一样，正在写的默认（没有要写的是 `None`），最后一个是删的是不是默认的预设，或者改名字的时候说过话没有，照先后，见 [`Core::kept`]。
    saving: Vec<(SessionId, usize, Option<conf::Saving>, bool)>,
    /// 回答途中选的预设，等那个会话的这一轮结束再换（见 [`Core::set_preset`]）：一个会话至多一张，是不是先压缩。
    later: Vec<(SessionId, String, bool)>,
    /// 命令行上另外给的，等着下一个打开的会话取走，见 [`Core::choose`]。
    mine: Option<&'static Conf>,
    /// 正在删的会话，见 [`Core::erased`]。
    erasing: Vec<(String, erase::Erasing)>,
    /// 从会话的套接字连上来的几条，见 [`mail`]。
    callers: Vec<mail::Caller>,
    /// 这里的会话给关着的会话发信时，可以在这里打开它，和人打开一样（见 [`Core::welcome`]）；头要能让它在没有人看着的时候做完。
    pub hosts: bool,
    /// 这样打开好了的，头还没有取走，见 [`Core::called`]。
    called: Vec<SessionId>,
    /// 正看着会话列表的，听别的窗口说它们那边怎么样了，见 [`Core::listen_in`]；后一格是登记在循环里的描述符，还没有的是 0。
    eye: Option<(Arc<Watch>, sys::Fd)>,
    /// 听到了、还没有取走的：编号，怎么样了（不是 [`Live::Idle`]、[`Live::Busy`]），[`Meta::unseen`]。编号是空的：可能漏了几句。
    pub news: Vec<(String, Live, u8)>,
    /// 通往帮手的连接，见 [`Core::assist`]；没有人用过的没有。
    aide: Option<sys::Pipe>,
    /// 上层带来的，哪几个会话手上有，见 [`Core::carry`]；平常是空的。跟着会话收走，`Core` 没了的时候不另收：程序正在退出，
    /// 收它的代码会落在平常的那一段里。
    given: core::mem::ManuallyDrop<Vec<aide::Given>>,
    /// 开着的子代理，先派的在前，见 [`kids`]。
    kids: Vec<Kid>,
    /// 人正看着的、正要换过去的会话，见 [`Core::hold`]。
    held: [u32; 2],
    /// 手机上切进去看着的几个子代理的会话，见 [`Core::watch`]。
    viewed: Vec<u32>,
    /// 人在哪个会话那时列着的几行里选，不在选是 `u32::MAX`，见 [`Core::picking`]。
    picking: u32,
    /// 最近一次算的图各多长，见 [`Core::drawn`]。放在 [`Session`] 里的话，别处的代码都要变长。
    drawn: std::cell::Cell<Option<Box<Drawn>>>,
    /// 系统信任哪些根证书，全部会话共用一份。
    trust: Trust,
}

type Sink<'a> = &'a mut dyn FnMut(SessionId, &Update);

/// 没有人要看的更新。各处写一个空的闭包的话，一处多一张表。
#[cold]
fn hush(_: SessionId, _: &Update) {}

/// 没有开成回合的，只报为什么。固定的字直接写进 `Update` 会成为一个 88 字节、带着地址的常量，一处一个（见 `DESIGN.md` 的「加字、加表的时候」）。
#[lean]
fn refuse(i: usize, why: &str, sink: Sink) {
    sink(SessionId(i as u32), &Update::TurnEnd { stop: StopReason::EndTurn, error: Some(why) });
}

/// 几张图（`Said::images`）后面再接几张。
fn also(out: &mut String, more: &str) {
    let sep = if out.is_empty() || more.is_empty() { "" } else { "," };
    fmt::put(out, &[sep, more]);
}

/// 等着的几句接成一句。
#[lean]
fn joined(all: Vec<Said>) -> Said {
    let mut out = Said::default();
    all.into_iter().for_each(|s| out.add(s));
    out
}

impl Said {
    /// 连着说的几句接在一起，中间隔一个空行。命令（`bang` 的、开循环的）不能接：接上就成了别的意思。
    #[lean]
    pub fn add(&mut self, more: Said) {
        if self.text.is_empty() {
            return *self = more;
        }
        if !more.text.is_empty() {
            self.text.push_str("\n\n");
        }
        let at = self.text.len();
        self.text.push_str(&more.text);
        self.pasted.extend(more.pasted.iter().map(|p| (p.0 + at, p.1 + at, p.2)));
        also(&mut self.images, &more.images);
    }

    /// 日志里多记的几格：贴的图、贴的几段（形状和旧版的一样，块上写的字只有文件的才记：贴的字有几行，照界面的语言现写）。
    fn tail(&self) -> String {
        if self.pasted.is_empty() && self.images.is_empty() { String::new() } else { self.more() }
    }

    #[cold]
    #[inline(never)]
    fn more(&self) -> String {
        let mut out = String::new();
        if !self.images.is_empty() {
            fmt::put(&mut out, &[IMAGES, &self.images, "]"]);
        }
        for (i, &(from, to, kind)) in self.pasted.iter().enumerate() {
            out.push_str(if i == 0 { PASTED } else { "," });
            out.push_str(&tools::fill("{\"from\":%,\"to\":%", &[tools::Arg::N(from as u64), tools::Arg::N(to as u64)]));
            if kind != acp::WORDS {
                let label = fmt::chip(self.text.get(from..to).unwrap_or(""), kind == acp::FOLDER);
                out.push_str(&tools::fill("%@\"", &[tools::Arg::S(LABEL), tools::Arg::S(&label)]));
            }
            out.push('}');
        }
        if !self.pasted.is_empty() {
            out.push(']');
        }
        out
    }

    /// 从日志里的一句读回来：`tail` 是那一行多记的几格。另记着人敲的是什么的，用人敲的。
    fn of(text: String, tail: &str) -> Said {
        if tail.is_empty() { Said { text, ..Said::default() } } else { Said::read(text, tail) }
    }

    #[cold]
    #[inline(never)]
    fn read(text: String, tail: &str) -> Said {
        let bang = tail.starts_with(SHELL);
        let text = if bang || tail.starts_with(TYPED) { typed(tail).unwrap_or(text) } else { text };
        let mut said = Said { text, bang, ..Said::default() };
        if bang {
            return said;
        }
        for p in tail.split("\"from\":").skip(1) {
            let mut n = p.split(|c: char| !c.is_ascii_digit()).filter_map(fmt::parse_u64);
            if let (Some(from), Some(to)) = (n.next(), n.next()) {
                let (from, to) = (from as usize, to as usize);
                let kind = if p.contains(LABEL) { labeled(p, said.text.get(from..to)) } else { acp::WORDS };
                said.pasted.push((from, to, kind));
            }
        }
        if tail.starts_with(IMAGES) {
            said.images = listed(tail);
        }
        said
    }
}

/// 块上写的字也记着的一段（日志里是 `p`，内容是 `said`）是什么。旧版的每一段都记着：内容是路径的才是文件。
#[cold]
#[inline(never)]
fn labeled(p: &str, said: Option<&str>) -> u8 {
    match said.filter(#[cold] |s| fmt::unquoted(s).starts_with('/') && !s.contains('\n')) {
        Some(_) if p.contains("/]\"") => acp::FOLDER,
        Some(_) => acp::FILE,
        None => acp::WORDS,
    }
}

const PASTED: &str = ",\"pasted\":[";
/// 贴的一段后面接着的，块上写的字。
const LABEL: &str = ",\"label\":\"";
const IMAGES: &str = ",\"images\":[";
const TYPED: &str = ",\"typed\":";
const SHELL: &str = ",\"shell\":";

/// 人自己说的：`tail` 是空的、是贴的图和几段（[`IMAGES`]、[`PASTED`]），或者另记着人敲的是什么（[`TYPED`]，开循环的那一句；[`SHELL`]，自己运行的
/// 命令）。别的几种是 `job`、`woke`、`cut`。
fn human(tail: &str) -> bool {
    tail.is_empty() || [PASTED, IMAGES, TYPED, SHELL].iter().any(|k| tail.starts_with(k))
}

/// 人自己说的，而且他敲的就是交给模型的。
#[cold]
fn verbatim(tail: &str) -> bool {
    human(tail) && !tail.starts_with(TYPED) && !tail.starts_with(SHELL)
}

/// 交给模型的和人敲的不一样的那一句，人敲的是什么。
#[lean]
fn typed(tail: &str) -> Option<String> {
    let (whole, mut said) = (tools::join(&["{\"k\":0", tail, "}"]), String::new());
    json::get(&whole, &["typed"]).or_else(|| json::get(&whole, &["shell"]))?.unescape_into(&mut said).then_some(said)
}

/// [`Said::tail`] 开头的几张图。
#[cold]
#[inline(never)]
fn listed(tail: &str) -> String {
    let whole = tools::join(&["{", &tail[1..], "}"]);
    let all = json::root(&whole).and_then(|v| v.child("images"));
    all.and_then(|v| v.0.strip_prefix('[')?.strip_suffix(']')).unwrap_or_default().into()
}

impl Note {
    /// 后台命令的回报的话，是第几条命令的。
    #[lean]
    fn job(&self) -> Option<u32> {
        fmt::parse_u64(self.tail.strip_prefix(",\"job\":\"j")?.split('"').next()?).map(|n| n as u32)
    }

    /// 定时触发、循环的：到了点的一次，或者人开循环的那一句。
    #[cold]
    fn waking(&self) -> bool {
        self.tail.contains(wakeup::TAIL)
    }

    /// 其中循环的。
    #[cold]
    fn looped(&self) -> bool {
        self.tail.contains(wakeup::PACE)
    }

    /// 人开循环的那一句。
    #[cold]
    fn opens(&self) -> bool {
        self.tail.starts_with(TYPED) && self.waking()
    }

    /// 是别的会话发来的。
    #[cold]
    fn peer(&self) -> bool {
        self.tail.starts_with(",\"from\":") || self.tail.starts_with(",\"peer\":")
    }
}

/// 日志第 `i` 行那句话：文字，和它多记的几格（原文，见 [`log::user`]）。照这两样再写一遍，说的和原来的一样。
#[lean]
fn words(log: &Log, i: usize, io: &mut [u8]) -> Option<(String, String)> {
    // 文字只留一份：原文读出来就地解转义。
    let (mut text, mut tail, mut on) = (Vec::new(), Vec::new(), 0);
    log.scan(i, io, &mut #[cold] |sc, tok, used, _| {
        match on {
            1 => text.extend_from_slice(used),
            2 => tail.extend_from_slice(used),
            _ => {}
        }
        match (tok, sc.key()) {
            _ if sc.depth() != 1 => {}
            // 用的模型、哪一张预设，再写的时候照那时的写；子代理用掉的已经记在这一行了，撤掉也算，再写一遍就算了两次。
            (Tok::Value, b"k" | b"context" | b"at" | b"model" | b"preset" | b"spent") | (Tok::End, _) => on = 0,
            (Tok::Value, b"text") => on = 1,
            (Tok::Value, key) => {
                on = 2;
                [b",\"", key, b"\":"].iter().for_each(|s| tail.extend_from_slice(s));
            }
            _ => {}
        }
        true
    });
    Some((json::into_string(text)?, String::from_utf8(tail).ok()?))
}

fn call_id(line: u32, id: &str, out: &mut String) {
    out.clear();
    fmt::num(line as u64, out);
    out.push('/');
    out.push_str(id);
}

/// 会话里的一条后台命令（见 [`Core::jobs`]）。
#[derive(Clone, Copy)]
pub struct JobAt {
    /// 编号；启动它的那个工具结果在日志第几行。
    pub n: u32,
    pub line: u32,
    /// 还在跑的是什么时候开始的（`fmt::mono_ms`）；结束了的，它的回报排第几（越大越晚）：日志第几行，还没进日志的接着往后数。
    pub since: Option<u64>,
    pub report: usize,
}

/// 日志第 `line` 行那条回答的第 `k` 个调用的参数（解掉转义的）；读不到就是空的。
#[lean]
fn call_args(log: &Log, line: usize, k: usize, io: &mut [u8]) -> String {
    // 读到的原文；在 `calls` 的数组里；走到第几个调用；正在抄。
    let (mut raw, mut list, mut n, mut on) = (Vec::new(), false, 0, false);
    if line < log.len() {
        log.scan(line, io, &mut #[cold] |sc, tok, used, first| {
            match (tok, sc.depth()) {
                _ if on => {
                    raw.extend_from_slice(used);
                    return !(tok == Tok::End && sc.depth() == 3);
                }
                (Tok::Value, 1) => list = sc.key() == b"calls" && first == b'[',
                (Tok::Value, 2) if list => n += 1,
                (Tok::Value, 3) if list => on = n == k + 1 && sc.key() == b"args",
                _ => {}
            }
            true
        });
    }
    json::into_string(raw).unwrap_or_default()
}

fn tool_kind(name: &str) -> ToolKind {
    match name {
        "shell" => ToolKind::Execute,
        "view" => ToolKind::Read,
        _ => ToolKind::Other,
    }
}

/// 调用 `c` 的参数（已经进了日志），从这里起只留一份：收来的原文就地解掉转义，报出去，再整个交给工具。
#[inline(always)] // 多一次调用，平常的代码就变大
fn opened(c: &mut Call) -> String {
    let mut args = core::mem::take(&mut c.args);
    let n = json::unescape_in(&mut args);
    args.truncate(n);
    String::from_utf8(args).unwrap_or_default()
}

/// 「这个调用马上要跑」的那一条更新：显示名称和完整的参数（`args`，解掉转义的）。`id`、`title` 是借来的缓冲，
/// 回来时里面是这个调用的。
fn announce(sid: SessionId, line: u32, c: &Call, args: &str, id: &mut String, title: &mut String, sink: Sink) {
    call_id(line, &c.id, id);
    tools::title(args, title);
    if title.is_empty() {
        title.push_str(&c.name);
    }
    sink(sid, &Update::ToolCallUpdate { id, status: ToolStatus::InProgress, title: Some(title), raw_input: Some(args), delta: None, text: None });
}

/// 索引里的长度照「模型看不了图」数；看得了的，带图的那几行拼请求时另数。人的话、结束的记录，几种接口都一样长；别的照 [`Session::how`] 数。
fn meter() -> api::Enc {
    api::Enc::meter(false)
}

/// 会话 `s` 用预设 `raw`。
#[lean]
fn keep(s: &mut Session, raw: &str) {
    let mut cell = tools::join(&[meta::PRESET, raw]);
    // 它也写进日志，一条记录只有一行：别的程序把 `meta.json` 排成几行的，换行去掉。
    cell.retain(|c| c != '\n' && c != '\r');
    if json::get(raw, &["name"]).is_some_and(|n| n.as_str_raw() == Some(preset::FULL)) {
        cell.clear();
    }
    s.off = preset::off(raw);
    s.rest = tools::join(&[&cell, s.rest.get(s.cut..).unwrap_or_default()]);
    s.cut = cell.len();
    // 检查点里有一段照能不能运行命令写（见 [`Fold::sealed`]）：重新数它有多长。
    s.fold.iter_mut().for_each(|f| f.len = list::UNKNOWN);
}

/// 第 `i` 行 `key` 那一格的字；没有的是空的。不内联：几处各抄一份。
#[cold]
#[inline(never)]
fn cell(log: &Log, i: usize, key: &str, io: &mut [u8]) -> String {
    let mut raw = Vec::new();
    log.value(i, key, io, &mut raw);
    json::into_string(raw).unwrap_or_default()
}

/// 请求里排在对话前面的那几样，配置决定的（系统提示，工具说明里写着的几个数）算成一个数：读一次配置算一次，变没变只比它。
#[boot]
fn front(system: &str) -> u64 {
    system.bytes().map(u64::from).chain(prompt::told().map(u64::from)).fold(0xcbf2_9ce4_8422_2325, |h, n| (h ^ n).wrapping_mul(0x0100_0000_01b3))
}

/// 用户身份给模型看的那一块：读一次配置拼一次，拼好了那三项就不留了。没有填的不去拼，拼的代码平常不载入。
#[boot]
fn introduce(c: &mut Conf) -> String {
    c.front = front(&c.system);
    if c.user.iter().all(|v| v.is_empty()) { String::new() } else { prompt::user(&core::mem::take(&mut c.user)) }
}

/// 「上次带过的事实」里 `want` 的几样（一样一位）照日志从第 `from` 行起、第 `to` 行以前重找。索引里记着哪一句带了哪几样，一样只读最后
/// 带着它的那一句。从头找的，日志里没有的就是没带过；不从头找的，没有的照旧。压缩换掉的几行里的，模型只看得到压缩那一行抄下来的
/// （旧版写的没有抄，都要重新带）。教学是哪一行说的都算，几样找齐了为止。记忆、技能的列表和用户身份记在一起（[`prompt::MEMORY`]），交回找到的
/// 那两份原文；记忆里写着的文件夹不在现在的数据目录里的（数据搬过家）不算带过。
#[lean]
fn recall_facts(s: &mut Session, from: usize, to: usize, mut want: u16, io: &mut [u8]) -> memo::Shelf {
    let Session { log, facts, taught, told, stale, dir, .. } = s;
    let mut guide = want & 1;
    #[cfg(feature = "agent")]
    let mut own = true;
    if from == 0 && guide > 0 {
        *taught = 0;
    }
    // 还没有找到的两份。
    let (mut lost, mut found) = ([want & 1 << prompt::USER; 2], memo::Shelf::default());
    if from == 0 && lost[0] > 0 {
        (*told, *stale) = ([0; 2], false);
    }
    let old = log.entries()[..to].iter().rposition(|e| e.kind == log::COMPACT).filter(|_| from == 0).and_then(|at| Fold::at(log, at));
    for i in (0..prompt::FACTS).filter(|i| from == 0 && want >> i & 1 == 1) {
        facts[i].clear();
    }
    let said = (old.map_or(from, |o| o.upto as usize)..to).rev().filter(|&i| log.entries()[i].kind == log::USER);
    for i in said.chain(old.map(|o| o.at as usize)) {
        let e = &log.entries()[i];
        if e.n & (want | guide | lost[0] | lost[1]) == 0 {
            continue;
        }
        let mut got = 0;
        prompt::seen(&cell(log, i, "context", io), &mut #[cold] |k, line| {
            if k == prompt::GUIDE {
                // 宿主自己的那一段照最后说的那一份：换过又换回来的，要再讲一遍。
                #[cfg(feature = "agent")]
                if guide > 0 && line.starts_with(prompt::OWN_OPEN) {
                    if !core::mem::take(&mut own) {
                        return;
                    }
                    *taught &= !prompt::OWN;
                }
                *taught |= if guide > 0 { prompt::taught(line) } else { 0 };
            } else if k >= prompt::MEMORY {
                let k = (k > prompt::MEMORY) as usize;
                if core::mem::take(&mut lost[k]) > 0 {
                    (found[k], told[k]) = memo::had(k, line, dir);
                    // 记忆在检查点里的，压缩以后还没有再看过。
                    *stale |= k == 0 && old.is_some_and(|o| o.at as usize == i);
                }
            } else if want >> k & 1 == 1 {
                facts[k] = line.into();
                got |= 1 << k;
            }
        });
        want &= !got;
        if *taught == prompt::ALL_TAUGHT {
            guide = 0;
        }
    }
    found
}

/// 上一回在后台跑着的命令跟着程序没了：没有回报的各补一条，跟着下一次请求走（那时才写进日志）。
/// 不内联：并进 [`scan`] 里要多一百多字节。
#[cold]
#[inline(never)]
fn recall_jobs(s: &mut Session, io: &mut [u8]) {
    // 启动、回报各有几条（撤掉的不算）：对得上就一行都不用读。
    let from = s.log.own();
    let of = |kind| s.log.entries()[from..].iter().filter(move |e| e.kind == kind && e.flags & log::JOB != 0);
    // 接着往下编号。不看文件：早的几个可能已经删掉了（[`jobs::trim`]）。分叉以前的那几个号也不再用：对话里还说着它们。
    s.jobs = s.log.entries().iter().rfind(|e| e.kind == log::TOOL && e.flags & log::JOB != 0).map_or(0, |e| e.n as u32);
    if from > 0 {
        s.jobs = s.log.entries()[..from].iter().filter_map(#[cold] |e| e.agent()).fold(s.jobs, u32::max);
    }
    let on = awaited(&s.log);
    s.awaits = on.is_some();
    // 人停的，算这一次运行里挂过：告诉模型的是停了，不是断了，编号也接着往下。
    if let Some((id, _)) = on && unwoken(&s.log, id) {
        s.woken = id as u32;
    }
    let mut again = 0;
    // 派过子代理的，一个能报好几次：数不出来，都看一遍。
    let sent = s.log.entries()[from..].iter().any(|e| e.agent().is_some());
    // 最近一次派出去（又叫起来）的那一行撤掉了的几个。日志里一次一行、接着是它的一份报告，所以后面撤掉的报告说的就是那一次，不再给一遍。
    let mut void: Vec<u32> = Vec::new();
    for i in from..if sent || of(log::TOOL).count() > of(log::USER).count() { s.log.len() } else { from } {
        let e = &s.log.entries()[i];
        let (kind, flags) = (e.kind, e.flags);
        void.extend(e.unsent());
        if let Some(n) = e.agent() {
            void.retain(|&x| x != n);
            s.jobs = s.jobs.max(n);
            let note = kids::lost(&s.log, i, n, io);
            s.notes.push(note);
            continue;
        }
        if flags & log::JOB == 0 {
            continue;
        }
        // 回报，撤掉了的也在内（人那一边的行都带着这一位）。
        if flags & log::WOKE != 0 {
            let Some((text, tail)) = words(&s.log, i, io) else { continue };
            let note = Note { words: Words::Here(text), tail, quiet: true, kept: true };
            // 说的是还没有做完的那一份，不算报过。
            if kids::unfinished(&note.tail) || kind != log::USER && kids::told(&note.tail) && note.job().is_some_and(|n| void.contains(&n)) {
                continue;
            }
            // 补的排在后面，撤掉了再给一遍的排在前面：先换掉补的。
            if let Some(k) = s.notes.iter().rposition(|n| n.job() == note.job()) {
                s.notes.remove(k);
                again -= (k < again) as usize;
                // 撤掉了的回报再给一遍，排在前面，同 [`Core::undo`]。
                if kind != log::USER {
                    s.notes.insert(again, note);
                    again += 1;
                }
            }
            continue;
        }
        if kind != log::TOOL {
            continue;
        }
        s.jobs = s.jobs.max(s.log.entries()[i].n as u32);
        let (mut raw, mut at) = (Vec::new(), 0);
        for key in ["job", "title"] {
            at = raw.len();
            s.log.value(i, key, io, &mut raw);
        }
        let (id, title) = core::str::from_utf8(&raw).unwrap_or_default().split_at_checked(at).unwrap_or_default();
        let (text, tail) = jobs::aborted(id, title);
        s.notes.push(Note { words: Words::Here(text), tail, quiet: true, kept: true });
    }
}

/// 往下扫一块日志，带过的事实跟着找；扫完了，会话空闲下来。没扫完的交回过几毫秒再来（见 [`Session::nap`]）。
#[cold]
#[inline(never)]
fn scan(s: &mut Session, c: &Conf, io: &mut [u8], pen: &mut log::Pen) -> std::io::Result<Option<u64>> {
    let St::Load(m) = &mut s.st else { return Ok(None) };
    let (from, rev) = (s.log.len(), s.log.rev());
    let again = s.log.step(&mut **m);
    // 出了错的，扫到的几行也已经在索引里了，下一次接着扫不会再看它们。这一块里有压缩的，前几块找到的可能换掉了，从头找。
    let on = s.log.rev() == rev && s.log.entries()[from..].iter().all(|e| e.kind != log::COMPACT);
    recall_facts(s, if on { from } else { 0 }, s.log.len(), prompt::ALL_FACTS, io);
    let again = again?;
    // 记着的行数比扫到的多，是还没有扫到那里：等扫过了再接着加，不然当成日志短了，从头加一遍，以前的几行也都要读。
    if again.is_none() || s.paid.rows as usize <= s.log.len() {
        s.paid.catch_up(&s.log, io);
    }
    if again.is_none() {
        // 一行也没有、`meta.json` 也读不懂的（断电以后两个文件都是空的）：原来有没有工具已经认不出来，不当成会话。
        if s.log.len() == 0 && s.cwd.as_os_str().is_empty() {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        s.st = St::Idle;
        // 会话当中换过预设的照最后一次，不论 `meta.json` 怎么写；`meta.json` 没了的照日志头一行（见 `push_with`），会话不能因此有了工具。
        let lost = s.cwd.as_os_str().is_empty();
        if let Some(i) = s.log.entries().iter().rposition(|e| (e.kind, e.n) == (log::OTHER, log::PRESET)).or(lost.then_some(0)) {
            let mut raw = Vec::new();
            if s.log.value(i, "preset", io, &mut raw) {
                keep(s, core::str::from_utf8(&raw).unwrap_or_default());
            }
        }
        // `meta.json` 缺了、读不懂的，照日志补。日志里也没有工作目录的，用程序现在的。
        if lost {
            // 压缩换掉的几行里的也算。
            let at = s.log.entries().iter().rposition(|e| e.kind == log::USER && e.n >> prompt::ENV & 1 == 1);
            let told = at.map(|i| cell(&s.log, i, "context", io)).unwrap_or_default();
            s.cwd = prompt::cwd(&told).map(PathBuf::from).or_else(|| std::env::current_dir().ok()).unwrap_or_default();
        }
        if untitled(s) {
            s.preview += &meta::heading(&s.log, io);
        }
        // 平常的到不了这里：最后一行说的是定时没有了。
        if s.log.entries().last().is_some_and(|e| e.kind == log::USER && e.flags & (GONE | log::JOB) == GONE) {
            half_noted(s, pen);
        }
        recall_jobs(s, io);
        mail::recall(s, io);
        // 上一回没走完程序就没了：补一条结束的记录。停下来又接着做的，一个字还没写就又没了：也补，下次不再自己接着做。
        let cut = s.log.halfway(io) || resume::halted(&s.log, io) == Some(true);
        if cut {
            let _ = s.log.append(pen, &mut meter(), &mut |o| log::end(o, "aborted", None));
        }
        pick::restore(s, s.mine.unwrap_or(c), io);
        if reported(&s.log, told(&s.log).1, &s.route(c).model).is_none() {
            s.stray.set((u32::MAX, 0, 0));
        }
        // 补上以后，从日志末尾看不出它断过了（见 [`meta::read`]）：它最后有过动静的时刻趁现在写下来，不然什么都没说就走的，列出来照的是断掉以前的那一轮。
        // 子代理的不排先后。
        if cut && !s.sub {
            write_meta(s, c);
        }
    }
    Ok(again.map(|moved| s.nap(moved)))
}

/// 写日志、拼请求之前调：日志被外面改过（或者没了）就照现在的文件重建索引，事实跟着重找。这一回合里有一行没写成的，
/// 记下来，回合要报错；空闲时才看出来的，只有上一回合最后的结束记录没写成的话不关下一句的事。
fn refresh(s: &mut Session, io: &mut [u8]) -> std::io::Result<()> {
    let out = s.log.out();
    let synced = s.log.sync(&mut api::Enc::by(&s.how));
    // 重建完了再问，问的是重建以前的那个：写盘线程随时会记下没写成，先问的话，问完才记下的那一次就没有人报了。
    if !matches!(synced, Ok(false)) && out.lost() && !matches!(s.st, St::Idle) {
        s.fault = true;
    }
    if synced? {
        // 没写进去的这时认下来：往后又写了别的行，光看行号就认不出来了。
        let n = s.log.len();
        s.unsaved.iter_mut().filter(|u| u.0 >= n).for_each(|u| (u.0, s.fault) = (usize::MAX, true));
        (s.fold, s.awaits, s.paid.rows) = (None, true, u32::MAX);
        s.stray.set((u32::MAX, 0, 0));
        recall_facts(s, 0, n, prompt::ALL_FACTS, io);
    }
    Ok(())
}

/// 这一条回答的思考带着，见 [`api::OWN`]。
#[cold]
fn own(e: &log::Entry) -> bool {
    e.kind == log::ASSISTANT && e.flags & api::OWN == api::OWN
}

/// 最近一次算过的图各多长、从第几行算起，是哪个会话的，那时的日志和接口（见 [`Core::drawn`]）；压完就扔，再问的只算留着的几张。
struct Drawn {
    id: String,
    key: [u32; 3],
    from: usize,
    all: Vec<(u32, u64)>,
}

/// 撤掉最近说的一句是为了什么：撤回；照原样再发一遍；看一眼它是什么，不撤；撤掉看过的那一句（日志的 [`Log::rev`]、第几行），连它以后别的回合。
#[derive(Clone, Copy)]
enum Take {
    Undo,
    Redo,
    Look,
    From((u32, u32)),
}

/// 日志里最近一次压缩，记在 [`Session::fold`]。认过的不再读：它写在第几行没变，就还是它。
fn folded(s: &mut Session) -> Option<Fold> {
    let at = s.log.entries().iter().rposition(|e| e.kind == log::COMPACT);
    if s.fold.as_ref().map(|f| f.at as usize) != at {
        (#[cold] || s.fold = at.and_then(|at| Fold::at(&s.log, at)).map(Box::new))();
    }
    s.fold.as_deref().copied()
}

/// 换掉前 `upto` 行、检查点长 `len` 的请求里，消息一共多少字节。不内联：两处各抄一遍。
#[lean]
fn size(s: &Session, upto: u32, len: u64) -> u64 {
    s.log.entries()[upto as usize..].iter().fold(len, |n, e| n + e.enc as u64)
}

/// 上下文占多少 token：最近一条报了用量的回答（它以后又压缩过的是那时估的），加上以后新写下的，照字节数估；新的从第几行起，里面像不像有带图的（[`DREW`]）。
fn told(log: &Log) -> (u64, usize) {
    // 从不报用量的，找过几条就不找了：每条都要读一次盘。
    let (mut more, mut tries, mut drew) = (0, 8, 0);
    for (i, e) in log.entries().iter().enumerate().rev() {
        if e.kind == log::COMPACT || e.kind == log::ASSISTANT && tries > 0 {
            tries -= 1;
            let n = count(&log.near(i, true), e.kind == log::COMPACT);
            // 没说完就断了的回答没有用量，再往前找。
            if n > 0 || e.kind == log::COMPACT {
                return (n + more / 4, i + 1 | drew);
            }
        }
        more += e.enc as u64;
        // 只看标志，多认几种没有关系：算的时候再认。
        if e.kind == log::TOOL && e.flags & log::PICTURE != 0 || e.kind == log::USER && e.n & log::PICTURED != 0 {
            drew = DREW;
        }
    }
    (more / 4, drew)
}

const DREW: usize = 1 << (usize::BITS - 1);

/// 第 `at` 行以前那一行（见 [`told`]）是 `model` 报的，交回它报的用量；压缩的，看那时用着哪个模型。回答没有写是哪个模型的，不算是它；压缩那一行没有写的，照旧
/// 信它。一条都没有的算是，交回 0。
#[lean]
fn reported(log: &Log, at: usize, model: &str) -> Option<u64> {
    let Some(i) = (at & !DREW).checked_sub(1) else { return Some(0) };
    let (row, folded) = (log.near(i, true), log.entries()[i].kind == log::COMPACT);
    let by = row.after(if folded { "\"for\":\"" } else { "\"model\":\"" });
    let own = by.map_or(folded, |by| by.get(model.len()) == Some(&b'"') && by.starts_with(model.as_bytes()));
    own.then(#[cold] || count(&row, folded))
}

/// 压缩、回答的那一行（末尾的一截）说的用量。压缩那一行里的 `usage` 是写摘要用掉的，不是上下文。
fn count(row: &log::Near, folded: bool) -> u64 {
    let read = |key| row.number(key).unwrap_or(0);
    if folded { read("\"after\":") } else { read("\"input\":") + read("\"output\":") }
}

/// 没有写成回答的请求：报了用量的单独记一行，会话的合计才不会少了它。
#[lean]
fn unsaid(s: &mut Session, used: &log::Usage, model: &str, pen: &mut log::Pen) {
    let used = bill(used, model);
    let row = ["{\"k\":\"spent\"", &used].concat();
    if !used.is_empty() && s.log.append(pen, &mut meter(), &mut #[cold] |o| log::whole(o, &row)).is_ok() {
        s.log.mark(log::EARLY);
    }
}

/// 这次请求用掉的，记进日志用。它是照 `asked` 发的，会话现在用的是 `now`：模型没有换过的照现在的价，发出去以后资料才取到的也就有价了。
fn paid(r: &Reply, asked: &Route, now: &Route) -> log::Usage {
    let mut u = log::Usage { input: r.input, output: r.output, cache_read: r.cache_read, cache_write: r.cache_write, ..Default::default() };
    u.cost = price::charge(if now.model == asked.model { &now.prices } else { &asked.prices }, &u, fmt::now_ms());
    u
}

/// 不是回答的一行里记的：用掉多少、用的是哪个模型，写成 `,"usage":{…},"model":"…"`；没有报用量的什么都不写。
#[lean]
fn bill(u: &log::Usage, model: &str) -> String {
    let mut out = Vec::new();
    if u.input + u.output > 0 {
        log::usage(u, &mut out);
        out.extend_from_slice(tools::fill(",\"model\":\"@\"", &[tools::Arg::S(model)]).as_bytes());
    }
    String::from_utf8(out).unwrap_or_default()
}

/// 窗口有 `window` 这么大的，用到多少 token 就自动压；不知道窗口有多大、写了不自动压的，没有这条线。
fn line(window: u64) -> u64 {
    match window * opt::LINE.get() as u64 / 100 {
        0 => u64::MAX,
        n => n,
    }
}

/// 给下一条回答留多少 token：窗口小的至多五分之一，不然刚说几句就算放不下。
fn spare(window: u64) -> u64 {
    (opt::SPARE_TOKENS.get() as u64).min(window / 5)
}

/// 窗口用了 `used` 以后还剩多少。用了多少有一截是估的，留一点余地。
fn left(window: u64, used: u64) -> u64 {
    window.saturating_sub(used + (window / 20).min(opt::MARGIN_TOKENS.get() as u64))
}

/// 请求里写的最大输出（0 是不写）：窗口剩下的放不下整份的，压到剩下的；剩下的连一条回答都放不下的照一条的写，放不放得下由对方说。
fn most(route: &Route, used: u64, window: u64) -> u32 {
    match route.max_tokens() {
        most if most > 0 && window > 0 => most.min(left(window, used).max(spare(window)) as u32),
        most => most,
    }
}

/// 对方说太长：记下它写的窗口。太长的可能只是写着的最大输出，压小了的交回真：原样再发一次，还太长才压缩。`route` 是发这一次用的，请求体有
/// `len` 个字节，上下文占 `used`，`cap` 见 [`Session::cap`]；`now` 是会话现在用的：发出去以后模型的资料取来了、重新读过配置的，已经另找了一份。
#[lean]
fn lower(c: &Conf, (route, now): (&Route, &Route), cap: u32, log: &Log, (len, used): (u64, u64), said: &[u8]) -> bool {
    let asked = most(route, used, route.size(cap)) as u64;
    // 它收下过比这还长的，不是真的；别的模型收下过的不算，往前找它自己最近报的一次：中间换过模型的，最后一条不是它的。
    let rows = (0..log.len()).rev().filter(#[cold] |&i| matches!(log.entries()[i].kind, log::ASSISTANT | log::COMPACT));
    let taken = rows.filter_map(#[cold] |i| reported(log, i + 1, &route.model)).find(#[cold] |&n| n > 0).unwrap_or(0);
    let (n, input) = Some(fault::limit(said)).filter(|l| l.0 as u64 > taken).unwrap_or_default();
    if n > 0 {
        // 学的是模型的，人设的不管。
        let was = route.size(0);
        // 比请求里不变的那一截（系统提示、工具说明）还小的，一句话都放不下：多半是中转站临时转给了别的模型，不记到以后去。
        let mut fixed = len.saturating_sub(log.entries().iter().map(|e| e.enc as u64).sum::<u64>()) / 4;
        // 索引里的长度没有算图：请求里有图的，也不是不变的那一截。
        if fixed >= n as u64 {
            let from = log.entries().iter().rposition(#[cold] |e| e.kind == log::COMPACT).and_then(#[cold] |at| Fold::at(log, at)).map_or(0, #[cold] |f| f.upto);
            fixed = fixed.saturating_sub(pics::weigh(log, from as usize, None).iter().map(#[cold] |p| p.1).sum::<u64>() / 4);
        }
        if !route.id().is_empty() && n as u64 > fixed && (was == 0 || (n as u64) < was) {
            learned::learn(c, &route.model, n as u64);
        }
        route.limit.set(n);
    }
    let window = route.size(cap);
    let room = if window > 0 { window } else { u64::MAX };
    let least = spare(room);
    // 没有写输入有多长的照估的算；算出来不比刚才小的写四分之一：一下子写到一条回答那么小，思考就写满了。
    let rest = left(room, if input > 0 { input as u64 } else { used }).max(least);
    let to = if input == 0 && rest >= asked { (asked / 4).max(least) } else { rest };
    // 压小过了还太长的、输入自己就放不下的，压小没有用。0 是不写，不是压小。
    let lower = (1..asked).contains(&to) && (n == 0 || input as u64 + least <= window);
    route.most.set(if lower { to as u32 } else { 0 });
    if now.model == route.model {
        (now.limit.set(route.limit.get()), now.most.set(route.most.get()));
    }
    lower
}

/// 模型调用了 `schedule_wakeup`，参数是 `args`：动会话的那一格（没有的见 [`wakeup::run`]）和事件循环的定时器。`tail` 是结果在日志那一行里多记的一格。
/// `log`、`notes` 是会话的：人刚停掉的（循环、它自己约的一次都是）、刚开的循环模型还不知道，它说的是原来的那个，照「没有了」答；不然停掉的
/// 又由它约起来，刚开的被它停掉。它约的一次到了点、还在排着的不算停掉。
#[lean]
fn schedule(args: &str, slot: Option<(&mut Option<Wake>, &mut u32)>, (log, notes): (&Log, &[Note]), second_ms: u64, (lp, token): (&mut Loop, u32), tail: &mut String) -> Outcome {
    let Some(args) = tools::object(args) else { return tools::not_an_object("schedule_wakeup") };
    let mut slot = slot;
    let off = slot.as_ref().is_some_and(|s| s.0.is_none()) && awaited(log).is_some_and(|w| w.1 || !notes.iter().any(Note::waking));
    if off || notes.iter().any(Note::opens) {
        return Outcome::Done(wakeup::none());
    }
    let (done, arm) = wakeup::run(args, slot.as_mut().map(|s| (&mut *s.0, &mut *s.1)), second_ms);
    match arm {
        wakeup::Arm::At(ms) => lp.timer_boot(ms, token),
        wakeup::Arm::Off => lp.timer_del(token),
        wakeup::Arm::Keep => return Outcome::Done(done),
    }
    *tail = slot.and_then(|s| s.0.as_ref()).map_or(wakeup::OFF_TAIL.into(), wakeup::tail);
    Outcome::Done(done)
}

/// 动了 `schedule_wakeup` 的一次调用（撤掉的不算）。
fn timed(e: &log::Entry) -> bool {
    e.kind == log::TOOL && e.flags & log::TIMED != 0
}

/// 人那一边的 `e` 里记的编号是不是 `n`。它在事实的上面，大得写不下的记的是 0（见 `api::Enc`）。
#[cold]
fn numbered(e: &log::Entry, n: u16) -> bool {
    n.checked_mul(1 << prompt::FACTS).unwrap_or(0) == e.n & !prompt::ALL_FACTS
}

/// 照模型看得到的日志还在等的那个 `schedule_wakeup`、循环：编号，是不是循环。后来没有停，没有告诉过它没了；约的一次，还得没有到过点。
#[cold]
#[inline(never)]
fn awaited(log: &Log) -> Option<(u16, bool)> {
    let mut on: Option<(u16, bool)> = None;
    for e in &log.entries()[log.own()..] {
        if timed(e) {
            // 循环里定的是它的下一次。
            on = (e.n > 0).then_some((e.n, on == Some((e.n, true))));
        } else if e.kind == log::USER && e.flags & log::LOOP != 0 {
            on = Some((e.n >> prompt::FACTS, true));
        } else if e.kind == log::USER && e.flags & (log::WOKE | log::JOB) == log::WOKE {
            let over = |&(n, looped): &(u16, bool)| (e.flags & log::GONE != 0 || !looped) && numbered(e, n);
            on = on.filter(|w| !over(w));
        }
    }
    on
}

/// 等着的 `id` 是人停的：约它以后有一行说停了、又撤掉了的，见 [`Core::unwake`]。
#[lean]
fn unwoken(log: &Log, id: u16) -> bool {
    let e = log.entries();
    let its = wakeup::gone(id as u32, true, false).1;
    for (i, e) in e.iter().enumerate().rev() {
        if timed(e) || e.kind == log::USER && e.flags & log::LOOP != 0 {
            break;
        }
        // 撤掉的行在索引里都成了不算数的，那几位别的行也用：看写着什么。这一行很短，都在开头这一截里。
        if e.kind == log::OTHER && e.flags & GONE == GONE && log.near(i, false).after(&its).is_some() {
            return true;
        }
    }
    false
}

/// 说定时、循环没有了的那一行有的两位。
const GONE: u8 = log::WOKE | log::GONE;

/// 记下人停了定时的那一行写了，还没有撤掉，程序就没了（见 [`Core::unwake`]）：撤掉它，不然看着像又开了一轮。交给模型的那一行（[`Core::missed`]）
/// 总在一轮里，不是它。
#[lean]
fn half_noted(s: &mut Session, pen: &mut log::Pen) {
    let Some((_, e)) = s.log.entries().split_last() else { return };
    let before = e.iter().rfind(#[cold] |e| !matches!(e.kind, log::OTHER | log::BAD | log::COMPACT));
    if before.is_some_and(#[cold] |e| e.kind == log::END && e.n != prompt::RESTARTED) {
        let _ = s.log.withdraw(s.log.len() - 1, pen, &mut meter());
    }
}

/// 标题里没有第一句话的那一段。
fn untitled(s: &Session) -> bool {
    matches!(s.preview.as_bytes().last(), None | Some(b'\n'))
}

fn write_meta(s: &mut Session, c: &Conf) {
    if s.dir.as_os_str().is_empty() {
        return;
    }
    // 头一句撤掉了、没写成的，标题里又没有它了；人起的名字留着。
    if !s.log.entries().iter().any(|e| e.kind == log::USER) {
        s.preview.truncate(s.preview.find('\n').map_or(0, |i| i + 1));
    }
    disk::replace(s.dir.join("meta.json"), stored(s, c), false);
}

/// 会话的 `meta.json` 现在该写什么。
#[optimize(size)]
#[inline(never)]
fn stored(s: &mut Session, c: &Conf) -> Vec<u8> {
    let mut rest = s.rest.clone().into_bytes();
    s.paid.count(&s.log);
    s.paid.put(&mut rest);
    // 上一轮是退出时停下的，还没有接着做：记一笔，列出来看得出它没有做完。子代理的不自己接着做，不记。
    // 平常的一轮只看最后一条结束行，不走到 `halted`：它在少用的那一段里。
    if !s.sub && s.log.entries().iter().rfind(|e| e.kind == log::END).is_some_and(|e| e.n == prompt::RESTARTED) && resume::halted(&s.log, &mut [0; 256]) == Some(false) {
        rest.extend_from_slice(b",\"halted\":");
        fmt::u64(s.log.size(), &mut rest);
    }
    if s.unseen > 0 {
        rest.extend_from_slice(b",\"unseen\":");
        fmt::u64(s.unseen as u64, &mut rest);
    }
    // 选着一档的写那一档，不写它这时填着的模型；这一次点名用别的，写原来的。
    let r = s.route(c);
    let model = s.gone.strip_prefix('=').unwrap_or(if r.tier > 0 { r.reference() } else { &r.model });
    meta::text(&s.id, &s.cwd, model, &s.preview, s.moved, &s.log, core::str::from_utf8(&rest).unwrap_or_default())
}

/// 等一条连接。排着要写的太多了，先不收（要发的照常发）：写盘线程办完一段再看（[`Core::landed`]）。
fn watch(token: u32, conn: &Conn, lp: &mut Loop) {
    let hold = if disk::full() { ev::READ } else { 0 };
    lp.set(conn.fd(), token, conn.interest() & !hold);
}

/// 连上 `route` 的模型服务，排好请求头：是会话 `id` 的请求，请求体有 `len` 个字节；`most` 是里面写的最大输出，和会话的 [`Session::cap`]。`kept` 是留着的连接，还能用就
/// 用它。没成的交回为什么、再试是不是也没有用。
#[optimize(size)]
fn dial(route: &Route, id: &str, len: u64, most: (u32, u32), kept: Option<Box<Conn>>, trust: Trust, io: &mut [u8]) -> Result<Box<Conn>, (String, bool)> {
    // 请求都从这里发：发不了的（见 [`Route::lack`]）在这里挡住，哪一处忘了先看，也不会发出坏的请求。
    let lack = route.lack();
    let Some(headers) = route.headers(id, most).filter(|_| lack.is_empty()) else { return Err((lack, true)) };
    let url = http::parse_url(&route.url).map_err(|why| (why.into(), true))?;
    let kept = kept.and_then(|mut c| (c.fits(&url) && c.rested(io).1).then_some(c));
    let mut conn = kept.map_or_else(|| Conn::open(&url, opt::DNS_THREADS.get(), trust), Ok)?;
    let mut path = String::from(url.path);
    let tail = if route.api() == Api::Chat { chat::PATH } else { route.api().path() };
    if !path.ends_with(tail) {
        path.push_str(tail);
    }
    path.push_str(url.query);
    let close = if opt::KEEP_S.get() == 0 { "Connection: close\r\n" } else { "" };
    let headers = tools::join(&["Content-Type: application/json\r\nAccept: text/event-stream\r\n", close, &headers]);
    conn.request(&path, &headers, len, opt::ERROR_BYTES.get());
    Ok(conn)
}

/// 连接走一步：能发的发，收到的认出来交给 `f`。另交回要发的是不是还在硬盘上：在等的，里面是这一次有没有进展。
#[allow(clippy::too_many_arguments)]
fn drive(conn: &mut Conn, plan: &mut Plan, sse: &mut api::Sse, reply: &mut Reply, log: &Log, io: &mut [u8], tmp: &mut String, f: &mut dyn FnMut(&Reply, Piece)) -> (Step, Option<bool>) {
    let mut body = Body::new(plan, log);
    let had = body.win.left;
    let mut on_data = |data: &[u8]| sse.feed(reply, data, tmp, f);
    let step = conn.drive(io, &mut body, &mut on_data);
    // 正文完了：最后一行没有换行的也算一行。
    if step == Step::Done {
        on_data(b"\n");
    }
    (step, body.win.wait.then_some(body.win.left < had))
}

/// 留着的连接拿出来，循环不再替它等。
fn unkeep(i: usize, s: &mut Session, lp: &mut Loop) -> Option<Box<Conn>> {
    let conn = s.kept.take()?;
    lp.del(conn.fd());
    lp.timer_del(K_KEEP | i as u32);
    Some(conn)
}

/// 等这条后台命令的管道。排着要写的太多了先不读，同 [`watch`]：命令写满了管道会自己停下。已经没了的照读：它留下的至多一管道，
/// 回报不用等硬盘。
#[cold]
fn listen(job: &Job, lp: &mut Loop) {
    if let Some(fd) = job.fd() {
        let hold = !job.ended() && disk::full();
        lp.set(fd, K_JOB | job.pid(), if hold { 0 } else { ev::READ });
    }
}

/// 等会话 `i` 正在跑的命令的管道，它的输出在往文件里写。同 [`listen`]。
#[cold]
fn heed(i: usize, sh: &shell::Shell, lp: &mut Loop) {
    if let Some(fd) = sh.fd() {
        lp.set(fd, K_PIPE | i as u32, if disk::full() { 0 } else { ev::READ });
    }
}

/// 不再等这条后台命令：它的管道、最长时间。
#[cold]
fn unlisten(job: &Job, lp: &mut Loop) {
    if let Some(fd) = job.fd() {
        lp.del(fd);
    }
    lp.timer_del(K_LIMIT | job.pid());
}

/// 取一家的模型资料。
struct Look {
    id: String,
    /// 正在取的那个进程、它的输出、已经读到的。
    run: Option<(sys::Child, sys::Pipe, Vec<u8>)>,
    /// 完了以后：为什么没有取来，取来了的是空的。
    why: String,
    /// 不用再取：目录里没有这一家，或者取来了（有的还缺几样的，再取也是这样）。
    none: bool,
    /// 没有取到的不提：人自己填的一家，地址有了，照样能说话。原因在 `/model` 里看得到。
    mute: bool,
}

impl Core {
    /// 照 `host` 交来的开。`other` 收核心不认识的配置项（见 [`conf::Other`]）。
    #[boot]
    pub fn open(host: Host, other: conf::Other) -> Core {
        Core::with(conf::read(host, String::new(), None, other))
    }

    /// 命令行上写的，代替配置里的；开会话以前说好。模型、系统提示只给接着打开的那一个会话，这个进程里再打开别的（来了信的），
    /// 照它们自己的。`ephemeral` 只管新开的会话（见 [`Conf`]）。不留在硬盘上的，后台命令的输出也在内存里，一条至多 8 MB；它发不了信，
    /// 不会在这个进程里打开别的，模型、系统提示就写在这一份里，应急模式接着改它（见 [`Core::aim`]）。
    #[lean]
    pub fn choose(&mut self, model: Option<&str>, system: Option<&str>, ephemeral: bool) {
        let mut one = (!ephemeral && (model.is_some() || system.is_some())).then(#[cold] || self.conf.again_for_one());
        let c = one.as_mut().unwrap_or(&mut self.conf);
        if let Some(m) = model {
            let was = core::mem::replace(&mut c.chat, m.into());
            c.once = true;
            c.agree(m.into());
            c.vouch(&was);
            c.reroute();
        }
        if let Some(s) = system {
            c.system = s.into();
            c.front = front(s);
            // 代替了它，读不读得出来不用说。读配置的时候最后记的是它。
            self.conf.bad.pop_if(|b| b.line == 0 && b.key == "prompt.md");
        }
        // 一个进程至多说一次，一直用到退出：不用数还有谁拿着它，平常的会话也就不多走一步。
        self.mine = one.map(#[cold] |c| &*Box::leak(Box::new(c)));
        self.conf.ephemeral = ephemeral;
        if ephemeral {
            crate::base::opt::store(&opt::TABLE.now[opt::JOB_MAX_MB as usize], opt::JOB_MAX_MB.get().min(8));
        }
    }

    /// 会话不留在硬盘上：说过的话、后台命令的输出都在内存里，退出以后就没有了。
    pub fn ephemeral(&self) -> bool {
        self.conf.ephemeral
    }

    /// 应急模式的供应商，代替配置里的；空的是没有给。给了地址的，配置里的密钥和模型都不用：密钥不能发到别的地址去。
    /// 交回是不是还缺地址、缺模型；都不缺的，照样可能发不了请求（见 [`Core::unready`]）。没有 `api` 这种接口的是 `None`。密钥
    /// 另外给了的，放在环境变量 `key` 里。
    #[lean]
    pub fn aim(&mut self, url: &str, model: &str, api: &str, key: &'static str) -> Option<(bool, bool)> {
        self.conf.api = crate::base::opt::index(route::DRIVERS, b'\n', api).map(|i| i as u8);
        if self.conf.api.is_none() && !api.is_empty() {
            return None;
        }
        self.conf.aim(url, model, key);
        let c = &mut self.conf;
        // 也不照 `sessions.default`：平常用的那一张可能没有 `shell`，那就什么都修不了。
        c.preset.clear();
        while let Some(i) = c.bad.iter().position(|b| b.key == conf::DEFAULT) {
            c.bad.remove(i);
        }
        // 接口的种类跟着地址走：只写了它的，不知道要给哪一家用。
        Some((url.is_empty() && (!api.is_empty() || c.route.url.is_empty() && c.route.id().is_empty()), c.route.model.is_empty()))
    }

    /// 见 [`Conf::no_default`]。
    pub fn no_default(&self) -> bool {
        self.conf.no_default()
    }

    /// 给头的测试：默认的写进 `dir` 里的 `config.toml`。
    #[cfg(any(test, feature = "testing"))]
    pub fn write_to(&mut self, dir: &Path) {
        self.conf.dir = Some(dir.into());
    }

    /// 给头的测试：会话放在 `data` 里，请求发到 `url`，不读配置文件。
    #[cfg(any(test, feature = "testing"))]
    pub fn at(data: PathBuf, url: String) -> Core {
        Core::with(Conf { data, route: Route::to(url, "供应商/模型", "", "").into(), ..Conf::default() })
    }

    /// 给头的测试：上下文窗口当作有 `n` 个 token。
    #[cfg(any(test, feature = "testing"))]
    pub fn window_is(&self, n: u32) {
        opt::CONTEXT.set(n);
    }

    /// 给头的测试：用到窗口的百分之 `n` 就自动压缩，0 是不自动压缩。
    #[cfg(any(test, feature = "testing"))]
    pub fn folds_at(&self, n: u32) {
        opt::LINE.set(n);
    }

    /// 照读好了的配置开。
    pub(crate) fn with(mut conf: Conf) -> Core {
        #[cfg(any(test, feature = "testing"))]
        {
            conf.env = conf.env.or(crate::testkit::ENV);
        }
        let who = introduce(&mut conf);
        let second_ms = if conf.second_ms > 0 { conf.second_ms } else { 1000 };
        Core { conf, sessions: Vec::new(), jobs: Vec::new(), line: Weak::new(), io: vec![0; IO], pen: log::Pen::default(), rec: Vec::new(), tmp: String::new(), os: String::new(), who, listing: None, top: Default::default(), prog: None, #[cfg(feature = "agent")] kit: Default::default(), second_ms, keeps: false, odd: None, looks: Vec::new(), looked: None, lost: String::new(), saving: Vec::new(), later: Vec::new(), mine: None, erasing: Vec::new(), callers: Vec::new(), hosts: false, called: Vec::new(), eye: None, news: Vec::new(), aide: None, given: Default::default(), kids: Vec::new(), held: [u32::MAX; 2], viewed: Vec::new(), picking: u32::MAX, drawn: Default::default(), trust: Trust::default() }
    }

    #[boot]
    fn session_dir(&self, id: &str) -> PathBuf {
        self.conf.data.join("sessions").join(id)
    }

    /// 开一个新会话，工作目录是 `cwd`。说第一句话时才在磁盘上建（[`Core::push_user`]）：开了没说话的不留下什么。
    #[boot]
    pub fn new_session(&mut self, cwd: &Path) -> Result<SessionId, &'static str> {
        let mut id = String::new();
        fmt::uuid_v7(&mut id);
        self.new_session_as(&id, cwd)
    }

    /// 同 [`Core::new_session`]，编号是 `id`。
    #[boot]
    fn new_session_as(&mut self, id: &str, cwd: &Path) -> Result<SessionId, &'static str> {
        let (mut dir, mut path) = (PathBuf::new(), PathBuf::new());
        if !self.conf.ephemeral {
            if self.conf.data.as_os_str().is_empty() {
                return Err("the HOME variable is not set, so the session cannot be saved");
            }
            dir = self.session_dir(id);
            path = dir.join("log.jsonl");
        }
        let log = Log::unborn(&path).map_err(unborn)?;
        let mut s = Session::new(id, dir, cwd.into(), String::new(), log, St::Idle);
        s.how = self.conf.route.how();
        if !self.conf.preset.is_empty() {
            keep(&mut s, &self.conf.preset);
        }
        if let Some(c) = self.mine.take() {
            s.heed(c);
        }
        Ok(self.seat(s))
    }

    /// 给会话一个编号：放开过的那几格（见 [`erase`]）先用。还有默认要写、写完了要告诉原来那个会话的，先不用它。
    #[boot]
    fn seat(&mut self, s: Session) -> SessionId {
        let free = self.sessions.iter().enumerate().position(|(i, s)| s.id == NOBODY && self.saving.iter().all(|x| x.0.0 as usize != i));
        let i = free.unwrap_or(self.sessions.len());
        match self.sessions.get_mut(i) {
            Some(place) => *place = s,
            None => {
                // 平常只有一个：不替以后的几个先占着。
                self.sessions.reserve_exact(1);
                self.sessions.push(s);
            }
        }
        SessionId(i as u32)
    }

    /// 同 [`Core::new_session`]，用叫 `name` 的预设；没有这一张的是 `None`。以后新开的仍然照默认的。
    #[lean]
    pub fn new_session_with(&mut self, cwd: &Path, name: &str) -> Option<Result<SessionId, &'static str>> {
        let raw = self.wanted(name)?;
        let usual = core::mem::replace(&mut self.conf.preset, raw);
        let made = self.new_session(cwd);
        self.conf.preset = usual;
        Some(made)
    }

    /// 接着编号是 `id` 的会话；还没有的，新开的就用这个编号。接着的以后也在 `cwd` 里办事。
    #[lean]
    pub fn resume(&mut self, id: &str, cwd: &Path, lp: &mut Loop) -> Result<SessionId, &'static str> {
        let sid = match self.load_session(id, lp) {
            Err(e) if e == NO_SUCH && fmt::is_uuid(id) => return self.new_session_as(id, cwd),
            sid => sid?,
        };
        self.work_in(sid, cwd);
        Ok(sid)
    }

    /// 会话以后在 `cwd` 里办事。
    #[cold]
    pub fn work_in(&mut self, s: SessionId, cwd: &Path) {
        self.sessions[s.0 as usize].cwd = cwd.into();
    }

    /// 会话连同它的目录一起删掉：头一句话什么都没做就撤回了的。别的会话也跟着关上。
    #[lean]
    pub fn discard(self, s: SessionId) {
        let dir = self.sessions[s.0 as usize].dir.clone();
        drop(self);
        disk::wait();
        let _ = meta::erase(&dir, Vec::new());
    }

    /// 打开磁盘上已有的会话（已经开着的交回原来的编号）。日志这里只扫头一块，小的就扫完了；大的在事件循环里接着扫，扫完以前
    /// [`Core::loading`] 是真的。
    #[cold]
    pub fn load_session(&mut self, id: &str, lp: &mut Loop) -> Result<SessionId, &'static str> {
        let sid = self.revive(id, lp)?;
        let s = &mut self.sessions[sid.0 as usize];
        (s.opened, s.called) = (true, false);
        self.shelve(sid.0 as usize, lp);
        if self.sessions[sid.0 as usize].unseen > 0 {
            self.seen_now(sid.0 as usize);
        }
        self.publish(sid.0 as usize, false);
        Ok(sid)
    }

    /// 人打开了会话 `i`：不再是没有看过的。日志还在读的等读完。
    #[cold]
    pub(super) fn seen_now(&mut self, i: usize) {
        if let Some(s) = self.sessions.get_mut(i).filter(#[cold] |s| s.unseen > 0 && !s.called && !matches!(s.st, St::Load(_))) {
            s.unseen = 0;
            write_meta(s, &self.conf);
            self.publish(i, false);
        }
    }

    /// 会话 `i` 怎么样了，和上次说的不一样的告诉看着列表的别的窗口（见 [`super::watch`]）。`busy` 是马上就要忙起来。
    /// 一轮至多走两三次，走完就放掉：标着 [`boot`] 的在一轮的末尾才走到，留到下一次就一直占着。
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn publish(&mut self, i: usize, busy: bool) {
        let s = &self.sessions[i];
        if s.log.len() > 0 && (!s.sub || s.opened) {
            self.air(i, busy);
            crate::base::split::settled();
        }
    }

    #[boot("turn")]
    #[inline(never)]
    fn air(&mut self, i: usize, busy: bool) {
        let s = &self.sessions[i];
        let on = busy || !matches!(s.st, St::Idle | St::Load(_)) || s.roused() || (!self.jobs.is_empty() || !self.kids.is_empty()) && self.works(SessionId(i as u32));
        let live = if on { Live::BusyElsewhere } else { Live::Elsewhere };
        let s = &mut self.sessions[i];
        let now = live as u8 * 4 + s.unseen;
        // 不留在硬盘上的没有别处列得出它。
        if core::mem::replace(&mut s.aired, now) != now && !s.dir.as_os_str().is_empty() {
            watch::tell(&s.dir, live, s.unseen, self.eye.as_ref().map(|(eye, _)| eye.clone()));
        }
    }

    /// 正要看会话列表（`on`）、不看了：看着的时候，别的窗口里的会话一有变化就放进 [`Core::news`]。要在去列（[`Core::scan`]、[`Core::turn_to`]）以前说。
    #[cold]
    #[inline(never)]
    pub fn listen_in(&mut self, on: bool, lp: &mut Loop) {
        if on == self.eye.is_some() || on && (self.conf.ephemeral || self.conf.data.as_os_str().is_empty()) {
            return;
        }
        match self.eye.take() {
            None => self.eye = Some((Watch::start(&self.conf.data), 0)),
            Some((eye, fd)) => {
                if fd > 0 {
                    lp.del(fd);
                }
                eye.stop();
            }
        }
    }

    #[inline]
    pub fn watching(&self) -> bool {
        self.eye.is_some()
    }

    /// 有人投来了，都收下。积了 [`watch::PILE`] 句的，后面的可能没有排进来：再加一句编号是空的，头要把列着的重新读一遍。
    #[lean]
    fn hark(&mut self) {
        let mut n = 0;
        while let Some(one) = self.eye.as_ref().and_then(#[cold] |(eye, _)| eye.next()) {
            n += 1;
            if n == watch::PILE {
                self.news.push(Default::default());
            }
            // 刚在这边打开的，那边关上时说的这时才到。
            if !self.sessions.iter().any(#[cold] |s| s.id == one.0) {
                self.news.push(one);
            }
        }
    }

    /// 信箱开好了：登记到循环里。
    #[cold]
    #[inline(never)]
    fn attend(&mut self, lp: &mut Loop) {
        if let Some((eye, fd)) = &mut self.eye
            && *fd == 0
            && eye.sock() > 0
        {
            *fd = eye.sock();
            lp.set(*fd, K_NEWS, ev::READ);
        }
    }

    /// 人在命令行上写的会话编号 `to` 是哪一个：写全了的原样交回，不看硬盘；只写了末尾几位的（`sessions` 那件工具印的就是），找出来。
    /// 程序交来的编号总是全的，不走这里。
    #[cold]
    #[inline(never)]
    pub fn which(&self, to: &str) -> Result<String, &'static str> {
        if fmt::is_uuid(to) {
            return Ok(to.into());
        }
        match meta::named(&self.conf.data.join("sessions"), to) {
            [Some(id), None] => Ok(id),
            [None, _] => Err(NO_SUCH),
            _ => Err(MANY),
        }
    }

    /// 同 [`Core::load_session`]，不是人打开的：做完了可以放开。
    #[cold]
    #[inline(never)]
    fn revive(&mut self, id: &str, lp: &mut Loop) -> Result<SessionId, &'static str> {
        // 打不开的也用掉：不能留给再打开的别的会话。
        let mine = self.mine.take();
        if let Some(i) = self.sessions.iter().position(|s| s.id == id) {
            // 上次扫到一半读不了的，从断的地方接着扫。
            kick(lp, i, 0);
            return Ok(SessionId(i as u32));
        }
        let dir = self.session_dir(id);
        if !fmt::is_uuid(id) {
            return Err(NO_SUCH);
        }
        let why = |e: std::io::Error| closed(e.kind()).unwrap_or(NOT_READ);
        // 还开着别的会话的不等：等的时候它们全停着。界面里换过来的也不问，人可能正打着字：由界面去请，见 [`Core::beg`]。
        let first = self.sessions.is_empty();
        let mut log = door::open(&dir, first, if first || self.held[0] == u32::MAX { opt::LEAVING_MS.get() } else { 0 })
            .map_err(#[cold] |e| if fsx::stat(&dir.join(meta::FIRST)).is_ok() && e.kind() == std::io::ErrorKind::NotFound { SEGMENTS } else { why(e) })?;
        // 拿到锁才读：正要退出的程序最后还会重写它一遍，工作目录、标题可能都换了。
        let (m, _) = meta::read(&dir, true).ok_or(NO_SUCH)?;
        if m.rest.contains(",\"fork\":") {
            self.graft(&m, &mut log)?;
        }
        // 挂着的 `schedule_wakeup` 只在开着它的进程里有：重开的会话不恢复。
        let how = mine.unwrap_or(&self.conf).route.how();
        let mut s = Session::new(id, dir, m.cwd.into(), m.title, log, St::Load(Box::new(api::Enc::by(&how))));
        s.how = how;
        if let Some(c) = mine {
            s.heed(c);
        }
        (s.rest, s.cut, s.sub, s.cap, s.moved, s.paid, s.unseen) = (m.rest, m.cut as usize, m.sub, m.window, m.updated, m.paid, m.unseen);
        if let Some(raw) = s.rest.get(meta::PRESET.len()..s.cut).map(str::to_owned) {
            keep(&mut s, &raw);
        }
        let more = scan(&mut s, &self.conf, &mut self.io, &mut self.pen).map_err(why)?;
        let sid = self.seat(s);
        if let Some(ms) = more {
            kick(lp, sid.0 as usize, ms);
        }
        self.open_door(sid.0 as usize);
        Ok(sid)
    }

    /// 从别的会话分出来的：前面接上那边的日志。旧版记的不认，见 [`FORKED`]；那边没有了、短了的，也不打开。
    #[lean]
    fn graft(&self, m: &meta::Meta, log: &mut Log) -> Result<(), &'static str> {
        let (len, from) = m.fork().ok_or(FORKED)?;
        log.graft(&self.session_dir(&from).join("log.jsonl"), len).map_err(#[cold] |_| NOT_READ)
    }

    /// 打开最近使用过的会话，不管它在哪个目录里工作；开在别处的照样报错，不换一个。
    /// 挑中的那一个，开着它的程序正要退出的，等它写完再挑一次：它最后记下的是人正看着的会话（见 [`Core::touch`]），不一定是这一个。等的时候被删掉
    /// 了的，也就换了一个。
    #[cold]
    #[inline(never)]
    pub fn load_last(&mut self, lp: &mut Loop) -> Result<SessionId, &'static str> {
        let root = self.conf.data.join("sessions");
        loop {
            let id = meta::last(&root).ok_or(NO_LAST)?;
            let dir = root.join(&id);
            if !door::leaving(&dir) {
                return self.load_session(&id, lp);
            }
            if let Err(e) = door::open(&dir, true, opt::LEAVING_MS.get())
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return Err(closed(e.kind()).unwrap_or(NOT_READ));
            }
        }
    }

    /// 最近使用过的会话。
    #[cold]
    #[inline(never)]
    pub fn last(&self) -> Option<String> {
        meta::last(&self.conf.data.join("sessions"))
    }

    /// 会话 `id` 开在别的窗口里：请那边放手，见 [`door::beg`]。
    #[cold]
    pub fn beg(&self, id: &str) -> Result<sys::Pipe, bool> {
        door::beg(&self.session_dir(id))
    }

    /// 那边怎么说，见 [`door::heard`]。
    #[cold]
    pub fn begged(line: &sys::Pipe) -> Result<[u64; 2], bool> {
        door::heard(line)
    }

    /// 以后还能打开的会话：编号、日志在哪里。没说过话的、不留在硬盘上的没有；还没读完的是硬盘上已有的，算说过。
    #[lean]
    pub fn resumable(&self, s: SessionId) -> Option<(String, PathBuf)> {
        let Session { id, dir, log, .. } = &self.sessions[s.0 as usize];
        (!dir.as_os_str().is_empty() && (self.loading(s) || log.first_said().is_some())).then(#[cold] || (id.clone(), dir.join("log.jsonl")))
    }

    /// 磁盘上的会话编号。
    pub fn id(&self, s: SessionId) -> &str {
        &self.sessions[s.0 as usize].id
    }

    /// 正在收的那条回答里已经到了的思考（`text` 是 false）或者字（还转义着），一块一块读（见 [`Log::pending`]）。
    #[cold]
    pub fn pending(&self, s: SessionId, text: bool, off: usize, buf: &mut [u8]) -> usize {
        let sess = &self.sessions[s.0 as usize];
        match &sess.st {
            St::Req(r) => sess.log.pending(&r.rec, text, off, buf),
            _ => 0,
        }
    }

    /// 正在收的那条回答里已经报出去的思考（`text` 是 false）或者字有多少字节（还转义着，见 [`log::Streamed::given`]）。
    pub fn pending_len(&self, s: SessionId, text: bool) -> u32 {
        match &self.sessions[s.0 as usize].st {
            St::Req(r) => r.rec.given(text),
            _ => 0,
        }
    }

    /// 正在收的那条回答里报过的第 `k` 个调用（从 0 数）的名字、已经到了的参数（还转义着），交给 `f`。
    pub fn pending_call(&self, s: SessionId, k: usize, f: &mut dyn FnMut(&str, &[u8])) {
        if let St::Req(r) = &self.sessions[s.0 as usize].st {
            r.reply.calls.iter().filter(|c| !c.id.is_empty()).nth(k).into_iter().for_each(|c| f(&c.name, &c.args));
        }
    }

    /// 正在跑的命令已经读到的输出的最后一截（见 [`shell::Shell::recent`]），接到 `out` 后面；交回它前面是不是还有输出。
    /// 读的是内存里留给模型看的那一份。
    pub fn running_output(&self, s: SessionId, buf: &mut Vec<u8>, out: &mut String) -> bool {
        match &self.sessions[s.0 as usize].st {
            St::Tool(run) => run.sh.as_ref().is_some_and(|sh| sh.recent(buf, out)),
            _ => false,
        }
    }

    /// 日志第 `line` 行的结果启动的是第几条后台命令。日志可能被外面改过，行号不能一直记着，认的是写在那一行里的编号。
    fn job_no(&self, s: SessionId, line: u32) -> u32 {
        self.sessions[s.0 as usize].log.entries()[line as usize].n as u32
    }

    /// 会话 `s` 的第 `n` 条后台命令，还在跑的话。
    fn job(&self, s: SessionId, n: u32) -> Option<&Job> {
        self.jobs.iter().find(|j| j.session == s.0 && j.n == n)
    }

    /// 日志第 `line` 行的结果启动的那条后台命令还在跑的话，它的编号。
    pub fn job_running(&self, s: SessionId, line: u32) -> Option<u32> {
        self.job(s, self.job_no(s, line)).map(|j| j.n)
    }

    /// 这个会话的后台命令，照启动的先后。只看索引，不读盘。
    #[lean]
    pub fn jobs(&self, s: SessionId) -> Vec<JobAt> {
        let Session { log, notes, .. } = &self.sessions[s.0 as usize];
        let mut all: Vec<JobAt> = Vec::new();
        for i in log.own()..log.len() + notes.len() {
            let (start, n) = match log.entries().get(i) {
                // 撤掉了的也带着这一位。
                Some(e) if e.flags & log::JOB != 0 && e.kind == log::TOOL => (true, e.n as u32),
                Some(e) if e.flags & log::JOB != 0 && e.kind == log::USER => (false, (e.n >> prompt::FACTS) as u32),
                Some(_) => continue,
                None => (false, notes[i - log.len()].job().unwrap_or(0)),
            };
            if n > 0 && start {
                all.push(JobAt { n, line: i as u32, since: self.job(s, n).map(|j| j.t0), report: 0 });
            } else if let Some(j) = all.iter_mut().rfind(|j| j.n == n) {
                j.report = i;
            }
        }
        all
    }

    /// 日志第 `line` 行的结果启动的那条后台命令的原文；找不到是空的。
    #[lean]
    pub fn job_command(&self, s: SessionId, line: u32) -> String {
        let (log, mut said) = (&self.sessions[s.0 as usize].log, String::new());
        let before = &log.entries()[..line as usize];
        // 一条回答的几个调用照先后跑，结果也照先后记：它是那条回答后面的第几个结果，就是第几个调用。
        if let Some(a) = before.iter().rposition(|e| e.kind == log::ASSISTANT) {
            let args = call_args(log, a, before[a..].iter().filter(|e| e.kind == log::TOOL).count(), &mut [0; 4096]);
            json::get(&args, &["command"]).map(|c| c.unescape_into(&mut said));
        }
        said
    }

    /// 后台命令的第 `at` 条回报（见 [`JobAt::report`]）的原文，一个 JSON 对象。
    #[lean]
    pub fn job_report(&self, s: SessionId, at: usize) -> String {
        let Session { log, notes, .. } = &self.sessions[s.0 as usize];
        if let Some(note) = at.checked_sub(log.len()).and_then(|i| notes.get(i)) {
            return tools::fill("{%}", &[tools::Arg::S(&note.tail[1..])]);
        }
        let mut raw = vec![0; log.line_len(at)];
        log.read_part(at, 0, &mut raw);
        String::from_utf8(raw).unwrap_or_default()
    }

    /// 有别处来的话还没有交给模型。
    pub fn owes(&self, s: SessionId) -> bool {
        !self.sessions[s.0 as usize].notes.is_empty()
    }

    /// 第 `k` 条结束了、回报还没有交给模型的后台命令、子代理：它的编号，和写进日志会是什么样的一行（没有时刻）。子代理的报告要从它的日志里读，
    /// `full` 才读，不然是空的。
    #[lean]
    pub fn late(&self, s: SessionId, k: usize, full: bool) -> Option<(u32, Vec<u8>)> {
        let (n, note) = self.sessions[s.0 as usize].notes.iter().filter_map(#[cold] |n| Some((n.job()?, n))).nth(k)?;
        let mut raw = Vec::from(*b"{\"text\":\"");
        match &note.words {
            Words::Here(text) => json::esc_inner(text, &mut raw),
            Words::Report(r) if full => json::esc_inner(&self.recital(r, &mut [0; log::NEAR]), &mut raw),
            _ => {}
        }
        raw.push(b'"');
        raw.extend_from_slice(note.tail.as_bytes());
        raw.push(b'}');
        Some((n, raw))
    }

    /// 停掉这个会话里编号从 `from` 到 `to` 的后台命令。`quiet` 不是 `None` 的收尾时有一份回报，写着是人停的（`true` 的不叫醒模型）；
    /// 是 `None` 的丢掉就是了（启动它们的那几行撤掉了）。
    #[lean]
    pub fn stop_jobs(&mut self, s: SessionId, (from, to): (u32, u32), quiet: Option<bool>, lp: &mut Loop) {
        self.jobs.retain_mut(|j| {
            let keep = j.session != s.0 || j.n < from || j.n > to;
            if let (false, Some(quiet)) = (keep, quiet) {
                j.quiet |= quiet;
                j.stop(jobs::Why::ByUser);
                // 收尾要发更新，留到下一次事件（见 [`Core::on_event`]）：和到了最长时间走同一条路，原因已经定了，不会再变。
                lp.timer(0, K_LIMIT | j.pid());
            } else if !keep {
                unlisten(j, lp);
            }
            keep || quiet.is_some()
        });
    }

    /// 那条命令的输出文件的最后一截（至多 `tool.recent_kb`）接到 `out` 后面，还在跑的、结束了的都行；交回它前面还有没有，文件没了的是
    /// `None`。同 [`Core::running_output`]，有二进制的不交。
    pub fn job_output(&self, s: SessionId, line: u32, buf: &mut Vec<u8>, out: &mut String) -> Option<bool> {
        jobs::recent(&self.sessions[s.0 as usize].dir, self.job_no(s, line), buf, out)
    }

    /// 这个会话有几条后台命令在跑、挂着的 `schedule_wakeup`、`/loop` 几点到（毫秒时刻；0 是下一次还没有定）。不内联：用它的三处各展开一份要多四百多字节。
    #[inline(never)]
    pub fn standing(&self, s: SessionId) -> (usize, Option<u64>) {
        (self.jobs.iter().filter(|j| j.session == s.0).count(), self.sessions[s.0 as usize].wake.as_ref().map(|w| w.at))
    }

    /// 挂着的 `schedule_wakeup`、`/loop` 几点到（同 [`Core::standing`]）、在等什么：模型说的，没有说的是到了点要办的那句话的开头；光一个 `/loop` 的两样都没有。
    #[lean]
    pub fn waking(&self, s: SessionId) -> Option<(u64, String)> {
        let w = self.sessions[s.0 as usize].wake.as_ref()?;
        let why = if !w.why.is_empty() { w.why.clone() } else if w.pace == Pace::Auto { String::new() } else { meta::title(&w.prompt) };
        Some((w.at, why))
    }

    /// 不用人再说话，它自己还有事：正在忙，有后台命令在跑，挂着 `schedule_wakeup`，或者有一轮马上要开。
    #[cold]
    pub fn awaits(&self, s: SessionId) -> bool {
        self.sessions.get(s.0 as usize).is_some_and(|sess| !sess.idle() || sess.roused() || self.standing(s) != (0, None))
    }

    /// 同 [`Core::awaits`]，挂着的 `schedule_wakeup` 不算。
    #[cfg(feature = "agent")]
    pub(crate) fn pressing(&self, s: SessionId) -> bool {
        self.sessions.get(s.0 as usize).is_some_and(|sess| !sess.idle() || sess.roused() || self.standing(s).0 > 0)
    }

    /// 上一次退出以前挂着的 `schedule_wakeup`、循环，重开以后没有了，AI 还不知道（下一句话时告诉它，见 [`Core::missed`]）：是不是循环。
    #[cold]
    pub fn stopped(&self, s: SessionId) -> Option<bool> {
        let s = &self.sessions[s.0 as usize];
        if s.wake.is_some() || s.woken > 0 || !s.awaits { None } else { awaited(&s.log).map(#[cold] |w| w.1) }
    }

    /// 头在这一回合结束后就退出（只问一句的）：这个会话里的 `schedule_wakeup`、`run_in_background` 照「此会话用不了」答，
    /// 不然挂上的那一次、后台命令的回报永远不会到。至多请求 `most` 次，0 是不限。
    #[cold]
    pub fn single_turn(&mut self, s: SessionId, most: u32) {
        self.sessions[s.0 as usize].single = Some(most);
    }

    pub fn busy(&self, s: SessionId) -> bool {
        !self.sessions[s.0 as usize].idle()
    }

    /// 有事在运行：有回合在跑，有后台命令在跑，或者派出去的子代理还在做。还在读日志的不算，等着定时到点的、人打断了子代理要接着说的不算。
    #[cold]
    pub fn works(&self, s: SessionId) -> bool {
        self.standing(s).0 > 0 || self.turns(s)
    }

    /// 同 [`Core::works`]，后台命令不算。
    #[cold]
    fn turns(&self, s: SessionId) -> bool {
        self.busy(s) || self.toils(s.0 as usize, true)
    }

    /// AI 是不是在工作，开着的会话都算上。后台命令不算：一直运行的服务会让它一直是。
    #[lean]
    pub fn active(&self) -> bool {
        (0..self.sessions.len() as u32).any(#[cold] |i| self.turns(SessionId(i)))
    }

    /// 人切到了这个会话、看着它退出：`--continue` 打开的就是它（见 [`recent`]）。它自己的日志、`meta.json` 不动，在列表里排在哪里也不变。
    #[cold]
    #[inline(never)]
    pub fn touch(&self, s: SessionId) {
        // 看着子代理的，回来还是从派它的那一个。
        let s = &self.sessions[self.boss(s).0 as usize];
        // 还没有读完的，是硬盘上已有的。
        if (s.log.len() > 0 || matches!(s.st, St::Load(_))) && !s.dir.as_os_str().is_empty() {
            recent::note(&self.top, &s.dir, fmt::now_ms(), true);
        }
    }

    /// 开着的几个会话，一个个交给 `f`。
    #[cold]
    pub fn each(&self, f: &mut dyn FnMut(SessionId, &str)) {
        self.sessions.iter().enumerate().for_each(#[cold] |(i, s)| f(SessionId(i as u32), &s.id));
    }

    /// 同 [`Core::busy`]，照编号找；没有开着的不算。派出去的还有没做完的也算，在等回话、等定时的不算。
    #[cold]
    pub fn running(&self, id: &str) -> bool {
        let i = self.sessions.iter().position(#[cold] |s| s.id == id);
        i.is_some_and(#[cold] |i| !self.sessions[i].idle() || self.toils(i, false))
    }

    /// 日志还没扫完：[`Core::log`] 里只有扫到的那几行。做完了的子代理可能在同一件事里就收走了，它的编号已经没有了。
    pub fn loading(&self, s: SessionId) -> bool {
        self.sessions.get(s.0 as usize).is_some_and(|s| matches!(s.st, St::Load(_)))
    }

    /// 出错以后在重试（等着再发，或者发了还没开始回答；停下来等摘要的不算）：第几次、最多几次、最近一次的错。头要显示它就读这里，不自己留一份。
    pub fn retrying(&self, s: SessionId) -> Option<(u32, u32, &str)> {
        let Session { st, retry, .. } = &self.sessions[s.0 as usize];
        let silent = match st {
            St::Req(r) => r.first.is_none(),
            _ => !self.folding(s),
        };
        (retry.n > 0 && silent).then_some((retry.n, retry.most as u32, &retry.why))
    }

    fn route(&self, s: SessionId) -> &Rc<Route> {
        self.sessions[s.0 as usize].route(&self.conf)
    }

    /// 会话用的模型给人看的三格：名字，哪一家的（见 [`Route::via`](super::route::Route::via)），思考强度（空的是不发）；还有它是模型分级的第几档
    /// 填的，0 是没有用一档；请求里没有写强度的，最后一样是对方默认用哪一档（不知道的是空的）。
    pub fn model(&self, s: SessionId) -> ([&str; 3], u8, &str) {
        let r = self.route(s);
        ([r.name(), r.via(), &r.effort], r.tier, if r.effort.is_empty() { r.usual() } else { "" })
    }

    /// 给测试：这一次发的思考强度。
    #[cfg(any(test, feature = "testing"))]
    pub fn effort(&self, s: SessionId) -> &str {
        &self.route(s).effort
    }

    /// 上下文现在占多少 token；窗口有多大，0 是不知道；会话的模型照哪一种币算钱（见 [`log::Cost::unit`]）。
    #[cold]
    pub fn usage(&self, s: SessionId) -> (u64, u64, [u8; 3]) {
        let r = self.route(s);
        (self.used(s.0 as usize), self.window(s), super::price::unit(&r.prices))
    }

    /// 上下文现在占多少 token：最近报的（[`told`]），加上以后新写下的，照字节数估。报它的是别的模型的，和照本地历史估的取大的一个：两个模型的数法
    /// 不一样，折叠历史的代理还会报得很少，照它的就不压了，换过去的收不下。
    #[inline(never)]
    fn used(&self, i: usize) -> u64 {
        let s = &self.sessions[i];
        let (now, at) = told(&s.log);
        if s.stray.get().0 == 0 && at < DREW { now } else { self.weighed(i, now, at) }
    }

    /// 第 `at` 行以前的用量是现在的模型报的，交回是多少（见 [`reported`]），换过的事到此为止；路上还有请求的先不算，那一条可能是换以前的模型在答。
    #[lean]
    fn owns(&self, i: usize, at: usize) -> Option<u64> {
        let s = &self.sessions[i];
        let own = reported(&s.log, at, &s.route(&self.conf).model);
        if own.is_some() && !matches!(s.st, St::Req(_)) {
            s.stray.set((0, 0, 0));
        }
        own
    }

    /// 同上，第 `at` 行以后带着图的，图也算上：模型还没有报过它们。
    #[cold]
    #[inline(never)]
    fn weighed(&self, i: usize, now: u64, at: usize) -> u64 {
        let now = now + self.drawn(i, at & !DREW).iter().map(|p| p.1).sum::<u64>() / 4;
        if self.owns(i, at).is_some() { now } else { now.max(self.whole(i)) }
    }

    /// 从第 `from` 行起的图各算多长（见 [`pics::weigh`]）；看不了图的，请求里没有图。每一张都要读一次盘，一次压缩要问好几遍：日志没有变的，用上一遍算的。
    #[cold]
    #[inline(never)]
    fn drawn(&self, i: usize, from: usize) -> Vec<(u32, u64)> {
        if !self.vision(i) {
            return Vec::new();
        }
        let s = &self.sessions[i];
        let api = s.route(&self.conf).api();
        let key = [s.log.rev(), s.log.len() as u32, api as u32];
        let last = self.drawn.take().filter(#[cold] |l| l.id == s.id && l.key == key && l.from <= from);
        let last = last.unwrap_or_else(#[cold] || Box::new(Drawn { id: s.id.clone(), key, from, all: pics::weigh(&s.log, from, Some(api)) }));
        let all = last.all.iter().filter(|p| p.0 as usize >= from).copied().collect();
        self.drawn.set(Some(last));
        all
    }

    /// 照本地的历史，请求里一共有多少 token：系统提示、工具说明，压缩过的只算检查点和它以后的。检查点还没数过多长的（刚打开）先不算它。
    #[lean]
    fn whole(&self, i: usize) -> u64 {
        let s = &self.sessions[i];
        let (vision, route) = (self.vision(i), s.route(&self.conf));
        // 一行日志都不带的请求：不读盘。
        let mut plan = Plan::new(&s.log, 0, None, route, 0, &s.conf(&self.conf).system, vision, s.shut(), None, &s.id, &mut []);
        #[cfg(feature = "agent")]
        plan.equip(&self.kit.defs);
        plan.aided(vision || self.conf.helper());
        // 认过的那一次之后又压过、撤回过的，或者还没有认过的（刚打开）：从日志里认。
        let last = s.log.entries().iter().rposition(|e| e.kind == log::COMPACT);
        let fold = s.fold.as_deref().copied().filter(|f| Some(f.at as usize) == last).or_else(#[cold] || Fold::at(&s.log, last?));
        let (upto, len) = fold.map_or((0, 0), |f| (f.upto, if f.len == list::UNKNOWN { 0 } else { f.len }));
        (plan.len() + size(s, upto, len) + self.drawn(i, upto as usize).iter().map(|p| p.1).sum::<u64>()) / 4
    }

    /// 头显示的用量 `seen`，本来是日志里最近一次报的。换了模型、还没有收到新的报的，改成压缩照着的那个数（[`Core::used`]）。画每一帧都问，没有换过的在这里
    /// 就答完了。
    pub fn shown(&self, s: SessionId, seen: &mut u64) {
        if self.sessions[s.0 as usize].stray.get().0 != 0 {
            *seen = self.reckon(s.0 as usize);
        }
    }

    /// 同上。画面不等硬盘：算过一次，以后写下的照索引里的长度加上去；有了新的回答、压缩、图，检查点数过了多长、看不看得了图变了，才再读日志。
    /// 请求在路上时认了是它自己报的（[`Core::owns`] 还留着换过的事），记在第 30 位：照它报的，不往上加。
    #[lean]
    fn reckon(&self, i: usize) -> u64 {
        const OWN: u32 = 1 << 30;
        let s = &self.sessions[i];
        let (rows, key, was) = s.stray.get();
        let now = s.fold.as_ref().map_or(0, |f| f.len as u32) & !OWN ^ (self.vision(i) as u32) << 31;
        let again = |e: &log::Entry| matches!(e.kind, log::ASSISTANT | log::COMPACT) || pics::shows(e);
        if let Some(new) = s.log.entries().get(rows as usize - 1..)
            && key & !OWN == now
            && !new.iter().any(again)
        {
            return if key & OWN != 0 { was } else { was + new.iter().map(|e| e.enc as u64).sum::<u64>() / 4 };
        }
        // 是现在的模型自己报的，照它报的。
        let own = self.owns(i, told(&s.log).1);
        let used = own.unwrap_or_else(#[cold] || self.used(i));
        if s.stray.get().0 > 0 {
            s.stray.set((s.log.len() as u32 + 1, if own.is_some() { now | OWN } else { now }, used));
        }
        used
    }

    /// 会话的标题：人起的名字，没有起的是人说的头一句话的开头。没有说过话的是空的。
    #[cold]
    pub fn title(&self, s: SessionId) -> &str {
        meta::shown(&self.sessions[s.0 as usize].preview)
    }

    /// 人给会话起的名字（`/rename`）；没有起的没有。
    pub fn name(&self, s: SessionId) -> Option<&str> {
        crate::base::opt::split(&self.sessions[s.0 as usize].preview, '\n').map(|t| t.0)
    }

    /// 用到多少 token 就自动压缩；不自动压缩的是最大的数。
    #[cold]
    pub fn fold_line(&self, s: SessionId) -> u64 {
        line(self.window(s))
    }

    /// 会话的工作目录。
    pub fn cwd(&self, s: SessionId) -> &Path {
        &self.sessions[s.0 as usize].cwd
    }

    /// 会话 `s` 是第几层的子代理：主会话派的是 1，它再派的是 2；不是子代理的是 0。派它的开没开着都算。
    pub fn sub(&self, s: SessionId) -> u8 {
        let s = &self.sessions[s.0 as usize];
        if s.sub { s.layer() } else { 0 }
    }

    /// 会话的模型（没有给会话的是默认的）少了什么，发不了请求；都有的是空的。
    #[cold]
    pub fn unready(&self, s: Option<SessionId>) -> String {
        self.way(s).unready()
    }

    /// 会话的模型（没有给会话的是默认的）照配置找出来的那一份。
    #[cold]
    pub(crate) fn way(&self, s: Option<SessionId>) -> &Route {
        s.map_or_else(|| &*self.mine.unwrap_or(&self.conf).route, |s| self.route(s))
    }

    /// 配置里写着关掉思考，会话的模型却关不掉；说过一次就不算了，换了模型、改了配置重新算。
    pub fn still_thinks(&self, s: SessionId) -> bool {
        self.route(s).still_thinks.take()
    }

    /// 起一个自己走自己的程序，交回起没起来，见 [`sys::launch`]。`line` 是程序和参数，以空格分开；程序和 `tool.shell` 一样找。给它的环境变量
    /// 和给命令的一样，密钥不给。
    #[cold]
    #[inline(never)]
    pub fn launch(&self, line: &str, last: &str, tell: bool) -> bool {
        let name = line.trim_start_matches(' ');
        let Some(p) = shell::Prog::named(&name[..name.find(' ').unwrap_or(name.len())], self.conf.env) else { return false };
        sys::launch(p, line, last, &shell::passes(&self.conf.hidden_env)).map(#[cold] |c| c.loose(tell)).is_some()
    }

    /// 哪些环境变量不交给别的程序：配置里写的那几个词，给 [`shell::script`] 用。
    #[cold]
    pub fn hidden(&self) -> String {
        self.conf.hidden_env.to_string()
    }

    /// 请求里带不带图：配置里写了 `vision` 的带，没有写的照资料（没有资料的见 [`Core::strip`]）。
    fn vision(&self, i: usize) -> bool {
        let s = &self.sessions[i];
        opt::VISION.get() != 0 || s.route(&self.conf).sees() && !s.retry.bare
    }

    /// 会话 `s` 现在的模型看不了图，也没有配别的模型替它看：说得准的才算。`models.vision` 写的是一档、那一档没有填的，和没有配一样。
    #[cold]
    pub fn blind(&self, s: SessionId) -> bool {
        !self.vision(s.0 as usize) && (self.conf.sight.is_empty() || self.conf.open(&self.conf.sight, "").model.is_empty())
    }

    /// 会话的上下文窗口有多大（token），人设过的照人设的；0 是不知道。
    #[inline(always)] // 少用的 `/status`、侧边栏也用它，不写的话平常走的代码里另留一份
    pub fn window(&self, s: SessionId) -> u64 {
        self.route(s).size(self.sessions[s.0 as usize].cap)
    }

    /// 取 `id` 这一家的模型资料，存起来（见 [`super::models`]）；`host`、`other` 同 [`Core::open`]，`from` 是代替配置里写的那份目录的，空的照
    /// 配置。没成的交回为什么、用哪个退出码说。
    pub fn fetch(id: &str, host: Host, from: String, other: conf::Other) -> Result<(), (String, i32)> {
        super::models::fetch(id, host, from, other)
    }

    /// [`Core::vendors`] 没有下载成的，原因前面的一句。
    pub const AWAY: &str = super::models::AWAY;

    /// 目录里有哪几家，或者 `id` 这一家用哪种接口、在哪个地址，见 [`super::models::vendors`]。
    #[cold]
    pub fn vendors(id: &str, host: Host, from: String, other: conf::Other) -> Result<String, (String, i32)> {
        super::models::vendors(id, host, from, other)
    }

    /// 发请求以前先看：少了什么、网址哪里不对，发不了（见 [`Route::lack`]）。资料还没有的去取，有了资料也发不了的不取；这一家的地址在正取着的
    /// 资料里的是 `None`：取完了再来。
    fn lack(&mut self, i: usize, lp: &mut Loop) -> Option<String> {
        if (!self.kids.is_empty() || self.sessions[i].single.is_some()) && let Some(why) = self.tired(i) {
            return Some(why);
        }
        self.lacks(&self.sessions[i].route(&self.conf).clone(), lp)
    }

    /// 同上，发给 `route` 的。
    fn lacks(&mut self, route: &Route, lp: &mut Loop) -> Option<String> {
        let (mut lack, nowhere) = (route.lack(), route.url.is_empty());
        if lack.is_empty() && let Err(why) = http::parse_url(&route.url) {
            lack = why.into();
        }
        if route.want && (nowhere || lack.is_empty()) {
            self.look_up(route.id(), !route.listed, lp);
        }
        (!nowhere || !self.fetching(route.id())).then_some(lack)
    }

    /// 另起一个进程去取 `id` 这一家的模型资料（见 [`super::models`]）。没有取到的，说下一句话的时候再取：打开时断着网，通了就好。
    /// 目录里没有这一家的，重新读配置以后才再取：整份目录有 7 MB。
    #[lean]
    fn look_up(&mut self, id: &str, mute: bool, lp: &mut Loop) {
        if self.looks.iter().any(|l| l.id == id) {
            return;
        }
        let mut look = Look { id: id.into(), run: None, why: String::new(), none: false, mute };
        // 临时的密钥要给它的，说的是命令行上给的那个模型。
        let c = self.sessions.iter().filter_map(#[cold] |s| s.mine).find(#[cold] |c| c.route.id() == id).unwrap_or(&self.conf);
        match sys::spawn_self(c"--models", id, &c.pin()) {
            Ok((child, pipe)) => {
                let fd = sys::raw(&pipe);
                lp.set(fd, K_MODELS | fd as u32, ev::READ);
                look.run = Some((child, pipe, Vec::new()));
            }
            Err(e) => look.why = fsx::strerror(e),
        }
        // 一样有 96 字节，照倍数长的话头一次就要四样的地方，平常只有一样，留到退出。
        self.looks.reserve_exact(1);
        self.looks.push(look);
        lp.spent();
    }

    /// 取模型资料的进程（读它的输出的是 `fd`）说了什么，或者完了：完了就照新的资料再找一遍，等着它的会话接着走。
    #[lean]
    fn look_done(&mut self, fd: sys::Fd, lp: &mut Loop) {
        let mine = |l: &&mut Look| l.run.as_ref().is_some_and(|r| sys::raw(&r.1) == fd);
        let Some(look) = self.looks.iter_mut().find(mine) else { return };
        let (Some((child, _, said)), mut buf) = (&mut look.run, [0; 512]) else { return };
        let n = sys::read(fd, &mut buf);
        if n > 0 {
            return fmt::keep(said, &buf[..n as usize], buf.len());
        }
        if n < 0 && matches!(fsx::errno(), sys::EAGAIN | sys::EINTR) {
            return;
        }
        lp.del(fd);
        let why = String::from_utf8_lossy(said);
        // 它说的前面是程序的名字。
        look.why = why.split_once(' ').filter(|x| x.0.ends_with(':')).map_or(&*why, |x| x.1).trim_end().into();
        // 另一头只有它拿着，断了就是它正在退出：这一等不用等硬盘，也不用等网络。
        match child.wait(0).map(|s| s.code()) {
            Some(Some(0 | super::models::NO_SUCH)) => look.none = true,
            // 说话够用了，不提。
            Some(Some(super::models::NO_OWN_LIST)) => {
                look.none = true;
                look.why.clear();
            }
            // 被强行结束的，来不及说为什么。
            Some(code) if code != Some(0) && look.why.is_empty() => {
                look.why = apart!("cold", "cannot get the model list: the process exited unexpectedly").into();
            }
            _ => {}
        }
        look.run = None;
        lp.spent();
        // 目录一直连不上的，不用每说一句都提示一遍；几家一起取的也只说一遍。
        if !look.mute && !look.why.is_empty() && look.why != self.lost {
            self.lost.clone_from(&look.why);
            self.looked = Some(look.why.clone());
        }
        self.looked.get_or_insert_default();
        self.informed();
        for i in 0..self.sessions.len() {
            // 等着替它看图的那一家的地址的，也从头来。
            if matches!(&self.sessions[i].st, St::Look(e) if e.waits()) {
                self.sessions[i].st = St::Start;
            }
            if matches!(self.sessions[i].st, St::Start) {
                kick(lp, i, 0);
            }
        }
    }

    /// 会话 `i` 用的那一家、替它看图的那一家没有取来的，可以再取一次；目录里没有它的、人自己填的不再取：说话用不着它，打开 `/model` 才再取。
    /// 选着一档的先换成它现在填的模型。
    #[lean]
    fn again(&mut self, i: usize) {
        self.retier(i);
        let lost = |l: &Look| l.run.is_none() && !l.none && !l.mute;
        if self.looks.iter().any(lost) {
            let eye = (!self.conf.sight.is_empty()).then(#[cold] || self.conf.open(&self.conf.sight, ""));
            let route = self.sessions[i].route(&self.conf);
            self.looks.retain(|l| !lost(l) || l.id != route.id() && eye.as_ref().is_none_or(#[cold] |e| l.id != e.id()));
        }
    }

    /// 刚取完模型资料（窗口、思考强度可能变了）：交回出了什么错，没有错的是空的。只交回一次。
    pub fn looked(&mut self) -> Option<String> {
        self.looked.take()
    }

    /// 配置的几个文件现在的样子，见 [`Conf::stamp`]。应急模式不看配置，总是一样。
    #[boot]
    pub fn stamp(&self) -> u64 {
        if self.ephemeral() { 0 } else { self.conf.stamp() }
    }

    /// 重新读配置（配置器改过以后），`other` 同 [`Core::open`]。当场生效；正在收的那次回答，请求是照旧的发的。
    #[cold]
    pub fn reload(&mut self, host: Host, other: conf::Other) {
        let c = conf::read(host, self.conf.agreed(), Some(&mut self.conf.writing), other);
        self.renew(c);
    }

    /// 配置换成 `c`。
    #[lean]
    pub(super) fn renew(&mut self, mut c: Conf) {
        if c.once {
            c.chat = core::mem::take(&mut self.conf.chat);
        }
        self.who = introduce(&mut c);
        let was = core::mem::replace(&mut self.conf, c).route;
        self.stay(&was);
        self.moved(&was);
        self.prog = None;
        // 窗口、最大输出可能就是照对方报的改的：报过的都不算数了，见 [`Conf::again`]。
        for r in self.sessions.iter().filter_map(|s| s.own.as_ref()) {
            (r.limit.take(), r.most.take());
        }
        self.reroute();
        // 上次取不到的，可能就是照它改的。
        self.looks.retain(|l| l.run.is_some());
        self.lost.clear();
        self.tell("\x1e{\"config\":true}\n");
    }

    /// 还没有配置：先走首次引导。
    pub fn fresh(&self) -> bool {
        self.conf.fresh
    }

    /// 没有 `config.toml`；环境变量给了模型的也算。
    pub fn no_file(&self) -> bool {
        self.conf.no_file
    }

    /// 最近一次读配置时，配置文件里写错的几处。
    pub fn bad_config(&self) -> &[Bad] {
        &self.conf.bad
    }

    /// 最近一次读配置时，几个程序共用的几份里没有收下的几处，见 [`Conf::odd`]。
    pub fn odd_config(&self) -> &[(PathBuf, Bad)] {
        &self.conf.odd
    }

    /// 头读完自己的几项以后，互相牵着的那几处还要往里记。
    pub fn bad_config_mut(&mut self) -> &mut Vec<Bad> {
        &mut self.conf.bad
    }

    /// 开始列磁盘上的会话（ACP 的 `session/list`）：在另一个线程里读，列好了用 [`Core::listed`] 取。
    #[cold]
    pub fn list(&mut self) {
        self.listing = Some(Listing::start(self.conf.data.join("sessions"), self.mine()));
    }

    /// 同上，由要的人自己拿着，用 [`Core::gather`] 取；排着要写的都写完了才列。只要最近的 `most` 个，和开着的几个；`since` 是连别的
    /// 窗口里正在做的一轮做了多久也看，见 [`Meta::since`]。
    #[cold]
    #[inline(never)]
    pub fn scan(&self, most: usize, since: bool) -> Arc<Listing> {
        Listing::later(self.conf.data.join("sessions"), self.mine(), most, since)
    }

    /// 去读会话纵览要的一段，见 [`Ask`]：同 [`Core::scan`]，读好了用 [`Core::page`] 取。
    #[lean]
    pub fn turn_to(&self, what: Ask) -> Arc<Asked> {
        Asked::later(self.conf.data.join("sessions"), self.mine(), what)
    }

    /// `a` 读好了的取走，还没好的是 `None`。开着的几个照内存里的，同 [`Core::gather`]：还在读日志的算空闲；硬盘上没有的（日志写不进去）、单独打开的旧的
    /// 子代理会话，要先后的（[`Ask::Near`]、[`Ask::All`]）里也有；以后翻到它再要（[`Ask::These`]），照样有。
    #[lean]
    pub fn page(&self, a: &Asked) -> Option<Page> {
        let mut page = a.take()?;
        for (k, s) in self.sessions.iter().enumerate() {
            let at = page.metas.iter().position(#[cold] |m| m.id == s.id);
            if !self.shows(s) {
                at.into_iter().for_each(#[cold] |i| page.metas[i].live = Live::Idle);
            } else if let Some(i) = at {
                self.present(k, &mut page.metas[i]);
            } else if let Some(id) = fmt::pack(&s.id).filter(#[cold] |id| (a.near() || page.last) && !page.ids.contains(id)) {
                let mut m = Meta { id: s.id.clone(), ..Meta::default() };
                self.present(k, &mut m);
                let i = page.metas.iter().position(#[cold] |x| x.updated < m.updated).unwrap_or(page.metas.len());
                // 读的那一段不一定是从头起的：比它们都近的排在最前，都远的排在最后。
                let next = page.metas.get(i).and_then(#[cold] |x| fmt::pack(&x.id));
                let at = next.and_then(#[cold] |x| page.ids.iter().position(#[cold] |id| *id == x)).unwrap_or(page.ids.len());
                let at = if i == 0 { 0 } else { at };
                page.ids.insert(at, id);
                page.metas.insert(i, m);
            } else if fmt::pack(&s.id).is_some_and(#[cold] |id| a.these().contains(&id)) {
                let mut m = Meta { id: s.id.clone(), ..Meta::default() };
                self.present(k, &mut m);
                page.metas.push(m);
            }
        }
        Some(page)
    }

    /// 现在开着几个。
    #[cfg(any(test, feature = "testing"))]
    pub fn seats(&self) -> usize {
        self.sessions.iter().filter(|s| s.id != NOBODY).count()
    }

    /// 除了 `but`，有没有会话可列：开着的里面有说过话的，或者放会话的目录不是空的（里面的可能列不出来）。
    #[boot]
    pub fn any(&self, but: SessionId) -> bool {
        if self.conf.ephemeral || self.conf.data.as_os_str().is_empty() {
            return false;
        }
        self.sessions.iter().enumerate().any(|(i, s)| i != but.0 as usize && self.shows(s))
            || fsx::inhabited(&self.conf.data.join("sessions"))
    }

    /// 开着的会话 `s` 照内存里的列：没说过话的、没有单独打开的子代理不列；还在扫的，盘上写的就是全部。
    #[cold]
    fn shows(&self, s: &Session) -> bool {
        s.log.len() > 0 && !matches!(s.st, St::Load(_)) && (!s.sub || s.opened)
    }

    /// 开着的会话 `k` 现在怎么样，写进 `m`。
    #[cold]
    #[inline(never)]
    fn present(&self, k: usize, m: &mut Meta) {
        let s = &self.sessions[k];
        // 第一句没写成、等着还给人的，标题照那一句：得切得回去才拿得到。
        m.title = if s.preview.is_empty() { meta::title(s.back.first().map_or("", #[cold] |b| &b.text)) } else { meta::shown(&s.preview).into() };
        m.live = if self.works(SessionId(k as u32)) { Live::Busy } else { Live::Idle };
        (m.wakes, m.sub, m.updated) = (s.wake.is_some(), false, s.moved);
        m.paid.clone_from(&s.paid);
        m.paid.count(&s.log);
    }

    /// 开着的几个会话，照内存里写标题的见 [`Core::present`]。
    #[cold]
    #[inline(never)]
    fn mine(&self) -> Vec<meta::Own> {
        self.sessions.iter().map(#[cold] |s| (s.id.clone(), s.moved, !matches!(s.st, St::Load(_)))).collect()
    }

    /// 列好了的会话，近的在前；没在列、还没好的是 `None`。这一次运行里开着、说过话的照内存里的，不管盘上写到哪了、有没有；
    /// 子代理的会话，人打开过的才在内。
    pub fn listed(&mut self) -> Option<Vec<Meta>> {
        let found = self.gather(self.listing.as_ref()?)?;
        self.listing = None;
        Some(found)
    }

    /// `l` 列好了的，同 [`Core::listed`]。
    #[cold]
    #[inline(never)]
    pub fn gather(&self, l: &Listing) -> Option<Vec<Meta>> {
        let mut found = l.take()?;
        for (k, s) in self.sessions.iter().enumerate() {
            if !self.shows(s) {
                found.iter_mut().filter(|m| m.id == s.id).for_each(|m| m.live = Live::Idle);
                continue;
            }
            let i = match found.iter().position(#[cold] |m| m.id == s.id) {
                Some(i) => i,
                None => {
                    found.insert(0, Meta { id: s.id.clone(), ..Meta::default() });
                    0
                }
            };
            self.present(k, &mut found[i]);
        }
        found.retain(|m| !m.sub);
        // 开着的几个，盘上的时刻可能还没有写到。
        meta::sort(&mut found);
        Some(found)
    }

    /// 把正在收的这次回答里已经到了的内容、正在跑的命令已有输出的最后一截，照平常的更新再报一遍：刚接上一个
    /// 跑着的会话的头（切回后台会话的界面、以后来订阅的第二个窗口）靠它补上日志里还没有的那一截。已经写完的行
    /// 在日志里，由头自己读。空闲的会话没有这一截。
    #[lean]
    pub fn replay(&mut self, s: SessionId, sink: Sink) {
        let Core { sessions, io, rec, tmp, .. } = self;
        let sess = &sessions[s.0 as usize];
        if let St::Tool(run) = &sess.st {
            let Some(sh) = &run.sh else { return };
            let (mut id, mut title) = (String::new(), String::new());
            match (run.calls.get(run.cur), &run.bang) {
                (Some(c), _) => {
                    // 参数交给工具以后这边就不留了：从日志里那条回答读回来。
                    let args = call_args(&sess.log, run.line as usize, run.cur, io);
                    announce(s, run.line, c, &args, &mut id, &mut title, sink);
                }
                (None, Some(b)) => bang::running(s, &b.0, sink),
                _ => return,
            }
            tmp.clear();
            sh.recent(rec, tmp);
            if !tmp.is_empty() {
                sink(s, &Update::ToolCallUpdate { id: &id, status: ToolStatus::InProgress, title: None, raw_input: None, delta: None, text: Some(tmp) });
            }
            return;
        }
        let St::Req(r) = &sess.st else { return };
        if r.reply.summary {
            sink(s, &Update::Summary);
        }
        // 正在想、还没有字的，再说一声开始想了。
        if r.first.is_some() && r.reply.calls.is_empty() && r.rec.given(false) + r.rec.given(true) == 0 {
            sink(s, &Update::AgentThoughtChunk { text: "" });
        }
        // 已经到了的思考、回答一块一块从日志读回来，读一块报一块（和流过来的时候一样是几段）。
        for is_text in [false, true] {
            // 读回来的是字符串引号里面的原文：先喂一个引号，后面的照字符串走，一截一截交回来，不切在转义、字的中间。
            let (mut walk, mut off) = (json::Walk::default(), 0);
            walk.feed(b"\"", false, &mut |_, _| {});
            loop {
                let n = sess.log.pending(&r.rec, is_text, off, io);
                let used = walk.feed(&io[..n], n < io.len(), &mut |_, ev| {
                    let json::Ev::Str(raw) = ev else { return };
                    tmp.clear();
                    json::unescape(raw, tmp);
                    sink(s, &if is_text { Update::AgentMessageChunk { text: tmp } } else { Update::AgentThoughtChunk { text: tmp } });
                });
                off += used;
                if n < io.len() || used == 0 {
                    break;
                }
            }
        }
        let mut id = String::new();
        for c in r.reply.calls.iter().filter(|c| !c.id.is_empty()) {
            call_id(r.line, &c.id, &mut id);
            tmp.clear();
            json::unescape(core::str::from_utf8(&c.args).unwrap_or(""), tmp);
            sink(s, &Update::ToolCall { id: &id, name: &c.name, title: "", kind: tool_kind(&c.name), raw_input: tmp });
        }
        // 正写着的一条长命令整条解开过：不留着，平常一段只有几个字。
        if tmp.capacity() > IO {
            *tmp = String::new();
        }
    }

    /// 头从这里读历史。
    pub fn log(&self, s: SessionId) -> &Log {
        &self.sessions[s.0 as usize].log
    }

    /// 照现在的会话，下一次请求的请求体（见 [`Plan::show`]），接到 `out` 后面；日志读不全的什么都不接。交回用的是哪一种接口，写法同配置里的
    /// `driver`；正在回答、索引又还没有照这一家数好的是 `None`。
    #[lean]
    pub fn request(&mut self, s: SessionId, out: &mut Vec<u8>, lp: &mut Loop) -> Option<&'static str> {
        let i = s.0 as usize;
        let (vision, window) = (self.vision(i), self.window(s));
        if self.other(i) && self.sessions[i].how != self.sessions[i].route(&self.conf).how() {
            if !matches!(self.sessions[i].st, St::Idle) {
                return None;
            }
            self.recount(i, lp);
            while matches!(self.sessions[i].st, St::Count(_)) {
                self.counting(i, lp);
                std::thread::sleep(core::time::Duration::from_millis(self.sessions[i].nap));
            }
            self.sessions[i].st = St::Idle;
        }
        let now = if window > 0 { self.used(i) } else { 0 };
        let s = &mut self.sessions[i];
        let mut old = folded(s);
        if let Some(f) = old.as_mut().filter(#[cold] |f| f.len == list::UNKNOWN) {
            let mut l = List::new(*f);
            while let Some(moved) = body::tally(&mut l, &s.log, &mut self.io) {
                std::thread::sleep(core::time::Duration::from_millis(s.nap(moved)));
            }
            f.len = l.made;
        }
        let route = s.route(&self.conf).clone();
        let mut plan = Plan::new(&s.log, s.log.len(), old, &route, most(&route, now, window), &s.conf(&self.conf).system, vision, s.shut(), None, s.seed(), &mut self.io);
        plan.aided(!vision && self.conf.helper());
        plan.show(&s.log, &mut self.io, out);
        Some(["openai-chat", "openai-responses", "anthropic"][route.api() as usize])
    }

    /// 说一句话。空闲时开一个回合。回合进行中的放进待送，跟着下一次请求走：正在收回答就掐断这次回答、马上发，
    /// 正在跑命令就等命令结束（命令不受影响）。
    pub fn say(&mut self, s: SessionId, said: Said, lp: &mut Loop) {
        let i = s.0 as usize;
        // 要先读记忆、技能的，读好了再从这里走一遍（[`Core::recalled`]）。
        if !self.gate(i) {
            let sess = &mut self.sessions[i];
            sess.pending.push(said);
            // 还在读的，读好了自己会往下走。
            if matches!(sess.st, St::Read(_)) {
                return;
            }
        } else if said.bang {
            return self.say_own(s, said, lp);
        } else {
            self.push_user(i, &said.text, &said.tail());
        }
        lp.timer(0, K_KICK | s.0);
    }

    /// 对一个空闲的会话说 `text`，后面接着 `more`：读到哪写到哪，多长都不攒在内存里，所以没写成的不还。
    pub fn ask(&mut self, s: SessionId, text: &str, more: Option<&mut log::More>, lp: &mut Loop) {
        self.gate_now(s.0 as usize);
        self.push_with(s.0 as usize, text, more, "");
        lp.timer(0, K_KICK | s.0);
    }

    /// 同 [`Core::say`]，说的话里没有贴的。
    #[cfg(any(test, feature = "testing"))]
    pub fn prompt(&mut self, s: SessionId, text: &str, lp: &mut Loop) {
        self.say(s, Said { text: text.into(), ..Said::default() }, lp);
    }

    /// 人自己运行的命令正在跑的话，是哪一条。
    pub fn banging(&self, s: SessionId) -> Option<&str> {
        match &self.sessions[s.0 as usize].st {
            St::Tool(run) => run.bang.as_ref().map(|b| &*b.0),
            _ => None,
        }
    }

    /// 等正在跑的命令结束、图看完、`/compact` 压完、记忆读好以后要送的话；不在等的时候是空的。头要显示它们就读这里，不自己留一份。
    pub fn waiting(&self, s: SessionId) -> &[Said] {
        let s = &self.sessions[s.0 as usize];
        let on = match &s.st {
            St::Tool(_) | St::Look(_) => true,
            St::Start => s.hand.is_some(),
            St::Read(r) => r.slow(),
            _ => false,
        };
        if on { &s.pending } else { &[] }
    }

    /// 有没有别处交进来、还没有进日志的（来信、命令和子代理的报告），几份。
    #[inline(never)]
    pub fn noted(&self, s: SessionId) -> usize {
        self.sessions[s.0 as usize].notes.len()
    }

    /// 别的会话、子代理发来，还没有交给模型的几封，照先后：来处那几格（见 [`Note`]）和原文的开头。会话空闲、不会为它们开回合的没有。
    #[cold]
    #[inline(never)]
    pub fn letters(&self, s: SessionId) -> Vec<(&str, &str)> {
        let s = &self.sessions[s.0 as usize];
        let on = !matches!(s.st, St::Idle) || s.roused();
        let mut all = Vec::new();
        for n in s.notes.iter().filter(#[cold] |_| on) {
            match &n.words {
                Words::Letter(l) => all.push((&*n.tail, &*l.head)),
                Words::Here(text) if n.tail.starts_with(",\"from\":") => all.push((&*n.tail, &**text)),
                _ => {}
            }
        }
        all
    }

    /// 说了还没有写进日志的一共几句，不管显示不显示（见 [`Core::waiting`]）：正在回答的、马上就发的也算。
    #[cold]
    pub fn held(&self, s: SessionId) -> usize {
        self.sessions[s.0 as usize].pending.len()
    }

    /// 等着的第 `k` 句不送了，交回来；这一轮照跑。
    #[lean]
    pub fn unsay(&mut self, s: SessionId, k: usize) -> Option<Said> {
        let pending = &mut self.sessions[s.0 as usize].pending;
        (k < pending.len()).then(|| pending.remove(k))
    }

    /// 会话里带着图的几行话，和等着送的几张图（`Said::images`）：新贴的编号接在它们后面。
    #[lean]
    pub(super) fn imaged(&self, s: SessionId) -> (Log, String) {
        let (s, mut held) = (&self.sessions[s.0 as usize], String::new());
        s.pending.iter().for_each(#[cold] |p| also(&mut held, &p.images));
        (s.log.only(#[cold] |e| pics::pictured(e, log::USER)), held)
    }

    /// 日志第 `row` 行那句话里叫 `name` 的图在哪；没有这一张的是 `None`。
    #[cold]
    pub fn image(&self, s: SessionId, row: u32, name: &str) -> Option<String> {
        self.sessions[s.0 as usize].log.image(row as usize, name)
    }

    /// 回合停下（被打断、出错）时没送出去的话：照先后交回并清掉，由头还给人。一条一条的，话和命令（`bang` 的、`/loop` 开头的）不接在一起。会话此时
    /// 可能又在跑了（到点的话开的回合）。排着的循环另外记着，不知道比别的几条先还是后，在最前面。
    pub fn take_back(&mut self, s: SessionId) -> Vec<Said> {
        core::mem::take(&mut self.sessions[s.0 as usize].back)
    }

    /// 打断正在跑的回合。待送的话不发，等头用 [`Core::take_back`] 取走。
    pub fn cancel(&mut self, s: SessionId, lp: &mut Loop) {
        let sess = &mut self.sessions[s.0 as usize];
        if !sess.idle() || !sess.pending.is_empty() {
            (sess.cancel, sess.now) = (true, false);
            lp.timer(0, K_KICK | s.0);
        }
    }

    /// 等着的话不等了：打断这一轮（正在跑的命令也停下），马上由它们另开一轮（`Ctrl+Enter`）。没有等着的什么都不做。
    #[cold]
    pub fn send_now(&mut self, s: SessionId, lp: &mut Loop) {
        if !self.waiting(s).is_empty() {
            self.cancel(s, lp);
            self.sessions[s.0 as usize].now = true;
        }
    }

    /// 这个会话里的全部停下（`/stop`）：打断正在跑的回合，停掉后台命令，取消挂着的 `schedule_wakeup`、`/loop`；已经排着、还没交给模型的
    /// 也不再叫醒它，跟着下一次请求走（见 [`Core::start_request`]），只有循环的不交了，其中人开它的那一句等头取走（[`Core::take_back`]）。
    /// 交回原来有没有东西可停。
    ///
    /// 这是人要停的，重开以后也算数：排着的信留在收件目录里，记下来，重开以后不为它们开回合（见 [`door::settle`]）；循环、定时也记一行
    /// 是人停的，见 [`Core::unwake`]。
    #[lean]
    pub fn stop(&mut self, s: SessionId, lp: &mut Loop) -> bool {
        self.sessions[s.0 as usize].stilled();
        let any = self.wind_down(s, lp);
        self.unwake(s.0 as usize, false);
        let (sess, mut held) = (&self.sessions[s.0 as usize], String::new());
        for n in &sess.notes {
            if let Words::Letter(l) = &n.words {
                held += &l.name;
                held.push('\n');
            }
        }
        if !held.is_empty() {
            door::settle(&sess.dir, sess.log.out(), Some(held));
        }
        any
    }

    /// 同 [`Core::stop`]，不是人要停的：会话要关了、程序要退出了，派出它的停了。什么都不记，重开以后照没有停过的办。
    #[lean]
    pub fn wind_down(&mut self, s: SessionId, lp: &mut Loop) -> bool {
        let mut any = self.busy(s) || self.standing(s).0 > 0;
        self.cancel(s, lp);
        self.stop_jobs(s, (0, u32::MAX), Some(true), lp);
        any |= !self.kids.is_empty() && self.part(s, lp);
        lp.timer_del(K_WAKE | s.0);
        let sess = &mut self.sessions[s.0 as usize];
        any |= sess.wake.take().is_some();
        // 开循环的那一句还没有交出去的，和别的没送出去的话一样还给人；到了点的一次写着「定下一次」，停了就不交了。
        for n in &sess.notes {
            if n.tail.starts_with(TYPED) {
                sess.back.push(Said::of(String::new(), &n.tail));
            }
        }
        sess.unloop();
        for n in &mut sess.notes {
            any |= !core::mem::replace(&mut n.quiet, true);
        }
        self.answered(s.0 as usize, lp);
        self.forget(s.0 as usize, lp);
        any
    }

    /// `/loop` 后面写的 `said`：隔多久、做什么；写的是 `off` 的是 `None`。开不成的交回为什么。什么都不改。
    #[lean]
    fn asks<'a>(&self, sid: SessionId, said: &'a str) -> Result<Option<(Pace, &'a str)>, &'static str> {
        if crate::base::opt::index("off clear stop ", b' ', said).is_some() {
            return Ok(None);
        }
        if preset::denied(self.sessions[sid.0 as usize].off, "schedule_wakeup") {
            return Err(apart!("cold", "the preset turns off wakeups"));
        }
        wakeup::asked(said, self.second_ms).map(Some).ok_or(apart!("cold", "add a prompt after the interval"))
    }

    /// `/loop` 后面写 `said` 的话，开不开循环；开不成的交回为什么。什么都不改。
    #[cold]
    pub fn loops(&self, sid: SessionId, said: &str) -> Result<bool, &'static str> {
        self.asks(sid, said.trim()).map(#[cold] |a| a.is_some())
    }

    /// 人输入了 `/loop`，后面写的是 `said`：开一个循环，换掉原来的和挂着的定时，当场交第一次，正忙的跟着下一次请求走；写的是 `off` 的停掉。
    /// 没有开成的、没有可停的交回为什么。
    #[lean]
    pub fn repeat(&mut self, sid: SessionId, said: &str, lp: &mut Loop) -> Result<(), &'static str> {
        let (i, said) = (sid.0 as usize, said.trim());
        let asked = self.asks(sid, said)?;
        let s = &mut self.sessions[i];
        let Some((pace, prompt)) = asked else {
            lp.timer_del(K_WAKE | sid.0);
            let n = s.notes.len();
            // 到了点、还没交出去的也不交了。
            s.notes.retain(|n| !n.waking());
            if s.wake.take().is_none() && s.notes.len() == n {
                return Err(apart!("cold", "no loop is running"));
            }
            s.unwoken = true;
            self.unwake(i, false);
            return Ok(());
        };
        // 换掉的那个循环还排着的话不交了。
        s.unloop();
        s.woken = s.woken.saturating_add(1);
        let mut w = Wake { id: s.woken, given: 1, at: 0, prompt: prompt.into(), pace, why: String::new() };
        let line = tools::join(&["/loop ", said]);
        let line = line.trim_end();
        let mut tail = Vec::from(TYPED);
        json::esc(line, &mut tail);
        tail.extend_from_slice(wakeup::tail(&w).as_bytes());
        let (text, tail) = (wakeup::wrapped(&w), String::from_utf8(tail).unwrap_or_default());
        match pace {
            Pace::Every(ms) => {
                w.at = fmt::now_ms().saturating_add(ms);
                lp.timer_boot(ms, K_WAKE | sid.0);
            }
            _ => lp.timer_del(K_WAKE | sid.0),
        }
        (s.wake, s.awaits) = (Some(w), true);
        if self.gate(i) {
            self.push_user(i, &text, &tail);
        } else {
            self.sessions[i].notes.push(Note { words: Words::Here(text), tail, quiet: false, kept: false });
        }
        lp.timer(0, K_KICK | sid.0);
        Ok(())
    }

    /// 挂着的到点了：它的话排进去，空闲的开一个回合，正忙的跟着下一次请求走。循环还留着：多久一次定好了的，这就定下一次；由模型定的等它定，
    /// 见 [`Core::lull`]。
    #[lean]
    fn due(&mut self, i: usize, lp: &mut Loop) {
        let s = &mut self.sessions[i];
        let Some(w) = &mut s.wake else { return };
        let note = Note { words: Words::Here(wakeup::wrapped(w)), tail: wakeup::tail(w), quiet: false, kept: false };
        // 上一次的还没有交出去：回合比间隔长的，不攒成好几句一样的。
        let queued = w.pace != Pace::Once && s.notes.iter().any(Note::looped);
        if !queued {
            w.given += 1;
        }
        match w.pace {
            Pace::Once => s.wake = None,
            Pace::Every(ms) => {
                w.at = fmt::now_ms().saturating_add(ms);
                lp.timer_boot(ms, K_WAKE | i as u32);
            }
            _ => w.at = 0,
        }
        if !queued {
            s.notes.push(note);
            kick(lp, i, 0);
        }
    }

    /// 说好的时刻已经过了的，这就办，不等定时器：它总比说好的晚一点点（定它的时候已经过了那一刻，说出去的又只到毫秒），宿主照着时刻来的，那时它还没有响。
    #[cfg(feature = "agent")]
    pub(crate) fn overdue(&mut self, lp: &mut Loop) {
        let now = fmt::now_ms();
        for i in 0..self.sessions.len() {
            if self.sessions[i].wake.as_ref().is_some_and(|w| w.at <= now) {
                lp.timer_del(K_WAKE | i as u32);
                self.due(i, lp);
            }
        }
    }

    /// 回合停下了，循环的下一次还没有定（出错、被打断的也算）：过 [`opt::LOOP_IDLE_MIN`] 分钟再来。它的话还排着的，做完那一次再看。
    #[lean]
    fn lull(&mut self, i: usize, lp: &mut Loop) {
        let s = &mut self.sessions[i];
        let ms = opt::LOOP_IDLE_MIN.get() as u64 * 60 * self.second_ms;
        if !s.roused() && let Some(w) = s.wake.as_mut().filter(|w| w.at == 0) {
            w.at = fmt::now_ms() + ms;
            lp.timer_boot(ms, K_WAKE | i as u32);
        }
    }

    /// 人停了定时、循环，模型还不知道：在日志里记一行，随即撤掉（同退出时后台命令的回报，见 [`Core::halt_one`]），重开以后才知道是人停的，不是跟着程序
    /// 没了的。正忙的等这一轮结束了再记；这一轮停在一半、以后接着做的（`round`），记在它里面，不撤，接着做的时候模型就看见了。
    #[lean]
    fn unwake(&mut self, i: usize, round: bool) {
        let s = &mut self.sessions[i];
        if !s.unwoken || !round && !matches!(s.st, St::Idle) {
            return;
        }
        s.unwoken = false;
        // 又约了一次的、已经告诉过模型的，没有要记的。
        if s.wake.is_some() || !s.awaits || refresh(s, &mut self.io).is_err() {
            return;
        }
        let (from, Some((id, looped))) = (s.log.len(), awaited(&s.log)) else { return };
        let (text, tail) = wakeup::gone(id as u32, true, looped);
        s.jot(&mut self.pen, &text, &tail);
        if !round && s.log.len() > from {
            let _ = s.log.withdraw(from, &mut self.pen, &mut meter());
        }
    }

    /// 发请求以前：模型以为还有定时、循环在等，其实没有了，告诉它一次。人停的，撤掉了到点的那一句或者改它的那一次，程序重开过（这一次运行里一次都
    /// 没有挂过）。
    #[lean]
    fn missed(&mut self, i: usize, sink: Sink) {
        let s = &mut self.sessions[i];
        s.awaits = false;
        if let Some((id, looped)) = awaited(&s.log) {
            let (text, tail) = wakeup::gone(id as u32, s.woken > 0, looped);
            self.push_user(i, &text, &tail);
            sink(SessionId(i as u32), &Update::UserMessageChunk { text: &text });
        }
    }

    /// 撤掉刚被打断的那个回合，交回它的那句话。只在这个回合里模型什么都没做的时候撤：会话空闲，日志的末尾
    /// 就是开回合的那一句和结束的记录。撤掉的两行留在文件里，以后不进请求。
    pub fn withdraw(&mut self, s: SessionId, lp: &mut Loop) -> Option<Vec<Said>> {
        let sess = &mut self.sessions[s.0 as usize];
        if !matches!(sess.st, St::Idle) || refresh(sess, &mut self.io).is_err() {
            return None;
        }
        // 平常停下来的一轮里模型说了话、做了事：到这里就知道不撤。
        let last = sess.log.entries().iter().rfind(|e| !matches!(e.kind, log::OTHER | log::END))?;
        if matches!(last.kind, log::ASSISTANT | log::TOOL) { None } else { self.idle_turn(s, lp) }
    }

    /// 见 [`Core::withdraw`]：末尾没有模型的话，细看这一轮是不是真的什么都没做。
    #[lean]
    fn idle_turn(&mut self, s: SessionId, lp: &mut Loop) -> Option<Vec<Said>> {
        let sess = &mut self.sessions[s.0 as usize];
        // 这一轮里换过模型的，记在结束那一行后面。
        let e = sess.log.entries();
        let e = &e[..=e.iter().rposition(|e| e.kind != log::OTHER)?];
        // 跟在这一句后面一起送的回报、别的会话的消息、说定时没了的那一句，不是模型做的事：越过它们。撤了以后都会再给一遍。回答是空的时候
        // 告诉模型的那一句也越过。发它以前自动压的、合好的最早几轮、图
        // 写成的文字也越过，跟着它走。
        let bang = |e: &log::Entry| e.flags & log::SHELL == log::SHELL;
        let with = |e: &log::Entry| e.kind == log::COMPACT || e.kind == log::OTHER && matches!(e.n, log::EARLY | log::DESCRIBED) || e.kind == log::USER && !bang(e) && e.flags & (log::JOB | log::GONE | log::PEER | log::CUT) != 0;
        let said = e[..e.len().checked_sub(1)?].iter().rposition(|e| !with(e))?;
        // 前一行不算数的，是刚撤到了一轮的中间，接着说的这一句开的回合。
        let starts_turn = (0..said).rfind(|&k| !e[k].midway() && !sess.log.aside(k, &mut self.io)).is_none_or(|k| matches!(e[k].kind, log::END | log::OTHER | log::COMPACT));
        // 到点交进来的那一句不是人说的，不撤；人自己运行的命令已经做了事，也留着。
        if e[said].kind != log::USER || bang(&e[said]) || e[said].flags & (log::WOKE | log::PEER) != 0 || e[e.len() - 1].kind != log::END || !starts_turn {
            return None;
        }
        self.retract(s, Take::Undo, lp)
    }

    /// 撤掉人最近说的一句和它以后的，交回那句话；一起送的几句算一句，一条一条交回（见 [`Core::take_back`]）。最后一轮里没有人说的话的，撤掉整轮，交回空的；
    /// 最后做的是压缩的只撤压缩，也交回空的；在一轮中间自动压的不单独撤，跟着它前面的话走。
    /// 有话在等命令结束的，先交回最后说的那一句，日志不动。没有可撤的、正忙着的是 `None`。
    #[lean]
    pub fn undo(&mut self, s: SessionId, lp: &mut Loop) -> Option<Vec<Said>> {
        let sess = &mut self.sessions[s.0 as usize];
        // 刚说的一条命令也在那里，还没有开始：同刚说的话，正忙着。
        if matches!(sess.st, St::Start | St::Read(_)) && sess.hand.is_none() {
            return None;
        }
        sess.pending.pop().map(#[cold] |p| vec![p]).or_else(|| self.retract(s, Take::Undo, lp))
    }

    /// 撤回没有写进日志：重开以后，撤掉的又回来。写进了没有要等写盘线程，撤回以后当场问一次，以后它每写完一批再问；说一次。
    pub fn unkept(&mut self, s: SessionId) -> bool {
        self.sessions[s.0 as usize].recant && self.lost_undo(s)
    }

    #[cold]
    #[inline(never)]
    fn lost_undo(&mut self, s: SessionId) -> bool {
        let s = &mut self.sessions[s.0 as usize];
        let wrote = s.log.landed();
        s.recant = wrote.is_none();
        wrote == Some(false)
    }

    /// 撤掉同样的几行，把开头的几句照原样再发一遍。没有可重做的、正忙着的交回 false。
    pub fn redo(&mut self, s: SessionId, lp: &mut Loop) -> bool {
        self.retract(s, Take::Redo, lp).is_some()
    }

    /// `/edit`：人最近说的一句，日志不动；前一个是它在哪，改好了交给 [`Core::edit`]。最后一轮不是人开的、最后做的是清空的、正忙着的是 `None`。
    #[lean]
    pub fn latest(&mut self, s: SessionId) -> Option<((u32, u32), Vec<Said>)> {
        let i = s.0 as usize;
        let (from, notes) = self.turn(i, Take::Look)?;
        let mut said = Vec::new();
        // 后来到的回报、别的会话来的不是人说的。
        for n in notes {
            let (typed, own) = (typed(&n.tail), !n.waking() && n.job().is_none() && !n.peer());
            if let Words::Here(text) = n.words
                && (typed.is_some() || own)
            {
                said.push(Said::of(typed.unwrap_or(text), &n.tail));
            }
        }
        (!said.is_empty()).then(|| ((self.sessions[i].log.rev(), from as u32), said))
    }

    /// 改好了：撤掉 `at`（见 [`Core::latest`]）那一句和它以后的，同 [`Core::undo`]；接着由头把改过的发出去。它已经不在了的、正忙着的交回 false。
    #[cold]
    pub fn edit(&mut self, s: SessionId, at: (u32, u32), lp: &mut Loop) -> bool {
        self.retract(s, Take::From(at), lp).is_some()
    }

    /// 照 `how` 该从第几行撤起；那几行里开头的几句话，和落在后面的回报（`quiet` 的）。
    #[lean]
    fn turn(&mut self, i: usize, how: Take) -> Option<(usize, Vec<Note>)> {
        let s = &mut self.sessions[i];
        // 最近说的话没写进去、还没来得及还给人的，不去撤它前面的那一轮。
        if !matches!(s.st, St::Idle) || refresh(s, &mut self.io).is_err() || s.unsaved.iter().any(|u| u.0 >= s.log.len()) {
            return None;
        }
        let e = s.log.entries();
        let said = |e: &log::Entry| e.kind == log::USER && e.flags & log::CUT == 0;
        let person = |e: &log::Entry| said(e) && e.flags & (log::WOKE | log::PEER) == 0;
        // 最后一轮从哪起：它最后一句前面的那个结束行以后。有计划地停下、重开以后接着做的是同一轮。分叉以前的不撤。
        let open = e[..e.iter().rposition(said)?].iter().rposition(|e| e.kind == log::END && e.n != prompt::RESTARTED).map_or(0, |k| k + 1).max(s.log.own());
        let mut from = open + e[open..].iter().rposition(person).or_else(|| e[open..].iter().position(said))?;
        // 紧挨着的几句是一起送的。
        while let Some(k) = e[open..from].iter().rposition(|e| e.kind != log::OTHER).filter(|k| person(&e[open + k])) {
            from = open + k;
        }
        // 最后做的是压缩：只撤它。重做的、改了再发的、在一轮中间自动压的连它一起；清空过的不重做，人刚说过前面的都不要。
        let last = |e: &[log::Entry]| e.iter().rposition(|e| e.kind != log::OTHER);
        let alone = |k: usize| last(&e[..k]).is_none_or(|k| e[k].kind == log::END) || s.log.near(k, false).after("\"trigger\":\"auto\"").is_none();
        if let Some(k) = last(e).filter(|&k| e[k].kind == log::COMPACT && alone(k)) {
            if matches!(how, Take::Undo) {
                from = k;
            } else if matches!(how, Take::From(_)) {
                // 手机应用写明从哪一轮撤起，清空也一起撤。界面改的那一句（[`Core::latest`]）后面没有清空。
            } else if s.log.near(k, false).after("\"trigger\":\"clear\"").is_some() {
                return None;
            }
        }
        if let Take::From((rev, row)) = how {
            from = Some(row as usize).filter(|_| s.log.kept(rev) > row)?;
        }
        // 开头的几句和落在里面的回报；`quiet` 的不是开头的。
        let (mut notes, mut later) = (Vec::new(), false);
        for (k, e) in e.iter().enumerate().skip(from) {
            later |= !matches!(e.kind, log::USER | log::OTHER);
            if e.kind == log::USER && e.flags & log::AGENT == log::AGENT && kids::sent_in(&s.log, from..k, e.n) {
                continue;
            }
            if said(e) && (!later || e.flags & (log::JOB | log::PEER) != 0) {
                let (text, tail) = words(&s.log, k, &mut self.io)?;
                notes.push(Note { words: Words::Here(text), tail, quiet: later, kept: true });
            }
        }
        Some((from, notes))
    }

    /// 撤掉的几行里启动的后台命令停下、不再回报，约下的、改过的 `schedule_wakeup` 取消。更早启动的命令的回报落在这几行里的，跟着下一次请求
    /// 再给一遍：命令已经结束了，模型得知道；别的会话发来的也是。
    #[lean]
    fn retract(&mut self, sid: SessionId, how: Take, lp: &mut Loop) -> Option<Vec<Said>> {
        let i = sid.0 as usize;
        let (from, notes) = self.turn(i, how)?;
        let s = &mut self.sessions[i];
        let e = s.log.entries();
        let started = (from..e.len()).find(|&k| e[k].kind == log::TOOL && e[k].flags & log::JOB != 0);
        let sent: Vec<u32> = e[from..].iter().filter_map(log::Entry::agent).collect();
        // 循环只跟着开它的那一句走，它的哪一次撤掉了都照常。
        let once = s.wake.as_ref().is_none_or(|w| w.pace == Pace::Once);
        let its = |e: &log::Entry| s.wake.as_ref().is_some_and(|w| numbered(e, w.id as u16));
        let woke = e[from..].iter().any(|e| once && timed(e) || e.kind == log::USER && e.flags & log::LOOP != 0 && its(e));
        // 被撤的几句带过的几样事实，要照前面的重找。撤掉压缩的都重找：换掉的几行又看得到了，关着的几样它没有抄。
        let told = e[from..].iter().fold(0, |all, e| all | match e.kind {
            log::USER => e.n,
            log::COMPACT => prompt::ALL_FACTS,
            _ => 0,
        }) & prompt::ALL_FACTS;
        // 压缩以前的思考又带得回去了（见 [`Core::recount`]）：下一次请求重数。
        let back = s.how.api == Api::Anthropic && e[from..].iter().any(|e| e.kind == log::COMPACT);
        let first = started.map(|k| self.job_no(sid, k as u32)).filter(|&n| n > 0).unwrap_or(u32::MAX);
        let s = &mut self.sessions[i];
        // 重做的带上原来带过的记忆、技能的列表，请求的前面一字不变，也不用再读盘。
        let mut shelf = if matches!(how, Take::Redo) && s.off & preset::SHELL == 0 { recall_facts(s, from, s.log.len(), told & 1 << prompt::USER, &mut self.io) } else { Default::default() };
        if s.off & preset::MEMORY != 0 {
            shelf[0].clear();
        }
        // 日志正写不进去的，也当撤掉了：能写了补记（见 [`log::Log::withdraw`]）。
        let _ = s.log.withdraw(from, &mut self.pen, &mut meter());
        if back {
            s.how = s.how.nobody();
        }
        // 又回到换模型以前的那一条了。
        s.stray.set((u32::MAX, 0, 0));
        s.unsaved.retain(|u| u.0 < from);
        recall_facts(s, 0, from, told, &mut self.io);
        let given = !shelf[0].is_empty();
        s.shelf = shelf;
        write_meta(s, &self.conf);
        self.recheck(i, lp);
        self.stop_jobs(sid, (first, u32::MAX), None, lp);
        self.recant(i, &sent, lp);
        let s = &mut self.sessions[i];
        s.awaits = true;
        // 撤掉的几行里起的。
        let gone = |n: u32| n >= first || sent.contains(&n);
        if woke {
            s.stilled();
            s.wake = None;
            lp.timer_del(K_WAKE | i as u32);
        }
        // 早结束的排在前面。
        let mut rest = core::mem::take(&mut s.notes);
        rest.retain(|n| !(woke && n.waking()) && !n.job().is_some_and(&gone));
        let (mut back, other) = (Vec::new(), s.wake.is_some());
        for n in notes {
            let (again, typed) = (matches!(how, Take::Redo) && !n.quiet, typed(&n.tail));
            // 重做开循环的那一句，就是照它再开一个；后来又开了别的，只把它再说一遍。
            if again && !other && n.opens() && typed.as_deref().is_some_and(|t| self.repeat(sid, t.strip_prefix("/loop").unwrap_or(t), lp).is_ok()) {
                continue;
            }
            // 报告是上面挑过的：同一个子代理叫起来过几次，编号是同一个。
            let keep = n.peer() || kids::told(&n.tail) || n.job().is_some_and(|job| job < first);
            match n.words {
                Words::Here(text) if again => {
                    self.push_user(i, &text, &n.tail);
                    lp.timer(0, K_KICK | sid.0);
                }
                words if keep => self.sessions[i].notes.push(Note { words, quiet: true, ..n }),
                // `typed` 排在第几格都认：旧版写的不在最前面（`shell` 在最前面）。
                Words::Here(text) if typed.is_some() || !n.waking() && n.job().is_none() => back.push(Said::of(typed.unwrap_or(text), &n.tail)),
                _ => {}
            }
        }
        let s = &mut self.sessions[i];
        s.notes.append(&mut rest);
        // 撤掉的那一轮里 AI 可能刚改过目录：下一回合再看一遍。
        s.stale |= given;
        s.shelf = Default::default();
        // 重做、编辑的马上又发一次请求，那里会告诉它。
        if matches!(how, Take::Undo) {
            self.unwake(i, false);
            self.sessions[i].recant = true;
        }
        Some(back)
    }

    /// 一句话写进日志，前面带上和上次不一样的事实；会话从空闲变成等着发请求。`tail` 不空的是别处交进来的（见 [`log::user`]）。
    fn push_user(&mut self, i: usize, text: &str, tail: &str) {
        self.push_with(i, text, None, tail);
    }

    /// 同 [`Core::push_user`]，`more` 是接在 `text` 后面的。交回写了没有（真的进了文件没有要以后才知道）。
    #[optimize(size)]
    fn push_with(&mut self, i: usize, text: &str, mut more: Option<&mut log::More>, tail: &str) -> bool {
        if self.sessions[i].sub && more.is_none() && verbatim(tail) {
            let (text, tail) = kids::personal(text, tail);
            return self.push_with(i, &text, None, &tail);
        }
        #[cfg(any(target_os = "android", test, feature = "testing", phone))]
        if self.os.is_empty() {
            self.os = tools::linux::os(self.conf.env);
        }
        if self.os.is_empty() {
            self.os = prompt::os_name();
        }
        // 这一家的资料没有取来的，这一次再取；选着模型分级的一档的，照它现在填的模型。
        if !self.looks.is_empty() || self.sessions[i].route(&self.conf).tier > 0 {
            self.again(i);
        }
        let s = &mut self.sessions[i];
        let person = human(tail);
        s.log.anew = person;
        let fresh = refresh(s, &mut self.io);
        s.log.anew = false;
        // 前面有一行没写成、还没报出来：这一回合反正到此为止，人说的这一句也不写，和前面没写成的一起还，先后不会反。
        let wrote = fresh.is_ok() && !(person && s.fault) && {
            #[cfg(not(any(test, feature = "testing")))]
            let now = (fmt::now_ms() / 1000) as i64;
            #[cfg(any(test, feature = "testing"))]
            let now = crate::testkit::CLOCK.get();
            let r = s.route(&self.conf);
            let mut facts = prompt::facts(&self.os, &self.who, &s.cwd, &s.id, &r.model, &r.effort, now, fmt::utc_offset(now));
            #[cfg(any(target_os = "android", test, feature = "testing", phone))]
            facts[0].push_str(&tools::linux::told(self.conf.env));
            let unsure = r.unsure();
            let used = if s.off != 0 { preset::mute(s.off, &mut facts, &s.facts) } else { String::new() };
            let used = if unsure { pick::UNSURE } else { &used };
            let mut context = prompt::due(facts, &mut s.facts);
            if s.single.is_some() {
                s.brief(&mut context);
            }
            // 平常的会话，头一句以后只看这一格；宿主自己的那一段不在里面。
            if s.taught != prompt::ALL_TAUGHT || cfg!(feature = "agent") {
                s.teach(&mut context);
            }
            if s.shelf[0].len() + s.shelf[1].len() > 0 {
                s.recall(tail, &mut context);
            }
            // 日志头一行也记着用的是哪一张：`meta.json` 没了，[`scan`] 照它补。
            let mark = s.rest.get(..s.cut).filter(|_| s.log.len() == 0).unwrap_or_default();
            s.log.append(&mut self.pen, &mut meter(), &mut |o| log::user_with(o, &context, text, more.as_deref_mut(), &[tail, mark, used])).is_ok()
        };
        if person && more.is_none() {
            let row = if wrote { s.log.len() } else { 0 };
            s.owe(row.wrapping_sub(1), Said { row: row as u32, ..Said::of(text.into(), tail) });
        }
        s.fault |= !wrote;
        if person {
            // 人说了话：和别的会话的来回从头算起。
            s.hops = 0;
            s.stir(&self.top);
        }
        if wrote && person && untitled(s) {
            // 这一轮没走完程序就没了的，也列得出来。
            s.preview += &meta::title(s.unsaved.last().map_or(text, |u| &u.1.text));
            write_meta(s, &self.conf);
        }
        s.st = St::Start;
        wrote
    }

    /// 事件循环交来的一件事。不是核心的 token（界面自己的）不理。
    pub fn on_event(&mut self, ev: Event, lp: &mut Loop, sink: Sink) {
        self.handle(ev, lp, &mut *sink);
        if !self.kids.is_empty() {
            self.mind(lp, sink);
        }
    }

    fn handle(&mut self, ev: Event, lp: &mut Loop, sink: Sink) {
        if ev.token & KIND == ev::SIGNAL {
            if ev.token & 0xFF == sys::SIGCHLD as u32 {
                sys::reap();
                for i in 0..self.sessions.len() {
                    self.child_check(i, lp, sink);
                }
                let mut k = 0;
                while k < self.jobs.len() {
                    // 收掉了一条，后面的就往前挪了一个。
                    self.jobs[k].check();
                    k += !self.job_done(k, lp, sink) as usize;
                }
            } else if ev.token == ev::LANDED {
                if self.eye.as_ref().is_some_and(|e| e.1 == 0) {
                    self.attend(lp);
                }
                self.landed(lp, sink);
            }
            return;
        }
        if ev.token & KIND == K_NEWS {
            return self.hark();
        }
        if ev.token & KIND == K_MODELS {
            return self.look_done((ev.token & !KIND) as sys::Fd, lp);
        }
        if matches!(ev.token & KIND, K_JOB | K_LIMIT) {
            return self.job_event(ev.token, lp, sink);
        }
        let i = (ev.token & !KIND) as usize;
        if i >= self.sessions.len() {
            return;
        }
        match ev.token & KIND {
            K_KICK => {
                // 这一次把排着的都办了：同一批里后来又定下的不用再来，不然会赶在下一次重试的前面。
                lp.timer_del(ev.token);
                let s = &self.sessions[i];
                if (s.hand.is_some() || matches!(s.st, St::Load(_) | St::Read(_) | St::Fold(_) | St::Copy(_) | St::Count(_))) && self.aside(i, lp, sink) {
                    return;
                }
                let s = &mut self.sessions[i];
                // 打断和回合的结束撞在一起时会话已经空了：没有要打断的，排着的话照常往下办。
                if core::mem::take(&mut s.cancel) && !matches!(s.st, St::Idle) {
                    self.do_cancel(i, lp, sink);
                } else if matches!(s.st, St::Start) || matches!(s.st, St::Idle) && s.roused() && (self.kids.is_empty() || self.pass(i)) && self.gate(i) {
                    self.start_request(i, lp, sink);
                } else {
                    let s = &mut self.sessions[i];
                    // 正在收回答时人又说了话：这次回答到此为止，带着新说的话重发。有一行没写成的也到此为止：反正记不下来，重发以前会报出来。
                    if matches!(s.st, St::Req(_)) && (!s.pending.is_empty() || s.log.out().lost()) && let St::Req(r) = core::mem::replace(&mut s.st, St::Start) {
                        self.drop_reply(i, r, lp, sink);
                        self.start_request(i, lp, sink);
                    }
                }
            }
            K_NET => self.net(i, lp, sink),
            K_GIST | K_SIGHT => self.side(ev.token & KIND, i, lp, sink),
            K_DOOR => self.knocked(i, lp),
            K_PIPE => self.pipe(i, lp, sink),
            // 要发的还在硬盘上（见 [`Core::net`]），平常也会等一下：不经过少用的那一段。
            K_TIME if matches!(&self.sessions[i].st, St::Req(r) if !r.reply.finished) => self.net(i, lp, sink),
            K_TIME => self.timed_out(i, lp, sink),
            // 同 [`K_WAKE`]：循环里又有了的，是后来那一条的。
            K_KEEP if !lp.armed(ev.token) => drop(unkeep(i, &mut self.sessions[i], lp)),
            // 同一批里先办的事可能刚把它改到以后：循环里又有它的定时器了，取出来的这一件就不算数。
            K_WAKE if !lp.armed(ev.token) => self.due(i, lp),
            _ => {}
        }
    }

    /// 对话以外的连接：写摘要的，看图的。
    #[cold]
    fn side(&mut self, kind: u32, i: usize, lp: &mut Loop, sink: Sink) {
        if kind == K_GIST { self.hear(i, lp) } else { self.seen(i, lp, sink) }
    }

    /// 平常走不到的几格：扫日志、压缩、看图，读记忆的时候又有别的事。交回 false 的照平常的办。
    #[lean]
    fn aside(&mut self, i: usize, lp: &mut Loop, sink: Sink) -> bool {
        let s = &mut self.sessions[i];
        match s.st {
            St::Load(_) => self.load(i, lp, sink),
            St::Read(_) if s.cancel => {
                let done = self.recalled(i, lp, sink);
                crate::base::split::settled();
                return done;
            }
            St::Read(_) => {}
            St::Fold(_) if !s.cancel || s.idle() => self.fold(i, lp, sink),
            St::Count(_) if !s.cancel || s.idle() => self.counting(i, lp),
            // 打断也等它写完：断在一行的中间，后面的就接不下去了。
            St::Copy(_) => self.copy(i, lp, sink),
            St::Look(_) => self.seen(i, lp, sink),
            // `/compact` 等着的到了；叫停了的、没有可压的了（日志在外面改过）就不压了。它不是一个回合，日志里什么都不记；等着的话还给人。
            St::Start if s.hand.is_some() => {
                let stop = core::mem::take(&mut s.cancel);
                // 附了要求，可是发不了请求：说出少了什么，不压。
                let lack = if stop || s.gist.is_some() || s.hand.as_ref().is_some_and(|h| h.asked.is_empty()) { None } else { self.lack(i, lp) };
                let why = lack.as_deref().filter(|why| !why.is_empty());
                if stop || why.is_some() || !self.press(i, lp) {
                    self.forget(i, lp);
                    let s = &mut self.sessions[i];
                    (s.hand, s.st) = (None, St::Idle);
                    s.leave(if stop { "interrupted" } else { "error" });
                    self.change_over(i, lp);
                    kick(lp, i, 0);
                    let stop = if why.is_some() { StopReason::EndTurn } else { StopReason::Cancelled };
                    sink(SessionId(i as u32), &Update::TurnEnd { stop, error: why });
                    if !self.sessions[i].pending.is_empty() {
                        self.start_request(i, lp, sink);
                    }
                }
            }
            _ => return false,
        }
        true
    }

    /// 接着扫日志；扫完了，这时说过的话照平常说（打断也排在它后面办）。读不了的报出来，话还给头：会话停在这里，再打开、再说话时接着扫。没有转换过的每次都照样报。
    #[lean]
    fn load(&mut self, i: usize, lp: &mut Loop, sink: Sink) {
        let s = &mut self.sessions[i];
        match scan(s, &self.conf, &mut self.io, &mut self.pen) {
            Ok(Some(ms)) => lp.timer(ms, K_KICK | i as u32),
            Ok(None) => {
                self.shelve(i, lp);
                if self.sessions[i].unseen > 0 {
                    self.seen_now(i);
                }
                self.publish(i, false);
                if self.sessions[i].called || !self.callers.is_empty() {
                    self.greet(i, "", lp);
                }
                let s = &mut self.sessions[i];
                if !s.pending.is_empty() {
                    let said = core::mem::take(&mut s.pending);
                    self.say_all(SessionId(i as u32), said, lp);
                } else if s.roused() {
                    // 扫的时候到了的信这时才答。
                    kick(lp, i, 0);
                }
            }
            Err(e) => {
                s.cancel = false;
                s.give_back();
                let why = if e.kind() == std::io::ErrorKind::InvalidData { UNDONE } else { NOT_READ };
                refuse(i, why, sink);
                // 为了一封信打开的，没有人在等着看它：放开，不占着它的日志。
                match self.sessions[i].called {
                    true => self.turn_away(i, why, lp),
                    false => self.greet(i, why, lp),
                }
            }
        }
    }

    /// 索引里的长度是不是照现在这一家数的：不是的（换了接口、换了一家）重数，交回 true，数完了再来。
    ///
    /// anthropic 的签名盖着前面的每一条消息：压缩换掉了前面的几条，压缩以前的思考就都带不回去了。日志里记着对方不认过的（[`log::UNSEALED`]），那一
    /// 行以前的也都不带：改过 `prompt.md`、换过密钥的会话，不用每次重开都先被退回来一次。
    #[cold]
    #[inline(never)]
    fn recount(&mut self, i: usize, lp: &mut Loop) -> bool {
        let s = &mut self.sessions[i];
        let mut how = s.route(&self.conf).how();
        let old = if how.api == Api::Anthropic { folded(s) } else { None };
        let e = s.log.entries();
        let (upto, at) = old.map_or((0, 0), |f| (f.upto as usize, f.at as usize));
        // 第几行以前的不带。从后往前找那一笔；同一回合里还有一笔的，是总也不认的一家（中转站每次换一个账号）：这一回合到完都不再带，不然每一步都白问
        // 一次，后台写的那一份也总是从头再来。写成循环：`rev().find()` 会另占平常的代码。
        let (mut bare, mut end, mut met) = (at, e.len(), false);
        for k in (at..e.len()).rev() {
            if e[k].kind == log::END {
                if met {
                    break;
                }
                end = k;
            } else if e[k].early() && s.log.near(k, false).after(log::UNSEALED).is_some() {
                if met {
                    (bare, how.unsealed) = (end, end == e.len());
                    break;
                }
                (bare, met) = (k, true);
            }
        }
        // 带着思考的头一条不比它早：已经照着数过了。
        if s.how == how && e[upto..].iter().position(own).is_none_or(|n| upto + n >= bare) {
            return false;
        }
        // 后台那一份的请求还在照原来的发。
        self.forget(i, lp);
        let s = &mut self.sessions[i];
        // 没数完就停下的，下一次从头数。
        let from = core::mem::replace(&mut s.how, how.nobody());
        s.st = St::Count(Recount::new(&mut s.log, from.api, how, bare));
        lp.timer(0, K_KICK | i as u32);
        true
    }

    /// 平常都是 chat，不用比。换到 chat 没数完就停下的，还写着一家（[`api::How::nobody`]）。
    fn other(&self, i: usize) -> bool {
        self.sessions[i].how.who.is_some() || self.sessions[i].route(&self.conf).api() != Api::Chat
    }

    /// 接着重数。
    #[lean]
    fn counting(&mut self, i: usize, lp: &mut Loop) {
        let s = &mut self.sessions[i];
        let St::Count(r) = &mut s.st else { return };
        let ms = match body::recount(r, &mut s.log, &mut self.io) {
            Some(moved) => s.nap(moved),
            None => {
                (s.how, s.st) = (core::mem::take(&mut r.how), St::Start);
                0
            }
        };
        lp.timer(ms, K_KICK | i as u32);
    }

    /// 写盘线程办完了一段，一个域名解析完了，或者记忆读好了：等它们的接着走。
    fn landed(&mut self, lp: &mut Loop, sink: Sink) {
        for i in 0..self.sessions.len() {
            match &self.sessions[i].st {
                // 等着重试的也不等到点：再发一次也记不下来。
                St::Req(_) | St::Start if self.sessions[i].log.out().lost() => lp.timer(0, K_KICK | i as u32),
                St::Req(r) if r.conn.fd() < 0 => self.net(i, lp, sink),
                St::Req(r) => watch(K_NET | i as u32, &r.conn, lp),
                St::Copy(_) | St::Look(_) => drop(self.aside(i, lp, sink)),
                St::Read(_) => {
                    self.recalled(i, lp, sink);
                    crate::base::split::settled();
                }
                St::Tool(run) => match &run.sh {
                    None => self.run_calls(i, lp, sink),
                    Some(sh) if sh.cap.file.is_some() => self.filed(i, lp, sink),
                    _ => {}
                },
                St::Idle if !self.sessions[i].unsaved.is_empty() => {
                    let s = &mut self.sessions[i];
                    match s.log.landed() {
                        None => {}
                        Some(true) if s.unsaved.iter().all(|u| u.0 < s.log.len()) => s.unsaved.clear(),
                        // 回合停下以后才知道没写成的，补报一次。
                        Some(_) => self.finish_turn(i, "error", Some(NO_LOG), StopReason::EndTurn, lp, sink),
                    }
                }
                _ => {}
            }
            if self.sessions[i].gist.is_some() {
                self.hear(i, lp);
            }
            let s = &mut self.sessions[i];
            let ear = s.log.ear();
            if ear > disk::Out::MAIL {
                // 目录重新建过的，原来那个没有人连得上了。
                if s.ear > 0 {
                    lp.del(s.ear);
                    sys::close(s.ear);
                }
                s.ear = ear;
                lp.set(ear, K_DOOR | i as u32, ev::READ);
            } else if ear == disk::Out::MAIL {
                self.visit(i, lp);
            }
        }
        self.jobs.iter().for_each(|j| listen(j, lp));
    }

    /// 日志停在一条说到一半的回答上。
    fn half(&self, i: usize) -> bool {
        self.sessions[i].log.last().is_some_and(|e| e.kind == log::ASSISTANT && e.flags & log::INKED != 0)
    }

    /// 别处交进来的话写进日志，照来的先后。刚派出去的子代理先登记：后台命令的回报里就写着派了谁，那一行要在它前面。
    #[lean]
    fn deliver(&mut self, i: usize, sink: Sink) {
        for k in 0..self.kids.len() {
            if self.kids[k].parent as usize == i && self.kids[k].due {
                self.enter(k);
            }
        }
        let s = &mut self.sessions[i];
        let notes = core::mem::take(&mut s.notes);
        // 循环是人开的：它开的一轮和人说了话一样，和别的会话的来回从头算起。落在一轮中间的不算，那时的次数是来信带来的；一起排着信的，读到信就又
        // 照信的走。
        if matches!(s.st, St::Idle) && notes.iter().any(Note::looped) {
            s.hops = 0;
        }
        for (k, n) in notes.into_iter().enumerate() {
            let Words::Here(text) = &n.words else {
                self.receive(i, k, n, sink);
                continue;
            };
            self.push_user(i, text, &n.tail);
            sink(SessionId(i as u32), &Update::UserMessageChunk { text });
        }
    }

    /// 发下一次请求。待送的话、别处交进来的话只在这里进日志（各报一条 `UserMessageChunk`），跟着这次请求走。
    #[optimize(size)]
    fn start_request(&mut self, i: usize, lp: &mut Loop, sink: Sink) {
        if self.sessions[i].aired / 4 != Live::BusyElsewhere as u8 {
            self.publish(i, true);
        }
        if !self.sessions[i].pending.is_empty() {
            if self.waited(i, lp, sink) {
                return;
            }
        } else if self.half(i) && refresh(&mut self.sessions[i], &mut self.io).is_ok() && self.half(i) {
            // 上一次说到一半断了：让模型接着说（人又说了话的听人的，和说话掐断回答一样）。
            self.push_user(i, prompt::REPLY_CUT, ",\"cut\":true");
        }
        if !self.sessions[i].notes.is_empty() {
            self.deliver(i, sink);
        }
        if self.sessions[i].awaits && self.sessions[i].wake.is_none() {
            self.missed(i, sink);
        }
        // 这几句可能还没写进文件：不等，请求从写盘线程的队列里读得到它们。盘慢的时候每一次请求都省下一次写的时间。
        let read = refresh(&mut self.sessions[i], &mut self.io);
        if self.sessions[i].fault {
            return self.end_turn(i, "error", Some(NO_LOG), lp, sink);
        }
        let Some(lack) = self.lack(i, lp) else {
            self.sessions[i].st = St::Start;
            return;
        };
        let (vision, window) = (self.vision(i), self.window(SessionId(i as u32)));
        let why = if lack.is_empty() && read.is_err() { NOT_READ } else { &lack };
        if !why.is_empty() {
            return self.give_up(i, why, lp, sink);
        }
        // 模型看不了图，又另外配了看得了的：没有写成文字的图先请它看。
        let other = !vision && !self.conf.sight.is_empty();
        if other && self.look(i, lp, sink) {
            return;
        }
        if self.other(i) && self.recount(i, lp) {
            return;
        }
        // 到线了的先压；压缩过的，先要知道检查点多长。平常只走到这个 `if`。
        let now = if window > 0 { self.used(i) } else { 0 };
        let (s, line) = (&mut self.sessions[i], line(window));
        let old = folded(s);
        if (s.gist.is_some() || old.is_some_and(|f| f.len == list::UNKNOWN) || now > line.min(window - spare(window)) || s.over || s.fresh) && self.press(i, lp) {
            return;
        }
        let s = &mut self.sessions[i];
        // 日志只往后加，所以不用逐条比：前面发过的会变，只有排在对话前面的变了。压缩、撤回以后的一次本来就会断，不算；头一次不算。
        // 预设关掉的几样里只看工具说明用得到的（见 `body.rs` 的 `some`）：环境信息、教学不在前面。
        let (off, typed) = (s.shut(), preset::TYPED);
        let given = (off & preset::CALLED | (off & typed == typed) as u32) << 1 | (vision && off & preset::VIEW == 0) as u32;
        let face = (s.conf(&self.conf).front.wrapping_add(given as u64), (s.log.rev() as u64) << 32 | old.map_or(0, |f| f.at) as u64);
        let was = core::mem::replace(&mut s.face, face);
        s.broke |= was.0 != 0 && was.0 != face.0 && was.1 == face.1;
        let seen = s.log.len();
        let route = s.route(&self.conf).clone();
        let most = most(&route, now, window);
        let mut plan = Plan::new(&s.log, seen, old, &route, most, &s.conf(&self.conf).system, vision, s.shut(), None, s.seed(), &mut self.io);
        #[cfg(feature = "agent")]
        plan.equip(&self.kit.defs);
        if other {
            plan.aided(self.conf.helper());
        }
        let kept = unkeep(i, s, lp);
        let conn = match dial(&route, s.seed(), plan.len(), (most, s.cap), kept, self.trust.clone(), &mut self.io) {
            Ok(c) => c,
            Err((why, fatal)) => return self.retry(i, Fault { why, most: if fatal { 0 } else { opt::RETRIES.get() }, after: None, again: false, seal: false, vague: false, image: false }, lp, sink),
        };
        let api = route.api();
        let Ok(mut rec) = s.log.stream() else {
            return self.end_turn(i, "error", Some(NO_LOG), lp, sink);
        };
        if api != Api::Chat {
            rec.count(Box::new(api::Enc::by(&s.how)));
        }
        watch(K_NET | i as u32, &conn, lp);
        s.st = St::Req(Box::new(Req { route, conn, plan, sse: api::Sse::new(api, seen as u32), reply: Reply::default(), rec, t0: fmt::mono_ms(), first: None, line: seen as u32 }));
    }

    fn net(&mut self, i: usize, lp: &mut Loop, sink: Sink) {
        let Core { sessions, io, tmp, .. } = self;
        let s = &mut sessions[i];
        // 没有请求：留着的连接有了动静，多半是对面关了。都没有的，是同一批里先办的事已经不要那条连接了，这一件不算数。
        if !matches!(s.st, St::Req(_)) {
            if let Some(c) = &mut s.kept {
                if c.rested(io).0 {
                    c.doze();
                } else {
                    unkeep(i, s, lp);
                }
            }
            return;
        }
        let St::Req(mut r) = core::mem::replace(&mut s.st, St::Idle) else { return };
        let sid = SessionId(i as u32);
        let Req { conn, plan, sse, reply, rec, t0, first, line, .. } = &mut *r;
        let (mut id, dir, asked) = (String::new(), &s.dir, conn.asked());
        let (step, wait) = drive(conn, plan, sse, reply, &s.log, io, tmp, &mut |rp, piece| {
            if first.is_none() {
                *first = Some(fmt::mono_ms() - *t0);
            }
            match piece {
                Piece::Text { raw, text } => {
                    rec.said(raw.as_bytes());
                    sink(sid, &Update::AgentMessageChunk { text })
                }
                Piece::Thought { raw, text } => {
                    rec.thought(raw.as_bytes());
                    sink(sid, &Update::AgentThoughtChunk { text })
                }
                Piece::Kept(raw) => rec.hold(raw, dir),
                Piece::Summary => sink(sid, &Update::Summary),
                Piece::Call { index, first, delta } => {
                    let c = &rp.calls[index];
                    call_id(*line, &c.id, &mut id);
                    if first {
                        sink(sid, &Update::ToolCall { id: &id, name: &c.name, title: "", kind: tool_kind(&c.name), raw_input: delta });
                    } else {
                        sink(sid, &Update::ToolCallUpdate { id: &id, status: ToolStatus::InProgress, title: None, raw_input: None, delta: Some(delta), text: None });
                    }
                }
            }
        });
        // 请求刚发完，要等它慢慢回答了：拼请求、执行上一步的工具（看图、压缩）用过的不留着。
        if !asked && r.conn.asked() {
            lp.spent();
        }
        // `[DONE]` 到了就是说完了：当场收尾，不等对方关连接（有的回应要读到关才算完，对方又不关）。
        if step == Step::Pending && !r.reply.done {
            // 说完了（`finish_reason` 到了）而 `[DONE]` 还没来：后面多半还有一段用量。安静了这么久它还不来、连接也
            // 不关，就照说完了收尾。这不是超时判错：没说完的回答多久不出字都一直等，由人来停。
            if r.reply.finished {
                lp.timer(opt::DONE_WAIT_MS.get() as u64, K_TIME | i as u32);
            }
            watch(K_NET | i as u32, &r.conn, lp);
            // 要发的还在硬盘上：连接一直可写，不等它，过一会儿再来。
            if let Some(moved) = wait {
                lp.del(r.conn.fd());
                lp.timer(s.nap(moved), K_TIME | i as u32);
            }
            let asked = r.conn.asked();
            s.st = St::Req(r);
            if asked {
                self.hand_over(i, lp);
            }
            return;
        }
        self.reply_over(i, r, step, lp, sink);
        // 请求刚发完，回答在同一圈里就到齐了的，走不到上面那一处。没成的多半还要再发，等那一次。
        if step != Step::Failed {
            self.hand_over(i, lp);
        }
    }

    /// 主请求发完了：有后台那一份在等的，轮到它。
    #[inline(never)]
    fn hand_over(&mut self, i: usize, lp: &mut Loop) {
        if self.sessions[i].gist.is_some() && self.follow(i, lp) {
            lp.spent(); // 生成请求体用过的，不和它的握手叠在一起
        }
    }

    /// 这次回答到头了（说完了、连接完了或者断了）。
    fn reply_over(&mut self, i: usize, r: Box<Req>, step: Step, lp: &mut Loop, sink: Sink) {
        lp.del(r.conn.fd());
        lp.timer_del(K_TIME | i as u32);
        // 留着的连接对面早就关了，请求它没有收到：换一条新的再发，不算重试，也不用说。
        if step == Step::Failed && r.conn.unseen() {
            self.sessions[i].st = St::Start;
            return kick(lp, i, 0);
        }
        let len = r.plan.len();
        let unsure = (r.plan.pictured() || self.sessions[i].retry.bare) && self.took(i, &r);
        let Req { route, conn, mut reply, mut rec, t0, first, line, mut sse, .. } = *r;
        // 说完了也没有一个字：扣着的空白照样记下来。
        if reply.finished && !sse.lead.is_empty() {
            rec.said(sse.lead.as_bytes());
        }
        let empty = !rec.any() && reply.calls.is_empty();
        if reply.error.is_empty() && (!reply.finished || empty || reply.fault.0 == api::CUT_SHORT) {
            sse.last_words(&mut reply);
        }
        let (why, said, status, broken) = if !reply.error.is_empty() {
            // 流里报的错带着状态码的照它分，没有的当成断了。
            (reply.error.as_str(), reply.said.as_str(), if (400..600).contains(&reply.code) { reply.code } else { 0 }, reply.broken)
        } else if !reply.fault.0.is_empty() {
            (reply.fault.0, reply.fault.0, reply.fault.1, false)
        } else if reply.finished {
            let nameless = !reply.full && reply.calls.iter().any(|c| c.name.is_empty());
            // 写到了上限却什么都没有：多半是思考写满了，又藏着不给看。再发还是写满，每次都照满额的输出收费。
            match empty {
                true if reply.full => (NO_ROOM, "", 400, false),
                true => (EMPTY, "", 0, true),
                false => (if nameless { "a tool call had no name" } else { "" }, "", 0, true),
            }
        } else if step == Step::Failed {
            (conn.error(), conn.said.as_str(), conn.status(), conn.broken)
        } else {
            (api::CUT_SHORT, "", 0, false)
        };
        let error = (!why.is_empty()).then(#[cold] || {
            // 要发的话没写成：请求的后半截读不到，补的是空格。对方说的不管是什么，起因都是这个，再发也一样。
            if self.sessions[i].log.out().lost() {
                return Fault { why: NO_LOG.into(), most: 0, after: None, again: false, seal: false, vague: false, image: false };
            }
            // 对方写明可以再来的，别的 4xx 也照 409 那样再来；密钥不对的、太长的、额度用完的还是不来。
            let by = if conn.again && matches!(status, 400..=499) && !matches!(status, 401 | 403 | 413) { 409 } else { status };
            let (mut most, long, after) = fault::sort(by, route.plain(status, said), broken);
            let after = conn.after.or(after);
            // 不再来的也留着 `after`：要等很久的（额度用完了，几小时以后才恢复）告诉人多久。
            if conn.fatal {
                most = 0;
            }
            let seal = route.api().unsealed(status, said);
            let vague = by == 400 && fault::unclear(by, said.as_bytes(), false);
            let image = unsure && fault::unclear(by, said.as_bytes(), !broken && !reply.error.is_empty());
            // 退回来以前已经换了模型：不收图的是原来那个，照样发给新的。
            let moved = image && !self.sessions[i].route(&self.conf).same(&route);
            let mut why = String::from(why);
            // 只看对方说的，我们自己写的话（里面有主机名）不动。
            if !reply.error.is_empty() || !matches!(conn.status(), 0 | 200) {
                route.hide(&mut why);
            }
            if why == api::POLICY && !reply.said.is_empty() {
                let mut told = tools::join(&[": ", &reply.said]);
                route.hide(&mut told);
                why.push_str(&told);
            }
            // 太长的已经说了是怎么回事，不再套一句「不是流」。
            Fault { why: if long { tools::join(&[TOO_LONG, why.strip_prefix(api::NOT_A_STREAM).unwrap_or(&why)]) } else { why }, most, after, again: moved || long && lower(&self.conf, (&route, self.sessions[i].route(&self.conf)), self.sessions[i].cap, &self.sessions[i].log, (len, self.used(i)), said.as_bytes()), seal, vague, image }
        });
        let keep = opt::KEEP_S.get() as u64;
        if error.is_none() && keep > 0 && conn.rest() {
            lp.set(conn.fd(), K_NET | i as u32, ev::READ);
            conn.doze();
            lp.timer_boot(keep * 1000, K_KEEP | i as u32); // 电脑睡过一觉，路上的路由器早把它忘了，发过去的没有人回
            self.sessions[i].kept = Some(conn);
        } else {
            drop(conn);
        }
        self.reply_end(i, reply, rec, error, false, (&route, t0, first, line), lp, sink);
    }

    /// 一次回答收完了（或者断了、被打断了、被掐断了）：写进日志，接着跑工具或者结束回合。`cancelled` 的由调用方接着办。
    #[allow(clippy::too_many_arguments)]
    fn reply_end(&mut self, i: usize, mut reply: Reply, mut rec: log::Streamed, error: Option<Fault>, cancelled: bool, (route, t0, first, line): (&Route, u64, Option<u64>, u32), lp: &mut Loop, sink: Sink) {
        let sid = SessionId(i as u32);
        let ms = fmt::mono_ms() - t0;
        let mut failed = error.is_some() || cancelled;
        // 写到了输出上限：最后一个调用多半没写全，前面的是一件事的前半，一个都不跑，和断了的一样收。
        let tell = match reply.full && !failed {
            true if rec.ink.any && reply.calls.is_empty() => prompt::REPLY_CUT,
            true => prompt::OUTPUT_LIMIT,
            false => "",
        };
        failed |= !tell.is_empty();
        let mut id = String::new();
        if failed {
            // 断了的回答只留字，调用不留（没收全，跑不得）。
            for c in reply.calls.iter().filter(|c| !c.id.is_empty()) {
                call_id(line, &c.id, &mut id);
                sink(sid, &Update::ToolCallUpdate { id: &id, status: ToolStatus::Failed, title: None, raw_input: None, delta: None, text: None });
            }
            reply.calls.clear();
        }
        // 参数不是一个 JSON 对象的，日志里记成 `{}`，结果里说它不是对象。
        reply.calls.iter_mut().for_each(Call::settle);
        let size = self.window(sid);
        let s = &mut self.sessions[i];
        let mut used = paid(&reply, route, s.route(&self.conf));
        // 没有成、也没有报用量的，留到重试的那一次。
        used.broke = (!failed || reply.usage_known) && core::mem::take(&mut s.broke);
        if s.sub {
            Core::spend(&mut self.kids, i, used.input + used.output);
        }
        if !failed || rec.any() {
            let calls: Vec<log::CallRef> = reply.calls.iter().map(|c| log::CallRef { id: &c.id, name: &c.name, args_raw: &c.args }).collect();
            let mut kept = "";
            if reply.from > 0 {
                kept = (#[cold] || match reply.from {
                    responses::MARKED => {
                        rec.hold(responses::kept_end(reply.half), &s.dir);
                        rec.hold(if reply.summary { log::SUMMED } else { "" }, &s.dir);
                        route.api().kept()
                    }
                    k => chat::KEPT[k as usize],
                })();
            }
            rec.finish(&calls, kept, &used, &route.model, first, ms);
            let meta = if rec.counted() { rec.meta() } else { chat::assistant_meta(&rec, &reply.calls, reply.from) };
            let wrote = s.log.commit(&rec, meta);
            if !wrote && !failed {
                return self.end_turn(i, "error", Some(NO_LOG), lp, sink);
            }
        } else {
            unsaid(s, &used, &route.model, &mut self.pen);
        }
        drop(rec);
        // 收完了的，对方没报用量也说一声：是哪个模型、用了多久。
        if reply.usage_known || !failed {
            sink(sid, &Update::TurnMeta { model: &route.model, ms, usage: used, first_ms: first.unwrap_or(ms) });
            if size > 0 && reply.usage_known {
                sink(sid, &Update::UsageUpdate { used: reply.input + reply.output, size });
            }
        }
        if cancelled {
            return;
        }
        if let Some(fault) = error {
            return self.failed(i, fault, lp, sink);
        }
        s.retry = Retry::default();
        if route.limit.get() > 0 {
            s.route(&self.conf).most.set(0);
        }
        if !tell.is_empty() {
            return self.go_on(i, tell, lp, sink);
        }
        s.full = 0;
        s.st = St::Tool(Box::new(Run { calls: reply.calls, cur: 0, line, said: Box::default(), sh: None, was: None, gone: None, pic: None, bang: None }));
        self.run_calls(i, lp, sink);
    }

    /// 回答写到了输出上限：让模型接着说，马上再发。每一次都照满额的输出收费，只有思考的回答又不带回去，模型看不到自己走到了哪，可能一直这样下去：
    /// 连着几次以后停下，由人来定。
    #[lean]
    fn go_on(&mut self, i: usize, tell: &str, lp: &mut Loop, sink: Sink) {
        let s = &mut self.sessions[i];
        if s.full as u32 >= opt::FULL_REPLIES.get() {
            return self.end_turn(i, "error", Some(NO_END), lp, sink);
        }
        s.full += 1;
        self.push_user(i, tell, ",\"cut\":true");
        kick(lp, i, 0);
    }

    /// 一次请求没有成：说太长的压小了马上再发，不算重试；别的过一会儿再来，或者就到这里。换了密钥、中转站换了账号，加密的思考就解不开了：
    /// 去掉它们马上再发。
    #[lean]
    fn failed(&mut self, i: usize, fault: Fault, lp: &mut Loop, sink: Sink) {
        // Claude 拒答的，说到一半的不算数：带着它再问，对方会一直拒绝。
        let s = &mut self.sessions[i];
        if fault.why.starts_with(api::POLICY) && s.route(&self.conf).api() == Api::Anthropic && s.log.last().is_some_and(|e| e.kind == log::ASSISTANT) {
            let _ = s.log.withdraw(s.log.len() - 1, &mut self.pen, &mut meter());
        }
        // 去掉图也没有成的，不看这一次是为了什么：报原来的错。
        if s.retry.bare {
            return self.retry(i, fault, lp, sink);
        }
        if fault.again {
            self.sessions[i].st = St::Start;
            kick(lp, i, 0);
        } else {
            let long = fault.why.starts_with(TOO_LONG) && self.shrink(i, lp);
            if !(long || fault.seal && self.unsealed(i, lp) || fault.vague && self.guess(i, lp) || fault.image && self.strip(i, &fault, lp)) {
                self.retry(i, fault, lp, sink);
            }
        }
    }

    /// 认不出的 400：照本地历史估的已经超出窗口的，当成太长，压一次再发。只试一次，不成的照原来的错办。有的服务太长时只说「bad request」，刚换过来的
    /// 模型还没有报过用量，估得又不准。
    #[lean]
    fn guess(&mut self, i: usize, lp: &mut Loop) -> bool {
        let window = self.window(SessionId(i as u32));
        if window == 0 || self.sessions[i].retry.guessed || self.whole(i) <= window {
            return false;
        }
        self.sessions[i].retry.guessed = true;
        self.shrink(i, lp)
    }

    /// 不知道看不看得了图的模型，退回了带着图的请求：去掉图马上再发一次，图换成一句「不能查看图片」，交回 true。只发一次：成了的记住（[`Core::took`]），
    /// 没成的照原来的错办（[`Core::retry`]）。对面忙也会回 500，这样的先照平常重试一次。
    #[lean]
    fn strip(&mut self, i: usize, fault: &Fault, lp: &mut Loop) -> bool {
        let s = &mut self.sessions[i];
        // 前面为了别的事（太忙）重试过几次的，不妨碍它：再来也没用的这一种，没有成就到这里了，不会去掉第二回。
        if fault.most > 0 && s.retry.n != 1 {
            return false;
        }
        s.retry = Retry { n: s.retry.n, most: fault.most as u16, bare: true, guessed: true, why: fault.why.clone() };
        s.st = St::Start;
        kick(lp, i, 0);
        true
    }

    /// 会话 `i` 带着图的、去掉了图的请求 `r` 到头了。有了头一个字，就是收下了：带着图的，模型看得了图，以后再退回来就是图本身的事；去掉图才收下的，
    /// 模型不收图，以后不再发，记进文件。配置、资料里写了的照写的，同一个模型的几个会话一起改。没有收下的，交回是不是可能因为图。
    #[lean]
    fn took(&mut self, i: usize, r: &Req) -> bool {
        let (route, blind) = (&r.route, self.sessions[i].retry.bare);
        let sent = !blind && r.plan.sent();
        if r.first.is_none() || !(blind || sent) {
            // 配置里写了 `vision` 的，是人说了算。
            return sent && route.image.get() == Image::Unsure && opt::VISION.get() == 0;
        }
        if blind {
            self.sessions[i].retry = Retry::default();
            learned::blind(&self.conf, route);
        }
        let own = self.sessions.iter().filter_map(#[cold] |s| s.own.as_ref());
        for r in own.chain([&self.conf.route]) {
            if r.image.get() == Image::Unsure && r.same(route) {
                r.image.set(if blind { Image::Refused } else { Image::Yes });
            }
        }
        false
    }

    /// 对方不认带回去的思考：在日志里记一笔，这一笔以前的都不带，重数一遍，交回 true；重开以后照的也是它（[`Core::recount`]），两边总是一样。
    /// 一条都没有带的，去掉也还是一样的请求；记不下来的，下一次还是带着：都交回 false。
    #[lean]
    fn unsealed(&mut self, i: usize, lp: &mut Loop) -> bool {
        let s = &mut self.sessions[i];
        if !s.log.entries().iter().any(own) || s.log.append(&mut self.pen, &mut meter(), &mut #[cold] |o| log::whole(o, log::UNSEALED)).is_err() {
            return false;
        }
        s.log.mark(log::EARLY);
        self.recount(i, lp)
    }

    /// 请求没成：能重试的过一会儿再发一次；不能重试、次数用完了、对面要求等得太久的，回合以这个错结束。
    #[lean]
    fn retry(&mut self, i: usize, Fault { mut why, mut most, mut after, .. }: Fault, lp: &mut Loop, sink: Sink) {
        let s = &mut self.sessions[i];
        let n = s.retry.n;
        if core::mem::take(&mut s.retry.bare) {
            (why, most, after) = (core::mem::take(&mut s.retry.why), s.retry.most as u32, None);
        }
        // 要等很久的由人来等：告诉他多久。
        let long = after.filter(|&a| a > opt::RETRY_AFTER_MAX_S.get() as u64 * 1000).map(|a| a.div_ceil(60_000));
        if let Some(min) = long {
            let (n, unit) = if min < 120 { (min, " min)") } else { (min.div_ceil(60), " h)") };
            why.push_str(ASKED);
            fmt::num(n, &mut why);
            why.push_str(unit);
        }
        if n >= most || long.is_some() {
            return self.end_turn(i, "error", Some(&why), lp, sink);
        }
        // 一样的请求再发，多半还是空的：说一声。连着几次都空的只说一次。
        let hollow = why == EMPTY && s.retry.why != EMPTY;
        // 对面说 0 秒的当没说：照它的来，次数会在一眨眼里用完。
        let own = 1000 * (1 << n.min(20)).min(opt::RETRY_WAIT_MAX_S.get() as u64);
        // 几个子代理多半一起被限流：各少等一点，不在同一刻再发，也不会超过上限。
        let own = own * (16 - (i as u64 & 7)) / 16;
        let wait_ms = after.filter(|&a| a > 0).unwrap_or(own) * self.second_ms / 1000;
        s.st = St::Start;
        kick(lp, i, wait_ms);
        sink(SessionId(i as u32), &Update::Retry { attempt: n + 1, limit: most, wait_ms, message: &why });
        s.retry = Retry { n: n + 1, most: most as u16, bare: false, guessed: s.retry.guessed, why };
        if hollow {
            self.push_user(i, prompt::REPLY_EMPTY, ",\"cut\":true");
        }
    }

    /// 照先后跑这次回答里的调用；碰到 shell 就停下等它的事件。都跑完了发下一次请求；一个都没有的，回合到这里结束。
    ///
    /// 这条回答写进了文件才开始（还没写进去的先回去，[`Core::landed`] 再叫）：命令一跑就可能改了东西，程序这时没了的话，
    /// 日志里要找得到这次调用；没写成的，这一回合就报出来。
    fn run_calls(&mut self, i: usize, lp: &mut Loop, sink: Sink) {
        // 已经叫停了、还没轮到 [`Core::do_cancel`]：剩下的不开始，不然全停以后又起来一条后台命令。
        if self.sessions[i].cancel && matches!(&self.sessions[i].st, St::Tool(run) if !run.calls.is_empty()) {
            return;
        }
        // 配了默认多模态模型的，图由它写成文字（[`Core::picture`]）。
        let (sid, vision, route) = (SessionId(i as u32), self.vision(i) || !self.conf.sight.is_empty(), self.sessions[i].route(&self.conf).clone());
        if !self.given.is_empty() {
            self.mark(i);
        }
        let (mut id, mut title) = (String::new(), String::new());
        loop {
            let s = &mut self.sessions[i];
            let St::Tool(run) = &mut s.st else { return };
            if run.cur == 0 {
                match s.log.landed() {
                    None => return,
                    Some(false) => return self.end_turn(i, "error", Some(NO_LOG), lp, sink),
                    Some(true) if run.calls.is_empty() => {
                        // 说完的轮压的时候换成清单就够了，不用摘要。
                        s.flops = 0;
                        if s.gist.as_ref().is_some_and(|g| !g.early) {
                            self.forget(i, lp);
                        }
                        return self.end_turn(i, "completed", None, lp, sink);
                    }
                    Some(true) => s.unsaved.clear(),
                }
            }
            if run.pic.is_some() {
                if self.pictured(i, sink) {
                    continue;
                }
                return;
            }
            #[cfg(feature = "agent")]
            if run.calls.get(run.cur).is_some_and(|c| self.kit.has(&c.name)) {
                if self.hosted(i, sink) {
                    continue;
                }
                return;
            }
            let Some(c) = run.calls.get_mut(run.cur) else {
                if run.was.is_some() {
                    self.watched(i);
                }
                break;
            };
            let shut = s.off != 0 && preset::denied(s.off, &c.name);
            let args = opened(c);
            announce(sid, run.line, c, &args, &mut id, &mut title, sink);
            if s.sub {
                crew::brief(&args, &mut run.said);
            }
            if let Some(watch) = self.conf.watch && run.was.is_none() && !self.conf.ephemeral {
                run.was = watch(&s.cwd, &args, None);
            }
            let mut tail = String::new();
            let outcome = if shut {
                tools::unknown(&c.name)
            } else if c.bad {
                tools::not_an_object(&c.name)
            } else if c.name == "shell" && let Some(why) = { if run.gone.is_none() { run.gone = shell::gone(&s.cwd) } &run.gone } {
                tools::failed(why.clone())
            } else if c.name == "schedule_wakeup" {
                s.awaits = true;
                schedule(&args, s.single.is_none().then_some((&mut s.wake, &mut s.woken)), (&s.log, &s.notes), self.second_ms, (lp, K_WAKE | i as u32), &mut tail)
            } else {
                // 模型自己在停一条后台命令：它知道了，那条命令的回报不再叫醒它。
                if c.name == "shell" {
                    self.jobs.iter_mut().for_each(|j| j.quiet |= j.session == i as u32 && jobs::kills(&args, j.pid()));
                }
                let prog = self.prog.get_or_insert_with(|| shell::Prog::find(&self.conf.shell, self.conf.env));
                tools::start(&c.name, args, &tools::Ctx { cwd: &s.cwd, vision, model: &route.model, effort: prompt::effort_name(&route.effort), dir: &s.dir, prog, hide: &self.conf.hidden_env, background: s.single.is_none(), env: self.conf.env, own: Some(&self.conf), #[cfg(any(target_os = "android", test, feature = "testing", phone))] machine: &s.facts[0] })
            };
            match outcome {
                Outcome::Done(done) => {
                    self.record(i, &done, &tail, sink);
                }
                Outcome::Picture(got) => self.picture(i, *got, sink),
                Outcome::Running(sh) if sh.timeout_ms == 0 => {
                    run.sh = Some(sh);
                    if let Err(e) = self.background(i, lp, sink) {
                        let (St::Tool(run), Some(prog)) = (&mut self.sessions[i].st, &self.prog) else { return };
                        // 丢掉就是整组杀掉、收尸。
                        run.sh = None;
                        let output = shell::refused(prog, &fsx::strerror(e));
                        self.record(i, &Done { ok: false, output, image: None }, "", sink);
                    }
                }
                Outcome::Running(mut sh) => {
                    if let Some(fd) = sh.fd() {
                        lp.set(fd, K_PIPE | i as u32, ev::READ);
                    }
                    let first = if self.conf.guard.is_some() { sh.timeout_ms.min(opt::GUARD_AFTER_MS.get() as u64) } else { sh.timeout_ms };
                    sh.rest = sh.timeout_ms - first;
                    lp.timer(first, K_TIME | i as u32);
                    run.sh = Some(sh);
                    return;
                }
            }
        }
        // 请求留到下一轮事件再发：和命令的结束同一轮到的话赶得上这一次请求。
        self.sessions[i].st = St::Start;
        lp.timer(0, K_KICK | i as u32);
    }

    /// 这一批都有了结果，宿主在它们运行以前看过的（见 [`conf::Watch`]）再看一次，它要告诉人的记进日志。夹在两条结果中间记的话，界面会把一步拆开。
    #[lean]
    fn watched(&mut self, i: usize) {
        let s = &mut self.sessions[i];
        let St::Tool(run) = &mut s.st else { return };
        let said = run.was.take().zip(self.conf.watch).and_then(#[cold] |(was, watch)| watch(&s.cwd, "", Some(&was)));
        for one in said.unwrap_or_default().lines() {
            let row = String::from("{\"k\":\"note\",\"said\":") + one;
            // 记不下的不说：文件还在那里，工具照样能用。
            if s.log.append(&mut self.pen, &mut meter(), &mut #[cold] |o| log::whole(o, &row)).is_ok() {
                s.log.mark(log::NOTE);
            }
        }
    }

    /// 轮到宿主的工具：连着的几件一起开始，它们互不相干（隔着命令的不算在内）；结果照先后记。交回记下了一件没有，没有的是还在等宿主答，
    /// 答了会叫醒循环（[`Core::landed`]）。
    #[cfg(feature = "agent")]
    fn hosted(&mut self, i: usize, sink: Sink) -> bool {
        let (sid, kit) = (SessionId(i as u32), &mut self.kit);
        let St::Tool(run) = &mut self.sessions[i].st else { return false };
        if !kit.waits(sid) {
            let (mut id, mut title) = (String::new(), String::new());
            for c in &mut run.calls[run.cur..] {
                if !kit.has(&c.name) {
                    break;
                }
                let args = opened(c);
                announce(sid, run.line, c, &args, &mut id, &mut title, sink);
                kit.start(sid, &c.name, (!c.bad).then_some(args));
            }
        }
        let Some(Some(done)) = kit.next(sid, false) else { return false };
        self.record(i, &done, "", sink);
        true
    }

    /// 看的图先存一份再记结果，见 [`Core::pictured`]。不留在硬盘上的会话不存，马上记。
    #[cold]
    #[inline(never)]
    fn picture(&mut self, i: usize, (image, file): (tools::Image, std::fs::File), sink: Sink) {
        if !self.vision(i) && !self.conf.helper() {
            return self.record(i, &tools::view::refused(), "", sink);
        }
        let s = &mut self.sessions[i];
        if s.dir.as_os_str().is_empty() {
            return self.record(i, &Done { ok: true, output: String::new(), image: Some(image) }, "", sink);
        }
        if let St::Tool(run) = &mut s.st {
            run.pic = Some(pics::keep(image, file, self.conf.data.clone()));
        }
    }

    /// 图存好了的记下这次调用的结果；没存成的照样给模型看，和从前一样每次从原来的文件里读。还没好的交回假。
    #[cold]
    #[inline(never)]
    fn pictured(&mut self, i: usize, sink: Sink) -> bool {
        let St::Tool(run) = &mut self.sessions[i].st else { return false };
        let Some(image) = run.pic.take_if(|p| Arc::strong_count(p) == 1).and_then(Arc::into_inner) else { return false };
        let image = Some(image.into_inner().unwrap_or_else(PoisonError::into_inner));
        self.record(i, &Done { ok: true, output: String::new(), image }, "", sink);
        true
    }

    /// 正在跑的命令从这里起在后台跑，这次调用的结果是启动的那一句。输出文件开不出来的不动它，交回错误号。
    #[lean]
    fn background(&mut self, i: usize, lp: &mut Loop, sink: Sink) -> Result<(), i32> {
        let s = &mut self.sessions[i];
        let St::Tool(run) = &mut s.st else { return Ok(()) };
        // 太长的已经有了文件，接着用它。
        let made = run.sh.as_ref().and_then(#[cold] |sh| sh.cap.file.clone());
        let (n, out) = match made {
            Some(made) => made,
            None => {
                let out = jobs::create(&s.dir, &mut s.jobs)?;
                (s.jobs, out)
            }
        };
        let Some(sh) = run.sh.take() else { return Ok(()) };
        let job = Job::adopt(i as u32, n, out, sh);
        listen(&job, lp);
        let longest = opt::MAX_RUNNING.get() as u64 * 1000;
        if longest > 0 {
            lp.timer(longest, K_LIMIT | job.pid());
        }
        let (output, tail) = job.started();
        self.jobs.push(job);
        jobs::trim(&s.dir, s.jobs, i as u32, &self.jobs, None);
        self.guard(None);
        self.record(i, &Done { ok: true, output, image: None }, &tail, sink);
        Ok(())
    }

    /// 会话 `front` 正在跑的命令交给看门的；没有说的是最后一条后台命令。还没有看门的、写不进去的另起一个，在跑的都交给它。起不来的，命令照跑。
    #[lean]
    fn guard(&mut self, front: Option<usize>) {
        if let Some(line) = self.line.upgrade()
            && match front {
                Some(i) => self.sessions[i].guard(&line),
                None => self.jobs.last_mut().is_some_and(#[cold] |j| j.guard(&line)),
            }
        {
            return;
        }
        let Some(line) = self.conf.guard.and_then(guard::start) else { return };
        self.line = Arc::downgrade(&line);
        self.jobs.iter_mut().for_each(#[cold] |j| _ = j.guard(&line));
        self.sessions.iter_mut().for_each(#[cold] |s| _ = s.guard(&line));
    }

    /// 一条后台命令的管道里有东西了，或者它到了最长时间。
    fn job_event(&mut self, token: u32, lp: &mut Loop, sink: Sink) {
        let Some(k) = self.jobs.iter().position(|j| j.pid() == token & !KIND) else { return };
        let job = &mut self.jobs[k];
        if token & KIND == K_LIMIT {
            job.stop(jobs::Why::TimedOut);
        } else if let Some(fd) = job.fd() {
            job.read(&mut self.io);
            if job.fd().is_none() {
                lp.del(fd);
            }
            sink(SessionId(job.session), &Update::JobUpdate { job: job.n, over: false });
        }
        self.job_done(k, lp, sink);
    }

    /// 第 `k` 条后台命令没了、它留下的也读完了的话：从表里拿掉，回报交进它的会话；不然接着等它的管道。交回是不是拿掉了。
    #[lean]
    fn job_done(&mut self, k: usize, lp: &mut Loop, sink: Sink) -> bool {
        if !self.jobs[k].done() {
            listen(&self.jobs[k], lp);
            return false;
        }
        let job = self.close_job(k, lp);
        kick(lp, job.session as usize, 0);
        self.publish(job.session as usize, false);
        sink(SessionId(job.session), &Update::JobUpdate { job: job.n, over: true });
        true
    }

    /// 第 `k` 条后台命令收尾：从表里拿掉，回报排进它的会话。
    #[lean]
    fn close_job(&mut self, k: usize, lp: &mut Loop) -> Job {
        let mut job = self.jobs.remove(k);
        unlisten(&job, lp);
        let (text, tail) = job.report();
        self.sessions[job.session as usize].notes.push(Note { words: Words::Here(text), tail, quiet: job.quiet, kept: false });
        job
    }

    /// 当前这个调用的结果写进日志、报出去，轮到下一个。`tail` 是那一行里多记的几格（见 [`log::tool`]）。
    fn record(&mut self, i: usize, done: &Done, tail: &str, sink: Sink) {
        let s = &mut self.sessions[i];
        let _ = refresh(s, &mut self.io);
        let St::Tool(run) = &mut s.st else { return };
        let Some(c) = run.calls.get(run.cur) else { return };
        let mut id = String::new();
        call_id(run.line, &c.id, &mut id);
        let image = done.image.as_ref().map(|im| log::ImageRef { blob: &im.blob, path: &im.path, mime: im.mime, size: im.size, width: im.width, height: im.height });
        let _ = s.log.append(&mut self.pen, &mut api::Enc::by(&s.how), &mut |o| log::tool(o, &c.id, &c.name, done.ok, &done.output, image.as_ref(), tail));
        run.cur += 1;
        let status = if done.ok { ToolStatus::Completed } else { ToolStatus::Failed };
        sink(SessionId(i as u32), &Update::ToolCallUpdate { id: &id, status, title: None, raw_input: None, delta: None, text: Some(&done.output) });
    }

    /// 读跑着的命令的管道里现有的（一次有上限；`last` 是命令已经退出或者被杀了，见 [`shell::Shell::read`]），
    /// 新到的输出作为增量报出去。
    fn drain(&mut self, i: usize, last: bool, lp: &mut Loop, sink: Sink) {
        let Core { sessions, io, .. } = self;
        let Session { st, dir, jobs, .. } = &mut sessions[i];
        let St::Tool(run) = st else { return };
        let Some(sh) = run.sh.as_mut() else { return };
        let Some(fd) = sh.fd() else { return };
        // 人自己运行的命令没有编号。
        let mut id = String::new();
        run.calls.get(run.cur).into_iter().for_each(|c| call_id(run.line, &c.id, &mut id));
        sh.read(io, last, Some((dir.as_path(), jobs)), &mut |text| {
            sink(SessionId(i as u32), &Update::ToolCallUpdate { id: &id, status: ToolStatus::InProgress, title: None, raw_input: None, delta: None, text: Some(text) })
        });
        if sh.fd().is_none() {
            lp.del(fd);
        } else if sh.cap.file.is_some() {
            heed(i, sh, lp);
        }
    }

    fn pipe(&mut self, i: usize, lp: &mut Loop, sink: Sink) {
        self.drain(i, false, lp, sink);
        self.child_check(i, lp, sink);
    }

    /// 这个会话跑着的命令退出了没有；退出了就收尾。
    fn child_check(&mut self, i: usize, lp: &mut Loop, sink: Sink) {
        let St::Tool(run) = &mut self.sessions[i].st else { return };
        let Some(sh) = run.sh.as_mut().filter(|sh| !sh.ended()) else { return };
        let Some(status) = sh.exited() else { return };
        // 命令自己退出了：先把它写下的读完，再清掉组里剩下的进程。
        self.drain(i, true, lp, sink);
        self.shell_end(i, shell::How::Exited(status), lp, sink);
    }

    /// 起了的命令里还没有收的，进程号交给 `f`；停掉了、还没死透的也算。不接 `SIGCHLD` 的 [`crate::Agent`] 一个一个地等它们。
    pub(crate) fn alive(&self, f: &mut dyn FnMut(u32)) {
        for s in &self.sessions {
            if let St::Tool(run) = &s.st && let Some(sh) = &run.sh {
                sh.alive(f);
            }
        }
        self.jobs.iter().for_each(|job| job.alive(f));
        sys::left(f);
    }

    /// 命令 `pid` 没了，也已经被别人收走了；`how` 是怎么没的，问不到的是 `None`。接着照 `SIGCHLD` 来了那样办。
    pub(crate) fn gone(&mut self, pid: u32, how: Option<ExitStatus>, lp: &mut Loop, sink: Sink) {
        if let Some(job) = self.jobs.iter_mut().find(|job| job.pid() == pid) {
            return job.gone(how);
        }
        let Some(i) = self.sessions.iter().position(|s| matches!(&s.st, St::Tool(run) if run.sh.as_ref().is_some_and(|sh| sh.pid() == pid))) else { return };
        // 它写下的先读完：说不知道的那一句要在最后。
        self.drain(i, true, lp, sink);
        let Session { st, dir, jobs, .. } = &mut self.sessions[i];
        let St::Tool(run) = st else { return };
        let Some(sh) = &mut run.sh else { return };
        sh.gone(how);
        if how.is_none() {
            sh.cap.note("The exit status is not known.\n", &mut Some((dir.as_path(), jobs)));
        }
    }

    #[lean]
    fn timed_out(&mut self, i: usize, lp: &mut Loop, sink: Sink) {
        // 说完了的回答等 `[DONE]` 等到头了。
        if matches!(self.sessions[i].st, St::Req(_)) {
            let St::Req(r) = core::mem::replace(&mut self.sessions[i].st, St::Idle) else { return };
            return self.reply_over(i, r, Step::Done, lp, sink);
        }
        let s = &mut self.sessions[i];
        let St::Tool(run) = &mut s.st else { return };
        // 同一批事件里命令先没了、只在等文件写完的：不是还在跑，挪不到后台，写完了自己会接着走。
        if s.cancel || run.sh.as_ref().is_some_and(#[cold] |sh| sh.ended()) {
            return;
        }
        // 人自己运行的没有时限，到点只是该交给看门的了。
        if let Some(sh) = &mut run.sh && (sh.rest > 0 || run.bang.is_some()) {
            if sh.rest > 0 {
                lp.timer(core::mem::take(&mut sh.rest), K_TIME | i as u32);
            }
            lp.spent();
            return self.guard(Some(i));
        }
        if run.sh.as_ref().is_some_and(|sh| sh.movable) && self.background(i, lp, sink).is_ok() {
            return self.run_calls(i, lp, sink);
        }
        self.kill(i, lp, sink);
        self.shell_over(i, lp, sink);
    }

    /// 停下正在跑的命令，它已经写下的读完。已经没了的不碰，交回假。
    #[lean]
    fn kill(&mut self, i: usize, lp: &mut Loop, sink: Sink) -> bool {
        let St::Tool(run) = &mut self.sessions[i].st else { return false };
        let Some(sh) = run.sh.as_mut().filter(#[cold] |sh| !sh.ended()) else { return false };
        sh.kill_group();
        self.drain(i, true, lp, sink);
        self.shell_dead(i, shell::How::Killed, lp);
        true
    }

    /// 命令没了，也读完了：不再等它的管道和时限。
    fn shell_dead(&mut self, i: usize, how: shell::How, lp: &mut Loop) {
        let St::Tool(run) = &mut self.sessions[i].st else { return };
        let Some(sh) = run.sh.as_mut() else { return };
        if let Some(fd) = sh.fd() {
            lp.del(fd);
        }
        sh.pipe = None;
        lp.timer_del(K_TIME | i as u32);
        sh.end(how);
    }

    fn shell_end(&mut self, i: usize, how: shell::How, lp: &mut Loop, sink: Sink) {
        self.shell_dead(i, how, lp);
        self.shell_over(i, lp, sink);
    }

    /// 没了的命令交出结果，接着往下跑。输出的全文还在写的等写完：结果里说了它在哪里，AI 马上就会去看，写完了 [`Core::landed`] 再叫。
    fn shell_over(&mut self, i: usize, lp: &mut Loop, sink: Sink) {
        let St::Tool(run) = &self.sessions[i].st else { return };
        if run.sh.as_ref().is_some_and(|sh| sh.cap.landing()) || self.shell_done(i, lp, sink) {
            return;
        }
        self.run_calls(i, lp, sink);
    }

    /// 没了的命令的结果记下来，交回是不是人自己运行的那一条。
    fn shell_done(&mut self, i: usize, lp: &mut Loop, sink: Sink) -> bool {
        let St::Tool(run) = &mut self.sessions[i].st else { return false };
        let Some(sh) = run.sh.take() else { return false };
        if run.bang.is_some() || sh.cap.file.is_some() {
            return self.seldom_done(i, sh, lp, sink);
        }
        let done = sh.finish();
        self.record(i, &done, "", sink);
        false
    }

    /// 同上：人自己运行的，或者输出另存了文件的。
    #[lean]
    fn seldom_done(&mut self, i: usize, sh: Box<shell::Shell>, lp: &mut Loop, sink: Sink) -> bool {
        let s = &mut self.sessions[i];
        if let Some((n, (_, out))) = &sh.cap.file {
            sh.cap.settle(false);
            jobs::trim(&s.dir, s.jobs, i as u32, &self.jobs, Some((*n, out.size())));
        }
        let St::Tool(run) = &mut s.st else { return false };
        if let Some(b) = run.bang.take() {
            self.banged(i, b, sh, lp, sink);
            return true;
        }
        self.record(i, &sh.finish(), "", sink);
        false
    }

    /// 写盘线程办完了一段，会话 `i` 的命令在往文件里写：没了的可以交结果了没有，还在跑的可以接着读了没有。
    #[lean]
    fn filed(&mut self, i: usize, lp: &mut Loop, sink: Sink) {
        let s = &self.sessions[i];
        let St::Tool(run) = &s.st else { return };
        let Some(sh) = &run.sh else { return };
        if !sh.ended() {
            heed(i, sh, lp);
        } else if !s.cancel {
            self.shell_over(i, lp, sink);
        } else if !sh.cap.landing() {
            // 人打断了的，见 [`Core::lingers`]。
            lp.timer(0, K_KICK | i as u32);
        }
    }

    /// 正在收的回答不要了（被打断、被新说的话掐断）：到了的字和思考照常进日志，调用不留。
    fn drop_reply(&mut self, i: usize, r: Box<Req>, lp: &mut Loop, sink: Sink) {
        lp.del(r.conn.fd());
        lp.timer_del(K_TIME | i as u32);
        let Req { route, reply, rec, t0, first, line, .. } = *r;
        self.reply_end(i, reply, rec, None, true, (&route, t0, first, line), lp, sink);
    }

    fn do_cancel(&mut self, i: usize, lp: &mut Loop, sink: Sink) {
        if matches!(self.sessions[i].st, St::Tool(_)) && self.lingers(i, lp, sink) {
            return;
        }
        self.unwait(i);
        self.cut(i, [prompt::CANCELLED_RUNNING, prompt::CANCELLED_BEFORE], lp, sink);
        self.finish_turn(i, "interrupted", None, StopReason::Cancelled, lp, sink);
        if self.sessions[i].wake.is_some() {
            self.lull(i, lp);
        }
        // 说好先压缩、再换预设的已经开始压了：压完才轮到它们，同 [`Core::end_turn`]。
        if !self.sessions[i].pending.is_empty() && self.sessions[i].hand.is_none() {
            return self.start_request(i, lp, sink);
        }
        // 打断只停这一回合：挂着的 `schedule_wakeup` 照常到点；已经到了、还排着的那一句再开一个回合，
        // 等下一轮事件才开，头这时还可能撤掉（[`Core::withdraw`]）刚停下的这一个。
        lp.timer(0, K_KICK | i as u32);
    }

    /// 正在做的事停在这里：到了的回答照常进日志；在跑的命令见 [`Core::quell`]。
    fn cut(&mut self, i: usize, said: [&str; 2], lp: &mut Loop, sink: Sink) {
        match self.sessions[i].st {
            St::Tool(_) => return self.quell(i, said, lp, sink),
            St::Look(_) => return self.unlook(i, lp),
            _ => {}
        }
        if let St::Req(r) = core::mem::replace(&mut self.sessions[i].st, St::Start) {
            self.drop_reply(i, r, lp, sink);
        }
    }

    /// 在跑的命令整组杀掉，它的结果写 `said` 的头一句，后面还没跑的写第二句。
    #[lean]
    fn quell(&mut self, i: usize, said: [&str; 2], lp: &mut Loop, sink: Sink) {
        // 人自己运行的那一条和到了时限的一样停下，已经有的输出照样记下来、交给模型看。已经自己没了，只是在等文件写完的：不等了，结果照记。
        if matches!(&self.sessions[i].st, St::Tool(run) if run.bang.is_some() || run.sh.as_ref().is_some_and(#[cold] |sh| sh.ended())) {
            self.kill(i, lp, sink);
            self.shell_done(i, lp, sink);
        }
        let St::Tool(run) = &mut self.sessions[i].st else { return };
        let mut first = false;
        if let Some(mut sh) = run.sh.take() {
            sh.kill_group();
            if sh.cap.file.is_some() {
                sh.cap.settle(true);
            }
            if let Some(fd) = sh.fd() {
                lp.del(fd);
            }
            lp.timer_del(K_TIME | i as u32);
            first = true;
        }
        // 宿主的几件：已经答了的照记，没有答的不等了。
        #[cfg(feature = "agent")]
        while let Some(done) = self.kit.next(SessionId(i as u32), true) {
            let tail = if done.is_some() { "" } else { ",\"cancelled\":true" };
            self.record(i, &done.unwrap_or_else(|| Done { ok: false, output: said[0].into(), image: None }), tail, sink);
        }
        while let St::Tool(run) = &self.sessions[i].st && run.cur < run.calls.len() {
            let text = said[!core::mem::take(&mut first) as usize];
            self.record(i, &Done { ok: false, output: text.into(), image: None }, ",\"cancelled\":true", sink);
        }
        self.watched(i);
    }

    fn finish_turn(&mut self, i: usize, reason: &str, mut error: Option<&str>, stop: StopReason, lp: &mut Loop, sink: Sink) {
        let s = &mut self.sessions[i];
        let busy = s.log.out().busy(true);
        // 日志没了又打不开的，也算没写进去。
        let bad = refresh(s, &mut self.io).is_err();
        let n = s.log.len();
        s.unsaved.extract_if(.., |u| bad || u.0 >= n).for_each(#[cold] |u| {
            // 开循环的那一句还给了人，循环也就没有开成；后来又开了、还排着的照旧。
            if matches!(u.1.text.strip_prefix("/loop").map(|t| t.as_bytes().first()), Some(None | Some(b' '))) && !s.notes.iter().any(Note::opens) {
                s.wake = None;
                lp.timer_del(K_WAKE | i as u32);
            }
            // 空的是记着回答、命令的结果的那一条，没有话要还。
            if !u.1.text.is_empty() {
                s.back.push(u.1);
            }
        });
        // 有没写成的，不管回合是怎么停下的都说出来。
        error = error.or((core::mem::take(&mut s.fault) || bad).then_some(NO_LOG));
        if !busy {
            s.unsaved.clear();
        } else if error.is_none() {
            // 说到一半的回答、命令的结果也还在写：没写成的同样补报，只是没有话要还。
            s.owe(n.saturating_sub(1), Said::default());
        }
        (s.retry, s.over, s.full, s.eyed) = (Retry::default(), false, 0, 0);
        let _ = s.log.append(&mut self.pen, &mut meter(), &mut |o| log::end(o, reason, error));
        s.st = St::Idle;
        // 人打断的、退出时停下的，不是它自己结束：还照人说话的时刻。
        if !matches!(reason, "interrupted" | "restarted") {
            s.stir(&self.top);
        }
        if s.now || reason != "completed" {
            s.leave(reason);
        }
        // 赶在下面几样前面：换预设会在 `end` 后面再记几行，先压缩的又忙起来了；下一回合要到 [`Core::end_turn`] 里才开。
        if !self.callers.is_empty() {
            self.answered(i, lp);
        }
        if self.sessions[i].unwoken {
            self.unwake(i, false);
        }
        let s = &self.sessions[i];
        if s.due != 0 || s.shelf[0].len() + s.shelf[1].len() > 0 {
            self.settle(i, lp);
        }
        if !self.sessions[i].sub {
            self.unlooked(i, reason);
        }
        write_meta(&mut self.sessions[i], &self.conf);
        self.publish(i, false);
        sink(SessionId(i as u32), &Update::TurnEnd { stop, error });
    }

    /// 会话 `i` 的一轮结束了，人没有在看着它（头说过正看着哪一个的才算，见 [`Core::hold`]；来了信才打开的总算）：记下来，列出来看得出。
    #[boot("turn")]
    #[inline(never)]
    fn unlooked(&mut self, i: usize, reason: &str) {
        let (s, at) = (&self.sessions[i], i as u32);
        let on = s.called || self.held[0] < u32::MAX - 1;
        if on && matches!(reason, "completed" | "error") && !self.held.contains(&at) && (self.kids.is_empty() || !self.held.iter().any(#[cold] |&h| self.over(at, h))) {
            self.sessions[i].unseen = 1 + (reason == "error") as u8;
        }
    }

    /// 下一次请求发不了，回合到此为止。说好的次数用完了的，不算出错。
    #[cold]
    #[inline(never)]
    fn give_up(&mut self, i: usize, why: &str, lp: &mut Loop, sink: Sink) {
        if self.sessions[i].single.is_some() && why.starts_with(TIRED.trim_end_matches('%')) {
            return self.finish_turn(i, "interrupted", None, StopReason::MaxRequests, lp, sink);
        }
        self.end_turn(i, "error", Some(why), lp, sink);
    }

    /// 回合结束：记一条 `end`，报 `TurnEnd`。没赶上这一回合的请求的话（待送的、别处交进来的）接着开下一回合；
    /// 出错的回合待送的话不在其中，它等头取走。
    fn end_turn(&mut self, i: usize, reason: &str, error: Option<&str>, lp: &mut Loop, sink: Sink) {
        self.finish_turn(i, reason, error, StopReason::EndTurn, lp, sink);
        let s = &self.sessions[i];
        // 说好先压缩、再换预设的已经开始压了：压完才轮到它们。
        if s.hand.is_some() {
        } else if !s.pending.is_empty() || s.roused() {
            self.start_request(i, lp, sink);
        } else if s.wake.as_ref().is_some_and(|w| w.at == 0) {
            self.lull(i, lp);
        }
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
#[cfg(any(test, feature = "testing"))]
#[path = "mix_tests.rs"]
mod mix;
