//! 工具目录：放在里面的一个能运行的文件就是一件命令，`mi tool <文件名>` 运行它。属于 head 层，全是少用的代码。
//!
//! 找和列都在那条命令自己的进程里做，会话不去看这几个目录。说明读文件头的注释，不运行里面的东西：打开别人的仓库，列一遍工具不该把
//! 那里的程序都跑一遍。同一个原因，项目里的排在最后，换不掉人自己的同名的一件。

use std::ffi::{CString, OsString};
use std::path::{Path, PathBuf};

use crate::base::opt::split;
use crate::base::split::lean;
use crate::base::fmt::{Arg::S, fill, put};
use crate::base::{fmt, fsx, sys};
#[cfg(any(target_os = "android", test, phone))]
use crate::head::env;

/// 项目里的工具目录，从项目的根算起。家目录自己就是项目时，它和 `config`、`data` 并排，那里没有别的东西叫这个名字。
const OWN: &str = concat!(".", home!(), "/tools");
/// 旧名字的那一个（2026.12.3 及更早的版本放在这里）：里面的照样能用，新的不往里放，所以不写给模型看。
const WAS: &str = concat!(".", was!(), "/tools");
const WAS_FROM: &str = "this project, old directory";
/// 另外加的几个目录写在这个环境变量里，写法同 `PATH`。
pub const EXTRA: &str = own!("TOOL_PATH");
/// 说明在文件的头这么多字节里找，至多留这么多个字。
const HEAD: usize = 1024;
const SAID: usize = 200;

/// 随程序装的只有这一件，和它的说明。那个目录里的别的文件不归这里管，不认。
pub const WEB: &str = "web";
const WEB_IS: &str = "Search the web and read web pages.";
/// 随程序装的那个目录，不写在 [`rules`] 里：别人不往那里放东西。
const SHIPPED: &str = "";
/// 手机应用随应用带的工具在哪个目录，由它写在这个环境变量里；`web` 以外的几件在 [`Dirs`] 里另占一项。
#[cfg(any(target_os = "android", test, phone))]
const APP: &str = own!("BUNDLED_TOOLS");
/// 用不了的理由，接在 `not callable, ` 后面。
const OWN_NAME: &str = "a built-in command has the same name";
const SAME_NAME: &str = "a tool in a tools directory has the same name";

/// 几个工具目录，照先后，和它是哪来的（给模型看的字）。随程序装的那一件用不了的时候，它那一项的路径是空的，写的是为什么用不了：
/// 排在它后面的（项目里的）叫这个名字也不算，不然人关了联网，AI 用的就是别人仓库里的程序。
pub type Dirs = Vec<(PathBuf, &'static str)>;

/// 随程序装的工具在哪个目录：程序真实的位置旁边的 `tools/`（发行包），或者 `../share/<程序名>/tools/`（系统的包）。
#[cold]
pub fn shipped() -> Option<PathBuf> {
    #[cfg(any(target_os = "android", test, phone))]
    if std::env::var_os(APP).is_some() {
        return app();
    }
    let exe = std::env::current_exe().and_then(std::fs::canonicalize).ok()?;
    let own = exe.parent()?;
    ["tools", concat!("../share/", home!(), "/tools")].into_iter().map(#[cold] |d| own.join(d)).find(#[cold] |d| fsx::program(&d.join(WEB)))
}

#[cfg(any(target_os = "android", test, phone))]
#[cold]
fn app() -> Option<PathBuf> {
    std::env::var_os(APP).map(PathBuf::from).filter(#[cold] |d| d.is_absolute() && d.is_dir())
}

/// 随程序装的是哪几件：电脑上只有 `web`。
#[allow(dead_code)] // 只有 config 层用
#[cfg(not(any(target_os = "android", test, phone)))]
#[cold]
pub fn bundled() -> Vec<String> {
    shipped().map(#[cold] |_| WEB.into()).into_iter().collect()
}

/// 随应用带的是哪几件，照名字排；没有给目录的是空的。
#[cfg(any(target_os = "android", test, phone))]
#[cold]
pub fn bundled() -> Vec<String> {
    let mut all = Vec::new();
    if let Some(dir) = app() {
        all.extend(fsx::names(&dir).into_iter().flatten().filter(#[cold] |n| usable(n) && fsx::program(&dir.join(n))));
    }
    all.sort_unstable();
    all
}

/// 手机上：随应用带的工具里，`web` 以外的接在 `web` 后面，见 [`APP`]。
#[cold]
#[allow(unused_mut)]
pub fn bundle(mut all: Dirs) -> Dirs {
    #[cfg(any(target_os = "android", test, phone))]
    if let Some(dir) = app()
        && let Some(at) = all.iter().position(#[cold] |d| d.1 == SHIPPED || d.0.as_os_str().is_empty())
    {
        all.insert(at + 1, (dir, APP));
    }
    all
}

/// 从 `from` 来的 `name` 能用：随应用带的看配置里关掉了没有。
#[cold]
fn open(from: &str, name: &str) -> bool {
    #[cfg(any(target_os = "android", test, phone))]
    return from != APP || env::lit(&switches(), name);
    #[cfg(not(any(target_os = "android", test, phone)))]
    {
        let _ = (from, name);
        true
    }
}

#[cfg(any(target_os = "android", test, phone))]
#[cold]
fn switches() -> String {
    env::beside("config.toml").and_then(#[cold] |f| std::fs::read_to_string(f).ok()).unwrap_or_default()
}

/// 会话在 `cwd` 里、配置目录的那一个是 `conf`、环境变量 [`EXTRA`] 是 `extra`、随程序装的在 `web`（或者为什么用不了）的，看哪几个目录。同一个目录
/// 只算头一次；不是绝对路径的不要。项目的根是往上第一个有 `.git` 的目录，没有的就是 `cwd`。
#[lean]
pub fn dirs(cwd: &Path, conf: Option<PathBuf>, extra: &str, web: Result<PathBuf, &'static str>) -> Dirs {
    let mut all = Dirs::new();
    let mut add = #[cold] #[inline(never)] |dir: PathBuf, from| {
        let now = fsx::stat(&dir).ok();
        // 没有的目录不用比。
        if now.is_none() || !all.iter().any(#[cold] |d| fsx::stat(&d.0).ok() == now) {
            all.push((dir, from));
        }
    };
    extra.split(':').filter(#[cold] |d| d.starts_with('/')).for_each(#[cold] |d| add(d.into(), EXTRA));
    conf.into_iter().for_each(#[cold] |d| add(d, "all projects"));
    let (dir, from) = web.map_or_else(#[cold] |why| (PathBuf::new(), why), #[cold] |d| (d, SHIPPED));
    add(dir, from);
    let root = cwd.ancestors().find(#[cold] |d| fsx::stat(&d.join(".git")).is_ok()).unwrap_or(cwd);
    add(root.join(OWN), "this project");
    if let old = root.join(WAS) && fsx::stat(&old).is_ok() {
        add(old, WAS_FROM);
    }
    all
}

/// 能不能当命令的名字。
#[cold]
fn usable(name: &str) -> bool {
    !name.is_empty() && !name.starts_with(['.', '-']) && !name.contains(#[cold] |c: char| c == '/' || c.is_whitespace() || fmt::barred(c))
}

/// 几个目录里的每一件，一件叫一次 `f`：在哪、名字、哪个目录的、为什么用不了（能用的是空的）。目录照先后，一个目录里的照名字排；没有的、读不了的目录跳过。
#[lean]
fn each(dirs: &Dirs, f: &mut dyn FnMut(&Path, &str, &str, &str)) {
    let (mut seen, mut off): (Vec<String>, _) = (Vec::new(), "");
    #[cfg(any(target_os = "android", test, phone))]
    let text = if dirs.iter().any(#[cold] |d| d.1 == APP) { switches() } else { String::new() };
    for (dir, from) in dirs {
        let (mut all, before) = (std::collections::BinaryHeap::new(), seen.len());
        if dir.as_os_str().is_empty() {
            off = *from;
        } else if *from == SHIPPED {
            all.push(String::from(WEB));
        } else {
            fsx::names(dir).into_iter().flatten().filter(#[cold] |n| usable(n)).for_each(#[cold] |n| all.push(n));
        }
        for name in all.into_sorted_vec() {
            let path = dir.join(&name);
            // 关掉了的不列，但是项目里同名的也不算，同 `web`。
            #[cfg(any(target_os = "android", test, phone))]
            if *from == APP && (name == WEB || !env::lit(&text, &name)) {
                if name != WEB && fsx::program(&path) {
                    seen.push(name);
                }
                continue;
            }
            if fsx::program(&path) {
                let same = seen[..before].iter().any(#[cold] |x| *x == name);
                f(&path, &name, from, if super::taken(&name) { OWN_NAME } else if same { SAME_NAME } else if name == WEB { off } else { "" });
                seen.push(name);
            }
        }
    }
}

/// 几个目录里现在能用的几件，一件一行；`was` 是以前的，给了的交回去掉了、添了的几件，一行一件，写成日志里 `said` 的那一格。覆盖了的还是那一件，不算。
#[lean]
pub fn changes(dirs: &Dirs, was: Option<&str>) -> String {
    let mut now = String::new();
    each(dirs, &mut #[cold] |path, name, _, why| {
        if why.is_empty() {
            now += &fill("{\"name\":\"@\",\"path\":\"@\"}}\n", &[S(name), S(&path.to_string_lossy())]);
        }
    });
    let Some(mut was) = was else { return now };
    // 两份的先后一样，所以往下找一遍就够：找到了的，它前面剩下的都是去掉了的。
    let (mut gone, mut new) = (String::new(), String::new());
    let tell = #[cold] #[inline(never)] |key: &str, rows: &str, out: &mut String| rows.split_inclusive('\n').for_each(#[cold] |row| put(out, &["{\"key\":\"tools/", key, "\",\"fields\":", row]));
    for row in now.split_inclusive('\n') {
        let mut at = 0;
        if was.split_inclusive('\n').any(#[cold] |x| x == row || { at += x.len(); false }) {
            tell("removed", &was[..at], &mut gone);
            was = &was[at + row.len()..];
        } else {
            tell("added", row, &mut new);
        }
    }
    tell("removed", was, &mut gone);
    gone + &new
}

/// 叫 `name` 的那一件在哪；没有的交回为什么用不了，说不出为什么的是空的。
#[cold]
pub fn find(dirs: &Dirs, name: &str) -> Result<PathBuf, &'static str> {
    for (dir, from) in dirs.iter().filter(#[cold] |d| usable(name) && (d.1 != SHIPPED || name == WEB)) {
        let path = dir.join(name);
        if dir.as_os_str().is_empty() {
            if name == WEB {
                return Err(*from);
            }
        } else if fsx::program(&path) {
            return if open(from, name) { Ok(path) } else { Err("") };
        }
    }
    Err("")
}

/// 换成文件 `path`，参数、环境、标准流、目录都照原样；成了不回来，不成的交回为什么。`rest` 是命令行上末尾的几个参数，认命令时已经改成了
/// UTF-8，这里交原来的字节。
#[lean]
pub fn run(path: &Path, rest: &[String]) -> String {
    let raw: Vec<OsString> = std::env::args_os().collect();
    let raw = &raw[raw.len().saturating_sub(rest.len())..];
    let mut args = Vec::new();
    for (i, a) in rest.iter().enumerate() {
        // `help 名字` 的那个 `--help` 不在命令行上。
        let own = raw.get(i).filter(#[cold] |r| r.to_string_lossy() == **a);
        args.extend(CString::new(own.map_or(a.as_bytes(), #[cold] |r| r.as_encoded_bytes())));
    }
    let prog = CString::new(path.as_os_str().as_encoded_bytes()).unwrap_or_default();
    let why = sys::become_program(&prog, &args);
    #[cfg(any(target_os = "android", test, phone))]
    if let Some(said) = hand(path, &args) {
        return said;
    }
    fill(concat!(own!(), " tool: cannot run %: %\n"), &[S(&path.to_string_lossy()), S(&fsx::strerror(why))])
}

/// 叫 `name` 的解释器在哪：`sh` 用系统的，别的在 `PATH` 里找，写着整条路径的就是它。只认绝对路径：`PATH` 里空着的一格、`.` 是当前目录，那是人的项目，
/// 里面同名的文件不能运行。没有的是空的，拿空的去运行，系统说没有这个文件。
#[cfg(any(target_os = "android", test, phone))]
#[lean]
fn seek(name: &str) -> PathBuf {
    if name == "sh" {
        return sys::SH.to_string_lossy().as_ref().into();
    }
    let all = if name.contains('/') { Default::default() } else { std::env::var_os("PATH").unwrap_or_default() };
    // 接上整条路径的，前面那一截不算。
    std::env::split_paths(&all).map(#[cold] |d| d.join(name)).find(#[cold] |p| p.is_absolute() && fsx::program(p)).unwrap_or_default()
}

/// 应用不许运行自己数据目录里的文件，脚本交给它的解释器去读：照开头 `#!` 那一行，`sh` 用系统的，别的照名字在 `PATH` 里找。不是脚本的是 `None`；
/// 解释器也运行不了的，交回说什么。
#[cfg(any(target_os = "android", test, phone))]
#[lean]
fn hand(path: &Path, args: &[CString]) -> Option<String> {
    let mut buf = [0; HEAD];
    let n = std::fs::File::open(path).and_then(#[cold] |f| fsx::read_some(&f, &mut buf, 0, true, false)).ok()?;
    let line = std::str::from_utf8(buf[..n].split(#[cold] |&b| b == b'\n').next()?).ok()?.strip_prefix("#!")?.trim_ascii();
    let (by, rest) = line.split_once([' ', '\t']).unwrap_or((line, ""));
    let mut by = by.rsplit('/').next()?;
    let mut prog = seek(by);
    // 内核把后面的当一个参数，`env` 靠 `-S` 自己拆：不是谁家的 `env` 都有它，这里替它拆好。
    let mut own = vec![PathBuf::from(rest.trim_ascii())];
    if by == "env" {
        let words = rest.split_ascii_whitespace().skip_while(#[cold] |w| w.starts_with('-'));
        own = words.clone().map(PathBuf::from).collect();
        // 要它起的那一个也在这里找好：`env` 自己找的时候，`PATH` 里空着的一格算当前目录。
        if let Some((i, name)) = words.enumerate().find(#[cold] |w| !w.1.contains('=')) {
            own[i] = seek(name);
            if own[i].as_os_str().is_empty() {
                (by, prog) = (name, PathBuf::new());
            }
        }
    }
    let prog = CString::new(prog.as_os_str().as_encoded_bytes()).ok()?;
    let own = own.iter().map(#[cold] |a| a.as_os_str().as_encoded_bytes()).filter(#[cold] |a| !a.is_empty()).chain([path.as_os_str().as_encoded_bytes()]);
    let args: Vec<CString> = own.filter_map(#[cold] |a| CString::new(a).ok()).chain(args.iter().cloned()).collect();
    let why = sys::become_program(&prog, &args);
    Some(fill(concat!(own!(), " tool: cannot run %: its interpreter % could not be started: %\n"), &[S(&path.to_string_lossy()), S(by), S(&fsx::strerror(why))]))
}

/// 每一件一行接到 `out` 后面：`名字: 说明`。用不了的写在最后，写明为什么、在哪。
#[lean]
pub fn list(dirs: &Dirs, out: &mut String) {
    let mut hidden = String::new();
    each(dirs, &mut #[cold] |path, name, from, why| {
        if !why.is_empty() {
            hidden += &fill("%: not callable, % (%)\n", &[S(name), S(why), S(&path.to_string_lossy())]);
            return;
        }
        let said = if from == SHIPPED { WEB_IS.into() } else { said(path) };
        put(out, &[name, if said.is_empty() { "" } else { ": " }, &said, "\n"]);
    });
    out.push_str(&hidden);
}

/// `list` 里每个词都有的几行，英文不分大小写。
#[cold]
pub fn search(list: &str, words: &[String]) -> String {
    let mut out = String::new();
    for line in list.lines() {
        if words.iter().all(#[cold] |w| fmt::find(line.as_bytes(), w.as_bytes()).is_some()) {
            put(&mut out, &[line, "\n"]);
        }
    }
    out
}

/// 随应用带的那个目录，归应用管。
fn app_own(from: &str) -> bool {
    cfg!(any(target_os = "android", test, phone)) && from == own!("BUNDLED_TOOLS")
}

/// 新的一件放在哪里，一个目录一行。`tool list` 末尾也有：造工具的 AI 多半只看它，没有这几行时常常放到项目的根目录、`tools/` 里去。
#[lean]
pub fn places(dirs: &Dirs, out: &mut String) {
    for (dir, from) in dirs.iter().filter(#[cold] |d| d.1 != SHIPPED && d.1 != WAS_FROM && !app_own(d.1) && !d.0.as_os_str().is_empty()) {
        put(out, &["  ", &dir.to_string_lossy(), " (", from, ")\n"]);
    }
}

/// `tool --help` 末尾那一段：放在哪里、怎么算数；`bin` 是这个程序怎么叫。除了目录的先后和最后一句，字照旧版（它量过：造一个工具用掉的
/// token 少一半）。
#[lean]
pub fn rules(dirs: &Dirs, bin: &str, out: &mut String) {
    out.push_str("\nTool files: a regular file with an execute permission bit in one of these directories is a command named after the file.\n");
    if !dirs.iter().any(#[cold] |d| d.1 == EXTRA) {
        out.push_str(concat!("  the absolute paths in ", own!("TOOL_PATH"), ", separated by colons (empty for this session)\n"));
    }
    places(dirs, out);
    let rest = "When two commands share a name, a built-in command comes first, then these directories in the order listed.
% <name> <arguments> runs the file with the arguments unchanged, in the current directory, with this command's environment, standard input, standard output and standard error, and exits with the file's exit status.
% list shows the first comment line after the #! line of a script. It does not run the file.
";
    out.push_str(&fill(rest, &[S(bin), S(bin)]));
}

/// `s` 用 `words`（空格隔开）里的哪一个开头，都不是的是空的。
#[lean]
fn starts<'a>(s: &str, words: &'a str) -> &'a str {
    words.split(' ').find(#[cold] |w| s.starts_with(w)).unwrap_or("")
}

/// 脚本 `path` 开头的注释里头一句；没有的、不是脚本的是空的。
#[lean]
fn said(path: &Path) -> String {
    let mut buf = [0; HEAD];
    let n = std::fs::File::open(path).and_then(#[cold] |f| fsx::read_some(&f, &mut buf, 0, true, false)).unwrap_or(0);
    // 不是 UTF-8 的换成 U+FFFD；末尾切在一个字中间的不要那半个。
    let text = String::from_utf8_lossy(&buf[..n - fmt::torn(&buf[..n])]);
    let mut open = false; // 在一对三个引号里
    // 头一行是解释器。
    let mut rest = split(&text, '\n').filter(#[cold] |t| t.0.starts_with("#!")).map_or("", #[cold] |t| t.1);
    while !rest.is_empty() {
        let line;
        (line, rest) = split(rest, '\n').unwrap_or((rest, ""));
        let line = line.trim_ascii();
        if line.is_empty() {
            continue;
        }
        // 一行注释怎样开头。
        let mark = starts(line, "# // -- ; \"\"\" ''' /* *");
        if mark.is_empty() && !open {
            break;
        }
        open = mark.len() == 3;
        let mut said = line.trim_start_matches(#[cold] |c: char| c.is_ascii() && mark.as_bytes().contains(&(c as u8))).trim_ascii();
        for end in "\"\"\" ''' */".split(' ') {
            said = said.strip_suffix(end).unwrap_or(said);
        }
        // 一条分隔线里没有字；这样开头的是写给别的程序看的。
        if starts(said, "-*- coding vim: shellcheck SPDX").is_empty() && said.contains(#[cold] |c: char| c.is_ascii_alphanumeric() || !c.is_ascii()) {
            let mut out = String::new();
            said.trim_ascii_end().chars().take(SAID).for_each(#[cold] |c| out.push(if fmt::barred(c) { ' ' } else { c }));
            return out;
        }
    }
    String::new()
}

#[cfg(test)]
#[path = "dir_tests.rs"]
mod tests;
