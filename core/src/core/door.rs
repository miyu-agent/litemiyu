//! 会话的门：会话目录里的套接字 `sock` 和收件目录 `inbox/`。属于 core 层，只认目录，不认识 [`super::Core`]。
//!
//! 送信的一方先把信放进对方的 `inbox/`，再连一下对方的 `sock`（敲门），不等它回话：对方忙着、停着、没有开着都一样，信已经在了。
//! 自己的会话起的命令也从 `sock` 连上来，问一句答一句，见 [`super::session`] 的 `mail`。
//!
//! 一封信是一个文件：头一行是一个 JSON 对象（`from` 是哪个会话、`title` 是它的标题、`hops` 转了几手），后面是给模型看的原文。
//! `hops` 是 0 的是来说一声「会话间的消息暂停了」，没有原文。文件名是 `<微秒时刻>-<进程号>.json`，照名字排就是先后；没有写完的
//! 前面多一个点。

use crate::base::split::lean;
use std::fs::File;
use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Release;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::api::Enc;
use super::jobs;
use super::log::Log;
use super::opt;
use super::tools::{Arg::{N, S}, fill};
use crate::base::disk::{self, Out};
use crate::base::opt::split;
use crate::base::{fmt, fsx, json, sys};

pub const INBOX: &str = "inbox";

/// 收件目录里的这个文件记着人停下会话的时候（`/stop`）排着、还没有读的几封信，一行一个文件名：重开以后不为它们开回合。旧版不看它，照旧开。
pub const STOPPED: &str = "stopped";

/// 一封到了的信。
pub struct Letter {
    /// 原文比 [`Letter::head`] 长的才有，一直开着：别处把它删了也读得完。
    file: Option<File>,
    /// 收件目录里的文件名。
    pub name: String,
    /// 原文从第几个字节起。
    at: u64,
    /// 原文的开头，还没有交给模型的时候给人看一行。
    pub head: Box<str>,
    /// 它是第几手；0 是说暂停了。
    pub hops: u32,
    /// 日志那一行里多记的几格（见 [`log::user_with`]）。
    pub tail: String,
    /// 上一次没有写进日志的、停下的时候就排着的（见 [`STOPPED`]）：不为它开回合，跟着下一次请求走。
    pub quiet: bool,
    /// 打开子代理的会话时就在的，见 [`super::Core::load_session`]。
    pub old: bool,
}

impl Letter {
    /// 从原文的第 `off` 个字节起读一截，交回读到了多少，到头了的是 0。
    #[lean]
    pub fn part(&self, off: usize, buf: &mut [u8]) -> usize {
        match &self.file {
            // 收下的时候读过一遍，多半还在内存里。
            Some(file) => fsx::read_some(file, buf, self.at + off as u64, true, false).unwrap_or(0),
            None => {
                let rest = self.head.as_bytes().get(off..).unwrap_or_default();
                let n = rest.len().min(buf.len());
                buf[..n].copy_from_slice(&rest[..n]);
                n
            }
        }
    }
}

/// 收件目录里叫 `name` 的文件：写完了没有、是哪个进程写的。不是信的是 `None`。
#[lean]
pub fn stamp(name: &str) -> Option<(bool, i32)> {
    let whole = name.strip_prefix('.');
    let (at, pid) = split(whole.unwrap_or(name).strip_suffix(".json")?, '-')?;
    fmt::parse_u64(at)?;
    Some((whole.is_none(), i32::try_from(fmt::parse_u64(pid)?).ok()?))
}

/// 目录 `dir` 里的信，照先后；看不了的是 `None`。没有写完就没了的顺手删掉。有 [`STOPPED`] 的记进 `held`。
#[cold]
#[inline(never)]
fn letters(dir: &Path, held: &mut bool) -> Option<Vec<String>> {
    let mut all: Vec<String> = Vec::new();
    for name in fsx::names(dir).ok()? {
        match stamp(&name) {
            Some((true, _)) => all.insert(all.partition_point(#[cold] |n| *n < name), name),
            Some((false, pid)) if sys::dead(pid) => drop(fsx::unlink(&dir.join(&*name), false)),
            None => *held |= name == STOPPED,
            _ => {}
        }
    }
    Some(all)
}

/// 人停下了会话 `dir`，`names`（一行一个）这几封还排着：记下来，换掉以前停的时候记的（那几封没有读的也在里面）。写不成的当作没有记，重开以后照旧为它们
/// 开回合。`names` 是 `None` 的是关门：把套接字的文件删掉。`out` 是会话的日志：做完以前不放开它的锁。
#[lean]
pub fn settle(dir: &Path, out: Arc<Out>, names: Option<String>) {
    let (sock, inbox) = (dir.join("sock"), dir.join(INBOX));
    disk::task(Box::new(#[cold] move || {
        let _ = match names {
            Some(all) => fsx::write_atomic(&inbox.join(STOPPED), &inbox.join(".stopped"), all.as_bytes()),
            None => fsx::unlink(&sock, false),
        };
        drop(out);
    }));
}

/// `inbox` 的 [`STOPPED`] 里记着 `name`；读不懂的当作没有。
#[lean]
fn was_held(inbox: &Path, name: &str) -> bool {
    let all = std::fs::read_to_string(inbox.join(STOPPED)).unwrap_or_default();
    all.split('\n').any(#[cold] |n| n == name)
}

/// [`STOPPED`] 里记着的都不在 `names` 里了，是都交出去了：删掉它。
#[lean]
fn let_go(inbox: &Path, names: &[String]) {
    if !names.iter().any(#[cold] |n| was_held(inbox, n)) {
        let _ = fsx::unlink(&inbox.join(STOPPED), false);
    }
}

/// 会话 `dir` 有几封信还没有读。
#[lean]
pub fn unread(dir: &Path) -> usize {
    letters(&dir.join(INBOX), &mut false).unwrap_or_default().len()
}

/// 现在写的一封信叫什么。
#[lean]
pub fn name() -> String {
    fill("%-%.json", &[N(fmt::now_us()), N(std::process::id() as u64)])
}

/// 把一封信放进会话 `dir` 的收件目录，敲一下它的门。交回它是哪个文件，和有没有人应门：没有的，下次打开时才读。
#[lean]
pub fn post(dir: &Path, letter: &str) -> Result<(PathBuf, bool), Error> {
    put(dir, &name(), letter)
}

/// 同 [`post`]，这一封叫 `name`。
#[lean]
pub fn put(dir: &Path, name: &str, letter: &str) -> Result<(PathBuf, bool), Error> {
    let inbox = dir.join(INBOX);
    // 会话刚被删掉的，它的目录不跟着建回来。
    fsx::mkdir(&inbox)?;
    let path = inbox.join(name);
    fsx::write_atomic(&path, &inbox.join([".", name].concat()), letter.as_bytes())?;
    // 排满了的也算有人应：它接下一条的时候就看见这一封。
    Ok((path, !unheard(dir)))
}

/// 告诉开着会话 `dir` 的程序，要等读到信 `name` 的那个回合结束，见 [`super::session`] 的 `mail`。要在投信以前说：没有配密钥的，一读到就结束了。
/// 交回等着的连接（见 [`told`]）；没有答应的，`Err` 里是同时最多等几个，0 是旧版的程序，不会答；没有人在听的是 `None`。
#[lean]
pub fn wait(dir: &Path, name: &str) -> Option<Result<sys::Pipe, u64>> {
    let Ok(line) = sys::dial(dir, true) else { return None };
    sys::send(sys::raw(&line), fill("{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"_yujian/wait\",\"params\":{\"letter\":\"%\"}}\n", &[S(name)]).as_bytes());
    let said = next(&line)?;
    let row = json::get(&said, &["result"]);
    let full = row.and_then(#[cold] |r| r.child("full")?.as_u64());
    Some(if row.is_some() && full.is_none() { Ok(line) } else { Err(full.unwrap_or(0)) })
}

/// 问自己的会话 `dir`，能不能打开关着的会话 `id`（见 [`super::Core::welcome`]），交回等着答的那一条；它没有开着的是 `None`。
#[lean]
pub fn wake(dir: &Path, id: &str) -> Option<sys::Pipe> {
    let line = reach(dir)?;
    sys::send(sys::raw(&line), fill("{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"_yujian/wake\",\"params\":{\"to\":\"%\"}}\n", &[S(id)]).as_bytes());
    Some(line)
}

/// 有人在听会话 `dir` 的门，顺手敲了一下。
#[cold]
pub fn knock(dir: &Path) -> bool {
    !unheard(dir)
}

/// 连接 `line` 上来的下一句，一次就读得全；断开了的是 `None`。
#[lean]
pub fn next(line: &sys::Pipe) -> Option<String> {
    let mut buf = [0; 1024];
    loop {
        match sys::recv(sys::raw(line), &mut buf) {
            n if n > 0 => return String::from_utf8(buf[..n as usize].into()).ok(),
            n if n < 0 && fsx::errno() == sys::EINTR => {}
            _ => return None,
        }
    }
}

/// 等到 `line` 那一头说回合结束了，照它说的位置从日志里读回来：`end` 那一行和说了话的最后一条回答（没有的是空的）。什么都没有说就断开的，是关掉了，或者
/// 没有要说的，两行都是空的；日志在那以后被改过、位置对不上的是 `None`。
#[lean]
pub fn told(dir: &Path, line: sys::Pipe) -> Option<[String; 2]> {
    let mut rows = [const { String::new() }; 2];
    let Some(said) = next(&line) else { return Some(rows) };
    let Ok(file) = File::open(&dir.join("log.jsonl")) else { return None };
    for i in 0..2 {
        let k = if i == 0 { "end" } else { "assistant" };
        let at = json::get(&said, &["result", k])?;
        let (off, len) = (at.child("0")?.as_u64()?, at.child("1")?.as_u64()? as usize);
        if len == 0 {
            continue;
        }
        // 前后各多读一个字节：都得是换行。
        let mut buf = vec![0; len + 2];
        let mut n = 0;
        while n < buf.len() {
            match fsx::read_some(&file, &mut buf[n..], off.checked_sub(1)? + n as u64, true, false) {
                Ok(got) if got > 0 => n += got,
                _ => return None,
            }
        }
        let text = match String::from_utf8(buf) {
            Ok(text) => text,
            _ => return None,
        };
        rows[i] = text.strip_prefix('\n')?.strip_suffix('\n').filter(#[cold] |l| l.starts_with(&*fill("{\"k\":\"@\"", &[S(k)])) && !l.contains('\n') && json::root(l).is_some())?.into();
    }
    Some(rows)
}

/// 会话此刻怎么样。
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(any(test, feature = "testing"), derive(Debug))]
pub enum State {
    Closed,
    Idle,
    /// 没有回合在跑，还有后台命令在跑。
    Jobs,
    Busy,
}

/// 会话 `dir` 的套接字没有人在听。不等它回话：停着的（`Ctrl+Z`）也看得出来。
#[cold]
fn unheard(dir: &Path) -> bool {
    sys::dial(dir, false).is_err_and(#[cold] |e| e.kind() != ErrorKind::WouldBlock)
}

/// 开着会话 `dir` 的程序是不是正要退出：套接字的文件还在，没有人听，日志还锁着。关好了的没有那个文件，被强行结束的留着文件，锁不在了。
#[cold]
#[inline(never)]
pub fn leaving(dir: &Path) -> bool {
    fsx::stat(&dir.join("sock")).is_ok() && unheard(dir) && held(dir)
}

/// 会话 `dir` 的日志锁着：有程序开着它。
#[cold]
#[inline(never)]
fn held(dir: &Path) -> bool {
    fsx::open_to_lock(&dir.join("log.jsonl")).and_then(#[cold] |f| fsx::lock(&f)).is_err_and(#[cold] |e| e.kind() == ErrorKind::WouldBlock)
}

/// 旧版还开着会话 `dir` 的报 `WouldBlock`：它锁的是目录里的 `lock`，不锁日志，不看就两边一起写。只试一下，不一直拿着：换了版本以后它不会再打开。
/// 要能写才行：网络上的目录（NFS），只读打开的加不了排他的锁。试不了的（没有这个文件、不让写）不拦着。
#[cold]
#[inline(never)]
pub fn older(dir: &Path) -> Result<(), Error> {
    match File::options().write(true).open(dir.join("lock")).and_then(#[cold] |f| fsx::lock(&f)) {
        Err(e) if e.kind() == ErrorKind::WouldBlock => Err(e),
        _ => Ok(()),
    }
}

/// 打开会话 `dir` 的日志。锁着、套接字却没有人在听的，是开着它的程序正要退出，最后几行还没有写完：`wait` 的话等它写完放开锁。套接字开不成
/// 的地方（有的文件系统不收）分不出来，所以至多等 `left` 毫秒。有人在听、答应让开的（见 [`leave`]），不管 `wait` 都等。`left` 是 0 的不问也不等，锁着
/// 就交回。没有日志的报 `NotFound`。
#[cold]
#[inline(never)]
pub fn open(dir: &Path, mut wait: bool, mut left: u32) -> Result<Log, Error> {
    let path = dir.join("log.jsonl");
    loop {
        // 没有的不能打开，会建一份空的。每次都看：等的时候它可能被删掉了。
        fsx::stat(&path)?;
        match Log::begin(&path) {
            Err(e) if e.kind() == ErrorKind::WouldBlock && left > 0 => match leave(dir) {
                None if wait => {}
                Some(true) => wait = true,
                _ => return Err(e),
            },
            got => {
                let log = got?;
                older(dir)?;
                return Ok(log);
            }
        }
        left = left.saturating_sub(10);
        // 不看哪个描述符，只睡十毫秒。
        sys::ready(-1, false, 10);
    }
}

/// 开着会话 `dir` 的程序早就答完了、只剩摘要没有写完的话，请它让开（见 [`crate::core::Core::linger`]）：交回让不让，没有人在听的是 `None`。
/// 等了 [`opt::LEAVING_MS`] 的六分之一还没有答的（`Ctrl+Z` 停着的）当它不让；没有答就断开的，是正在退出。
#[lean]
fn leave(dir: &Path) -> Option<bool> {
    let line = match sys::dial(dir, false) {
        Ok(line) => line,
        Err(e) => return (e.kind() == ErrorKind::WouldBlock).then_some(false),
    };
    let (fd, mut buf) = (sys::raw(&line), [0; 128]);
    sys::send(fd, b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"_yujian/leave\"}\n");
    let yes = sys::ready(fd, false, opt::LEAVING_MS.get() as i32 / 6) > 0
        && match sys::recv(fd, &mut buf) {
            n if n > 0 => core::str::from_utf8(&buf[..n as usize]).is_ok_and(#[cold] |s| s.contains("\"result\"")),
            _ => true,
        };
    Some(yes)
}

/// 会话 `dir` 开在别的窗口里：请那边放手（见 [`super::session`] 的 `handover`）。回音从交回的这条连接上来，见 [`heard`]；没有人在听的是
/// `Err`：要不要过一会儿再试。旧版开着的不要，它不会放手。
#[cold]
pub fn beg(dir: &Path) -> Result<sys::Pipe, bool> {
    let line = sys::dial(dir, false).map_err(#[cold] |_| older(dir).is_ok())?;
    sys::send(sys::raw(&line), b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"_yujian/handover\"}\n");
    Ok(line)
}

/// 请了放手的那一头在连接 `line` 上有动静了，一次就读得全：放开了的，停掉了几个后台命令、几个子代理；没有的，要不要再问一次——没有答就断开的要：
/// 那边正在退出，或者先给了别人。只说「好」的（见 [`leave`]）也是，它马上就退出。
#[lean]
pub fn heard(line: &sys::Pipe) -> Result<[u64; 2], bool> {
    let mut buf = [0; 128];
    let n = sys::recv(sys::raw(line), &mut buf);
    if n <= 0 {
        return Err(true);
    }
    let said = core::str::from_utf8(&buf[..n as usize]).unwrap_or_default();
    let get = #[cold] |key| json::get(said, &["result", key]).and_then(#[cold] |v| v.as_u64());
    get("jobs").zip(get("agents")).map(#[cold] |(jobs, kids)| [jobs, kids]).ok_or(said.contains("\"result\":true"))
}

/// 会话 `dir` 有没有开着、有没有回合在跑、有没有后台命令在跑。不等它回话：停着的（`Ctrl+Z`）也看得出来。
#[lean]
pub fn state(dir: &Path) -> State {
    // 没有开着的多数连套接字都没有，看一眼就够。
    let Ok(sock) = fsx::stat(&dir.join("sock")) else { return State::Closed };
    if unheard(dir) {
        return State::Closed;
    }
    let Ok(log) = Log::skim(&dir.join("log.jsonl"), 0, &mut Enc::meter(false)) else { return State::Idle };
    match log.halfway(&mut [0; 4096]) {
        true => State::Busy,
        // 它打开以前就没有回报的，命令早就跟着上一个程序没了，不算。看最后起的那一条的输出文件就够：它是这一次起的，以前没有回报的在那以前就都补上了。
        _ if log.owed().is_some_and(#[cold] |n| fsx::stat(&jobs::path(dir, n).as_ref()).is_ok_and(#[cold] |s| s.ms() >= sock.ms())) => State::Jobs,
        _ => State::Idle,
    }
}

/// 开着的一个会话的收件目录：打开已有的会话、头一次有人敲门的时候才有。看它在写盘线程里做，做完叫一声事件循环。
pub struct Door {
    dir: PathBuf,
    st: Mutex<Found>,
}

#[derive(Default)]
struct Found {
    /// 打开已有的会话时绑好的套接字；没有的是 0。
    sock: sys::Fd,
    /// 新到的信，照先后。
    letters: Vec<Letter>,
    /// 看见过的信的名字：还没有删掉的，不再读一遍。
    seen: Vec<String>,
    /// 说过几次要看、看完了第几次。
    asked: u32,
    looked: u32,
    /// 看完的那一次，描述符用完了，有的没有看成；套接字也没有开成。
    short: bool,
    shut: bool,
}

impl Drop for Found {
    /// 套接字绑好了，会话却已经关了：没有人来取，也没有人关。
    #[cold]
    fn drop(&mut self) {
        if self.sock > 0 {
            sys::close(self.sock);
        }
    }
}

impl Door {
    /// 会话 `dir` 的。
    #[cold]
    #[inline(never)]
    pub fn new(dir: &Path) -> Arc<Door> {
        Arc::new(Door { dir: dir.into(), st: Mutex::default() })
    }

    /// 看有没有新的信。`out` 是会话的日志；`bind` 是先开套接字，上一个程序没有收走的旧文件删掉（日志锁着，不会是别的程序正用着的）；
    /// `done` 是一封写进日志了的信（写成了没有）：真的进了文件才删它，没写成的还给会话，信也还在，不会丢。都在写盘线程里做，做完
    /// 告诉事件循环（[`Out::MAIL`]）。交回这是第几次。
    #[cold]
    #[inline(never)]
    pub fn look(self: &Arc<Door>, out: Arc<Out>, bind: bool, done: Option<(Letter, bool)>) -> u32 {
        let (d, n) = (self.clone(), self.found().asked + 1);
        self.found().asked = n;
        disk::task(Box::new(#[cold] move || {
            let mut short = false;
            if core::mem::take(&mut d.found().shut) || bind {
                let _ = fsx::unlink(&d.dir.join("sock"), false);
                let sock = sys::listen(&d.dir);
                short = sock < 0 && sys::spent();
                let mut f = d.found();
                (f.sock, f.shut) = (sock, short);
            }
            short |= d.work(&out, done);
            let mut f = d.found();
            (f.looked, f.short) = (n, short);
            out.ear.store(Out::MAIL, Release);
        }));
        n
    }

    /// 里面那把锁不拿着等硬盘：事件循环也要拿它。
    #[cold]
    fn found(&self) -> MutexGuard<'_, Found> {
        self.st.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 绑好的套接字、新到的信，取走；看完了第几次；是不是有的没有看成，过一会儿要再看（见 [`Door::again`]）。
    #[cold]
    #[inline(never)]
    pub fn take(&self) -> (sys::Fd, Vec<Letter>, u32, bool) {
        let mut f = self.found();
        (core::mem::take(&mut f.sock), core::mem::take(&mut f.letters), f.looked, f.short)
    }

    /// 有的没有看成，要再看。
    #[cold]
    pub fn again(&self) -> bool {
        self.found().short
    }

    /// 说过要看，还没有看完。
    #[cold]
    pub fn behind(&self) -> bool {
        let f = self.found();
        f.asked != f.looked || !f.letters.is_empty()
    }

    /// 看一遍，交回是不是描述符用完了，没有看全。
    #[cold]
    #[inline(never)]
    pub fn work(&self, out: &Out, done: Option<(Letter, bool)>) -> bool {
        let inbox = self.dir.join(INBOX);
        if let Some((l, wrote)) = done {
            if wrote && !out.lost() {
                let _ = fsx::unlink(&inbox.join(&l.name), false);
                self.found().seen.retain(#[cold] |n| *n != l.name);
            } else {
                self.found().letters.push(Letter { quiet: true, ..l });
            }
        }
        let mut held = false;
        let Some(names) = letters(&inbox, &mut held) else { return sys::spent() };
        if held {
            let_go(&inbox, &names);
        }
        for name in names {
            if self.found().seen.contains(&name) {
                continue;
            }
            let path = inbox.join(&name);
            // 读不懂的（不是用这个库的程序写的）留在那里，不再看它。
            let mut letter = match File::open(&path) {
                Ok(file) => read(file, name.clone()),
                Err(_) if sys::spent() => return true,
                Err(_) => None,
            };
            // 只来说一声的，说过就没有用了。
            if letter.as_ref().is_some_and(#[cold] |l| l.hops == 0) {
                let _ = fsx::unlink(&path, false);
            }
            let mut f = self.found();
            // 一次都还没有说过要看，是打开的时候当场看的这一遍。
            if let Some(l) = &mut letter {
                l.old = f.asked == 0;
                l.quiet = held && was_held(&inbox, &name);
            }
            f.seen.push(name);
            f.letters.extend(letter);
        }
        false
    }
}

/// 读一封信的头一行，原文走一遍：它不是 UTF-8 的不收；走过的已经在内存里，写进日志时不用等硬盘。
#[lean]
pub(super) fn read(file: File, name: String) -> Option<Letter> {
    let mut buf = [0; 4096];
    let (mut head, mut at, mut have) = (None, 0, 0);
    loop {
        let n = fsx::read_some(&file, &mut buf[have..], at, true, false).ok()?;
        (at, have) = (at + n as u64, have + n);
        let keep = if n > 0 { fmt::torn(&buf[..have]) } else { 0 };
        let text = core::str::from_utf8(&buf[..have - keep]).ok()?;
        if head.is_none() {
            let (line, rest) = split(text, '\n')?;
            // 包着的头一行里有对方的名字，另外算，不然名字长的看不到说了什么。
            let named = rest.find('\n').filter(#[cold] |&n| rest.starts_with('<') && n < 4 * HEAD).unwrap_or(0);
            let row = json::root(line)?;
            // 解开再写一遍，不照抄：写坏了的一封不会让日志里那一行也读不出来。
            let word = #[cold] |key| {
                let mut s = String::new();
                row.child(key)?.unescape_into(&mut s).then_some(s)
            };
            let mut tail = fill(",\"from\":\"@\"", &[S(&word("from")?)]);
            if let Some(title) = word("title").filter(#[cold] |t| !t.is_empty()) {
                tail += &fill(",\"title\":\"@\"", &[S(&title)]);
            }
            head = Some((line.len() as u64 + 1, row.child("hops")?.as_u64()? as u32, tail, rest[..rest.floor_char_boundary(HEAD + named)].into()));
        }
        if n == 0 {
            break;
        }
        buf.copy_within(have - keep..have, 0);
        have = keep;
    }
    let end = at;
    let (at, hops, tail, head): (_, _, _, Box<str>) = head?;
    // 留着的开头就是全文的，不再占着一个文件：子代理派得多的时候，排着的信有几十封。
    let file = (end - at > head.len() as u64).then_some(file);
    Some(Letter { file, name, at, head, hops, tail, quiet: false, old: false })
}

/// 一封信留在内存里的开头至多多少个字节：外面包着的一行（见 [`super::peers::VENUE`]），和够写满一行的字。
const HEAD: usize = 640;

/// 会话刚开始的时候，等写盘线程建好它至多几毫秒。平常一毫秒都不到，硬盘在忙的时候会久得多。
const BORN_MS: u32 = 3000;

/// 会话起的命令连上它自己的会话 `dir`。头一句就起的命令，会话的目录、日志、套接字可能还没有建好：日志还没有、或者还是空的，隔十毫秒再连。
/// 重开的会话日志里早就有字，套接字也要过一会儿才开好：日志有字、又没有锁着的，才是会话已经关了，不等；不留在硬盘上的会话给命令的目录是空的，也不等。
/// 套接字开不成的地方（有的文件系统不收）和还没有开好的分不出来，也要等满。
/// 目录没有了的（会话删掉了）和还没有建的分不出来，等满才知道。
#[lean]
pub fn reach(dir: &Path) -> Option<sys::Pipe> {
    let mut left = if dir.as_os_str().is_empty() { 0 } else { BORN_MS };
    loop {
        // 先看日志再连：反过来的话，两步之间刚好建完的会当成关了。
        let closed = fsx::stat(&dir.join("log.jsonl")).is_ok_and(#[cold] |s| s.size > 0) && !held(dir);
        match sys::dial(dir, true) {
            Ok(line) => return Some(line),
            Err(_) if closed || left == 0 => return None,
            Err(_) => sys::ready(-1, false, 10),
        };
        left = left.saturating_sub(10);
    }
}

/// 问会话 `dir` 一句（方法名、参数的原文），等它答：交回结果的原文。它没有开着、断开了的是 `None`。
#[lean]
pub fn ask(dir: &Path, method: &str, params: &str) -> Option<String> {
    let line = reach(dir)?;
    let said = fill("{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"@\",\"params\":%}\n", &[S(method), S(params)]);
    // 一句放得进空的缓冲。
    sys::send(sys::raw(&line), said.as_bytes());
    let (mut got, mut buf) = (Vec::new(), [0; 512]);
    loop {
        match sys::recv(sys::raw(&line), &mut buf) {
            n if n > 0 => got.extend_from_slice(&buf[..n as usize]),
            n if n < 0 && fsx::errno() == sys::EINTR => {}
            _ => break,
        }
    }
    Some(json::root(core::str::from_utf8(&got).ok()?)?.child("result")?.0.into())
}
