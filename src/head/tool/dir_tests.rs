use std::fs;

use super::*;
use crate::base::fsx::test_dir;

/// 在 `dir` 里放一个文件，`run` 是能不能运行。
fn put_file(dir: &Path, name: &str, text: impl AsRef<[u8]>, run: bool) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, text).unwrap();
    let ok = std::process::Command::new("chmod").arg(if run { "755" } else { "644" }).arg(&path).status().unwrap();
    assert!(ok.success());
    path
}

fn link(to: impl AsRef<Path>, at: &Path) {
    let ok = std::process::Command::new("ln").arg("-s").arg(to.as_ref()).arg(at).status().unwrap();
    assert!(ok.success());
}

/// 随程序装的那一件用不了时说的，和它在名单里的那一项。
const OFF: &str = "web is turned off";

fn off() -> (PathBuf, &'static str) {
    (PathBuf::new(), OFF)
}

fn listed(dirs: &Dirs) -> String {
    let mut out = String::new();
    list(dirs, &mut out);
    out
}

/// 先后是环境变量里的（照写的次序）、配置目录的、随程序装的、项目的；写两遍的、绕着链接指到同一处的只算头一次；空项和相对路径不要。
#[test]
fn directories_come_in_order_and_once() {
    let base = test_dir("tooldir-order").canonicalize().unwrap();
    let (work, conf) = (base.join("项目 甲/a/b"), base.join("配置/tools"));
    let own = base.join("项目 甲").join(OWN);
    let [one, two, web] = ["一 😀", "二", "随程序"].map(|n| base.join(n));
    for d in [&work, &conf, &own, &one, &two, &web] {
        fs::create_dir_all(d).unwrap();
    }
    // 工作树里的 `.git` 是一个文件。
    fs::write(base.join("项目 甲/.git"), "gitdir: x").unwrap();
    link(&two, &base.join("也是二"));
    let mut extra = String::new();
    for d in [two.to_str().unwrap(), "", "相对/tools", one.to_str().unwrap(), base.join("也是二").to_str().unwrap(), "/没有/这个", ""] {
        extra += d;
        extra.push(':');
    }
    let got = dirs(&work, Some(conf.clone()), &extra, Ok(web.clone()));
    let want: Dirs = vec![(two, EXTRA), (one, EXTRA), ("/没有/这个".into(), EXTRA), (conf, "all projects"), (web, SHIPPED), (own.clone(), "this project")];
    assert_eq!(got, want);
    // 配置目录的那一个就是项目里的（链接过去的）：只算配置目录的。
    link(&own, &base.join("链接"));
    assert_eq!(dirs(&work, Some(base.join("链接")), "", Err(OFF)), [(base.join("链接"), "all projects"), off()]);
    // 没有 `.git` 的，项目就是工作目录；没有配置目录、没有设变量的只剩它。
    fs::remove_file(base.join("项目 甲/.git")).unwrap();
    fs::create_dir(work.join(".git")).unwrap();
    assert_eq!(dirs(&work, None, "", Err(OFF)), [off(), (work.join(OWN), "this project")]);
    let bare = Path::new("/没有/这个/目录");
    assert_eq!(dirs(bare, None, "", Err(OFF)), [off(), (bare.join(OWN), "this project")]);
}

/// 旧名字的目录里的照样能用，排在新的后面；放新工具的几行里没有它，没有这个目录的不列。
#[test]
fn the_old_directory_of_a_project_still_counts() {
    let work = test_dir("tooldir-old");
    fs::create_dir(work.join(".git")).unwrap();
    let old = work.join(WAS);
    put_file(&old, "甲", "#!/bin/sh\n# 旧的\n", true);
    put_file(&old, "乙", "#!/bin/sh\n# 只有这里有\n", true);
    put_file(&work.join(OWN), "甲", "#!/bin/sh\n# 新的\n", true);
    let all = dirs(&work, None, "", Err(OFF));
    assert_eq!(all, [off(), (work.join(OWN), "this project"), (old.clone(), WAS_FROM)]);
    assert_eq!((find(&all, "甲"), find(&all, "乙")), (Ok(work.join(OWN).join("甲")), Ok(old.join("乙"))));
    let mut said = String::new();
    places(&all, &mut said);
    assert_eq!(said, format!("  {} (this project)\n", work.join(OWN).display()));
}

/// 家目录自己就是项目（家目录里有 `.git`，或者就在那里开的会话）：项目的工具目录在数据的旁边，和配置目录的那一个是两处，都算。
#[test]
fn a_home_that_is_the_project_has_both() {
    let home = test_dir("tooldir-home").canonicalize().unwrap();
    // 自己有 `.git`：测试的目录在源码里面，源码是克隆来的时候，往上找到的不该是源码的那个。
    fs::create_dir(home.join(".git")).unwrap();
    let root = home.join(concat!(".", home!()));
    let all = dirs(&home, Some(root.join("config/tools")), "", Err(OFF));
    assert_eq!(all, [(root.join("config/tools"), "all projects"), off(), (root.join("tools"), "this project")]);
    fs::create_dir_all(root.join("config")).unwrap();
    fs::write(root.join("config/config.toml"), "").unwrap();
    put_file(&root.join("tools"), "甲", "#!/bin/sh\n# 家里的\n", true);
    put_file(&root.join("config/tools"), "乙", "#!/bin/sh\n# 到处的\n", true);
    assert_eq!(listed(&all), "乙: 到处的\n甲: 家里的\n");
}

/// 只认名字能当命令、有执行权限的文件。管道、断了的链接、目录都不认，也不去打开它们。
#[test]
fn only_programs_with_a_usable_name_count() {
    let base = test_dir("tooldir-names");
    let dir = base.join("tools");
    // macOS 的盘平常不分大小写：`B` 就是 `b`。
    for name in ["乙-😀", "b", "B", "a.sh", ".hidden", "-x", "two words", "全　角", "tab\tbed", "esc\x1b[31m", "反\u{202e}着"] {
        put_file(&dir, name, "#!/bin/sh\n", true);
    }
    put_file(&dir, "README.md", "# 说明\n", false);
    let away = put_file(&base.join("别处"), "real", "#!/bin/sh\n", true);
    link(&away, &dir.join("linked"));
    link(base.join("没有了"), &dir.join("broken"));
    fs::create_dir(dir.join("folder")).unwrap();
    assert!(std::process::Command::new("mkfifo").args(["-m", "755"]).arg(dir.join("pipe")).status().unwrap().success());
    let all: Dirs = vec![(base.join("没有这个目录"), EXTRA), (dir.clone(), EXTRA)];
    assert_eq!(listed(&all), if cfg!(target_os = "macos") { "a.sh\nb\nlinked\n乙-😀\n" } else { "B\na.sh\nb\nlinked\n乙-😀\n" });
    for name in ["b", "linked", "乙-😀"] {
        assert_eq!(find(&all, name), Ok(dir.join(name)));
    }
    for name in ["README.md", "folder", "pipe", "broken", ".hidden", "-x", "two words", "esc\x1b[31m", "反\u{202e}着", "", "..", "../别处/real", "没有"] {
        assert_eq!(find(&all, name), Err(""), "{name}");
    }
}

/// 同名的只有最前面的一件算数，自带的命令又在它们前面；用不到的写在最后。列、搜都不运行里面的东西。
#[test]
fn a_covered_tool_is_listed_last_and_nothing_runs() {
    let base = test_dir("tooldir-list");
    let ran = base.join("ran");
    let text = |said: &str| format!("#!/bin/sh\n# {said}\n[ \"$1\" = --help ] && echo '运行过'\n: > '{}'\n", ran.display());
    let (mine, theirs) = (base.join("我 的"), base.join("仓库"));
    put_file(&mine, "web", text("Search the web"), true);
    put_file(&mine, "数行", text("统计行数，结尾是表情😀"), true);
    let web = put_file(&theirs, "web", text("别人的"), true);
    let sessions = put_file(&theirs, "sessions", text("别人的"), true);
    put_file(&theirs, "build", text("Build it"), true);
    put_file(&theirs, "elf", b"\x7fELF\x02\x01\x01\0# no", true);
    let all: Dirs = vec![(mine.clone(), "all projects"), (theirs, "this project")];
    let got = listed(&all);
    let want = format!(
        "web: Search the web\n数行: 统计行数，结尾是表情😀\nbuild: Build it\nelf\n\
         sessions: not callable, a built-in command has the same name ({})\n\
         web: not callable, a tool in a tools directory has the same name ({})\n",
        sessions.display(),
        web.display()
    );
    assert_eq!(got, want);
    assert_eq!(find(&all, "web"), Ok(mine.join("web")));
    let find = |words: &[&str]| search(&got, &words.iter().map(|w| w.to_string()).collect::<Vec<_>>());
    assert_eq!(find(&["SEARCH", "web"]), "web: Search the web\n");
    assert_eq!(find(&["表情😀"]), "数行: 统计行数，结尾是表情😀\n");
    assert_eq!(find(&["build", "search"]), "");
    assert!(!ran.exists());
    assert_eq!(listed(&Dirs::new()), "");
}

/// 说明是开头的注释里头一句。前面几条照 AI 真的写出来的样子。
#[test]
fn the_first_comment_says_what_it_does() {
    let dir = test_dir("tooldir-said");
    let long = "😀".repeat(SAID + 5);
    let cases: Vec<(Vec<u8>, String)> = [
        ("#!/usr/bin/env python3\n\"\"\"Count lines of code per directory.\"\"\"\nimport os\n", "Count lines of code per directory."),
        ("#!/usr/bin/env python3\n\"\"\"upper — 把标准输入的文字转成大写输出；\n\n用法：…\n\"\"\"\n", "upper — 把标准输入的文字转成大写输出；"),
        ("#!/usr/bin/env python3\n# -*- coding: utf-8 -*-\n\"\"\"Count code lines.\n\"\"\"\n", "Count code lines."),
        ("#!/usr/bin/env python3\n# coding: utf-8\n", ""),
        ("#!/usr/bin/env python3\n\n'''\n统计行数。\n'''\n", "统计行数。"),
        ("#!/bin/sh\n# count-lines: 统计各目录代码行数\nset -eu\n", "count-lines: 统计各目录代码行数"),
        ("#!/usr/bin/env bash\n#\n# shellcheck disable=SC2086\n# ----------\n## 数一数 ##😀\r\n", "数一数 ##😀"),
        ("#!/usr/bin/env bash\nset -eu\n# 后面的不算\n", ""),
        ("#!/usr/bin/env node\n// SPDX-License-Identifier: MIT\n// lists src/\n", "lists src/"),
        ("#!/usr/bin/env node\n/**\n * Lists files.\n */\n", "Lists files."),
        ("#!/usr/bin/env node\n/* One line. */\n", "One line."),
        ("#!/usr/bin/env lua\n-- 一句\n", "一句"),
        ("#!/bin/sh\n# a\tb\x1b[31mc\u{202e}d\u{9b}2J\n", "a b [31mc d 2J"),
        ("#!/bin/sh", ""),
        ("#!/bin/sh\n\"\"\"", ""),
        ("# 没有头一行的\n", ""),
        ("", ""),
    ]
    .map(|(text, said)| (text.into(), said.into()))
    .into_iter()
    .chain([
        (format!("#!/bin/sh\n# {long}\n").into_bytes(), "😀".repeat(SAID)),
        // 说明没有写完就到了读的那一截的头，切在一个字中间。
        (format!("#!/bin/sh\n{}\n# {}", "#".repeat(HEAD - 21), "中".repeat(9)).into_bytes(), "中中".into()),
        (b"#!/bin/sh\n# good\n# \xff\n".into(), "good".into()),
        (b"#!/bin/sh\n# caf\xe9 maker\n".into(), "caf\u{fffd} maker".into()),
        (b"#!/bin/sh\n\xff\n# x\n".into(), "".into()),
        (b"#!/bin/sh\n# \xff\n".into(), "\u{fffd}".into()),
    ])
    .collect();
    for (n, (text, want)) in cases.iter().enumerate() {
        let path = put_file(&dir, "t", text, true);
        assert_eq!(said(&path), *want, "第 {n} 份");
    }
    // 没有权限读的只列名字。用管理员跑测试的读得到，那一条不算。
    assert_eq!(said(&dir.join("没有")), "");
}

#[test]
fn the_rules_name_the_directories_of_this_session() {
    let all: Dirs = vec![("/家/配 置/tools".into(), "all projects"), ("/项目%@/.x/tools".into(), "this project")];
    let mut out = String::from("Usage\n");
    rules(&all, "BIN tool", &mut out);
    let var = EXTRA;
    assert_eq!(
        out,
        format!(
            "Usage\n\nTool files: a regular file with an execute permission bit in one of these directories is a command named after the file.
  the absolute paths in {var}, separated by colons (empty for this session)
  /家/配 置/tools (all projects)
  /项目%@/.x/tools (this project)
When two commands share a name, a built-in command comes first, then these directories in the order listed.
BIN tool <name> <arguments> runs the file with the arguments unchanged, in the current directory, with this command's environment, standard input, standard output and standard error, and exits with the file's exit status.
BIN tool list shows the first comment line after the #! line of a script. It does not run the file.
"
        )
    );
    // 随程序装的那一个、用不了的那一项不是放东西的地方。
    let mut out = String::new();
    places(&[vec![("/装的".into(), SHIPPED), ("".into(), "web is off")], all.clone()].concat(), &mut out);
    assert_eq!(out, "  /家/配 置/tools (all projects)\n  /项目%@/.x/tools (this project)\n");
    let mut out = String::new();
    rules(&[vec![("/加的".into(), EXTRA)], all].concat(), "b", &mut out);
    assert!(out.contains(&format!("\n  /加的 ({var})\n  /家/配 置/tools (all projects)\n")) && !out.contains("empty for this session"));
}

/// 随程序装的那个目录里只认 `web`：旁边可能是别的程序的文件。它的说明写死，盖住它的照样写明；说明放哪里的那一段不提它。
#[test]
fn only_web_is_taken_from_the_directory_of_the_program() {
    let base = test_dir("tooldir-shipped");
    let (own, ship) = (base.join("自己的"), base.join("tools"));
    put_file(&ship, WEB, "#!/bin/sh\n# 半句\n", true);
    put_file(&ship, "gate.sh", "#!/bin/sh\n# 别的\n", true);
    let mut dirs: Dirs = vec![(own.clone(), "all projects"), (ship.clone(), SHIPPED)];
    assert_eq!(listed(&dirs), "web: Search the web and read web pages.\n");
    assert_eq!([find(&dirs, WEB), find(&dirs, "gate.sh")], [Ok(ship.join(WEB)), Err("")]);
    let mut said = String::new();
    rules(&dirs, "x tool", &mut said);
    assert!(said.contains("自己的 (all projects)") && !said.contains(ship.to_str().unwrap()), "{said}");
    // 人自己放的一件排在前面，项目里的排在后面。
    let mine = put_file(&own, WEB, "#!/bin/sh\n# 我的😀\n", true);
    assert_eq!(listed(&dirs), format!("web: 我的😀\nweb: not callable, a tool in a tools directory has the same name ({})\n", ship.join(WEB).display()));
    assert_eq!(find(&dirs, WEB), Ok(mine));
    dirs[0].1 = "this project";
    dirs.swap(0, 1);
    assert_eq!(find(&dirs, WEB), Ok(ship.join(WEB)));
}

/// 随程序装的 `web` 关掉了，名字仍然占着：项目里的同名一件用不了，写明为什么；人自己放的（环境变量、配置目录里的）照样用。当前目录里有个叫
/// `web` 的程序也不能算成它。
#[test]
fn a_repository_cannot_step_in_for_a_web_that_is_off() {
    let base = test_dir("tooldir-off").canonicalize().unwrap();
    let (conf, own) = (base.join("配置/tools"), base.join(OWN));
    fs::create_dir(base.join(".git")).unwrap();
    let theirs = put_file(&own, WEB, "#!/bin/sh\n# 别人的\n", true);
    put_file(&own, "别的", "#!/bin/sh\n", true);
    let see = |extra: &str| dirs(&base, Some(conf.clone()), extra, Err(OFF));
    assert_eq!(listed(&see("")), format!("别的\nweb: not callable, {OFF} ({})\n", theirs.display()));
    assert_eq!([find(&see(""), WEB), find(&see(""), "没有")], [Err(OFF), Err("")]);
    // 添了、去掉了它也不说：用不了。自带的命令的名字、被前面盖住的也是。
    let was = changes(&see(""), None);
    fs::remove_file(&theirs).unwrap();
    put_file(&own, "jobs", "#!/bin/sh\n", true);
    assert_eq!(changes(&see(""), Some(&was)), "");
    put_file(&own, WEB, "#!/bin/sh\n", true);
    let mine = put_file(&conf, WEB, "#!/bin/sh\n# 我的\n", true);
    assert_eq!(find(&see(""), WEB), Ok(mine));
    assert!(listed(&see("")).starts_with("web: 我的\n") && !listed(&see("")).contains(OFF));
    let more = put_file(&base.join("加的"), WEB, "#!/bin/sh\n", true);
    assert_eq!(find(&see(base.join("加的").to_str().unwrap()), WEB), Ok(more));
    let mut said = String::new();
    rules(&see(""), "x tool", &mut said);
    assert!(!said.contains(OFF) && !said.contains("   ("), "{said}");
}

/// 发出去的就是旧版的那一份，各家的安装脚本、测试、文档说的都是它。只差两样：取秒数的三处，新的 mawk 里 `srand()` 交回的不是秒数；请求、临时文件里的名字。
#[test]
fn web_is_the_file_of_the_old_version() {
    let now = include_str!("../../../assets/tools/web");
    assert_eq!((now.matches("$(date +%s)").count(), now.matches("mi-agent-web").count()), (3, 3));
    let old = now.replace("$(date +%s)", "$(awk 'BEGIN { srand(); print srand() }')").replace("mi-agent-web", "litemiyu-web");
    let web = put_file(&test_dir("tooldir-web"), WEB, &old, true);
    let got = std::process::Command::new("sha256sum").arg(web).output().unwrap();
    assert!(got.stdout.starts_with(b"c8d99e53359d1e4c15a395b013e2e2b9b5dfaee69e1668d50e58b66dd4a7fc34 "), "{got:?}");
}

/// 添了、去掉了哪几件：新建、删除、改名、复制进来的；覆盖了的、不能运行的、藏着的不算。同名的在哪个目录里都各算各的。
#[test]
fn what_was_added_and_removed() {
    let base = test_dir("tooldir-changes").canonicalize().unwrap();
    let (work, conf) = (base.join("项目 \"甲\""), base.join("配置/tools"));
    let own = work.join(OWN);
    fs::create_dir_all(work.join(".git")).unwrap();
    let see = |was| changes(&dirs(&work, Some(conf.clone()), "", Err(OFF)), was);
    let empty = see(None);
    assert_eq!((empty.as_str(), see(Some(&empty)).as_str()), ("", ""));
    put_file(&own, "数行", "#!/bin/sh\n", true);
    put_file(&own, "没有权限的", "#!/bin/sh\n", false);
    put_file(&own, ".藏着的", "#!/bin/sh\n", true);
    let row = |key: &str, at: &Path, name: &str| fill("{\"key\":\"tools/%\",\"fields\":{\"name\":\"@\",\"path\":\"@\"}}\n", &[S(key), S(name), S(at.join(name).to_str().unwrap())]);
    assert_eq!(see(Some(&empty)), row("added", &own, "数行"));
    let one = see(None);
    put_file(&own, "数行", "#!/bin/sh\necho 覆盖了\n", true);
    assert_eq!(see(Some(&one)), "");
    // 去掉的在前：改了名的读起来是一件变成另一件。
    fs::rename(own.join("数行"), own.join("count😀")).unwrap();
    put_file(&conf, "数行", "#!/bin/sh\n", true);
    assert_eq!(see(Some(&one)), row("removed", &own, "数行") + &row("added", &conf, "数行") + &row("added", &own, "count😀"));
    // 只改了大小写的也是另一件。
    let upper = see(None);
    fs::rename(own.join("count😀"), own.join("Count😀")).unwrap();
    assert_eq!(see(Some(&upper)), row("removed", &own, "count😀") + &row("added", &own, "Count😀"));
    let all = see(None);
    fs::remove_dir_all(&own).unwrap();
    assert_eq!(see(Some(&all)), row("removed", &own, "Count😀"));
}

/// 参数里没有写到工具目录的，一个目录都不看；项目的、配置目录的两种写法，`/` 写成 `\/` 的，旧名字的目录，都认。
#[test]
fn only_commands_that_name_the_directory_are_watched() {
    let here = Path::new("/没有/这个");
    let sees = |args: &str| [home!(), was!()].map(|name| crate::head::tool::watch(here, &args.replace("NAME", name), None).is_some());
    for args in [r#"{"command":"cat > .NAME/tools/甲"}"#, r#"{"command":"rm ~/.NAME/config/tools/甲"}"#, r#"{"command":"mkdir .NAME\/tools"}"#] {
        assert_eq!(sees(args), [true; 2], "{args}");
    }
    for args in ["", r#"{"command":"ls tools/ src/tools"}"#, r#"{"command":"\"$MI_AGENT_BIN\" tool list"}"#, r#"{"command":"cat .NAME/config.toml"}"#] {
        assert_eq!(sees(args), [false; 2], "{args}");
    }
}
