//! 命令那一头：`mi tool` 换成的。说明、报错给模型看，写法照 `head/tool.rs`，不随界面的语言变。
//!
//! 头一个词是办什么，后面跟着 `mi` 已经写好的字，这里接着写：
//! - `list <它的几行> <末尾的几行>`、`search <它的几行> <词>…`；
//! - `call <没有这件命令时说什么> <名字> <参数>…`。
use std::path::{Path, PathBuf};

use super::conf::{self, Spec};
use super::{args, book, clean, place, show};
use crate::base::fmt::{self, Arg::S, fill};
use crate::base::json::{self, Raw};
use crate::base::split::lean;
use crate::base::{fsx, rpc, sys};
use crate::core::peers::{self, Me};
use crate::head::{env, tool};

const FAIL: &str = concat!(own!(), " tool: %\n");
/// 一行说明最多多少个字。
const SAID: usize = 200;

/// 办完交回退出码。
#[cold]
pub fn run(list: &[String]) -> i32 {
    let (code, said) = go(list);
    sys::write_all(if code > 1 { sys::STDERR } else { sys::STDOUT }, said.as_bytes());
    code
}

#[lean]
pub fn go(list: &[String]) -> (i32, String) {
    let word = #[cold] |i: usize| list.get(i).map_or("", #[cold] |a| a);
    let Some(dir) = env::session() else { return (2, word(1).into()) };
    // 读不了的不能照没有服务说：编辑器给的能不能用也要看它。
    let text = match text(&dir) {
        Ok(text) => text,
        Err(why) => {
            let why = fill("MCP servers cannot be used now: config.toml cannot be read: %. The user has to correct this.", &[S(&why)]);
            return match word(0) {
                "call" => (1, fill(FAIL, &[S(&why)])),
                "search" => (0, tool::search(word(1), &list[2..]) + &why + "\n"),
                _ => (0, [word(1), &why, "\n", word(2)].concat()),
            };
        }
    };
    let mut all = conf::read(&text);
    if env::given() {
        given(&dir, &mut all);
    }
    match word(0) {
        "call" => call(&dir, &all, list),
        how => {
            let mut out = String::from(word(1));
            lines(&dir, &all, &mut out);
            if how == "search" { (0, tool::search(&out, &list[2..])) } else { (0, out + word(2)) }
        }
    }
}

/// 会话 `dir` 用的 `config.toml`，没有的是空的；读不了的是为什么。
#[lean]
pub fn text(dir: &Path) -> Result<String, String> {
    match place(dir, "config/config.toml").map(std::fs::read_to_string) {
        Some(Ok(text)) => Ok(text),
        Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => Err(e.raw_os_error().map_or("it is not valid UTF-8".into(), fsx::strerror)),
        _ => Ok(String::new()),
    }
}

/// 编辑器给这个会话的几个接在 `all` 后面。只要名字、怎么认存着的目录、写错在哪里，环境变量和请求头留在帮手那里。问不到的（会话关了、服务没有了）照没有办。
#[lean]
fn given(dir: &Path, all: &mut Vec<Spec>) {
    let Ok(said) = (Asker { dir, server: "" }).ask("{\"all\":true}\n") else { return };
    json::get(&said, &["all"]).unwrap_or(Raw("[]")).each(&mut #[cold] |s| {
        all.push(Spec::shown(s));
    });
}

/// 命令行上单写服务 `name`：和 `mi tool` 自己的一个词同名的，后面加一个点。
#[cold]
fn alone(name: &str) -> String {
    [name, if tool::taken(name) { "." } else { "" }].concat()
}

/// 每个服务的几件，一件一行；没有起过的只有一行，说怎样列出来。
#[lean]
fn lines(dir: &Path, all: &[Spec], out: &mut String) {
    let worn = Me::new(Some(dir.into()), &mut env::alone).map_or(String::new(), #[cold] |me| me.preset);
    let cache = place(dir, "cache").unwrap_or_default();
    for s in all.iter().filter(#[cold] |s| s.on && super::lets(&worn, &s.name)) {
        if let Some(why) = s.fault() {
            *out += &fill("%: not callable, %\n", &[S(&clean(&s.name)), S(&clean(&why))]);
            continue;
        }
        match book::load(&cache, &s.name, s.mark()) {
            Some(book) => brief(&s.name, &book, out),
            None => *out += &fill("%: an MCP server whose tools are not listed yet. This starts it and lists them: % %\n", &[S(&s.name), S(tool::bin()), S(&alone(&s.name))]),
        }
    }
}

/// 目录 `book` 里的每一件一行：`服务.名字: 说明的头一句`。
#[lean]
fn brief(server: &str, book: &str, out: &mut String) {
    book::each(book, &mut #[cold] |name, t| {
        let about = clean(&book::text(t.child("description")));
        let first = book::head(about.trim().lines().next().unwrap_or(""), SAID).replace('\t', " ");
        fmt::put(out, &[server, ".", name, if first.is_empty() { "" } else { ": " }, &first, "\n"]);
    });
}

/// 说一句用法不对的，末尾写怎样看用法。
#[cold]
fn wrong(why: &str, name: &str) -> (i32, String) {
    (2, fill(FAIL, &[S(&fill("%. Run % % --help", &[S(why), S(tool::bin()), S(name)]))]))
}

#[lean]
fn call(dir: &Path, all: &[Spec], list: &[String]) -> (i32, String) {
    let [_, none, name, rest @ ..] = list else { return (2, String::new()) };
    let (server, own) = name.split_once('.').unwrap_or((name, ""));
    let Some(s) = all.iter().find(#[cold] |s| s.name == server) else { return (2, none.clone()) };
    let fail = #[cold] |why: String| (1, fill(FAIL, &[S(&why)]));
    if let (Some(why), true) = (s.fault(), s.on) {
        return fail(fill("the MCP server % cannot be used: %", &[S(server), S(&clean(&why))]));
    }
    let ask = Asker { dir, server };
    // 关了的不看缓存：由帮手说为什么用不了。
    let cached = if own.is_empty() || !s.on { None } else { place(dir, "cache").and_then(#[cold] |c| book::load(&c, server, s.mark())) };
    let mut fresh = cached.is_none();
    let mut book = match cached {
        Some(b) => b,
        None => match ask.book() {
            Ok(b) => b,
            Err(e) => return e,
        },
    };
    if own.is_empty() {
        return (0, page(dir, s, &book));
    }
    let mut note = String::new();
    loop {
        let mut found = None;
        book::each(&book, &mut #[cold] |name, t| {
            if name == own || found.is_none() && book::text(t.child("name")) == own {
                found = Some(t);
            }
        });
        let Some(t) = found else {
            // 缓存的可能旧了：重新要一份再找。
            if !core::mem::replace(&mut fresh, true) {
                match ask.book() {
                    Ok(b) => book = b,
                    Err(e) => return e,
                }
                continue;
            }
            let mut names = String::new();
            book::each(&book, &mut #[cold] |name, _| fmt::put(&mut names, &[" ", server, ".", name]));
            return (2, fill(FAIL, &[S(&fill("the MCP server % has no tool \"%\". Its tools:%", &[S(server), S(&clean(own)), S(if names.is_empty() { " none" } else { &names })]))]));
        };
        let params = args::params(t.child("inputSchema").unwrap_or(Raw("{}")));
        if rest.iter().take_while(#[cold] |a| *a != "--").any(#[cold] |a| matches!(&**a, "--help" | "-h")) {
            return (0, help(name, server, t, &params, !about(&book).is_empty()));
        }
        let (given, json) = match args::build(name, &params, rest) {
            Ok(a) => a,
            Err(why) => return wrong(&clean(&why), name),
        };
        let head = if s.url.is_empty() { String::new() } else { super::net::mirror(t.child("inputSchema").unwrap_or(Raw("")), &given) };
        let line = fill("{\"server\":\"@\",\"tool\":%,\"head\":\"@\",\"args\":%}\n", &[S(server), S(t.child("name").map_or("\"\"", #[cold] |n| n.0)), S(&head), S(&given)]);
        let said = match ask.ask(&line) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let of = #[cold] |key: &str| json::get(&said, &[key]);
        // 帮手要说的一句：服务重新起过。只说一次，照新的目录再来一遍的也留着它。
        if let Some(n) = of("note") {
            note = book::text(Some(n));
        }
        let (text, bad) = match of("result") {
            Some(r) => show::show(r, dir, server),
            None => {
                let (text, unknown) = (book::text(of("message").or_else(#[cold] || of("said"))), of("code").is_some_and(#[cold] |c| matches!(c.0, "-32602" | "-32020")));
                // 说参数、请求头不对的，可能是这件工具已经没有了、换了参数：看一眼现在的目录。
                if unknown && !core::mem::replace(&mut fresh, true)
                    && let Ok(b) = ask.book()
                    && b != book
                {
                    book = b;
                    // 还没有做，可以照新的再来一遍；标准输入已经读过的不行。
                    if !rest.iter().any(#[cold] |a| a == "-") {
                        continue;
                    }
                }
                (clean(&text), true)
            }
        };
        if json {
            let note = if note.is_empty() { note } else { fill(",\"note\":\"@\"", &[S(&note)]) };
            return (bad as i32, fill("{\"ok\":%,\"output\":\"@\"%}\n", &[S(if bad { "false" } else { "true" }), S(&text), S(&note)]));
        }
        let gap = if note.is_empty() { "" } else { "\n" };
        return (bad as i32, note + gap + text.trim_end_matches('\n') + "\n");
    }
}

#[cold]
fn about(book: &str) -> String {
    clean(&book::text(json::get(book, &["about"]))).trim().into()
}

/// `tool <服务>`：它自己的说明、有哪几件工具。在本机运行的写明它在哪个目录里：它说的相对路径从那里算，不写的话 AI 会去工作目录里找。
#[lean]
fn page(dir: &Path, s: &Spec, book: &str) -> String {
    let (server, about, mut out) = (&*s.name, about(book), String::new());
    if !about.is_empty() {
        out += &fill("Instructions written by the MCP server %:\n%\n\n", &[S(server), S(&about)]);
    }
    let was = out.len();
    brief(server, book, &mut out);
    if out.len() == was {
        return out + &fill("The MCP server % has no tools.\n", &[S(server)]);
    }
    out += &fill("\nParameters: % %.<tool> --help\n", &[S(tool::bin()), S(server)]);
    if s.url.is_empty() {
        let at = super::serve::home(dir, server);
        out += &fill("The server runs in %. Relative paths it gives or takes start there.\n", &[S(&at.to_string_lossy())]);
    }
    out
}

#[lean]
fn help(name: &str, server: &str, t: Raw, params: &[args::Param], told: bool) -> String {
    let kind = #[cold] |p: &args::Param| if p.kind.is_empty() { "<any>".into() } else { ["<", &p.kind, ">"].concat() };
    let mut out = fill("Usage: % % [--json]", &[S(tool::bin()), S(name)]);
    for p in params {
        fmt::put(&mut out, &[if p.must { " --" } else { " [--" }, &p.name, " ", &kind(p), if p.must { "" } else { "]" }]);
    }
    fmt::put(&mut out, &["\n\n", book::text(t.child("description")).trim(), "\n"]);
    if !params.is_empty() {
        out.push_str("\nParameters:\n");
    }
    let mut far = false;
    for p in params {
        fmt::put(&mut out, &["  --", &p.name, " ", &kind(p), if p.must { ", required" } else { "" }]);
        if !p.only.is_empty() {
            fmt::put(&mut out, &[", one of: ", &p.only.join(", ")]);
        }
        out.push('\n');
        p.about.lines().for_each(#[cold] |l| fmt::put(&mut out, &["      ", l, "\n"]));
        if !p.shape.is_empty() {
            fmt::put(&mut out, &["      JSON schema: ", &p.shape, "\n"]);
            far |= p.shape.contains("\"$ref\"");
        }
    }
    for key in ["$defs", "definitions"] {
        if let Some(v) = t.child("inputSchema").and_then(#[cold] |s| s.child(key)).filter(#[cold] |_| far) {
            fmt::put(&mut out, &["\n", key, ": ", v.0, "\n"]);
        }
    }
    fmt::put(&mut out, &["\n--json-args '<object>' gives all parameters as one JSON object. --json prints {\"ok\":…,\"output\":…}.\n", tool::NOTES]);
    if told {
        out += &fill("The MCP server % has instructions for its tools: % %\n", &[S(server), S(tool::bin()), S(&alone(server))]);
    }
    clean(&out)
}

/// 向帮手要东西。
/// [`rpc::BUSY`]。
const BUSY: &str = "-32001";

struct Asker<'a> {
    dir: &'a Path,
    server: &'a str,
}

impl Asker<'_> {
    /// 现在的目录：没有起的服务会起来。
    #[lean]
    fn book(&self) -> Result<String, (i32, String)> {
        let said = self.ask(&fill("{\"server\":\"@\"}\n", &[S(self.server)]))?;
        match json::get(&said, &["book"]) {
            Some(b) => Ok(b.0.into()),
            None => Err((1, clean(&book::text(json::get(&said, &["said"]))) + "\n")),
        }
    }

    /// 说一句 `line`，等它答一句。从会话的门进去，说要帮手，会话把这条连接整条交给它。
    #[lean]
    fn ask(&self, line: &str) -> Result<String, (i32, String)> {
        let lost = #[cold] |why: &str| (3, fill(FAIL, &[S(why)]));
        // 帮手闲着自己退出的那一刻交过去的，没有人收：再要一次。它一时收不过来的，会话说一声，隔一会儿再来，等到它收下：人随时可以中断。
        let mut lost_once = false;
        loop {
            let Some(to) = peers::reach(self.dir) else { return Err(lost("the session has ended or is not saved to disk.")) };
            sys::send(sys::raw(&to), b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"_yujian/aide\"}\n");
            let mut lines = rpc::Lines::new(0);
            let Some(hello) = next(&mut lines, &to) else {
                if core::mem::replace(&mut lost_once, true) {
                    return Err(lost("the program for MCP servers stopped. Run the command again."));
                }
                continue;
            };
            let code = json::get(&hello, &["error", "code"]).map_or("", #[cold] |c| c.0);
            match json::get(&hello, &["version"]) {
                Some(v) if v.0.trim_matches('"') == env!("CARGO_PKG_VERSION") => {}
                Some(_) => return Err(lost(concat!(own!(), " was updated while this session was open. The user has to close and reopen it before MCP servers can be used."))),
                None if code == BUSY => {
                    std::thread::sleep(std::time::Duration::from_millis(30));
                    continue;
                }
                None if code == "-32603" => {
                    return Err((1, fill(FAIL, &[S(&fill("the program for MCP servers could not be started: %", &[S(&beside().to_string_lossy())]))])));
                }
                None => return Err(lost("MCP servers can only be used by the commands of a session.")),
            }
            pour(&to, line.as_bytes());
            return next(&mut lines, &to).ok_or_else(#[cold] || (1, fill(FAIL, &[S("the program for MCP servers stopped before it answered. The call may have been partly done.")])));
        }
    }
}

#[cold]
fn beside() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

/// 都写出去；那边没有了的，读的时候会知道。连接不等人（会话那一头设的）。
#[lean]
fn pour(to: &sys::Pipe, mut line: &[u8]) {
    while !line.is_empty() {
        match sys::send(sys::raw(to), line) {
            n @ 1.. => line = &line[n as usize..],
            _ if fsx::errno() == sys::EAGAIN => _ = sys::ready(sys::raw(to), true, -1),
            _ => return,
        }
    }
}

/// 下一行；断开了的是 `None`。
#[lean]
pub fn next(lines: &mut rpc::Lines, from: &sys::Pipe) -> Option<String> {
    loop {
        if let Some(line) = lines.line() {
            return line.ok().filter(#[cold] |l| json::valid(l));
        }
        sys::ready(sys::raw(from), false, -1);
        if !lines.fill(sys::raw(from)) {
            return lines.line()?.ok().filter(#[cold] |l| json::valid(l));
        }
    }
}
