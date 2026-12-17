//! `litemiyu tool`（CT-1，2026-12-14）：模型在会话起的 shell 里经通道调这个会话的工具（`lm2_core::door`）。
//!
//! 在 `main.rs` 最前面分流（跳板后面），不读配置、不起别的线程。说明、参数格式都向会话要（`list`：这个会话允许的工具的说明
//! 数组），所以预设、子代理裁掉的、MCP 服务这时给的都算在里面。
//!
//! - `list`：名字和说明的第一行（`--json` 的照别的命令包成一行 `{"ok":…,"output":…}`，CT-13）；`search <词>…`：名字或完整说明里
//!   每个词都有的（不分大小写）。
//! - `<名> --help`：照工具说明和参数格式生成：用法、完整说明、每个参数的类型、必填、说明。`help` 同 `--help`，`help <名>` 同
//!   `<名> --help`（CT-13）。
//! - `<名> --参数 值 …`：照参数格式把值换成 JSON（字符串原样；整数、数要写得像数；布尔不带值的算真；数组、对象写 JSON）。不带
//!   参数名的值照参数的先后依次填（CT-13，`args.rs`）。
//!   值写 `-` 的从标准输入读（只能读一次）；`--json-args -`（或 `--json-args '<对象>'`）整份参数照 JSON 交。
//! - 原生的 `shell`、`view`、`schedule_wakeup` 写成命令的（CT-13）：回一句它是直接调用的工具、不是这里的命令，退出码 2。
//! - CT-15：`describe`、`info`、`show` 同 `help`；`call <名> …`、`run <名> …` 同 `<名> …`（不带名字的同 `--help`）；会话里真有
//!   叫这几个名字的命令时跑真命令。会话里的 `litemiyu <名> …`，`<名>` 不是程序自己的顶层命令、是这个会话的命令的同
//!   `litemiyu tool <名> …`（`forms.rs`）。
//! - CT-18：参数写错的用法错说哪个参数、能取哪些值（只许几个值的在交给会话以前核对），末尾接怎么看用法（`args.rs`）；`jobs` 的
//!   `action` 也认 `read`（同 `output`，[`lm2_core::tools::ALSO`]），`--help` 照实列出。
//! - CT-28：单独的 `--` 表示参数名到此为止，后面的全部当成值（照 `--help` 列的顺序填，`--` 开头的也是值，`--help`、`--json` 也是），
//!   照命令行的习惯（`args.rs`、`agent.rs`）。只管自带的、MCP 的命令；tools 目录里的照旧原样交给那个程序（`--` 也原样交过去）。
//! - 输出默认是交给模型的那一份结果原样；`--json` 的写成 `{"ok":…,"output":…}` 一行。
//! - 退出码：成功 0，工具报错 1，用法错 2（必填的参数没写的也算，CT-9b），通道连不上（没在会话起的 shell 里、会话已经结束、排队满了）3。
//! - 删掉的 `read`、`write`、`edit`、`ask_user`（CT-3b）：会话里没有这件命令时，标准错误上写原生调用回的那一句改用什么
//!   （`lm2_core::turn::inner::moved`），退出码 2。
//!
//! - tools 目录（CT-4，`dir.rs`）：项目级、全局级目录里的可执行文件接在 `list`、`search` 后面（说明取 `--help` 的第一行）；
//!   `tool <名> 参数…` 换成那个程序执行，参数原样交过去。和会话的命令同名的，会话的优先。总的 `--help` 后面写这份约定（CT-11）。
//!
//! MCP 工具写作 `<服务>.<工具>`。给模型看的字（用法、报错）是这里的几处常量和 `format!`，原文和意思交项目主人过目。

use std::io::{BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::process::ExitCode;

use lm2_core::door::{self, Op, Status, wire};

/// 程序的写法（说明、报错里照它写，不靠 PATH）。
const BIN: &str = "\"$LITEMIYU_BIN\" tool";

/// 不带参数、`--help` 时的用法。
const OVERVIEW: &str = r#"Usage: "$LITEMIYU_BIN" tool <command> [--<parameter> <value> ...] [--json] [--] [<value> ...]
       "$LITEMIYU_BIN" tool list [--json]
       "$LITEMIYU_BIN" tool search <words>
       "$LITEMIYU_BIN" tool <command> --help
"#;

/// 每份 `--help` 和总的用法后面接的那几句。
const NOTES: &str = r#"Values written without a parameter name fill the parameters in the order --help lists them; every argument after a lone -- is such a value.
A value written as - is read from standard input. --json-args - reads all parameters as one JSON object from standard input.
--json prints the result as one line: {"ok":true|false,"output":"..."}.
Exit status: 0 success, 1 the tool reported an error, 2 usage error, 3 the session cannot be reached.
"#;

/// 一件工具的说明。
struct Spec {
    /// 命令里的名字（MCP 的写 `<服务>.<工具>`）。
    name: String,
    description: String,
    params: Vec<Param>,
}

struct Param {
    name: String,
    /// JSON Schema 的 `type`；没写的是空的。
    kind: String,
    required: bool,
    description: String,
    /// `enum` 里的几个（字符串的照原样，别的写 JSON）。
    choices: Vec<String>,
}

/// 用法错、连不上这类：退出码和交给标准错误的一句。
struct Exit(u8, String);

fn usage(text: String) -> Exit {
    Exit(2, format!("litemiyu tool: {text}\n"))
}

fn unreachable(why: &str) -> Exit {
    Exit(
        3,
        format!(
            "litemiyu tool: cannot reach the session: {why}. {BIN} works only in a shell that LiteMiyu started for the session.\n"
        ),
    )
}

/// 第一个参数是 `tool` 的接过来跑完，交回退出码；别的是 `None`，照常往下走。
pub fn entry() -> Option<ExitCode> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != "tool" {
        return None;
    }
    let argv: Result<Vec<String>, _> = args.map(std::ffi::OsString::into_string).collect();
    let result = match argv {
        Ok(argv) => run(&argv),
        Err(_) => Err(usage("arguments must be UTF-8 text".to_owned())),
    };
    Some(finish(result))
}

/// 跑完的结果换成退出码；用法错、连不上这类的那一句交给标准错误。
fn finish(result: Result<u8, Exit>) -> ExitCode {
    match result {
        Ok(code) => ExitCode::from(code),
        Err(Exit(code, text)) => {
            let _ = std::io::stderr().write_all(text.as_bytes());
            ExitCode::from(code)
        }
    }
}

fn run(argv: &[String]) -> Result<u8, Exit> {
    let Some(first) = argv.first() else {
        return print(&overview());
    };
    match first.as_str() {
        "--help" | "-h" if argv.len() == 1 => print(&overview()),
        // `describe`、`info`、`show` 同 `help`；`call <名> …`、`run <名> …` 同 `<名> …`（CT-15）。会话里真有这个名字的命令的跑它。
        "describe" | "info" | "show" if !forms::real(first) => help_of(first, &argv[1..]),
        "call" | "run" if !forms::real(first) => run(&argv[1..]),
        "help" => help_of(first, &argv[1..]),
        "list" => {
            let mut json = false;
            for arg in &argv[1..] {
                match arg.as_str() {
                    "--json" if !json => json = true,
                    other => {
                        return Err(usage(format!(
                            "unexpected argument \"{other}\" for list. Usage: {BIN} list [--json]"
                        )));
                    }
                }
            }
            emit("list", Status::Ok, all_listed(&[])?, json)
        }
        "search" => {
            let words: Vec<String> = argv[1..].iter().map(|w| w.to_lowercase()).collect();
            if words.is_empty() {
                return Err(usage(format!(
                    "search needs words, as {BIN} search <words>"
                )));
            }
            print(&all_listed(&words)?)
        }
        name if !name.starts_with('-') => command(name, &argv[1..]),
        other => Err(usage(format!("unknown option {other}. Run {BIN} --help"))),
    }
}

/// `help` 同 `--help`；`help <名>` 同 `<名> --help`（CT-13）。`word` 是写的那个词（`help`，或者 CT-15 的 `describe` 这几个），
/// 用法错里照它写（CT-18）。
fn help_of(word: &str, rest: &[String]) -> Result<u8, Exit> {
    match rest {
        [] => print(&overview()),
        [name] if matches!(name.as_str(), "list" | "search" | "help") => print(&overview()),
        [name] if !name.starts_with('-') => command(name, &["--help".to_owned()]),
        _ => Err(usage(format!(
            "{word} takes one command name, as {BIN} {word} <command>"
        ))),
    }
}

/// 不带参数、`--help` 时印的全文：用法、NOTES，后面接工具文件的约定（CT-11）。连得上会话的写这个会话实际的两级目录。
fn overview() -> String {
    let dirs = dir::dirs().ok().map(|(dirs, _)| dirs);
    format!("{OVERVIEW}{NOTES}{}", dir::contract(dirs.as_ref()))
}

fn print(text: &str) -> Result<u8, Exit> {
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
    Ok(0)
}

/// 问会话一次：连上、交令牌和这一问、读答。
fn ask(op: Op, name: &str, args: &str) -> Result<(Status, String), Exit> {
    let sock = std::env::var(door::SOCK)
        .ok()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| unreachable(&format!("{} is not set", door::SOCK)))?;
    let token = std::env::var(door::TOKEN)
        .ok()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| unreachable(&format!("{} is not set", door::TOKEN)))?;
    let mut stream = UnixStream::connect(&sock).map_err(|e| unreachable(&e.to_string()))?;
    // 自己的工作目录随这一问交过去（CT-9b）：会话照它算相对路径。取不到的（目录被删了）不给，照会话的工作目录算。
    let cwd = std::env::current_dir()
        .map(|p| std::os::unix::ffi::OsStringExt::into_vec(p.into_os_string()))
        .unwrap_or_default();
    wire::write_request_in(&mut stream, (&token, op, name), &cwd, args)
        .map_err(|e| unreachable(&e.to_string()))?;
    let answer = wire::read_answer(&mut BufReader::new(&stream)).map_err(|_| {
        Exit(
            3,
            "litemiyu tool: the session refused this call (wrong token, or the session has ended).\n"
                .to_owned(),
        )
    })?;
    match answer.0 {
        Status::Ended => Err(Exit(
            3,
            "litemiyu tool: the session has ended.\n".to_owned(),
        )),
        Status::Busy => Err(Exit(
            3,
            "litemiyu tool: too many calls are waiting in this session.\n".to_owned(),
        )),
        _ => Ok(answer),
    }
}

/// 向会话要允许的工具的说明。
fn specs() -> Result<Vec<Spec>, Exit> {
    let (_, raw) = ask(Op::List, "", "")?;
    let mut specs = parse_specs(&raw);
    agent::adopt(&mut specs);
    args::also(&mut specs);
    Ok(specs)
}

/// 交给模型的名字换成命令里的名字：`mcp__<服务>__<工具>` 写作 `<服务>.<工具>`。
fn shown_name(name: &str) -> String {
    match name
        .strip_prefix("mcp__")
        .and_then(|rest| rest.split_once("__"))
    {
        Some((service, tool)) => format!("{service}.{tool}"),
        None => name.to_owned(),
    }
}

/// 一段原文的 JSON 字符串解开；不是字符串的照原文。
fn text_of(raw: &[u8]) -> String {
    let mut src = raw;
    lm2_json::Reader::new(&mut src)
        .string()
        .unwrap_or_else(|_| String::from_utf8_lossy(raw).into_owned())
}

/// 工具说明数组（OpenAI Chat 的写法）读成 [`Spec`]，参数照说明里写的先后。
fn parse_specs(raw: &str) -> Vec<Spec> {
    use lm2_json::raw::{elements, fields};
    let mut out = Vec::new();
    let _ = elements(raw.as_bytes(), &mut |tool| {
        let mut spec = Spec {
            name: String::new(),
            description: String::new(),
            params: Vec::new(),
        };
        let mut required = Vec::new();
        let _ = fields(tool, &mut |key, function| {
            if key != "function" {
                return Ok(());
            }
            fields(function, &mut |key, v| {
                match key {
                    "name" => spec.name = shown_name(&text_of(v)),
                    "description" => spec.description = text_of(v),
                    "parameters" => fields(v, &mut |key, v| {
                        match key {
                            "required" => elements(v, &mut |r| {
                                required.push(text_of(r));
                                Ok(())
                            })?,
                            "properties" => fields(v, &mut |name, schema| {
                                spec.params.push(param(name, schema));
                                Ok(())
                            })?,
                            _ => {}
                        }
                        Ok(())
                    })?,
                    _ => {}
                }
                Ok(())
            })
        });
        for p in &mut spec.params {
            p.required = required.contains(&p.name);
        }
        if !spec.name.is_empty() {
            out.push(spec);
        }
        Ok(())
    });
    out
}

fn param(name: &str, schema: &[u8]) -> Param {
    let mut p = Param {
        name: name.to_owned(),
        kind: String::new(),
        required: false,
        description: String::new(),
        choices: Vec::new(),
    };
    let _ = lm2_json::raw::fields(schema, &mut |key, v| {
        match key {
            "type" => p.kind = text_of(v),
            "description" => p.description = text_of(v),
            "enum" => lm2_json::raw::elements(v, &mut |c| {
                p.choices.push(text_of(c));
                Ok(())
            })?,
            _ => {}
        }
        Ok(())
    });
    p
}

/// 说明的第一行。
fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default().trim()
}

/// `list`、`search`：每件一行，名字和说明的第一行；`words` 有的只列名字或完整说明里每个词都有的。
fn listing(specs: &[Spec], words: &[String]) -> String {
    let mut out = String::new();
    for spec in specs {
        let hay = format!("{}\n{}", spec.name, spec.description).to_lowercase();
        if words.iter().all(|w| hay.contains(w.as_str())) {
            out.push_str(&format!(
                "{}: {}\n",
                spec.name,
                first_line(&spec.description)
            ));
        }
    }
    out
}

/// `list`、`search`：会话的命令在前，tools 目录里的接在后面（CT-4，[`dir::listing`]）。
fn all_listed(words: &[String]) -> Result<String, Exit> {
    let specs = specs()?;
    let (found, cache) = dir::found(&specs)?;
    Ok(listing(&specs, words) + &dir::listing(&found, &cache, words))
}

/// 参数的类型怎么写（没写的当字符串）。
fn kind_of(p: &Param) -> &str {
    if p.kind.is_empty() { "string" } else { &p.kind }
}

/// `<名> --help`。
fn help(spec: &Spec) -> String {
    let mut line = format!("Usage: {BIN} {} [--json]", spec.name);
    for p in &spec.params {
        let one = format!("--{} <{}>", p.name, kind_of(p));
        match p.required {
            true => line.push_str(&format!(" {one}")),
            false => line.push_str(&format!(" [{one}]")),
        }
    }
    let mut out = format!("{line}\n\n{}\n", spec.description.trim_end());
    if !spec.params.is_empty() {
        out.push_str("\nParameters:\n");
        for p in &spec.params {
            out.push_str(&format!("  --{} <{}>", p.name, kind_of(p)));
            if p.required {
                out.push_str(", required");
            }
            if !p.choices.is_empty() {
                out.push_str(&format!(", one of: {}", p.choices.join(", ")));
            }
            out.push('\n');
            for l in p.description.lines() {
                out.push_str(&format!("      {l}\n"));
            }
        }
    }
    out.push('\n');
    out.push_str(NOTES);
    out
}

/// `<名> …`：要 `--help` 的给说明，别的照参数格式拼好参数调。
fn command(name: &str, rest: &[String]) -> Result<u8, Exit> {
    let specs = specs()?;
    let Some(spec) = specs.iter().find(|s| s.name == name) else {
        // tools 目录里的（CT-4）：换成那个程序，不回来。
        dir::run(name, rest, &specs)?;
        // 删掉的四件（CT-3b）：照原生调用回的那一句说改用什么，原样交给标准错误，算用法错。
        if let Some(text) = lm2_core::turn::inner::moved(name) {
            return Err(Exit(2, text.to_owned()));
        }
        // 原生的三件（CT-13）：模型直接调用的工具，不经命令（`lm2_core::turn::inner::allows`）。
        if lm2_core::prompt::NATIVE.contains(&name) {
            return Err(usage(format!(
                "\"{name}\" is a tool called directly, not a command of {BIN}. Run {BIN} list"
            )));
        }
        return Err(usage(format!(
            "this session has no command \"{name}\". Run {BIN} list"
        )));
    };
    if name == agent::NAME {
        return agent::run(spec, rest);
    }
    if asks_help(rest) {
        return print(&help(spec));
    }
    // `apply_patch` 不带参数的从标准输入读补丁（CT-2）：同 `--patch -`。
    let defaulted: Vec<String>;
    let rest = match name == "apply_patch" && rest.iter().all(|a| a == "--json") {
        true => {
            defaulted = [rest, &["--patch".to_owned(), "-".to_owned()]].concat();
            &defaulted[..]
        }
        false => rest,
    };
    let (args, json) = arguments(spec, rest, &mut stdin_text)?;
    required(spec, &args)?;
    choices(spec, &args)?;
    let (status, output) = ask(Op::Call, name, &args)?;
    emit(name, status, output, json)
}

/// `rest` 里要说明：单独的 `--` 以前写了 `--help` 或 `-h`（CT-28：`--` 以后的是值）。
fn asks_help(rest: &[String]) -> bool {
    rest.iter()
        .take_while(|a| *a != "--")
        .any(|a| a == "--help" || a == "-h")
}

/// 标准输入整份读成字（`--参数 -`）。
fn stdin_text() -> Result<String, Exit> {
    let mut text = String::new();
    std::io::stdin()
        .read_to_string(&mut text)
        .map(|_| text)
        .map_err(|_| usage("standard input is not UTF-8 text".to_owned()))
}

/// 答打印出来、交回退出码：成功 0、工具报错 1；`json` 的写成一行 `{"ok":…,"output":…}`。
fn emit(name: &str, status: Status, output: String, json: bool) -> Result<u8, Exit> {
    let code = match status {
        Status::Ok => 0,
        Status::Failed => 1,
        _ => {
            return Err(usage(format!(
                "this session has no command \"{name}\". Run {BIN} list"
            )));
        }
    };
    let mut shown = output.into_bytes();
    if json {
        let mut line = Vec::with_capacity(shown.len() + 32);
        let mut w = lm2_json::Writer::new(&mut line);
        let written = (|| {
            w.begin_object()?;
            w.key("ok")?;
            w.bool(code == 0)?;
            w.key("output")?;
            w.string(&String::from_utf8_lossy(&shown))?;
            w.end_object()
        })();
        if written.is_ok() {
            line.push(b'\n');
            shown = line;
        }
    }
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(&shown).and_then(|()| out.flush());
    Ok(code)
}

mod agent;
mod args;
mod dir;
mod forms;
use args::{DASHES, arguments, choices, required};
pub use forms::as_command;

#[cfg(test)]
mod tests;
