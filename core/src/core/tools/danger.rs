//! AI 要运行的命令里认出最危险的几种，不运行。只防失手：只看写在命令里的字，写在脚本文件里的、变量拼出来的认不出来。
//!
//! 不解析整条命令：从头走一遍，切出一条条简单的命令（`$(…)`、反引号里的也算），看头一个词是不是那几个程序，再看它的参数。引号里的字平常不看，
//! 只有交给 shell 的 `-c`，或者交给 [`HANDS`] 里那几个程序的，才当成命令再看一遍：`echo`、`grep`、`git commit -m` 的引号里写着同样的字是正当的。

use std::ffi::CStr;
use std::path::PathBuf;

use crate::base::{fmt, split::lean};

use super::super::opt;
use super::{Ctx, say};

type Found = Result<(), &'static str>;

pub const PARENT: &str = "Not run: this would kill the shell's parent process, which is this program or, once that has exited, the user's whole login session. Save the PID of what you start (`cmd & pid=$!`) and kill only that.";
pub const ALL: &str = "Not run: `-1` as the target of kill means every process of the user, including the desktop. Save the PID of what you start (`cmd & pid=$!`) and kill only that.";
pub const USERS: &str = "Not run: this would end every process of the user or the whole login session, including the desktop. Name the program (`pkill -u USER NAME`), or save the PID of what you start (`cmd & pid=$!`) and kill only that.";
pub const FILES: &str = "Not run: this would delete the root directory, the home directory, or all of ~/.config, ~/.local, ~/.local/share, ~/.ssh, ~/.gnupg or this program's own data. Name the exact files or subdirectories to delete.";
pub const DEVICES: &str = "Not run: `--privileged`, or passing in all of /dev or /sys, gives the container every device of this machine and can crash the desktop. Pass only the single devices it needs with `--device`.";
/// 接在上面几句的末尾。
pub const ASK: &str = " If the user asked for exactly this, ask them to run it themselves.";

/// 家目录里整个删除时要拦的。这几份名单以空格分隔，见 [`listed`]。
const KEPT: &[u8] = b"/.config /.local /.local/share /.ssh /.gnupg";
const SHELLS: &[u8] = b"sh bash zsh dash ash ksh fish";
/// 后面接着一条命令的词；后面接着选项、再接着一条命令的程序。
const WORDS: &[u8] = b"then do else elif if while until ! { export coproc";
const WRAPS: &[u8] = b"xargs sudo doas env nohup setsid exec command builtin nice ionice timeout stdbuf time systemd-run dbus-run-session taskset";
/// 会把参数当成命令交给 shell 的程序：带空格的参数再看一遍。
const HANDS: &[u8] = b"eval trap ssh su runuser script watch flock tmux screen labwc sway swaymsg hyprctl niri xterm";
/// 后面的字只是写出来、搜索用的，或者在另一个根目录、另一台机器里运行的：不看。
const NOPE: &[u8] = b"echo printf grep rg chroot arch-chroot systemd-nspawn bwrap kubectl";
/// 要认的几个。
const ASKED: &[u8] = b"kill pkill killall loginctl systemctl rm docker podman";
/// 退出登录的几个 `loginctl` 命令。
const LEAVE: &[u8] = b"terminate-user terminate-session terminate-seat kill-user kill-session";
/// `docker run` 的选项里不带值的。
const PLAIN: &[u8] = b"rm init read-only interactive tty detach";
/// 命令里套着命令，最多看几层。
const DEEP: u8 = 8;

/// 走到一处时知道的：家目录（没有就是空的），数据、配置的目录，宿主以前的几个目录，`cd` 到了哪里（说不准的是 `None`），`HOME` 是不是换过。
struct At<'a> {
    home: &'a [u8],
    own: [&'a [u8]; 2],
    former: &'a [PathBuf],
    cwd: Option<Vec<u8>>,
    moved: bool,
    deep: u8,
}

/// 有哪几个词凑在一起的才细看。`#` 开头的是一条的头一个词：有它，后面的又有一个，就要。末尾的 NUL 是命令到头了；`/dev` 后面写到底，`docker ps 2>/dev/null` 太常见。
const HINTS: &[u8] = b"#kill?ppid?-1?#pkill? -u?u ?uid?--user?#killall? -u?u ?--user?#loginctl?terminate-?kill-?#systemctl?exit?#docker?privileged?/sys?/dev:?/dev,?/dev ?dev/:?dev/,?dev/ ?/dev\"?#podman?privileged?/sys?/dev:?/dev,?/dev ?dev/:?dev/,?dev/ ?/dev\"?#rm ?~?*?home?/root?/users? .?/.?\".?'.?//?/ ?/;?/&?/|?/)?/>?/'?/\"?/\\?/\t?/\n?/\0";

/// 不运行这条命令时告诉 AI 的话；可以运行的是 `None`。`line` 是交给系统的那一条：变量名、等号，后面才是命令。`ctx.own` 是空的不看。
///
/// 每条命令都走，所以在平常的一段里，照最短的编：先照 [`HINTS`] 粗看，`rm -rf target`、`kill 1234` 到这里就完了，不载入后面少用的代码。
/// 放在家目录以外、名字里没有这些字的数据目录（`/srv/x`）会漏掉，写成 `"rm"`、`rm` 后面是制表符的也是。
#[optimize(size)]
#[inline(never)]
pub fn refused(line: &CStr, ctx: &Ctx) -> Option<String> {
    if hinted(line) { closely(line.to_bytes(), ctx) } else { None }
}

#[inline(always)]
fn hinted(line: &CStr) -> bool {
    let has = #[inline(always)] |word: &[u8]| fmt::find(line.to_bytes_with_nul(), word).is_some();
    let mut on = false;
    for word in HINTS.split(|&b| b == b'?') {
        match word.strip_prefix(b"#") {
            Some(first) => on = has(first),
            None if on && has(word) => return true,
            None => {}
        }
    }
    false
}

/// 细看一遍。
#[lean]
fn closely(line: &[u8], ctx: &Ctx) -> Option<String> {
    let command = &line[line.iter().position(|&b| b == b'=')? + 1..];
    let conf = ctx.own.filter(|_| opt::BLOCK.get() > 0)?;
    let home = ctx.env.and_then(|env| env("HOME")).unwrap_or_default();
    let home = home.as_encoded_bytes();
    let own = [conf.data.as_os_str().as_encoded_bytes(), conf.dir.as_ref().map_or(b"", |d| d.as_os_str().as_encoded_bytes())];
    let former = conf.former.map_or_else(Vec::new, #[cold] |ask| ask());
    let mut at = At { home: home.strip_suffix(b"/").unwrap_or(home), own, former: &former, cwd: None, moved: false, deep: 0 };
    at.cwd = path(ctx.cwd.as_os_str().as_encoded_bytes(), &at);
    look(command, &mut at).err().map(|why| say(&[why, ASK]))
}

struct Scan<'a, 'b, 'c> {
    b: &'a [u8],
    i: usize,
    /// 走到它就回去：`)`、反引号；最外面的是 0。
    end: u8,
    /// 正在读的几条命令的词，带着引号的原文；套在里面的接在后面。
    words: Vec<&'a [u8]>,
    at: &'b mut At<'c>,
}

#[lean]
fn look(text: &[u8], at: &mut At) -> Found {
    if at.deep == DEEP {
        return Ok(());
    }
    at.deep += 1;
    let got = Scan { b: text, i: 0, end: 0, words: Vec::new(), at }.commands();
    at.deep -= 1;
    got
}

impl<'a> Scan<'a, '_, '_> {
    #[lean]
    fn commands(&mut self) -> Found {
        let from = self.words.len();
        // 还没有读到的 here 文档：结束的那一行、开头的制表符算不算、是不是交给 shell 的、里面的 `$(…)` 和反引号运行不运行（结束的那个词没有加引号）。
        let mut doc: Option<(Vec<u8>, bool, bool, bool)> = None;
        let mut skip = false;
        // 在几层 `case` 里面：里面的 `)` 是一个分支写完了，不是 `$(` 的收尾。
        let mut cases = 0u32;
        while let Some(&c) = self.b.get(self.i) {
            match c {
                b' ' | b'\t' | b'\r' => self.i += 1,
                b'\\' if self.b.get(self.i + 1) == Some(&b'\n') => self.i += 2,
                b'#' => self.i = self.line(),
                // 重定向：后面的一个词不是参数。
                b'<' | b'>' => {
                    let start = self.i;
                    while matches!(self.b.get(self.i), Some(b'<' | b'>' | b'&' | b'|')) {
                        self.i += 1;
                    }
                    skip = true;
                    // 只看前 64 个词：很长的一条里有很多个重定向时，每个都从头看完要十几秒。
                    let fed = #[cold] |s: &Self| {
                        let any = #[cold] |f: &dyn Fn(&[u8]) -> bool| s.words[from..].iter().take(64).any(#[cold] |w| f(name(w)));
                        any(&#[cold] |w| listed(SHELLS, w)) && !any(&#[cold] |w| listed(NOPE, w) || listed(b"docker podman", w))
                    };
                    if &self.b[start..self.i] == b"<<<" && fed(self) {
                        while matches!(self.b.get(self.i), Some(b' ' | b'\t')) {
                            self.i += 1;
                        }
                        look(&plain(self.word()?, false), self.at)?;
                        skip = false;
                    } else if &self.b[start..self.i] == b"<<" {
                        let tabs = self.b.get(self.i) == Some(&b'-');
                        self.i += tabs as usize;
                        while matches!(self.b.get(self.i), Some(b' ' | b'\t')) {
                            self.i += 1;
                        }
                        let raw = self.word()?;
                        let tag = plain(raw, false);
                        // `$((1 << 3))` 不是 here 文档。
                        if tag.first().is_some_and(|b| !b.is_ascii_digit()) {
                            let open = raw == tag;
                            doc = Some((tag, tabs, fed(self), open));
                        }
                        skip = false;
                    }
                }
                b'`' if self.end != c => skip = self.take(skip)?,
                b'\n' | b';' | b'&' | b'|' | b'(' | b')' | b'`' => {
                    judge(&self.words[from..], self.at)?;
                    match &self.words[from + self.words[from..].iter().take_while(|w| listed(WORDS, w)).count()..] {
                        [b"case", _, b"in", ..] => cases += 1,
                        [b"esac", ..] => cases = cases.saturating_sub(1),
                        _ => {}
                    }
                    self.words.truncate(from);
                    skip = false;
                    if c == b'(' {
                        self.within(b')')?;
                        continue;
                    }
                    self.i += 1;
                    if c == self.end && (c == b'`' || cases == 0) {
                        return Ok(());
                    }
                    if c == b'\n' && let Some((tag, tabs, fed, open)) = doc.take() {
                        let text = self.body(&tag, tabs);
                        if open {
                            Scan { b: text, i: 0, end: 0, words: Vec::new(), at: self.at }.holes()?;
                        }
                        if fed {
                            look(text, self.at)?;
                        }
                    }
                }
                _ => skip = self.take(skip)?,
            }
        }
        judge(&self.words[from..], self.at)?;
        self.words.truncate(from);
        Ok(())
    }

    /// 读一个词，放进这条命令；`skip` 的不放，`2>` 前面的数字也不放。
    #[lean]
    fn take(&mut self, skip: bool) -> Result<bool, &'static str> {
        let w = self.word()?;
        if !skip && !(matches!(self.b.get(self.i), Some(b'<' | b'>')) && w.iter().all(u8::is_ascii_digit)) {
            self.words.push(w);
        }
        Ok(false)
    }

    /// 从这里起的一个词，引号没有收尾的一直到末尾。
    #[lean]
    fn word(&mut self) -> Result<&'a [u8], &'static str> {
        let (b, from, mut quoted) = (self.b, self.i, false);
        while let Some(&c) = b.get(self.i) {
            match c {
                b'\\' => self.i += 2,
                b'`' if self.end == c => break,
                b'`' => self.within(c)?,
                b'$' if b.get(self.i + 1) == Some(&b'(') => {
                    self.i += 1;
                    self.within(b')')?;
                }
                b'"' => {
                    quoted = !quoted;
                    self.i += 1;
                }
                b'\'' if !quoted => {
                    // `$'…'` 里的 `\'` 不是收尾。
                    let escapes = self.i > from && b[self.i - 1] == b'$';
                    self.i += 1;
                    while let Some(&c) = b.get(self.i).filter(|c| **c != b'\'') {
                        self.i += 1 + (escapes && c == b'\\') as usize;
                    }
                    self.i += 1;
                }
                b' ' | b'\t' | b'\r' | b'\n' | b';' | b'&' | b'|' | b'(' | b')' | b'<' | b'>' if !quoted => break,
                _ => self.i += 1,
            }
        }
        self.i = self.i.min(b.len());
        Ok(&b[from..self.i])
    }

    /// 套在里面的一段命令，从左边的括号、反引号起，到 `end` 为止。里面的 `cd` 不影响外面。
    #[lean]
    fn within(&mut self, end: u8) -> Found {
        if self.at.deep == DEEP {
            self.i = self.b.len();
            return Ok(());
        }
        self.i += 1;
        self.at.deep += 1;
        let was = core::mem::replace(&mut self.end, end);
        // 不写 `clone`：它用的函数在别的一片代码里。
        let cwd = self.at.cwd.as_ref().map(|c| {
            let mut copy = Vec::with_capacity(c.len());
            copy.extend_from_slice(c);
            copy
        });
        let got = self.commands();
        (self.end, self.at.cwd) = (was, cwd);
        self.at.deep -= 1;
        got
    }

    /// 不加引号的 here 文档：正文照原样写出去，里面的 `$(…)`、反引号先运行。引号在这里没有意思。
    #[lean]
    fn holes(&mut self) -> Found {
        while let Some(&c) = self.b.get(self.i) {
            match c {
                b'\\' => self.i += 2,
                b'`' => self.within(c)?,
                b'$' if self.b.get(self.i + 1) == Some(&b'(') => {
                    self.i += 1;
                    self.within(b')')?;
                }
                _ => self.i += 1,
            }
        }
        Ok(())
    }

    /// 这一行的末尾。
    fn line(&self) -> usize {
        self.b[self.i..].iter().position(|&c| c == b'\n').map_or(self.b.len(), |n| self.i + n)
    }

    /// here 文档的正文，走到结束的那一行后面。
    #[lean]
    fn body(&mut self, tag: &[u8], tabs: bool) -> &'a [u8] {
        let (b, from) = (self.b, self.i);
        while self.i < b.len() {
            let (start, end) = (self.i, self.line());
            let mut line = &b[start..end];
            while tabs && line.first() == Some(&b'\t') {
                line = &line[1..];
            }
            self.i = end;
            if line == tag {
                return &b[from..start];
            }
            self.i = (end + 1).min(b.len());
        }
        &b[from..]
    }
}

/// 去掉一层引号和反斜杠。`mark` 时，引号里不展开的 `$`、`~`、`*` 换成 1、2、3，和会展开的分开。
#[lean]
fn plain(raw: &[u8], mark: bool) -> Vec<u8> {
    let (mut out, mut quote, mut i) = (Vec::with_capacity(raw.len()), 0, 0);
    while let Some(&c) = raw.get(i) {
        i += 1;
        let mut dead = quote == b'\'';
        let mut c = c;
        if c == quote {
            quote = 0;
            continue;
        } else if quote == 0 && matches!(c, b'"' | b'\'') {
            quote = c;
            continue;
        } else if c == b'\\' && !dead && let Some(&next) = raw.get(i) && (quote == 0 || matches!(next, b'$' | b'`' | b'"' | b'\\' | b'\n')) {
            i += 1;
            if next == b'\n' {
                continue;
            }
            (c, dead) = (next, true);
        }
        out.push(match c {
            b'$' if mark && dead => 1,
            b'~' if mark && (dead || quote > 0) => 2,
            b'*' if mark && (dead || quote > 0) => 3,
            _ => c,
        });
    }
    out
}

/// `list` 里有没有 `x`。
#[lean]
fn listed(list: &[u8], x: &[u8]) -> bool {
    list.split(|&c| c == b' ').any(|w| w == x)
}

/// 程序的名字：`/bin/rm`、`\rm`、`"rm"` 都是 `rm`。
#[lean]
fn name(raw: &[u8]) -> &[u8] {
    let mut w = raw;
    while let [b'\\' | b'"' | b'\'', rest @ ..] | [rest @ .., b'"' | b'\''] = w {
        w = rest;
    }
    &w[w.iter().rposition(|&c| c == b'/').map_or(0, |n| n + 1)..]
}

#[lean]
fn shell(raw: &[u8]) -> bool {
    listed(SHELLS, name(raw))
}

/// `X=…`。
#[lean]
fn assigned(raw: &[u8]) -> bool {
    raw.iter().position(|c| !c.is_ascii_alphanumeric() && *c != b'_').is_some_and(|n| n > 0 && raw[n] == b'=')
}

/// 一条简单的命令。
#[lean]
fn judge(mut words: &[&[u8]], at: &mut At) -> Found {
    let (mut fed, mut wrapped) = (false, false);
    let (what, args) = loop {
        let Some((first, rest)) = words.split_first() else { return Ok(()) };
        words = rest;
        let what = name(first);
        if assigned(first) {
            at.moved |= first.starts_with(b"HOME=");
        } else if rest.is_empty() && !listed(b"cd popd", what) {
            // 没有参数的不用看。
            return Ok(());
        } else if listed(WRAPS, what) {
            wrapped = true;
            fed |= what == b"xargs";
        } else if wrapped && (first.starts_with(b"-") || first[0].is_ascii_digit()) {
            // 外面那一层自己的选项、数字；`-u root` 这样的连着后面一个词，那个词就是要找的程序的除外。
            if let [b'-', c] = first && b"ugnpcskCIPLadoe".contains(c) && let [v, rest @ ..] = words && !v.starts_with(b"-") && !assigned(v) && !(listed(SHELLS, name(v)) || listed(ASKED, name(v)) || listed(HANDS, name(v)) || listed(NOPE, name(v))) {
                words = rest;
            }
        } else if what == b"function" || what == b"coproc" && rest.get(1) == Some(&&b"{"[..]) {
            // 后面是它的名字。
            words = &rest[1..];
        } else if !listed(WORDS, what) {
            break (what, rest);
        }
    };
    match what {
        b"kill" => return kill(args, fed),
        b"pkill" => {
            let any = |f: &dyn Fn(&[u8]) -> bool| args.iter().any(|x| f(&plain(x, true)));
            return if any(&|x| x == b"-0") { Ok(()) } else if any(&parent) { Err(PARENT) } else { everyone(args, false, fed) };
        }
        b"killall" => return everyone(args, true, fed),
        b"loginctl" if args.iter().any(|x| listed(LEAVE, &plain(x, true))) => return Err(USERS),
        // 只有头一个不是选项的才是它的命令：`systemctl --user stop exit` 不是。
        b"systemctl" if args.contains(&&b"--user"[..]) && args.iter().find(|x| !x.starts_with(b"-")).is_some_and(|x| plain(x, true) == b"exit") => return Err(USERS),
        b"rm" => return rm(args, at),
        b"docker" | b"podman" => return container(args),
        b"cd" | b"pushd" | b"popd" => {
            let to = args.iter().find(|x| x.len() == 1 || !x.starts_with(b"-"));
            at.cwd = match to {
                None if what == b"cd" => path(b"~", at),
                Some(x) if *x != b"-" => path(&plain(x, true), at),
                _ => None,
            };
        }
        // 只是写出来；换了根目录的，里面的家目录是另一个。
        _ if listed(NOPE, what) => {}
        _ => {
            if listed(HANDS, what) {
                for x in args.iter().filter(|x| x.contains(&b' ')) {
                    look(&plain(x, false), at)?;
                }
                // 交给 shell 的 `-c` 也带空格，已经看过了：再看一遍，每套一层就多一倍。
                return Ok(());
            }
            // `sh -c '…'`，写在别的程序后面的也算（`find -exec`、`cage --`）。
            let mut args = args.iter();
            if !shell(what) && !args.any(|x| shell(x)) {
                return Ok(());
            }
            while let Some(x) = args.next().filter(|x| x.starts_with(b"-")) {
                if x.starts_with(b"--") {
                    continue;
                }
                if x.contains(&b'c') {
                    return args.next().map_or(Ok(()), |x| look(&plain(x, false), at));
                }
                if x.ends_with(b"o") {
                    args.next();
                }
            }
        }
    }
    Ok(())
}

/// `$PPID`，前面可以有 `-`、`-P`、`--parent=`；`$(ps -o ppid= -p $$)` 也是。`ps --ppid $$` 是它自己起的那些，不是。
#[lean]
fn parent(x: &[u8]) -> bool {
    let (ps, rest) = x.split_at(fmt::find(x, b"|").unwrap_or(x.len()));
    let has = |x: &[u8], w| fmt::find(x, w).is_some();
    listed(b"$PPID -$PPID -P$PPID --parent=$PPID ${PPID} -${PPID} -P${PPID} --parent=${PPID}", x)
        || x.starts_with(b"$(ps ") && has(ps, b"ppid") && (has(ps, b"$$") && !has(ps, b"--ppid") || has(rest, b"$$") && !others(ps, rest))
}

/// 从 `ps` 列的单子里照 `$$` 挑的（`rest` 是管道后面的），印的都是 `pid` 那一栏：挑的是自己起的那些。看不清印了哪一栏的都不算
/// （没有 `print`，`$0`、`$NF`，第 10 栏以后，`pid` 和 `ppid` 没有写在同一串里的）。
#[lean]
fn others(ps: &[u8], rest: &[u8]) -> bool {
    let Some(at) = fmt::find(rest, b"print") else { return false };
    let list = ps.split(|&c| c == b' ').find(|w| fmt::find(w, b"ppid").is_some()).unwrap_or(b"");
    let Some(col) = list.split(|&c| c == b',').take(9).position(|c| c.starts_with(b"pid") || c.ends_with(b"opid")) else { return false };
    let mut cols = rest[at..].split(|&c| matches!(c, 1 | b'$')).skip(1).peekable();
    cols.peek().is_some() && cols.all(|c| c.first() == Some(&(b'1' + col as u8)) && !c.get(1).is_some_and(u8::is_ascii_digit))
}

#[lean]
fn kill(args: &[&[u8]], fed: bool) -> Found {
    // `-1` 写在头一个是信号，后面的才是「所有进程」；光有它、后面什么都没有的也当成后一种，`xargs` 会接上的除外。
    let (mut signal, mut lone, mut any, mut named) = (false, false, false, false);
    for x in args {
        let x = &plain(x, true)[..];
        if core::mem::take(&mut named) {
            if x == b"0" {
                return Ok(());
            }
        } else if parent(x) {
            return Err(PARENT);
        } else if x == b"--" {
            signal = true;
        } else if x.starts_with(b"-") && !signal && !any {
            // 列出信号的名字、只看在不在的。
            if listed(b"-l -L --list --table -0", x) {
                return Ok(());
            }
            (signal, named, lone) = (true, listed(b"-s -n --signal", x), x == b"-1");
        } else if x == b"-1" {
            return Err(ALL);
        } else {
            any = true;
        }
    }
    if lone && !any && !fed { Err(ALL) } else { Ok(()) }
}

/// `pkill`、`killall`（`all`）只写了是谁的、没有写程序名的，就是这个人的全部进程。还有别的条件的（终端、进程组、最新的一个）不拦；`xargs` 会接上名字的也是。
#[lean]
fn everyone(args: &[&[u8]], all: bool, fed: bool) -> Found {
    let (mut user, mut skip) = (false, false);
    for x in args {
        let x = &plain(x, true)[..];
        if core::mem::take(&mut skip) {
            continue;
        }
        match x {
            b"--user" | b"--euid" | b"--uid" => (user, skip) = (true, true),
            b"--signal" => skip = true,
            b"--" => {}
            // 信号：`-9`、`-KILL`、`-USR1`、`-RTMIN+1`；`-U1000` 是人。
            [b'-', c, rest @ ..] if (c.is_ascii_digit() || !rest.is_empty()) && !(*c == b'U' && rest[0].is_ascii_digit()) && x[1..].iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'+') => {}
            // 几个字母可以写在一起，`-fu 某人`；要带一个词的在末尾时，词是后面那一个。
            [b'-', letters @ ..] if letters[0] != b'-' => {
                let free: &[u8] = if all { b"efiIqrvwxg" } else { b"efiIqrvwxcA" };
                if let Some(k) = letters.iter().position(|c| !free.contains(c)) {
                    match letters[k] {
                        b'u' | b'U' => user = true,
                        b's' if all => {}
                        _ => return Ok(()),
                    }
                    skip = k + 1 == letters.len();
                }
            }
            _ if [&b"--user="[..], b"--euid=", b"--uid="].iter().any(|o| x.starts_with(o)) => user = true,
            _ if x.starts_with(b"--signal=") || listed(b"--echo --full --exact --wait --quiet --verbose --ignore-case", x) => {}
            _ => return Ok(()),
        }
    }
    if user && !skip && !fed { Err(USERS) } else { Ok(()) }
}

#[lean]
fn rm(args: &[&[u8]], at: &At) -> Found {
    let deep = |x: &&[u8]| *x == b"--recursive" || x.starts_with(b"-") && !x.starts_with(b"--") && x.iter().any(|c| c | 32 == b'r');
    if args.iter().take_while(|x| **x != b"--").any(deep) && args.iter().any(|x| path(&plain(x, true), at).is_some_and(|p| kept(&p, at))) { Err(FILES) } else { Ok(()) }
}

/// 参数里写的路径（[`plain`] 标记过的）是哪一个：从 `/` 写起，去掉 `.`、`..` 和多余的斜杠，根是空的。开头是别的变量的说不准。
#[lean]
fn path(x: &[u8], at: &At) -> Option<Vec<u8>> {
    let home = Some(at.home).filter(|h| !h.is_empty() && !at.moved);
    let (base, rest) = match x {
        [b'/', ..] => (&b""[..], x),
        [b'~', rest @ ..] | [b'$', b'H', b'O', b'M', b'E', rest @ ..] if rest.is_empty() || rest[0] == b'/' => (home?, rest),
        // `${HOME}`、`${HOME:?}`。
        [b'$', b'{', b'H', b'O', b'M', b'E', rest @ ..] if matches!(rest.first(), Some(b'}' | b':')) => (home?, &rest[rest.iter().position(|&c| c == b'}')? + 1..]),
        [] | [b'~' | b'$' | b'`', ..] => return None,
        _ => (at.cwd.as_deref()?, x),
    };
    // 比系统收得下的还长。
    if base.len() + rest.len() > 4096 {
        return None;
    }
    let mut out = Vec::with_capacity(base.len() + rest.len() + 1);
    out.extend_from_slice(base);
    for part in rest.split(|&c| c == b'/') {
        match part {
            b"" | b"." => {}
            b".." => out.truncate(out.iter().rposition(|&c| c == b'/').unwrap_or(0)),
            _ => {
                out.push(b'/');
                out.extend_from_slice(part);
            }
        }
    }
    Some(out)
}

/// 整个删除它要不要拦：根、家目录和程序自己的目录（以前的也算），还有它们上面的、[`KEPT`]。写成 `目录/*` 的就是整个目录。
#[lean]
fn kept(mut p: &[u8], at: &At) -> bool {
    while let Some(n) = p.iter().rposition(|&c| c == b'/').filter(|&n| listed(b"* ** .* .[!.]* .[^.]* .??* {*,.*}", &p[n + 1..])) {
        p = &p[..n];
    }
    let within = |dir: &[u8]| dir.strip_prefix(p).is_some_and(|rest| matches!(rest, [] | [b'/', ..]));
    p.is_empty() || within(at.home) || within(at.own[0]) || within(at.own[1]) || !at.home.is_empty() && p.strip_prefix(at.home).is_some_and(|rest| listed(KEPT, rest))
        || at.former.iter().any(#[cold] |dir| within(dir.as_os_str().as_encoded_bytes()))
}

/// `docker`、`podman`：把整个 `/dev`、`/sys` 或者全部设备交给容器的。`/sys` 只读的不算，监控程序的官方写法就是那样。
#[lean]
fn container(args: &[&[u8]]) -> Found {
    let Some(n) = args.iter().position(|x| matches!(*x, b"run" | b"create" | b"exec")) else { return Ok(()) };
    // 前一个选项还等着它的值：`v` 是 `-v`、`--device`，`m` 是 `--mount`，`x` 是别的；0 是没有。
    let mut wait = 0;
    for x in &args[n + 1..] {
        let x = &plain(x, true)[..];
        let (kind, val) = if wait != 0 && !x.starts_with(b"-") {
            (wait, Some(x))
        } else if let Some(x) = x.strip_prefix(b"--") {
            let n = x.iter().position(|&c| c == b'=');
            let kind = match &x[..n.unwrap_or(x.len())] {
                b"privileged" if !listed(b"privileged=false privileged=0", x) => return Err(DEVICES),
                b"volume" | b"device" => b'v',
                b"mount" => b'm',
                key if key == b"privileged" || listed(PLAIN, key) => continue,
                _ => b'x',
            };
            (kind, n.map(|n| &x[n + 1..]))
        } else if let Some(x) = x.strip_prefix(b"-") {
            // 几个开关可以连着写：`-itv /a:/b`。
            let Some(n) = x.iter().position(|c| !b"itdPq".contains(c)) else { continue };
            (if x[n] == b'v' { b'v' } else { b'x' }, Some(&x[n + 1..]).filter(|v| !v.is_empty()))
        } else {
            // 镜像的名字：后面是容器里的命令。
            return Ok(());
        };
        wait = if val.is_none() { kind } else { 0 };
        let (mut from, mut safe) = (&b""[..], false);
        for (n, part) in val.unwrap_or(b"").split(|c| matches!(c, b':' | b',')).enumerate() {
            safe |= listed(b"ro readonly readonly=true", part);
            if kind == b'v' && n == 0 {
                from = part;
            } else if kind == b'm' && (part.starts_with(b"source=") || part.starts_with(b"src=")) {
                from = &part[part.iter().position(|&c| c == b'=').unwrap_or(0) + 1..];
            }
        }
        let from = from.strip_suffix(b"/").unwrap_or(from);
        if from == b"/dev" || from == b"/sys" && !safe {
            return Err(DEVICES);
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "danger_tests.rs"]
mod tests;
