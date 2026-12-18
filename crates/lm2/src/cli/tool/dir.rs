//! tools 目录里的命令（CT-4，[`lm2_core::tooldir`]）：`list`、`search` 里列出来，`tool <名> 参数…` 原样交给那个程序执行。
//!
//! 各级目录（CT-10 起加随程序装的那一级，CT-27 起加 `LITEMIYU_TOOL_PATH` 里的）和缓存目录向会话要（[`Op::Dirs`]：命令这一头拿不到
//! 数据放在哪，`LITEMIYU_*` 在 shell 里删掉了；`LITEMIYU_TOOL_PATH` 照会话进程的，命令这一头不读自己的环境）；找、跑 `--help`
//! 都在命令这一头，会话线程不等这些程序。执行用 `exec` 换成那个程序（Android 上脚本换成它的解释器，`lm2_core::tooldir::command`）：工作目录、环境、标准输入输出、退出码都是它自己的，不经
//! 会话的通道，不归预设管。

use std::path::{Path, PathBuf};

use lm2_core::door::{Op, Status};
use lm2_core::tooldir::{self, Dirs, Tool, help};

use super::{Exit, Spec};

/// 列出来的一件：自带的、MCP 的说明里有同名的（`shadowed`）照旧列在后面，写明被盖住了；随程序装的被两级目录里同名的盖住的
/// （`covered`，CT-10）也一样。
pub(super) struct Found {
    pub tool: Tool,
    pub shadowed: bool,
    pub covered: bool,
}

/// 各级目录和缓存目录。
pub(super) fn dirs() -> Result<(Dirs, PathBuf), Exit> {
    let (status, text) = super::ask(Op::Dirs, "", "")?;
    let mut lines = text.lines();
    match (status, lines.next(), lines.next(), lines.next()) {
        (Status::Ok, Some(project), Some(global), Some(cache)) => {
            let bundled = lines.next().filter(|l| !l.is_empty()).map(PathBuf::from);
            let on = lines
                .next()
                .unwrap_or_default()
                .split(' ')
                .filter(|n| !n.is_empty())
                .map(str::to_owned)
                .collect();
            let extra = lines
                .next()
                .unwrap_or_default()
                .split(':')
                .filter(|d| !d.is_empty())
                .map(PathBuf::from)
                .collect();
            let dirs = Dirs {
                project: project.into(),
                global: global.into(),
                extra,
                bundled,
                on,
            };
            Ok((dirs, cache.into()))
        }
        _ => Err(super::unreachable(
            "the session did not give its tools directories",
        )),
    }
}

/// 总的用法后面那一段（CT-11）的全文：`$dirs` 是向会话要来的目录（[`dirs`]），有的写这个会话实际的项目级、
/// `LITEMIYU_TOOL_PATH` 里的（CT-27，每个一行；没有的写一行这个变量是空的）、全局级目录，连不上会话的（`None`）写找法。随程序装的
/// 那一级不写。同名时「built-in command」和 [`listing`] 里被盖住的那一句同一个说法。
/// `$files` 是第一句里认哪些文件，`$more` 接在 `tool <名>` 那一句后面（电脑上是空的；Android 的另写，AD-113）。
macro_rules! contract_text {
    ($dirs:expr, $files:literal, $more:literal) => {{
        let (project, extra, global) = match $dirs {
            Some(d) => (
                d.project.display().to_string(),
                match d.extra.is_empty() {
                    true => format!("  the absolute paths in {VAR}, separated by colons (empty for this session)\n"),
                    false => d
                        .extra
                        .iter()
                        .map(|p| format!("  {} ({VAR})\n", p.display()))
                        .collect(),
                },
                d.global.display().to_string(),
            ),
            None => (
                ".litemiyu/tools in the project root, the nearest directory at or above the session's working directory that contains .git, otherwise the working directory".to_owned(),
                format!("  the absolute paths in the session's {VAR}, separated by colons\n"),
                "tools in the configuration directory".to_owned(),
            ),
        };
        format!(
            concat!(
                "\nTool files: ",
                $files,
                " in one of these directories is a command named after the file.\n\
\x20 {project} (this project)\n\
{extra}\
\x20 {global} (all projects)\n\
When two commands share a name, a built-in command comes first, then these directories in the order listed.\n\
{bin} <name> <arguments> runs the file with the arguments unchanged, in the current directory, with this command's environment, \
standard input, standard output and standard error, and exits with the file's exit status.\n",
                $more,
                "{bin} list shows the first non-empty line that <file> --help prints to standard output when it exits with status 0 within 3 seconds; \
it runs --help again after the file changes.\n"
            ),
            project = project,
            extra = extra,
            global = global,
            bin = super::BIN
        )
    }};
}

/// 工具文件的约定（CT-11，`contract_text!`）：有执行位的普通文件算一件。
#[cfg(not(target_os = "android"))]
pub(super) fn contract(dirs: Option<&Dirs>) -> String {
    contract_text!(dirs, "a regular file with an execute permission bit", "")
}

/// 同上（Android，AD-113）：认法照 `lm2_core::tooldir::launch::counts`（有执行位的，或者开头是 `#!` 的），跑法照
/// `launch::command`（开头是 `#!` 的交给那一行的解释器、照名字在 `PATH` 里找，`sh` 是系统的 `sh`；别的文本文件交系统的 `sh`；
/// 二进制直接执行）。电脑上的单元测试也编，断言全文。
#[cfg(any(target_os = "android", test))]
pub(super) fn contract_android(dirs: Option<&Dirs>) -> String {
    contract_text!(
        dirs,
        "a regular file that has an execute permission bit or starts with #!",
        "A file that starts with #! is read by the interpreter named on that line, found by name in PATH, with sh meaning the system sh; \
other text files are read by the system sh, and a binary file is executed directly.\n"
    )
}

/// 另加 tools 目录的环境变量（CT-27，[`tooldir::PATH_VAR`]）。
const VAR: &str = tooldir::PATH_VAR;

#[cfg(target_os = "android")]
pub(super) use contract_android as contract;

/// tools 目录里的几件，和会话交的说明 `specs` 比过有没有被盖住；连缓存目录一起交回。
pub(super) fn found(specs: &[Spec]) -> Result<(Vec<Found>, PathBuf), Exit> {
    let (dirs, cache) = dirs()?;
    let taken = |name: &str| tooldir::reserved(name) || specs.iter().any(|s| s.name == name);
    let (all, covered) = tooldir::scan_all(&dirs);
    let all = all
        .into_iter()
        .map(|tool| (tool, false))
        .chain(covered.into_iter().map(|tool| (tool, true)))
        .map(|(tool, covered)| Found {
            shadowed: taken(&tool.name),
            covered,
            tool,
        })
        .collect();
    Ok((all, cache))
}

/// `list`、`search` 里 tools 目录那一段：没被盖住的每件一行「名字: 说明第一行」（没有说明的只写名字），`words` 有的只列名字或
/// 说明全文里每个词都有的；被盖住的另起几行写明。
pub(super) fn listing(found: &[Found], cache: &Path, words: &[String]) -> String {
    let paths: Vec<&Path> = found.iter().map(|f| f.tool.path.as_path()).collect();
    let helps = help::all(&paths, cache);
    let mut out = String::new();
    let mut hidden = String::new();
    for (f, text) in found.iter().zip(&helps) {
        let text = text.as_deref().unwrap_or_default();
        let hay = format!("{}\n{text}", f.tool.name).to_lowercase();
        if !words.iter().all(|w| hay.contains(w.as_str())) {
            continue;
        }
        let first = help::first_line(text);
        match (f.shadowed, first.is_empty()) {
            (true, _) => hidden.push_str(&format!(
                "{}: not callable, a built-in command has the same name ({})\n",
                f.tool.name,
                f.tool.path.display()
            )),
            (false, _) if f.covered => hidden.push_str(&format!(
                "{}: not callable, a tool in a tools directory has the same name ({})\n",
                f.tool.name,
                f.tool.path.display()
            )),
            (false, true) => out.push_str(&format!("{}\n", f.tool.name)),
            (false, false) => out.push_str(&format!("{}: {first}\n", f.tool.name)),
        }
    }
    out.push_str(&hidden);
    out
}

/// `tool <名> 参数…`：tools 目录里有、没被盖住的换成那个程序（成了就不回来）；没有的交回 `Ok(())`。
pub(super) fn run(name: &str, rest: &[String], specs: &[Spec]) -> Result<(), Exit> {
    use std::os::unix::process::CommandExt;
    if tooldir::reserved(name) {
        return Ok(());
    }
    let (found, _) = found(specs)?;
    let Some(f) = found
        .into_iter()
        .find(|f| f.tool.name == name && !f.shadowed && !f.covered)
    else {
        return Ok(());
    };
    let mut command = tooldir::command(&f.tool.path);
    let err = command.args(rest).exec();
    // Android 上照 `tooldir/launch.rs` 说起不来的原因（AD-103）。
    #[cfg(target_os = "android")]
    return Err(Exit(
        126,
        tooldir::launch::failed(&f.tool.path, &command, &err),
    ));
    #[cfg(not(target_os = "android"))]
    Err(Exit(
        126,
        format!(
            "litemiyu tool: cannot run {}: {err}\n",
            f.tool.path.display()
        ),
    ))
}

#[cfg(test)]
#[path = "dir_tests.rs"]
mod tests;
