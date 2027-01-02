//! `shell`：非阻塞地跑一条命令。子进程自成会话和进程组，标准输出和标准错误接同一根管道，
//! 管道的读端非阻塞、登记在事件循环里。前台命令的输出，内存里只留头尾各 5000 个字（`tool.output_chars` 的一半），超过了的全文另写进
//! 文件（[`Capture::spill`]）；到了时限的挪到后台接着跑（`core/jobs.rs`）。

use crate::base::split::{apart, lean};
use std::ffi::{CStr, CString};
use std::path::Path;
use std::process::ExitStatus;
use std::sync::Arc;

use crate::base::disk::{self, Out, chars};
use crate::base::json;
use crate::base::{fmt, fsx, guard, sys};

use super::super::{jobs, log, opt, prompt::{self, word}};
#[cfg(any(target_os = "android", test, feature = "testing", phone))]
use super::linux;
use super::{Arg::{N, S}, Ctx, Done, Outcome, bad_args, danger, failed, fill, got, join, need_str, not_an_object, object, say};

/// 两段二进制之间夹着的字不足这么多字节的并进去。
const GAP: usize = 64;

/// 命令跑着的时候一次事件里最多从管道读这么多字节，免得输出太快时一直读不完、事件循环转不动。64 kB 是 4 kB 页的
/// 系统上管道默认的容量（默认是 16 页，16 kB 页的系统上就是 256 kB）；页大的系统上管道里一次可能剩得更多，下次事件
/// 接着读，命令结束时剩下的一次读完。量过：再小、再大吞吐都一样，取它是为了少转几圈事件循环。
const EVENT: usize = 64 * 1024;

/// 命令经这个环境变量交给 shell。名字不跟着程序换：跑命令以前就去掉了，命令看不到它。
const COMMAND_VAR: &[u8] = b"_command=";

const SH: &str = match sys::SH.to_str() {
    Ok(sh) => sh,
    Err(_) => unreachable!(),
};

/// 用哪个 shell、另加什么：shell 头一次用时找一次，重读了配置再找。
pub struct Prog {
    pub path: String,
    /// 上层要给这条命令另加的一个环境变量，`名字=值`；空的是没有，见 `Core::mark`。
    pub mark: &'static CStr,
}

impl Prog {
    /// `named` 是配置里写的；空的、找不到的自己找：先 `bash`，没有再 `sh`。
    pub fn find(named: &str, env: Option<fsx::Var>) -> Prog {
        Prog { path: [named, "bash", "/bin/bash", "sh"].into_iter().find_map(|name| Prog::named(name, env)).unwrap_or_else(|| SH.into()), mark: c"" }
    }

    /// 以 `/` 开头的是路径，没有 `/` 的在 `PATH` 里找；找不到、是相对路径的交回 `None`。
    pub fn named(name: &str, env: Option<fsx::Var>) -> Option<String> {
        // 接上一个绝对路径就是它自己。
        let dirs = match name.find('/') {
            Some(0) => "/".into(),
            None => env?("PATH")?,
            _ => return None,
        };
        let path = std::env::split_paths(&dirs).filter(|d| d.is_absolute()).map(|d| d.join(name)).find(|p| p.is_file())?;
        path.into_os_string().into_string().ok()
    }

    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or("")
    }
}

fn lead(b: u8) -> bool {
    b & 0xC0 != 0x80
}

/// 最后 `most` 个字从第几个字节起；没有这么多字的是 0。
fn back(bytes: &[u8], mut most: usize) -> usize {
    let mut enough = |b: &u8| {
        most -= lead(*b) as usize;
        most == 0
    };
    bytes.iter().rposition(&mut enough).unwrap_or(0)
}

/// 输出结尾的一截，`before` 是它前面那个字节：起点不在行首、第一个换行落在前一半里的，从那个换行后面起。
#[cfg_attr(target_os = "android", lean)] // 平常走不到，那里平常的一段快满了
fn from_line(part: &[u8], before: u8) -> &[u8] {
    match part.iter().position(|&b| b == b'\n') {
        Some(nl) if before != b'\n' && nl < part.len() / 2 => &part[nl + 1..],
        _ => part,
    }
}

/// 输出的最后一截，至多 `most` 个字。
#[cold]
#[inline(never)]
pub fn last(bytes: &[u8], most: usize) -> &[u8] {
    match back(bytes, most) {
        0 => bytes,
        at => from_line(&bytes[at..], bytes[at - 1]),
    }
}

fn binary_byte(b: u8) -> bool {
    matches!(b, 0x00..=0x06 | 0x0E..=0x1A | 0x1C..=0x1F)
}

fn has_binary(bytes: &[u8]) -> bool {
    bytes.iter().copied().any(binary_byte)
}

/// 输出的最后一截 `bytes` 接到 `out` 后面给人看：两头没收全的半个字不要，有二进制的整截不要。
#[lean]
pub fn show(bytes: &[u8], out: &mut String) {
    let (start, last) = (bytes.iter().position(|&b| lead(b)).unwrap_or(bytes.len()), back(bytes, 1));
    let half = core::str::from_utf8(&bytes[last..]).is_err_and(|e| e.error_len().is_none());
    let end = if half { last } else { bytes.len() };
    if !has_binary(bytes) && start < end {
        out.push_str(&String::from_utf8_lossy(&bytes[start..end]));
    }
}

/// 太长的输出写到哪里：会话的目录，和它用过的最大的编号（见 [`jobs::create`]）。没有地方可写的是 `None`。
pub type Room<'a> = Option<(&'a Path, &'a mut u32)>;

/// 读到的输出：头半份、尾至多两个半份（攒到两份再裁回一份，不是每次都挪），和几个计数。半份是 `most` 的一半。
#[derive(Default)]
pub struct Capture {
    /// 给模型看的最多多少个字。起命令时定下来：中途改了配置，已经裁掉的回不来，不能换一个数。
    most: usize,
    head: Vec<u8>,
    tail: Vec<u8>,
    head_chars: usize,
    head_full: bool,
    tail_chars: usize,
    /// 尾巴前面紧挨着的那个字节（裁过才有意义）。
    before_tail: u8,
    pub bytes: u64,
    chars: u64,
    /// 超过了上限的，全文写在第几个文件里、它的路径。
    pub file: Option<(u32, (String, Arc<Out>))>,
}

impl Capture {
    pub fn new() -> Capture {
        Capture { most: opt::OUTPUT_CHARS.get() as usize, ..Capture::default() }
    }

    /// 字数照「不是后续字节」数。一个字至多四个字节，所以两段另外照字节封顶（头四倍半份、尾八倍半份）：
    /// 正常的文字碰不到这两个数；全是后续字节的二进制输出一个字也数不出来，没有它们存的就没有上限。
    pub fn push(&mut self, chunk: &[u8], room: &mut Room) {
        let half = self.most / 2;
        self.bytes += chunk.len() as u64;
        self.chars += chars(chunk) as u64;
        if self.chars.max(self.bytes / 4) > self.most as u64 {
            self.spill(chunk, room);
        }
        let mut rest = chunk;
        if !self.head_full {
            let mut take = rest.len();
            for (k, &b) in rest.iter().enumerate() {
                if lead(b) && self.head_chars == half || self.head.len() + k == 4 * half {
                    take = k;
                    self.head_full = true;
                    break;
                }
                self.head_chars += lead(b) as usize;
            }
            self.head.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
        }
        if rest.is_empty() {
            return;
        }
        self.tail.extend_from_slice(rest);
        self.tail_chars += chars(rest);
        // 没有超过上限的不裁：[`Capture::spill`] 要从头写起。
        if self.tail_chars > self.most || self.tail.len() > 8 * half {
            self.trim();
        }
    }

    /// 又读到的 `chunk` 过了上限，还没有放进头尾：头一次的，到这时为止的全部写进一个新的文件，以后的接在后面，到 `jobs.output_max_mb` 为止。
    /// 写的是原来的字节，都交给写盘线程写。建不成的下一次再试，直到头尾裁过了：补不全的不写。
    /// 不留在硬盘上的会话不写：它的文件在内存里，留到退出，多半又正是盘坏了、内存紧的时候。
    #[lean]
    fn spill(&mut self, chunk: &[u8], room: &mut Room) {
        let mut at = self.bytes - chunk.len() as u64;
        if self.file.is_none() {
            let Some((dir, last)) = room.as_mut().filter(#[cold] |r| at == (self.head.len() + self.tail.len()) as u64 && !r.0.as_os_str().is_empty()) else { return };
            let Ok(made) = jobs::create(dir, last) else { return };
            self.file = Some((**last, made));
            at = 0;
        }
        let Some((_, (_, out))) = &self.file else { return };
        let most = (opt::JOB_MAX_MB.get() as u64) << 20;
        for part in if at == 0 { [&self.head[..], &self.tail, chunk] } else { [chunk, b"", b""] } {
            let n = part.len().min(most.saturating_sub(at) as usize);
            // 缺过一段的，后面的不接。
            if n > 0 && out.size() == at {
                out.append(part[..n].to_vec());
            }
            at += part.len() as u64;
        }
    }

    /// 全文还没有写完；写完了叫一声事件循环（[`crate::base::ev::LANDED`]）。
    pub fn landing(&self) -> bool {
        self.file.as_ref().is_some_and(#[cold] |f| f.1.1.busy(true))
    }

    /// 命令没了，文件不再写。没写成的那一份不提，所以也不留：盘多半是满了，占着的话，这条命令的结果都写不进日志。被人打断的（`cut`）结果里
    /// 没有输出，也不提它，一样不留。
    #[lean]
    pub fn settle(&self, cut: bool) {
        let Some((_, (path, out))) = self.file.clone() else { return };
        // 排在它自己的后面，那时才知道写成了没有。先截短：别处可能还开着它，只删名字地方空不出来。
        disk::task(Box::new(#[cold] move || {
            if cut || out.lost() {
                let _ = out.cut(0);
                let _ = fsx::unlink(Path::new(&path), false);
            }
        }));
    }

    /// 全文在哪个文件里，接在末尾那一句里。没有写完、没写成的不提：AI 照着去看，看到的不全。
    #[lean]
    fn place(&self, out: &mut String) {
        let Some((_, (path, file))) = self.file.as_ref().filter(#[cold] |f| !f.1.1.busy(false) && !f.1.1.lost()) else { return };
        let size = file.size();
        if size < self.bytes {
            out.push_str(&fill(" The first % MB of the output: %", &[N(size >> 20), S(path)]));
        } else {
            out.push_str(&fill(" Full output: %", &[S(path)]));
        }
    }

    /// 接在最后的一句，自成一行。
    #[lean]
    pub fn note(&mut self, line: &str, room: &mut Room) {
        if self.tail.last().or(self.head.last()).is_some_and(#[cold] |&b| b != b'\n') {
            self.push(b"\n", room);
        }
        self.push(line.as_bytes(), room);
    }

    /// 全文的文件。
    #[cfg(test)]
    pub fn kept(&self) -> Option<&Out> {
        self.file.as_ref().map(|f| &*f.1.1)
    }

    /// 现在存着多少字节。
    #[cfg(test)]
    pub fn held(&self) -> usize {
        self.head.len() + self.tail.len()
    }

    /// 存着的原样交给 `put`：头、省掉了多少个字（省掉过的）、尾。
    pub fn pour(self, put: &mut dyn FnMut(Vec<u8>)) {
        let mut gap = String::new();
        if self.bytes > (self.head.len() + self.tail.len()) as u64 {
            if !self.head.ends_with(b"\n") {
                gap.push('\n');
            }
            gap.push_str(&self.omitted(chars(&self.head) + chars(&self.tail)));
        }
        put(self.head);
        put(gap.into());
        put(self.tail);
    }

    /// 「省掉了多少个字」那一行：一共的减掉留着的 `kept`。照字节封过顶的（见 [`Capture::push`]）字数照字节折算。
    fn omitted(&self, kept: usize) -> String {
        fill("[... % characters omitted ...]\n", &[N(self.chars.max(self.bytes / 4).saturating_sub(kept as u64))])
    }

    /// 尾巴裁到最后半份（至多四倍那么多个字节）。
    #[cfg_attr(target_os = "android", lean)] // 平常走不到，那里平常的一段快满了
    fn trim(&mut self) {
        let half = self.most / 2;
        // 照字节封顶的（二进制的输出才会走到）剩下几个字要重数。
        let by_bytes = self.tail.len().saturating_sub(4 * half);
        let at = back(&self.tail, half).max(by_bytes);
        if at == 0 {
            return;
        }
        self.before_tail = self.tail[at - 1];
        self.tail.drain(..at);
        self.tail_chars = if at == by_bytes { chars(&self.tail) } else { half };
    }

    /// 给模型看的输出正文：没超过上限的整段；超过的截成头尾两段，中间说省了多少、末尾说一共多少。
    /// 每一段都以换行结尾；什么都没输出的是空的。
    pub fn body(&mut self) -> String {
        let mut out = String::new();
        // 照字节封过顶的（见 [`Capture::push`]）字数照字节折算，不然会把截过的当成完整的。
        self.chars = self.chars.max(self.bytes / 4);
        if self.chars <= self.most as u64 {
            let mut all = core::mem::take(&mut self.head);
            all.extend_from_slice(&self.tail);
            self.tail = Vec::new();
            // 平常的输出原样就是要给的字：整块直接当正文，不再拷一份。
            let plain = !has_binary(&all) && !all.windows(2).any(|w| w == b"\r\n");
            let all = match String::from_utf8(all) {
                Ok(mut text) if plain => {
                    if !text.is_empty() && !text.ends_with('\n') {
                        text.push('\n');
                    }
                    return text;
                }
                Ok(text) => text.into_bytes(),
                Err(e) => e.into_bytes(),
            };
            shown(&all, &mut out);
            return out;
        }
        self.trim();
        // 开头一段：最后一个换行落在后一半里的，截在它后面。
        let mut head = &self.head[..];
        if let Some(at) = head.iter().rposition(|&b| b == b'\n') {
            if at >= head.len() / 2 {
                head = &head[..=at];
            }
        }
        let tail = from_line(&self.tail, self.before_tail);
        shown(head, &mut out);
        out.push_str(&self.omitted(chars(head) + chars(tail)));
        shown(tail, &mut out);
        out.push_str("(Showed the start and end of ");
        fmt::num(self.chars, &mut out);
        out.push_str(" characters.");
        self.place(&mut out);
        out.push_str(")\n");
        out
    }
}

/// 一截输出写成给模型看的字：二进制的行换成一句，解不开的字节换成 U+FFFD，`\r\n` 换成 `\n`，不是空的就以换行结尾。
#[cfg_attr(target_os = "android", lean)] // 平常走不到，那里平常的一段快满了
pub fn shown(bytes: &[u8], out: &mut String) {
    let start = out.len();
    if has_binary(bytes) {
        let mut folded = Vec::with_capacity(bytes.len() / 2);
        fold(bytes, &mut folded);
        out.push_str(&String::from_utf8_lossy(&folded));
    } else {
        out.push_str(&String::from_utf8_lossy(bytes));
    }
    if out[start..].contains("\r\n") {
        unix(out, start);
    }
    if out.len() > start && !out.ends_with('\n') {
        out.push('\n');
    }
}

/// `out` 从 `start` 起的 `\r\n` 换成 `\n`：少有命令这样写，换的代码不在平常走的里面占地方。
#[lean]
fn unix(out: &mut String, start: usize) {
    let fixed = fmt::unix(&out[start..]);
    out.truncate(start);
    out.push_str(&fixed);
}

/// 含二进制字节的行并成一段（两段之间不足 [`GAP`] 字节的字也并进去），一段换成一行说明。少有命令输出二进制，理由同上。
#[lean]
fn fold(bytes: &[u8], out: &mut Vec<u8>) {
    let mut run: Option<u64> = None;
    let mut gap = 0usize..0usize;
    let marker = |n: u64, out: &mut Vec<u8>| {
        out.extend_from_slice(b"[... ");
        fmt::u64(n, out);
        out.extend_from_slice(b" bytes of binary data ...]\n");
    };
    let mut at = 0;
    for line in bytes.split_inclusive(|&b| b == b'\n') {
        let end = at + line.len();
        if has_binary(line) {
            run = Some(run.unwrap_or(0) + gap.len() as u64 + line.len() as u64);
            gap = end..end;
        } else if let Some(n) = run {
            if gap.is_empty() {
                gap = at..end;
            } else {
                gap.end = end;
            }
            if gap.len() >= GAP {
                marker(n, out);
                out.extend_from_slice(&bytes[gap.clone()]);
                run = None;
                gap = end..end;
            }
        } else {
            out.extend_from_slice(line);
        }
        at = end;
    }
    if let Some(n) = run {
        marker(n, out);
        out.extend_from_slice(&bytes[gap]);
    }
}

/// 跑着的一条命令。
pub struct Shell {
    child: sys::Child,
    pub pipe: Option<sys::Pipe>,
    pub cap: Capture,
    /// 这一步的说明。
    pub title: String,
    /// 0 是不等它：马上放到后台。
    pub timeout_ms: u64,
    /// 还没有交给看门的（`tool.guard_after_ms`），先等到那时，再等这么多毫秒才是时限。0 是交过了、不用交，或者没有时限（人自己运行的）。
    pub rest: u64,
    /// 到了时限挪到后台接着跑，不结束掉。
    pub movable: bool,
    /// 见 [`lost`]。
    lost: bool,
    /// 命令已经没了（见 [`Shell::end`]）：怎么没的，还有没有留下别的进程。
    over: Option<(How, bool)>,
    /// 上一段末尾没收全的半个字。
    carry: [u8; 4],
    carry_n: usize,
}

/// 命令是怎么结束的：自己退出的还是被信号杀的（日志里的那一格、给模型看的说法），退出码或者信号。
pub fn status(st: ExitStatus) -> (&'static str, &'static str, u64) {
    match st.code() {
        Some(n) => (",\"exit\":", "Exit status ", n as u64),
        None => (",\"signal\":", "Killed by signal ", sys::exit_signal(st).unwrap_or(0) as u64),
    }
}

/// 起不了命令（或者放不到后台）的那一句。
#[cold]
#[inline(never)]
pub fn refused(prog: &Prog, why: &str) -> String {
    say(&["Could not run ", prog.name(), ": ", why, "."])
}

pub enum How {
    Exited(ExitStatus),
    /// 整组杀掉了：AI 的命令到了时限，或者人打断了自己运行的那一条。
    Killed,
}

/// 命令退出时还留着东西在跑的，状态后面再加的一句。
pub const LEFT: &str = "What it left running was killed when it returned. To keep a command running, use run_in_background.\n";

/// firefox 的截图写不出来的，最后加的一句。
pub const LOST: &str = apart!("cold", "Firefox switches to / before it writes --screenshot, so a relative path is dropped without an error. An absolute path such as \"$PWD/shot.png\" works.\n");

/// 命令里调了 firefox，`--screenshot` 的路径是相对的：它起来先切到 `/`，文件写不出来，退出码照样是 0。去掉引号以后不以 `/`、`$`、`~`
/// 开头的算；没有写路径的用默认的名字，也算。
#[lean]
pub fn lost(command: &[u8]) -> bool {
    let mut words = core::str::from_utf8(command).unwrap_or("").split_ascii_whitespace();
    if !words.clone().any(|w| w.rsplit('/').next().is_some_and(|name| name.starts_with("firefox"))) {
        return false;
    }
    let path = words.find_map(|w| w.strip_prefix("--screenshot").filter(|p| p.is_empty() || p.starts_with('=')));
    path.is_some_and(|p| {
        let at = p.strip_prefix('=').or(words.next()).unwrap_or("").bytes().find(|b| !matches!(b, b'"' | b'\''));
        !matches!(at, Some(b'/' | b'$' | b'~'))
    })
}

/// 状态后面另加的那几句。
#[cold]
fn more(output: &mut String, left: bool, lost: bool) {
    if left {
        output.push_str(LEFT);
    }
    if lost {
        output.push_str(LOST);
    }
}

/// 名字里带着这些词的环境变量像是带着密钥。配置只能往上加，不能去掉。
pub(super) const HIDDEN: &str = "KEY SECRET TOKEN PASSWORD PASSWD CREDENTIAL";

/// 环境变量名里带着 `words` 里的一个词（大写，用空格隔开；前面有等号的要整个一样）、或者是本程序自己的。不分大小写。人另外加的工具目录
/// （`…TOOL_PATH`）、手机应用随应用带的工具的目录要交过去：命令里叫的 `tool` 子命令照它找。应用给的进 Linux 环境的脚本也是。
pub(super) fn withheld(name: &str, words: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    prompt::word(word::MODEL).strip_suffix("MODEL=").is_some_and(|own| upper.strip_prefix(own).is_some_and(|rest| rest != "TOOL_PATH" && !(cfg!(any(target_os = "android", test, feature = "testing", phone)) && matches!(rest, "BUNDLED_TOOLS" | "LINUX_RUN")))) || words.split(' ').any(|w| if let Some(w) = w.strip_prefix('=') { upper == w } else { !w.is_empty() && upper.contains(w) })
}

/// 手机上在 Linux 环境里运行的命令，本程序的环境变量里只有这两个目录交给它。
#[cfg(any(target_os = "android", test, feature = "testing", phone))]
#[cold]
pub(super) fn shared(name: &str) -> bool {
    prompt::word(word::MODEL).strip_suffix("MODEL=").and_then(#[cold] |own| name.strip_prefix(own)).is_some_and(#[cold] |rest| matches!(rest, "TOOL_PATH" | "BUNDLED_TOOLS"))
}

/// 一个环境变量交不交给别的程序，给的是名字。`hide` 是配置里写的那几个词（`tool.hidden_env`）。
#[inline(always)]
pub fn passes(hide: &str) -> impl Fn(&[u8]) -> bool {
    let words = join(&[HIDDEN, " ", hide]).to_ascii_uppercase();
    move |name| core::str::from_utf8(name).is_ok_and(|n| !withheld(n, &words))
}

/// 不是命令的一段脚本，由 [`sys::SH`] 运行，见 [`sys::spawn_piped`]。环境变量和给命令的一样：`hide` 是 `Core::hidden` 给的，密钥不给。
#[cold]
pub fn script(hide: &str, args: &[&CStr], set: &[&CStr]) -> Result<(sys::Child, sys::Pipe), i32> {
    sys::spawn_piped(sys::SH, args, &passes(hide), set, c".")
}

/// 两段接成一个以 NUL 结尾的串（中间带 NUL 的成了空串：路径、模型名里不会有）。
#[inline(never)]
pub(super) fn cstr(lead: &str, rest: &[u8]) -> CString {
    CString::new([lead.as_bytes(), rest].concat()).unwrap_or_default()
}

/// 会话的目录 `cwd` 在不在。不在的在原处新建一个空的，交回告诉模型的话，这一条命令不运行：它是以为东西还在的时候写的，目录原来是别的仓库里面的工作树
/// 时，`git` 会改到外面那个仓库。建不成的每次都再试，放回来了就接着用。
pub fn gone(cwd: &Path) -> Option<String> {
    (!cwd.is_dir()).then(#[cold] #[inline(never)] || {
        let at = cwd.to_string_lossy();
        match std::fs::create_dir_all(cwd) {
            Ok(()) => say(&["Not run: the working directory ", &at, " no longer exists. It was deleted or moved, or its disk is not mounted. It has been created again, empty, and commands can run there now. Git commands there may act on a repository in a parent directory."]),
            Err(e) => say(&["Not run: the working directory ", &at, " cannot be used or created again: ", &fsx::strerror(e.raw_os_error().unwrap_or(0)), ". It may have been deleted or moved, or its disk is not mounted. Commands can run once it is back."]),
        }
    })
}

pub fn start(args: String, ctx: &Ctx) -> Outcome {
    let Some(root) = object(&args) else {
        return not_an_object("shell");
    };
    // 参数只扫这一遍，要的几个键一起取出来（命令可以很长）。重名的键认最后一个；要后台的两个键有一个是 true 就算。
    let (mut command, mut description, mut limit, mut background) = (None, None, None, false);
    root.fields(&mut |k, v| match k {
        "command" => command = Some(v),
        "description" => description = Some(v),
        "timeout" if !v.is_null() => limit = Some(v),
        "run_in_background" | "watch" => background |= v.as_bool() == Some(true),
        _ => {}
    });
    let command = match need_str(command, "command") {
        Ok(raw) => raw,
        Err(e) => return e,
    };
    // 命令（引号里面的原文）在参数里从哪到哪。
    let at = command.as_ptr() as usize - args.as_ptr() as usize;
    let end = at + command.len();
    let mut title = String::new();
    match need_str(description, "description") {
        Ok(raw) => json::unescape(raw, &mut title),
        Err(e) => return e,
    }
    let [_, most, usual, _] = prompt::told();
    // 写成字符串的数字也认。
    let mut timeout = match limit.map(|v| v.as_u64().or_else(|| v.as_str_raw().and_then(|s| fmt::parse_u64(s.trim()))).ok_or(v)) {
        None | Some(Ok(0)) => usual as u64,
        Some(Ok(n)) => n.min(most as u64),
        Some(Err(v)) => return bad_args(&["`timeout` takes a non-negative integer; got ", &got(v)]),
    };
    if background {
        if !ctx.background {
            return failed(say(&["Running in the background is not available here."]));
        }
        timeout = 0;
    }
    // 命令全程只留参数里的这一份：就在原地解掉转义，把它前面改写成变量名、后面补上 NUL，原地成了一条环境变量，
    // 指针直接交给系统。前面一定放得下（`{"command":"` 比变量名长），解出来的不会更长。
    let mut args = args.into_bytes();
    let n = json::unescape_in(&mut args[at..end]);
    // 系统对一条环境变量的长度有上限：超过的起不了进程，这里先说清楚是命令太长。
    let max = sys::arg_limit() - COMMAND_VAR.len() - 1;
    if n > max {
        let (mut len, mut limit) = (String::new(), String::new());
        fmt::num(n as u64, &mut len);
        fmt::num(max as u64, &mut limit);
        return failed(say(&["The command is ", &len, " bytes long. The limit is ", &limit, " bytes."]));
    }
    let var = at - COMMAND_VAR.len();
    args[var..at].copy_from_slice(COMMAND_VAR);
    args[at + n] = 0;
    let Ok(command) = CStr::from_bytes_with_nul(&args[var..=at + n]) else {
        return failed(refused(ctx.prog, "the command contains a NUL character"));
    };
    if let Some(why) = danger::refused(command, ctx) {
        return failed(why);
    }
    #[cfg(any(target_os = "android", test, feature = "testing", phone))]
    let linux = match linux::place(ctx.env) {
        Ok(place) => place,
        Err(why) => return failed(linux::unusable(&why)),
    };
    // 开头是 `sleep` 的到了时限照样结束掉：它等的就是时间，挪到后台没有用。
    let first = args[at..at + n].split(u8::is_ascii_whitespace).find(|w| !w.is_empty());
    let movable = ctx.background && first != Some(b"sleep");
    let lost = fmt::find(command.to_bytes(), b"--screenshot").is_some() && lost(command.to_bytes());
    // 命令外面套的一句。`set -u`：没设过的变量让命令停下，`rm -rf "$X/"*` 不会变成 `/*`。不用 `-u` 参数：那样用户的 `BASH_ENV`、`.zshenv` 也照它跑。
    // 写在 `eval` 外面：语法错的时候 bash 把 `eval` 的第一行整行报给模型。`…_BIN` 是正在跑的这个程序（shell 是它起的），命令里用它叫
    // `tool` 子命令；文件换过、删了，照这条路径起的也还是这一份。两样在别的系统上怎么写，见 [`sys::by_path`]。
    let run = cstr(&sys::dressed(prompt::word(word::RUN)), b"");
    let flags = &[c"--noprofile", c"--norc", c"-c", &*run][if ctx.prog.name() == "bash" { 0 } else { 2 }..];
    let model = cstr(prompt::word(word::MODEL), ctx.model.as_bytes());
    let effort = cstr(prompt::word(word::EFFORT), ctx.effort.as_bytes());
    let dir = cstr(prompt::word(word::DIR), ctx.dir.as_os_str().as_encoded_bytes());
    let set = [command, c"GIT_TERMINAL_PROMPT=0", c"PAGER=cat", c"GIT_PAGER=cat", c"NO_COLOR=1", c"TERM=dumb", &model, &effort, &dir, ctx.prog.mark];
    #[cfg(any(target_os = "android", test, feature = "testing", phone))]
    if let Some(it) = linux {
        return (#[cold] #[inline(never)] move || it.start(&set, ctx).map_or_else(failed, #[cold] |started| running(started, linux::noted(ctx.machine, true), title, timeout, movable, lost)))();
    }
    let started = match sys::spawn_piped(&cstr("", ctx.prog.path.as_bytes()), flags, &passes(ctx.hide), &set, &cstr("", ctx.cwd.as_os_str().as_encoded_bytes())) {
        Ok(started) => started,
        Err(e) => return failed(refused(ctx.prog, &fsx::strerror(e))),
    };
    #[cfg(not(any(target_os = "android", test, feature = "testing", phone)))]
    let cap = Capture::new();
    #[cfg(any(target_os = "android", test, feature = "testing", phone))]
    let cap = linux::noted(ctx.machine, false);
    running(started, cap, title, timeout, movable, lost)
}

#[inline(always)]
fn running((child, reader): (sys::Child, sys::Pipe), cap: Capture, title: String, timeout_ms: u64, movable: bool, lost: bool) -> Outcome {
    Outcome::Running(Box::new(Shell { child, pipe: Some(reader), cap, title, timeout_ms, rest: 0, movable, lost, over: None, carry: [0; 4], carry_n: 0 }))
}

impl Shell {
    /// 管道的读端；读到头以后是 `None`。
    pub fn fd(&self) -> Option<sys::Fd> {
        self.pipe.as_ref().map(sys::raw)
    }

    /// 读管道里现有的（不阻塞），一次至多 [`EVENT`] 字节：命令写得比这边读得快时管道永远不空，读到空为止就回不去
    /// 事件循环了；没读完的下一轮接着读（管道还可读，循环会再叫）。`last` 是命令已经退出或者被杀了的那一次：
    /// 它留在管道里的全读完，一个字节不少；这以后组里别的进程再写的不管。每读到一段，能当文字看的部分交给 `on`
    /// （增量，核心不另存）：含二进制字节的那一段不交；段尾没收全的半个字留到下一段。读到头时关掉读端。
    pub fn read(&mut self, io: &mut [u8], last: bool, mut room: Room, on: &mut dyn FnMut(&str)) {
        let mut left = match self.fd() {
            Some(fd) if last => sys::readable(fd),
            _ => EVENT,
        };
        while left > 0 {
            let Some(fd) = self.fd() else { return };
            let keep = self.carry_n;
            io[..keep].copy_from_slice(&self.carry[..keep]);
            let n = sys::read(fd, &mut io[keep..]);
            if n < 0 {
                match fsx::errno() {
                    sys::EINTR => continue,
                    sys::EAGAIN => return,
                    _ => {}
                }
            }
            if n <= 0 {
                self.pipe = None;
                return;
            }
            let n = n as usize;
            left = left.saturating_sub(n);
            self.cap.push(&io[keep..keep + n], &mut room);
            let chunk = &io[..keep + n];
            self.carry_n = 0;
            if has_binary(chunk) {
                continue;
            }
            match core::str::from_utf8(chunk) {
                Ok(s) => on(s),
                Err(e) => {
                    let good = e.valid_up_to();
                    if e.error_len().is_none() {
                        // 末尾是没收全的半个字。
                        let rest = &chunk[good..];
                        self.carry[..rest.len()].copy_from_slice(rest);
                        self.carry_n = rest.len();
                        // SAFETY: valid_up_to 之前的字节是合法的 UTF-8。
                        on(unsafe { core::str::from_utf8_unchecked(&chunk[..good]) });
                    } else {
                        on(&String::from_utf8_lossy(chunk));
                    }
                }
            }
        }
    }

    /// 已经读到的输出的最后一截（至多 `tool.recent_kb`，从一个字的开头起），接到 `out` 后面；和 [`Shell::read`]
    /// 一样只交能当文字看的。用的是留给模型看的那份头尾，不另存。`buf` 是借来拼的缓冲。交回这一截前面是不是还有输出。
    #[lean]
    pub fn recent(&self, buf: &mut Vec<u8>, out: &mut String) -> bool {
        let (head, tail) = (&self.cap.head, &self.cap.tail);
        let most = opt::RECENT_KB.get() as usize * 1024;
        // 尾巴裁过的和开头那一段不连着，不拿开头的来凑。
        let whole = self.cap.bytes == (head.len() + tail.len()) as u64;
        let from_head = if whole { most.saturating_sub(tail.len()).min(head.len()) } else { 0 };
        buf.clear();
        buf.extend_from_slice(&head[head.len() - from_head..]);
        buf.extend_from_slice(&tail[tail.len().saturating_sub(most)..]);
        show(buf, out);
        self.cap.bytes > buf.len() as u64
    }

    /// 命令退出了没有（不阻塞）。
    pub fn exited(&mut self) -> Option<ExitStatus> {
        self.child.try_wait()
    }

    /// 进程号，也是它那一组的组号。
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// 见 [`sys::Child::guard`]。
    #[cold]
    pub fn guard(&mut self, line: &Arc<guard::Line>, front: bool) -> bool {
        self.child.guard(line, front)
    }

    /// 还没有收的命令，进程号交给 `f`。
    pub fn alive(&self, f: &mut dyn FnMut(u32)) {
        if self.child.alive() {
            f(self.pid());
        }
    }

    /// 命令被别人收走了，见 [`sys::Child::gone`]。
    pub fn gone(&mut self, how: Option<ExitStatus>) {
        self.child.gone(how.unwrap_or_default());
    }

    /// 整组杀掉（命令自己退出以后也调：组里剩下的孙进程一起清掉）。不等它：卡在盘上的（D 状态）杀了也要等盘回来才没。
    pub fn kill_group(&mut self) {
        #[cfg(any(target_os = "android", test, feature = "testing", phone))]
        if self.child.alive() {
            sys::fell(self.pid());
            return;
        }
        sys::kill_group(self.pid());
    }

    /// 命令没了，它写下的也读完了：组里剩下的进程一起清掉。结果可能还要等文件写完，那时组号可能已经是别人的了，所以只在这里清。
    pub fn end(&mut self, how: How) {
        let left = sys::kill_group(self.pid()) && self.movable && matches!(how, How::Exited(_));
        self.over = Some((how, left));
    }

    /// 命令没了，结果还没有交。
    pub fn ended(&self) -> bool {
        self.over.is_some()
    }

    /// 怎么没的，见 [`Shell::end`]。
    pub fn how(&mut self) -> (How, bool) {
        self.over.take().unwrap_or((How::Killed, false))
    }

    /// 结果：输出正文后面接一行状态。模型自己写 `… &` 留下的要告诉它，不然它只看到进程没了、日志是空的。
    pub fn finish(mut self) -> Done {
        let (how, left) = self.how();
        let mut output = self.cap.body();
        let ok = match how {
            How::Killed => {
                output.push_str("Stopped at the ");
                fmt::num(self.timeout_ms, &mut output);
                output.push_str(" ms timeout.\n");
                false
            }
            How::Exited(st) if st.success() => {
                if self.cap.bytes == 0 {
                    output.push_str(log::NO_OUTPUT);
                }
                true
            }
            How::Exited(st) => {
                let (_, words, n) = status(st);
                output.push_str(words);
                fmt::num(n, &mut output);
                output.push('\n');
                false
            }
        };
        if left || self.lost {
            more(&mut output, left, self.lost);
        }
        Done { ok, output, image: None }
    }
}

#[cfg(test)]
pub fn capture_for_test(chunks: &[&[u8]]) -> String {
    let mut c = Capture::new();
    for chunk in chunks {
        c.push(chunk, &mut None);
    }
    c.body()
}
