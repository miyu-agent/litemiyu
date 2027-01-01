//! 后台命令：一条在后台跑着的命令（[`Job`]）、它的输出文件、交给模型的字。什么时候读、什么时候收尾，在 `session.rs`。
//! 启动那一句里写着输出文件和停的办法。
//!
//! 输出写进 `<会话目录>/jobs/j<编号>.out`，是原样的字节，边跑边交给写盘线程写，内存里不留。前台命令到了时限挪过来时，它留在内存里的
//! 输出写在文件开头；太长的已经有了自己的文件（[`shell::Capture::push`]，也是这里建的），接着往里写。
//! 不留在硬盘上的会话写进没有名字的文件（[`fsx::nameless`]），这条命令的编号就是文件的编号。

use crate::base::split::lean;
use std::fs::File;
use std::path::Path;
use std::process::ExitStatus;
use std::sync::{Arc, Mutex, PoisonError};

use crate::base::disk::{self, Out};
use crate::base::opt::nth;
use crate::base::{fmt, fsx, guard, sys};

use super::opt;
use super::tools::{Arg::*, defuse, fill, shell};

/// 命令为什么没了：自己退出了、模型停掉的（[`Job::quiet`]）、到了最长时间、输出超过了上限、人停掉的、程序退出时一起停掉的。
#[derive(Clone, Copy, PartialEq)]
pub enum Why {
    Exited,
    Stopped,
    TimedOut,
    TooLarge,
    ByUser,
    Restarted,
    /// 自己退出了，退出码问不到，见 [`Job::gone`]。
    Unknown,
}

/// 回报和日志里写的原因，先后同 [`Why`]。
const REASONS: &str = "exited\nstopped\ntimed_out\ntoo_large\nstopped\nrestarted\nexited, exit status not known\n";

/// `j3` 是第几号；写的不是这个样子的是 `None`。
#[cold]
pub fn number(id: &str) -> Option<u32> {
    u32::try_from(fmt::parse_u64(id.strip_prefix("j")?)?).ok()
}

/// 启动时说的、压缩以后再说一遍的（见 [`Job::active`]）里都有的两截。
const ENDS: &str = "When it ends, its exit status and output arrive as a message";
const WHERE: &str = ". Its output goes to %. To stop it: `kill -- -%`.";

pub struct Job {
    /// 哪个会话的。
    pub session: u32,
    /// 编号（`j1` 的 1）、输出文件。
    pub n: u32,
    path: String,
    out: Arc<Out>,
    /// 命令。留在内存里的输出已经写进文件、放掉了。
    sh: Box<shell::Shell>,
    /// 什么时候开始的（`fmt::mono_ms`）。
    pub t0: u64,
    /// 读到了多少字节。
    pub bytes: u64,
    /// 模型自己停的：结束的回报不叫醒它，跟着下一次请求走。
    pub quiet: bool,
    /// 命令已经没了：为什么、它留在管道里的还有多少字节没读。
    over: Option<(Why, usize)>,
}

/// 会话不留在硬盘上的那些输出文件。命令没了以后，照 [`path`] 还要读得到，编号也不能给了别的文件：一直开着，到程序退出、丢掉
/// [`crate::Agent`]（会话也是到那时才没有）。
pub static KEPT: Mutex<Vec<Arc<Out>>> = Mutex::new(Vec::new());

/// 第 `n` 条命令的输出在哪个文件里；会话不留在硬盘上的，`n` 是描述符。
#[cold]
pub fn path(dir: &Path, n: u64) -> String {
    if dir.as_os_str().is_empty() {
        return fsx::in_proc(n as u32);
    }
    fill("%/jobs/j%.out", &[S(&dir.to_string_lossy()), N(n)])
}

/// 会话目录 `dir` 里第 `n` 条命令的输出文件，最后一截（至多 `tool.recent_kb`，还没写进去的也算）里给人看的（见
/// [`shell::show`]）接到 `out` 后面，交回它前面还有没有；文件没了的是 `None`。
pub fn recent(dir: &Path, n: u32, buf: &mut Vec<u8>, out: &mut String) -> Option<bool> {
    let file = File::open(path(dir, n as u64));
    let file = if fsx::SEALS { file.or_else(|e| fsx::held(path(dir, n as u64).as_ref()).ok_or(e)) } else { file };
    let file = Out::of(file.ok()?).ok()?;
    let (size, _) = file.tail(opt::RECENT_KB.get() as u64 * 1024, buf).ok()?;
    shell::show(buf, out);
    Some(size > buf.len() as u64)
}

/// 给会话目录 `dir` 里的下一条后台命令、太长的一份输出开文件。`last` 是用过的最大的编号：从它后面一个试起，文件已经有了的往上试。日志里只有
/// 后台命令的编号，所以重开以后要看文件：早先的输出删掉了的，它的编号也不再用，告诉过 AI 的路径不会变成别的输出。
/// 出错交回错误号。
#[lean]
pub fn create(dir: &Path, last: &mut u32) -> Result<(String, Arc<Out>), i32> {
    let errno = |e: &std::io::Error| e.raw_os_error().unwrap_or(0);
    let nameless = dir.as_os_str().is_empty();
    if !nameless {
        // 在循环外面建：`jobs` 这个名字被别的文件占着时，它报的也是「已经有了」。
        let jobs = dir.join("jobs");
        fsx::mkdir_p(&jobs).map_err(|e| errno(&e))?;
        // 大得不像话的是别人放进来的，不跟着它走。
        let used = fsx::names(&jobs).unwrap_or_default().iter().filter_map(#[cold] |n| number(n.strip_suffix(".out")?)).filter(#[cold] |&n| n < 10_000).max();
        *last = (*last).max(used.unwrap_or(0));
    }
    loop {
        *last += 1;
        let at = path(dir, *last as u64);
        let made = if nameless { fsx::nameless(Path::new("")) } else { fsx::create_new(Path::new(&at)) };
        match made.and_then(Out::new) {
            Err(e) if errno(&e) == sys::EEXIST => {}
            Err(e) => return Err(errno(&e)),
            Ok(out) if nameless => {
                *last = fsx::number(&out.file);
                KEPT.lock().unwrap_or_else(PoisonError::into_inner).push(out.clone());
                return Ok((path(dir, *last as u64), out));
            }
            Ok(out) => return Ok((at, out)),
        }
    }
}

/// 会话 `session`（目录是 `dir`，用到了第 `last` 个编号）的输出加起来太多的，从最早的删起，删到不超过为止；`jobs` 里它的那几条还在跑，和刚写完的 `mine`
/// （编号、多长）一样，只算不删。
/// 要一个一个地看大小，所以在写盘线程里做。
#[lean]
pub fn trim(dir: &Path, last: u32, session: u32, jobs: &[Job], mine: Option<(u32, u64)>) {
    if dir.as_os_str().is_empty() {
        return;
    }
    let (dir, mut live, mut left) = (dir.to_path_buf(), Vec::new(), (opt::JOBS_MAX_MB.get() as u64) << 20);
    for (n, bytes) in jobs.iter().filter(|j| j.session == session).map(|j| (j.n, j.bytes)).chain(mine) {
        live.push(n);
        left = left.saturating_sub(bytes);
    }
    disk::task(Box::new(#[cold] move || {
        for n in (1..=last).rev() {
            if live.contains(&n) {
                continue;
            }
            let at = path(&dir, n as u64);
            let size = fsx::stat(Path::new(&at)).map_or(0, |s| s.size);
            // 有一条放不下了，比它早的也都不留；空的不占地方，留着。
            if size > left {
                let _ = fsx::unlink(Path::new(&at), false);
            }
            left = left.saturating_sub(size);
        }
    }));
}

/// 参数里有没有启动那一句教的 `kill -- -<组号>`：模型在停掉 `pid` 那一组。写成别的样子的不认，不过是多叫醒它一次。
pub fn kills(args: &str, pid: u32) -> bool {
    let args = args.as_bytes();
    (0..args.len()).filter_map(|i| args[i..].strip_prefix(b"kill -- -")).any(|s| {
        let digits = s.iter().take_while(|c| c.is_ascii_digit());
        digits.fold(0u64, |n, c| n.saturating_mul(10).saturating_add((c - b'0') as u64)) == pid as u64
    })
}

/// 标签里的一个字段，`raw` 是一个 JSON 字符串的原文（带着两头的引号）：里面的 `"`、`&`、`<`、`>` 写成 `\u0022` 的样子
/// （U+2028、0x7F 到 0x9F 照原样：标题是模型写的一句说明，用不着为它们多带一张表）。
#[lean]
pub fn escape(raw: &str) -> String {
    let (mut out, mut esc) = (Vec::new(), false);
    for b in raw.bytes() {
        out.extend_from_slice(match b {
            // 反斜杠已经写出去了。
            b'"' if esc => b"u0022",
            b'&' => b"\\u0026",
            b'<' => b"\\u003c",
            b'>' => b"\\u003e",
            _ => core::slice::from_ref(&b),
        });
        esc = b == b'\\' && !esc;
    }
    String::from_utf8(out).unwrap_or_default()
}

/// 程序没了、重开以后补的回报（没有状态，也不带输出），和日志里那一行多记的几格。`id`、`title` 是日志里那两格的
/// 原文，带着两头的引号。
pub fn aborted(id: &str, title: &str) -> (String, String) {
    let text = fill("<command-ended job=% title=% reason=\"aborted\">\n</command-ended>\n", &[S(id), S(&escape(title))]);
    (text, fill(",\"job\":%,\"title\":%,\"reason\":\"aborted\"", &[S(id), S(title)]))
}

impl Job {
    /// 把起来了的命令接过来。它到这时为止的输出写在文件开头；已经写在 `out` 里的（见 [`shell::Capture::file`]）不再写一遍。
    #[lean]
    pub fn adopt(session: u32, n: u32, (path, out): (String, Arc<Out>), mut sh: Box<shell::Shell>) -> Job {
        let cap = core::mem::take(&mut sh.cap);
        let t0 = fmt::mono_ms() - sh.timeout_ms;
        let mut job = Job { session, n, path, out, sh, t0, bytes: 0, quiet: false, over: None };
        if cap.file.is_some() {
            // 文件里缺了后面的，只比它长一点：往后的不接，算总量时也不多算。
            job.bytes = cap.bytes.min(job.out.size() + 1);
        } else {
            cap.pour(&mut |bytes| job.put(bytes));
        }
        job
    }

    /// 进程号，也是它那一组的组号。
    pub fn pid(&self) -> u32 {
        self.sh.pid()
    }

    /// 见 [`sys::Child::guard`]。
    #[cold]
    pub fn guard(&mut self, line: &Arc<guard::Line>) -> bool {
        self.sh.guard(line, false)
    }

    /// 管道的读端；读到头以后是 `None`。
    pub fn fd(&self) -> Option<sys::Fd> {
        self.sh.fd()
    }

    /// 命令已经没了；它留在管道里的（至多一管道）可能还没读完。
    pub fn ended(&self) -> bool {
        self.over.is_some()
    }

    /// 启动的结果，和日志里那一行多记的几格。
    #[lean]
    pub fn started(&self) -> (String, String) {
        let n = N(self.n as u64);
        let form = "Started j% in the background. %, which starts a new turn if this turn has ended; a reply given before then is followed by that turn% No sleep, no polling.\n";
        (fill(form, &[n, S(ENDS), S(&self.place())]), fill(",\"job\":\"j%\",\"title\":\"@\"", &[n, S(&self.sh.title)]))
    }

    /// 还在跑，启动它的那一行压缩掉了：再告诉模型一遍（见 `session/fold.rs` 的 `active`）。
    #[lean]
    pub fn active(&self) -> String {
        fill("<active-command job=\"j%\" title=%>\n%%\n</active-command>\n", &[N(self.n as u64), S(&self.named()), S(ENDS), S(&self.place())])
    }

    /// 输出在哪、怎么停。
    #[cold]
    fn place(&self) -> String {
        let place = fill(WHERE, &[S(&self.path), N(self.pid() as u64)]);
        if fsx::sealed(&self.path) { place + " Only `view` can open that file; shell commands cannot." } else { place }
    }

    /// 标题，写成标签里的一个字段。
    #[cold]
    fn named(&self) -> String {
        escape(&fill("\"@\"", &[S(&self.sh.title)]))
    }

    /// 接在输出文件后面；写文件只经这里。写不进去（盘满了）的丢掉：命令照跑，结束时照报。挪过来以前到过上限的，中间缺了一段，不接。
    #[cold]
    fn put(&mut self, bytes: Vec<u8>) {
        let whole = self.out.size() == self.bytes;
        self.bytes += bytes.len() as u64;
        if whole {
            self.out.append(bytes);
        }
    }

    /// 从管道读一次（至多 `io` 那么多）、交去写；输出超过了上限（`jobs.output_max_mb`）就停掉命令。
    #[lean]
    pub fn read(&mut self, io: &mut [u8]) {
        let Some(fd) = self.fd() else { return };
        let most = self.over.map_or(io.len(), |o| o.1.min(io.len()));
        let n = sys::read(fd, &mut io[..most]);
        if n < 0 && matches!(fsx::errno(), sys::EINTR | sys::EAGAIN) {
            return;
        }
        let n = n.max(0) as usize;
        if n == 0 {
            self.sh.pipe = None;
        }
        self.put(io[..n].to_vec());
        if let Some(over) = &mut self.over {
            over.1 = if n == 0 { 0 } else { over.1 - n };
        } else if self.bytes > (opt::JOB_MAX_MB.get() as u64) << 20 {
            self.stop(Why::TooLarge);
            // 留在管道里的不要了。
            self.over = Some((Why::TooLarge, 0));
        }
    }

    /// 命令自己退出了没有（不阻塞）。
    #[cold]
    pub fn check(&mut self) {
        if self.over.is_none() && self.sh.exited().is_some() {
            self.stop(if self.quiet { Why::Stopped } else { Why::Exited });
        }
    }

    /// 还没有收的，进程号交给 `f`。
    pub fn alive(&self, f: &mut dyn FnMut(u32)) {
        self.sh.alive(f);
    }

    /// 命令没了，也被别人收走了。问不到怎么没的，状态那一格先占着：不再去收，也不再杀，只是不说它。
    pub fn gone(&mut self, how: Option<ExitStatus>) {
        self.sh.gone(how);
        if how.is_none() && !self.quiet {
            self.stop(Why::Unknown);
        }
    }

    /// 整组杀掉，不等它真的没了；`why` 是原因。它已经写进管道里的还要读完，后来的不管。收过尸的不再杀：那个组号可能已经是别人的了。
    #[cold]
    pub fn stop(&mut self, why: Why) {
        if !self.ended() {
            self.sh.kill_group();
            self.over = Some((why, self.fd().map_or(0, sys::readable)));
        }
    }

    /// 程序要退出了：停掉它，它已经写进管道里的读完。自己先退出了、还没有轮到收尾的，不算停掉的。
    #[cold]
    pub fn leave(&mut self, io: &mut [u8]) {
        self.check();
        self.stop(Why::Restarted);
        while let Some((_, left)) = self.over.filter(#[cold] |o| o.1 > 0) {
            self.read(io);
            // 读不出来了。
            if self.over.is_some_and(#[cold] |o| o.1 >= left) {
                break;
            }
        }
    }

    /// 内存里留着多少字节输出。
    #[cfg(test)]
    pub fn held(&self) -> usize {
        self.sh.cap.held()
    }

    /// 命令没了，它留下的也读完了：可以收尾了。
    pub fn done(&self) -> bool {
        matches!(self.over, Some((_, 0)))
    }

    /// 结束的回报：交给模型的那一块，和日志里那一行多记的几格。
    pub fn report(&mut self) -> (String, String) {
        let why = self.over.map_or(Why::Exited, |o| o.0);
        let reason = S(nth(REASONS, '\n', why as usize));
        let (n, ms) = (N(self.n as u64), N(fmt::mono_ms() - self.t0));
        // 是怎么退出的，只有自己退出的写；人停的也要说一句。
        let (key, words, code, dot) = match self.sh.exited().filter(|_| why == Why::Exited).map(shell::status) {
            Some((key, words, code)) => (key, words, N(code), ".\n"),
            None => ("", if why == Why::ByUser { "The user stopped this.\n" } else { "" }, S(""), ""),
        };
        let text = fill(
            "<command-ended job=\"j%\" title=% reason=\"%\">\n%%%Ran for % ms.\nOutput%</command-ended>\n",
            &[n, S(&self.named()), reason, S(words), code, S(dot), ms, S(&self.output())],
        );
        (text, fill(",\"job\":\"j%\",\"title\":\"@\",\"reason\":\"%\"%%,\"ms\":%", &[n, S(&self.sh.title), reason, S(key), code, ms]))
    }

    /// 回报里输出的那几行，「Output」后面起：全部，或者最后的几个字（`jobs.report_chars`）。
    fn output(&self) -> String {
        let (most, mut buf) = (opt::REPORT_CHARS.get() as usize, Vec::new());
        // 一个字至多四个字节；多读一点，看得到这一截前面是不是换行。
        let all = self.out.tail(4 * most as u64 + 4, &mut buf).map_or(0, |t| t.1);
        if all == 0 {
            return fill(": 0 characters.\n", &[]);
        }
        let part = shell::last(&buf, most);
        let n = disk::chars(part) as u64;
        let form = if n == all { ":\n" } else { ", the last % of % characters (all of it in %):\n" };
        let mut out = fill(form, &[N(n), N(all), S(&self.path)]);
        let mut shown = String::new();
        shell::shown(part, &mut shown);
        defuse(&shown, "</command-ended", &mut out);
        out
    }
}
