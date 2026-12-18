//! tools 目录那一段的列法（CT-4）：说明第一行、没有说明的只写名字、`search` 查全文、被盖住的另写。不连会话。

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::*;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/tooldir-cli"
    ))
    .join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("建得了");
    dir
}

fn script(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().expect("有上级")).expect("建得了");
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).expect("写得进");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("改得了");
}

fn found(dir: &Path, name: &str, shadowed: bool) -> Found {
    Found {
        tool: Tool {
            name: name.to_owned(),
            path: dir.join(name),
            project: true,
            bundled: false,
        },
        shadowed,
        covered: false,
    }
}

#[test]
fn the_tools_dir_part_of_list_and_search() {
    let root = scratch("listing");
    let cache = root.join("cache");
    script(
        &root.join("构建"),
        "printf '构建这个项目😀\\n用法：构建 --目标 发布\\n'",
    );
    script(&root.join("silent"), "exit 3");
    script(&root.join("jobs"), "echo 我自己的 jobs");
    let all = [
        found(&root, "jobs", true),
        found(&root, "silent", false),
        found(&root, "构建", false),
    ];
    let jobs = root.join("jobs");
    assert_eq!(
        listing(&all, &cache, &[]),
        format!(
            "silent\n构建: 构建这个项目😀\njobs: not callable, a built-in command has the same name ({})\n",
            jobs.display()
        )
    );
    // `search` 查名字和 `--help` 全文（第二行里的字也算），不分大小写。
    assert_eq!(
        listing(&all, &cache, &["发布".into()]),
        "构建: 构建这个项目😀\n"
    );
    assert_eq!(listing(&all, &cache, &["sil".into()]), "silent\n");
    assert_eq!(listing(&all, &cache, &["没有".into()]), "");
    let _ = std::fs::remove_dir_all(&root);
}

/// 随程序装的那一件被两级目录里同名的盖住（CT-10）：排在最后，写明被盖住了、写它自己的路径；`search` 照样查得到。
#[test]
fn a_covered_bundled_tool_is_listed_as_not_callable() {
    let root = scratch("covered");
    let cache = root.join("cache");
    let bundled = root.join("bundled");
    script(&bundled.join("web"), "printf 'Search the web.\\n'");
    script(&root.join("web"), "printf '我的联网😀\\n'");
    let mut covered = found(&bundled, "web", false);
    covered.covered = true;
    covered.tool.bundled = true;
    covered.tool.project = false;
    let all = [found(&root, "web", false), covered];
    let text = format!(
        "web: 我的联网😀\nweb: not callable, a tool in a tools directory has the same name ({})\n",
        bundled.join("web").display()
    );
    assert_eq!(listing(&all, &cache, &[]), text);
    assert_eq!(
        listing(&all, &cache, &["search".to_owned()]),
        format!(
            "web: not callable, a tool in a tools directory has the same name ({})\n",
            bundled.join("web").display()
        )
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// 总的 `--help` 后面那一段（CT-11）里，`tool <名>`、`tool list` 那两句：两种情形一样。
const RUNS: &str = "\"$LITEMIYU_BIN\" tool <name> <arguments> runs the file with the arguments unchanged, in the current directory, with this command's environment, standard input, standard output and standard error, and exits with the file's exit status.
\"$LITEMIYU_BIN\" tool list shows the first non-empty line that <file> --help prints to standard output when it exits with status 0 within 3 seconds; it runs --help again after the file changes.
";

/// 连得上会话：写会话交来的两级目录（路径里带中文、空格），`LITEMIYU_TOOL_PATH` 没有目录的写一行它是空的（CT-27），随程序装的
/// 那一级不写。
#[test]
fn the_contract_names_the_session_s_own_directories() {
    let dirs = Dirs {
        project: PathBuf::from("/home/某人/我的 项目/.litemiyu/tools"),
        global: PathBuf::from("/home/某人/.config/litemiyu/tools"),
        extra: Vec::new(),
        bundled: Some(PathBuf::from("/opt/litemiyu/tools")),
        on: vec!["web".to_owned()],
    };
    let text = contract(Some(&dirs));
    assert_eq!(
        text,
        format!(
            "
Tool files: a regular file with an execute permission bit in one of these directories is a command named after the file.
  /home/某人/我的 项目/.litemiyu/tools (this project)
  the absolute paths in LITEMIYU_TOOL_PATH, separated by colons (empty for this session)
  /home/某人/.config/litemiyu/tools (all projects)
When two commands share a name, a built-in command comes first, then these directories in the order listed.
{RUNS}"
        )
    );
    assert!(!text.contains("/opt/litemiyu"), "{text}");
}

/// 连不上会话：几行目录写找法（CT-27 起有 `LITEMIYU_TOOL_PATH` 那一行）。
#[test]
fn without_a_session_the_contract_says_how_the_directories_are_found() {
    assert_eq!(
        contract(None),
        format!(
            "
Tool files: a regular file with an execute permission bit in one of these directories is a command named after the file.
  .litemiyu/tools in the project root, the nearest directory at or above the session's working directory that contains .git, otherwise the working directory (this project)
  the absolute paths in the session's LITEMIYU_TOOL_PATH, separated by colons
  tools in the configuration directory (all projects)
When two commands share a name, a built-in command comes first, then these directories in the order listed.
{RUNS}"
        )
    );
}

/// `LITEMIYU_TOOL_PATH` 里有目录（CT-27）：每个一行写实际的路径（带空格、中文），照会话交来的先后，夹在项目级和全局级之间。
#[test]
fn the_contract_lists_the_tool_path_directories_in_order() {
    let dirs = Dirs {
        project: PathBuf::from("/w/.litemiyu/tools"),
        global: PathBuf::from("/c/tools"),
        extra: vec![PathBuf::from("/opt/我的 工具"), PathBuf::from("/srv/tools")],
        bundled: None,
        on: Vec::new(),
    };
    let text = contract(Some(&dirs));
    assert_eq!(
        text,
        format!(
            "
Tool files: a regular file with an execute permission bit in one of these directories is a command named after the file.
  /w/.litemiyu/tools (this project)
  /opt/我的 工具 (LITEMIYU_TOOL_PATH)
  /srv/tools (LITEMIYU_TOOL_PATH)
  /c/tools (all projects)
When two commands share a name, a built-in command comes first, then these directories in the order listed.
{RUNS}"
        )
    );
}

/// Android 的那一份（AD-113）：第一句照 Android 的认法（有执行位的，或者开头是 `#!` 的），`tool <名>` 那一句后面接解释器的
/// 那一句；其余同电脑上。
#[test]
fn on_android_the_contract_follows_how_android_counts_and_runs_a_tool() {
    let dirs = Dirs {
        project: PathBuf::from("/storage/emulated/0/LiteMiyu/我的 项目😀/.litemiyu/tools"),
        global: PathBuf::from("/data/user/0/io.github.miyu_agent.litemiyu/files/config/tools"),
        bundled: Some(PathBuf::from(
            "/data/user/0/io.github.miyu_agent.litemiyu/cache/bundled",
        )),
        extra: Vec::new(),
        on: vec!["web".to_owned()],
    };
    let text = contract_android(Some(&dirs));
    assert_eq!(
        text,
        "
Tool files: a regular file that has an execute permission bit or starts with #! in one of these directories is a command named after the file.
  /storage/emulated/0/LiteMiyu/我的 项目😀/.litemiyu/tools (this project)
  the absolute paths in LITEMIYU_TOOL_PATH, separated by colons (empty for this session)
  /data/user/0/io.github.miyu_agent.litemiyu/files/config/tools (all projects)
When two commands share a name, a built-in command comes first, then these directories in the order listed.
\"$LITEMIYU_BIN\" tool <name> <arguments> runs the file with the arguments unchanged, in the current directory, with this command's environment, standard input, standard output and standard error, and exits with the file's exit status.
A file that starts with #! is read by the interpreter named on that line, found by name in PATH, with sh meaning the system sh; other text files are read by the system sh, and a binary file is executed directly.
\"$LITEMIYU_BIN\" tool list shows the first non-empty line that <file> --help prints to standard output when it exits with status 0 within 3 seconds; it runs --help again after the file changes.
"
    );
    assert!(!text.contains("/cache/bundled"), "{text}");
}
