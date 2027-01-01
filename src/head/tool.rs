//! 命令式工具：`mi tool <名字> --参数 值`。AI 在 `shell` 里写 `"$MI_AGENT_BIN" tool …`，别的程序直接写 `mi tool …`。属于 head 层：认命令行、
//! 印结果；自带的几件由 [`Me`] 做，别的在 [`dir`] 里找。说明、报错给模型看，写法照旧版，不随界面的语言变。

use crate::base::split::{self, lean};
use super::env;
use super::line::{leave, stdin, whole};
use crate::base::fmt::{self, Arg::S, fill};
use crate::base::opt::{index, split};
use crate::base::{door, fsx, sys};
use crate::core::peers::{Me, Wait};
use crate::core::written;
use std::ffi::CString;
use std::path::PathBuf;

#[path = "tool/dir.rs"]
mod dir;
#[allow(unused_imports)] // 只有 mcp 层用
pub use dir::search;
#[allow(unused_imports)] // 只有 config 层用
pub use dir::bundled;
#[path = "tool/usage.rs"]
pub mod usage;

/// 几件命令，两件之间隔一个 NUL：头一行是名字，接着是说明，再是参数。`--help` 照原样印，哪个参数是什么类型、是不是必填、只能写哪几个也从这里认。
/// 不带 `--` 的一个参数（`<task>`）只能直接写值。
const TOOLS: &str = "agent
Start a subagent.
It runs on its own and reports to this session when it finishes.
A finished subagent keeps its context; send_message gives it more work.

Parameters:
  <task>, required
      The whole task for the subagent, as one argument. Write - to read it from standard input.
  --description <string>
      Short title, 3 to 5 words. Default: the start of the task's first line.
  --fork
      Start from a copy of this conversation.
\0jobs
List or stop background jobs.
A subagent listed as interrupted was interrupted by the user and does not continue on its own; a message to it makes it continue.

Parameters:
  --action <string>, one of: list, stop
      Default: list.
  --id <string>
      Job id, like j1.
\0send_message
Send a message to another session.
An idle or closed session starts a turn with it; a closed one that cannot be opened receives it when reopened.

Parameters:
  --to <string>, required
      A subagent's job id like j1, parent, or a session id.
  --message <string>, required
      Not blank.
\0session_usage
Show token usage, cost and context fill.
\0sessions
List your other sessions.

Parameters:
  --limit <integer>
      Default 20.
  --offset <integer>
";

/// `send_message` 另外认的一个参数，只给会话外面的程序：会话里的 AI 用不了，说明里也没有。
const WAIT: &str = "  --wait
      Wait for the turn that reads the message to end, and print the last text of the answer. All other output goes to standard error.
";
const NO_WAIT: &str = "--wait works only outside a session. To get an answer here, ask for it in the message; the other session replies with %";

/// `%` 都换成这个程序怎么叫，见 [`bin`]。
const USAGE: &str = "Usage: % <command> [--<parameter> <value> ...] [--] [<value> ...]
       % list
       % search <words>
       % <command> --help
";

pub const NOTES: &str = "Values written without a parameter name fill the parameters in the order --help lists them; every argument after a lone -- is such a value.
A value written as - is read from standard input.
Exit status: 0 success, 1 the tool reported an error, 2 usage error, 3 the session cannot be reached.
";

/// 名字归自带的，工具目录里同名的用不到：[`TOOLS`] 里的几件（预设关了的也算）、这里自己认的几个词、直接调用的几件。
const TAKEN: &str = "agent\njobs\nsend_message\nsession_usage\nsessions\nlist\nsearch\nhelp\nshell\nview\nschedule_wakeup\nsubagent\n";
/// 其中自带的有几件。
const OURS: usize = 5;

#[cold]
pub fn taken(name: &str) -> bool {
    index(TAKEN, b'\n', name).is_some()
}

/// `me` 能用的几个工具目录；自己的会话已经没有了的，照现在的目录算。
#[cold]
fn dirs(me: Option<&Me>) -> dir::Dirs {
    // 写给模型的：它拿这一句告诉人去哪里打开。
    let web = if !env::web() {
        Err("web is turned off in the configuration")
    } else if me.is_some_and(#[cold] |me| !me.has(dir::WEB)) {
        Err("web is turned off in the preset of this session")
    } else {
        dir::shipped().ok_or("web is not installed next to this program")
    };
    let cwd = me.map_or_else(#[cold] || std::env::current_dir().unwrap_or_default(), #[cold] |me| me.cwd.clone());
    dir::bundle(dir::dirs(&cwd, env::beside("tools"), &env::var(dir::EXTRA), web))
}

/// 交给核心的 [`Watch`](crate::core::conf::Watch)：AI 的命令往工具目录里添了、从里面去掉了哪几件，正文里各有一行。每一次调用都走这里，参数里没有写到
/// 工具目录的，到这里为止，一个文件也不看。
pub fn watch(cwd: &std::path::Path, args: &str, was: Option<&str>) -> Option<String> {
    let has = |word: &str| fmt::find(args.as_bytes(), word.as_bytes()).is_some();
    // 配置目录里的是 `.mi-agent/config/tools`，中间隔着一层；有的模型把 `/` 写成 `\/`。
    if was.is_none() && !((has(home!()) || has(was!())) && has("/tools")) {
        return None;
    }
    changed(cwd, was)
}

#[lean]
fn changed(cwd: &std::path::Path, was: Option<&str>) -> Option<String> {
    // 随程序装的不会变，不看；项目里叫这个名字的一直用不了。
    let dirs = dir::dirs(cwd, env::conf_dir().map(#[cold] |d| d.join("tools")), &env::var(dir::EXTRA), Err(dir::WEB));
    Some(dir::changes(&dirs, was))
}

/// 没有办成：退出码、说什么。
type Exit = (i32, String);

#[cold]
fn lost() -> Exit {
    (3, concat!(own!(), " tool: the session has ended or is not saved to disk.\n").into())
}

/// 这个程序怎么叫：会话起的命令照环境变量写，不靠 `PATH`。
#[cold]
pub fn bin() -> &'static str {
    if std::env::var_os(own!("BIN")).is_some() { concat!("\"$", own!("BIN"), "\" tool") } else { concat!(own!(), " tool") }
}

/// 会话外面的程序给关着的会话 `id` 发信：另起一份本程序在后台打开它（见 `head/wake.rs`），交回和它的连接。
#[lean]
fn open(id: &str) -> Option<sys::Pipe> {
    let (Some(ours), Some(theirs)) = door::pair() else { return None };
    let (id, none) = (CString::new(id).ok()?, fsx::nothing().ok()?.into());
    // 用 `setsid` 甩开了会话的命令也算外面的：它带着的那几样说的是那个会话。
    let inner = env::session().is_some();
    let keep = #[cold] |name: &[u8]| !(inner && concat!(own!("SESSION_LOG"), "\n", own!("MODEL"), "\n", own!("EFFORT"), "\n", own!("GIVEN")).lines().any(#[cold] |n| n.as_bytes() == name));
    let to = [sys::raw(&theirs), sys::raw(&none), sys::raw(&none)];
    // 它自成一个会话：终端关了、`Ctrl+C` 都到不了它。目录不换：数据目录、证书这些写成相对路径的环境变量，说的都是这里。它进不去的（`sudo -u` 换了人）才到 `/` 去。
    #[cfg(test)]
    let args = [c"--exact", c"head::wake::tests::as_the_background", c"--nocapture", &id];
    #[cfg(not(test))]
    let args = [env::WAKE, &id];
    let go = #[cold] |dir| sys::spawn(&sys::own_exe(), &args, &keep, &[], Some((dir, to)));
    go(c".").or_else(#[cold] |_| go(c"/")).ok()?.loose(false);
    Some(ours)
}

#[cold]
fn me() -> Option<Me> {
    let mut me = Me::new(env::session(), &mut env::alone)?;
    // 测试程序不是都有后台的那一份。
    me.opener = (cfg!(not(test)) || !env::var("YUJIAN_TEST_WAKE").is_empty()).then_some(open);
    Some(me)
}

/// 会话起的命令，配置里又写着 `[mcp.…]`、或者编辑器给了服务的：换成旁边的 `mi-mcp` 去办，写法见它的 `cli.rs`；成了不回来。没有装它的、换不成的，照没有配置过办。
#[lean]
fn servers(text: &str, words: &[&str], rest: &[String]) {
    if env::session().is_none() || fmt::find(text.as_bytes(), b"mcp").is_none() && !env::given() {
        return;
    }
    beside(words, rest);
}

/// 换成旁边的 `mi-mcp`，参数是 `words` 和 `rest`。换不成的才回来，交回它在哪、系统的错误号。
#[lean]
pub fn beside(words: &[&str], rest: &[String]) -> (PathBuf, i32) {
    let exe = env::sibling(concat!(own!(), "-mcp"));
    let args: Vec<CString> = words.iter().copied().chain(rest.iter().map(#[cold] |a| &**a)).map(#[cold] |a| CString::new(a).unwrap_or_default()).collect();
    let why = sys::become_program(&CString::new(exe.as_os_str().as_encoded_bytes()).unwrap_or_default(), &args);
    (exe, why)
}

#[cold]
fn config() -> String {
    env::beside("config.toml").and_then(#[cold] |f| std::fs::read_to_string(f).ok()).unwrap_or_default()
}

/// 名字 `want` 归配置里的一个 MCP 服务：`服务`、`服务.工具`。服务和这里的一个词同名的（[`TAKEN`]），要写成 `服务.`。
#[lean]
fn serves(text: &str, want: &str) -> bool {
    if taken(want) {
        return false;
    }
    let server = split(want, '.').map_or(want, #[cold] |w| w.0);
    let has = #[cold] |key: &str| written(text, &["mcp.", server, ".", key].concat()).is_some();
    has("command") || has("url")
}

/// `mi tool …`：办完就退出。
#[cold]
pub fn run(args: &[String]) -> ! {
    let (code, said) = go(args).map_or_else(#[cold] |e| e, #[cold] |said| (0, said));
    sys::write_all(if code > 1 { sys::STDERR } else { sys::STDOUT }, said.as_bytes());
    leave(code, &[])
}

/// 会话起的命令里漏写了 `tool` 的（`"$MI_AGENT_BIN" agent …`）：`args` 开头是这个会话能用的一件命令，工具目录里的也算，就照 `mi tool …` 办，不回来；别的回去照平常报。
#[lean]
pub fn meant(args: &[String]) {
    let word = args.first().map_or("", #[cold] |a| a);
    let known = #[cold] |me: Me| match index(TAKEN, b'\n', word) {
        Some(i) => i < OURS && me.has(word),
        None => serves(&config(), word) || env::given() && fmt::find(word.as_bytes(), b".").is_some() || dir::find(&dirs(Some(&me)), word) != Err(""),
    };
    if env::session().is_some() && !word.starts_with('-') && me().is_some_and(known) {
        run(args)
    }
}

#[lean]
fn go(args: &[String]) -> Result<String, Exit> {
    let word = #[cold] |i: usize| args.get(i).map_or("", #[cold] |a| a);
    // `help 名字` 同 `名字 --help`。
    let help = word(0) == "help";
    let want = word(help as usize);
    if matches!(want, "" | "help" | "--help" | "-h") {
        let mut out = fill(USAGE, &[S(bin()); 4]) + NOTES;
        dir::rules(&dirs(me().as_ref()), bin(), &mut out);
        return Ok(out);
    }
    let me = me().ok_or_else(lost)?;
    let mut list = String::new();
    for tool in TOOLS.split('\0').filter(#[cold] |t| me.has(name(t))) {
        if name(tool) == want {
            let whole = match want {
                "agent" => me.tiers(tool),
                "send_message" if me.outside() => [tool, WAIT].concat(),
                _ => tool.into(),
            };
            return command(&me, &whole, &args[1..], help);
        }
        let mut lines = tool.lines();
        fmt::put(&mut list, &[lines.next().unwrap_or_default(), ": ", lines.next().unwrap_or_default(), "\n"]);
    }
    let dirs = dirs(Some(&me));
    let conf = config();
    let none = fill(concat!(own!(), " tool: this session has no command \"%\". Run % list\n"), &[S(want), S(bin())]);
    let own = [String::from("--help")];
    let rest = if help { &own } else { args.get(1..).unwrap_or(&[]) };
    // 先后：自带的，MCP 服务的，工具目录里的。
    if serves(&conf, want) {
        servers(&conf, &["call", &none, want], rest);
    }
    if matches!(want, "list" | "search") {
        dir::list(&dirs, &mut list);
    } else if !taken(want) {
        match dir::find(&dirs, want) {
            // 成了不回来。
            Ok(path) => return Err((126, dir::run(&path, rest))),
            // 编辑器给的服务，这里不知道有哪几个；写错了的，由它说错在哪里。
            Err("") => servers(&conf, &["call", &none, want], rest),
            Err(why) => return Err((2, fill(concat!(own!(), " tool: %. Run % list\n"), &[S(why), S(bin())]))),
        }
    }
    let form = match want {
        // 说明怎么看参数：不说的，有一半会漏写 `tool`，绕去看 `mi --help`。
        "list" => {
            let mut more = fill("\nParameters: % <command> --help\nNew commands: executable files in one of these directories\n", &[S(bin())]);
            dir::places(&dirs, &mut more);
            servers(&conf, &["list", &list, &more], &[]);
            return Ok(if list.is_empty() { list } else { list + &more });
        }
        "search" if args.len() > 1 => {
            servers(&conf, &["search", &list], rest);
            return Ok(dir::search(&list, rest));
        }
        "search" => concat!(own!(), " tool: % needs words, as % search <words>\n"),
        // 直接调用的三件，模型有时也这样叫。
        "shell" | "view" | "schedule_wakeup" => concat!(own!(), " tool: \"%\" is a tool called directly, not a command of %. Run % list\n"),
        _ => return Err((2, none)),
    };
    Err((2, fill(form, &[S(want), S(bin()), S(bin())])))
}

#[cold]
fn name(tool: &str) -> &str {
    split(tool, '\n').map_or("", #[cold] |t| t.0)
}

/// 一件命令的一个参数。
#[derive(Clone, Copy)]
struct Param<'a> {
    /// 写在命令行上的样子：`--to`、`<task>`。
    name: &'a str,
    /// 类型，带着尖括号；直接写值的是空的。
    kind: &'a str,
    must: bool,
    /// 只能写哪几个，用逗号、空格隔开；空的是没有限定。
    only: &'a str,
}

impl Param<'_> {
    /// 能不能写 `v`。
    #[lean]
    fn takes(&self, v: &str) -> bool {
        self.only.is_empty() || self.only.split(", ").any(#[cold] |x| x == v)
    }
}

/// 命令 `tool` 的参数。
#[lean]
fn params(tool: &str) -> Vec<Param<'_>> {
    let mut all = Vec::new();
    for l in tool.lines() {
        let Some(l) = l.strip_prefix("  ").filter(#[cold] |l| l.starts_with(['-', '<'])) else { continue };
        let must = l.strip_suffix(", required");
        let l = must.unwrap_or(l);
        let at = l.find(", one of: ");
        let (l, only) = at.map_or((l, ""), #[cold] |at| (&l[..at], &l[at + 10..]));
        let (name, kind) = split(l, ' ').unwrap_or((l, ""));
        all.push(Param { name, kind, must: must.is_some(), only });
    }
    all
}

#[lean]
fn help(tool: &str) -> String {
    let mut out = String::from("Usage: ");
    fmt::put(&mut out, &[bin(), " ", name(tool)]);
    for p in params(tool) {
        fmt::put(&mut out, &[if p.must { " " } else { " [" }, p.name, if p.kind.is_empty() { "" } else { " " }, p.kind, if p.must { "" } else { "]" }]);
    }
    fmt::put(&mut out, &["\n\n", &tool[name(tool).len() + 1..], "\n", NOTES]);
    out
}

/// 办 `tool` 这一件；`tell` 是只要它的说明。
#[lean]
fn command(me: &Me, tool: &str, rest: &[String], tell: bool) -> Result<String, Exit> {
    if tell || rest.iter().take_while(#[cold] |a| *a != "--").any(#[cold] |a| matches!(a.as_str(), "--help" | "-h")) {
        return Ok(help(tool));
    }
    // 它没有参数，多写了什么都不算错（照旧版）。
    if name(tool) == "session_usage" {
        return usage::usage(me).ok_or_else(lost);
    }
    let why = &#[cold] |why: String| (2, fill(concat!(own!(), " tool: %. Run % % --help\n"), &[S(&why), S(bin()), S(name(tool))]));
    if name(tool) == "send_message" && !me.outside() && rest.iter().take_while(#[cold] |a| *a != "--").any(#[cold] |a| a == "--wait") {
        return Err(why(fill(NO_WAIT, &[S(name(tool))])));
    }
    let vals = values(tool, rest).map_err(why)?;
    if name(tool) == "send_message" && vals.iter().flatten().nth(1).is_some_and(#[cold] |text| text.trim().is_empty()) {
        return Err(why("--message is empty".into()));
    }
    let n = #[cold] |i: usize, usual| vals[i].as_deref().and_then(#[cold] |n| fmt::parse_u64(n.trim())).unwrap_or(usual);
    match (name(tool), &vals[..]) {
        ("sessions", _) => Ok(me.sessions(n(0, 20).max(1), n(1, 0))),
        ("agent", [Some(task), title, ..]) => {
            let all = params(tool);
            let get = #[cold] |name| all.iter().zip(&vals).find(#[cold] |x| x.0.name == name).and_then(#[cold] |x| x.1.as_deref()).unwrap_or("");
            let (tier, effort) = (get("--model"), get("--effort"));
            // 三档里有它，只是没有填：不算写错了参数。
            match all.iter().find(#[cold] |p| p.name == "--model" && !tier.is_empty() && !p.takes(tier)) {
                Some(p) => Err((1, fill("No model is set for the % tier. Tiers with a model set: %.\n", &[S(tier), S(p.only)]))),
                None => me.agent(task, title.as_deref(), tier, effort, !get("--fork").is_empty()).map_err(#[cold] |said| (1, said)),
            }
        }
        ("jobs", [Some(act), id]) if act == "stop" => match id {
            Some(id) => me.stop(id).map_err(#[cold] |said| (1, said)),
            None => Err(why(fill("--id is required for % --action stop", &[S("jobs")]))),
        },
        ("jobs", _) => Ok(me.jobs()),
        (_, [Some(to), Some(text), Some(_)]) => wait(me, to, text),
        (_, [Some(to), Some(text), ..]) => me.send(to, text, None).map_err(#[cold] |said| (1, said)),
        _ => Ok(String::new()),
    }
}

/// 等到的回答写到哪里：标准输出。测试程序的标准输出里有它自己的话，写到标准错误。
const ANSWER: sys::Fd = if cfg!(test) { sys::STDERR } else { sys::STDOUT };

/// 发给 `to` 的，等到回答：标准输出里只有它，别的都写到标准错误，脚本直接拿得到；没有写出去的不算拿到，退出码照 `ask`。`Ctrl+C` 照平常结束，对方看到连接断了就放掉。
#[lean]
fn wait(me: &Me, to: &str, text: &str) -> Result<String, Exit> {
    split::thin();
    match me.send(to, text, Some(Wait { tell: aloud, ask: concat!(own!(), " ask --resume") })) {
        Ok(said) => match sys::write_all(ANSWER, whole(said).as_bytes()) {
            0 => Ok(String::new()),
            sys::EPIPE => Err((141, String::new())),
            _ => {
                aloud("The answer could not be written to standard output.\n");
                Err((1, String::new()))
            }
        },
        Err(why) => {
            aloud(&why);
            Err((1, String::new()))
        }
    }
}

#[cold]
fn aloud(said: &str) {
    sys::write_all(sys::STDERR, said.as_bytes());
}

/// 命令行上写的参数，照说明里的先后；没有写的是 `None`。写得不对的交回为什么。
#[lean]
fn values(tool: &str, rest: &[String]) -> Result<Vec<Option<String>>, String> {
    let all = params(tool);
    let mut vals: Vec<Option<String>> = Vec::new();
    all.iter().for_each(#[cold] |_| vals.push(None));
    // 没有写名字的，等写了名字的都放好了，再照先后填进还空着的。
    let (mut bare, mut k) = (Vec::new(), 0);
    while let Some(arg) = rest.get(k) {
        k += 1;
        if arg == "--" {
            bare.extend(&rest[k..]);
            break;
        }
        let Some(key) = arg.strip_prefix("--") else {
            bare.push(arg);
            continue;
        };
        let Some(at) = all.iter().position(#[cold] |p| p.name == arg) else {
            let mut why = fill("unknown parameter --% for %. Parameters:", &[S(key), S(name(tool))]);
            all.iter().for_each(#[cold] |p| fmt::put(&mut why, &[" ", p.name]));
            return Err(why);
        };
        if vals[at].is_some() {
            return Err(fill("--% was given twice", &[S(key)]));
        }
        // 没有写类型的，写了就是要。
        if all[at].kind.is_empty() {
            vals[at] = Some(key.into());
            continue;
        }
        // 单独的 `--` 是它的值；别的 `--` 开头的是下一个参数。
        let Some(v) = rest.get(k).filter(#[cold] |v| !v.starts_with("--") || v.len() == 2) else {
            return Err(fill("--% needs a value", &[S(key)]));
        };
        k += 1;
        vals[at] = Some(value(all[at], v)?);
    }
    for v in bare {
        let Some(at) = all.iter().zip(&vals).position(#[cold] |x| x.1.is_none() && !(x.0.kind.is_empty() && x.0.name.starts_with('-'))) else {
            return Err(fill("unexpected argument \"%\" for %", &[S(v), S(name(tool))]));
        };
        vals[at] = Some(value(all[at], v)?);
    }
    match all.iter().zip(&vals).find(#[cold] |x| x.0.must && x.1.is_none()) {
        Some((p, _)) => Err(fill("% is required for %", &[S(p.name), S(name(tool))])),
        None => Ok(vals),
    }
}

/// 参数 `p` 的值写着 `v`；`-` 是整份标准输入，不是 UTF-8 的字节换成 `\u{fffd}`，和 `mi ask` 一样。
#[lean]
fn value(p: Param, v: &str) -> Result<String, String> {
    let mut all = Vec::from(v);
    let mut n = 0;
    while v == "-" {
        all.resize(n + 4096, 0);
        let got = stdin(n, &mut all[n..]);
        n += got;
        if got == 0 {
            all.truncate(n);
            break;
        }
    }
    let v = String::from_utf8_lossy(&all).into_owned();
    if p.kind == "<integer>" && fmt::parse_u64(v.trim()).is_none() {
        return Err(fill("% expects <integer>, got \"%\"", &[S(p.name), S(&v)]));
    }
    // 说明里列的是自己的模型的几档，点了别的模型的照那一个认：有没有由会话说，见 [`Me::agent`]。
    let later = p.name == "--model" && Me::tier(&v) || p.name == "--effort" && !v.is_empty();
    if !p.takes(&v) && !later {
        return Err(fill("% takes one of: %; got \"%\"", &[S(p.name), S(p.only), S(&v)]));
    }
    Ok(v)
}

#[cfg(test)]
#[path = "tool_tests.rs"]
mod tests;
