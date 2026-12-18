//! tools 目录（CT-4）：两级、同名、执行位、符号链接、名字、盖住、回合开始那一行、增删的比较。

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

/// 测试用的目录：`target/lm2-test/tooldir/<名字>-<进程>-<序号>`，先清空。
pub(super) fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/tooldir"
    ))
    .join(format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("建得了");
    dir
}

/// 写一个脚本，`mode` 是权限。
pub(super) fn script(path: &Path, body: &str, mode: u32) {
    std::fs::create_dir_all(path.parent().expect("有上级")).expect("建得了");
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).expect("写得进");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("改得了");
}

fn dirs(root: &Path) -> Dirs {
    Dirs {
        project: root.join("p"),
        global: root.join("g"),
        extra: Vec::new(),
        bundled: None,
        on: Vec::new(),
    }
}

fn names(tools: &[Tool]) -> Vec<(&str, bool)> {
    tools.iter().map(|t| (t.name.as_str(), t.project)).collect()
}

/// 项目根是往上第一层有 `.git` 的（文件也算），没有的是工作目录本身；全局级在配置目录下。
#[test]
fn the_project_dir_is_under_the_nearest_git_root() {
    let root = scratch("root");
    let work = root.join("repo/a/b");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(root.join("repo/.git"), "gitdir: /nonexistent\n").unwrap();
    let d = Dirs::of(&work, Path::new("/cfg"));
    assert_eq!(d.project, root.join("repo/.litemiyu/tools"));
    assert_eq!(d.global, PathBuf::from("/cfg/tools"));
    let _ = std::fs::remove_dir_all(&root);
    // 没有 `.git` 的（根目录往上也没有）：工作目录本身。
    let d = Dirs::of(Path::new("/"), Path::new("/cfg"));
    assert_eq!(d.project, PathBuf::from("/.litemiyu/tools"));
}

/// 可执行的普通文件、指向它的符号链接算；没有执行位的、目录、断了的链接、以 `.`、`-` 开头的、带空白的不算；同名的项目级赢。
#[test]
fn executables_count_and_the_project_one_wins() {
    let root = scratch("scan");
    let d = dirs(&root);
    script(&d.project.join("构建"), "echo 项目", 0o755);
    script(&d.project.join("same"), "echo p", 0o700);
    script(&d.global.join("same"), "echo g", 0o755);
    script(&d.global.join("only-global"), "echo g", 0o755);
    script(&d.global.join("noexec"), "echo g", 0o644);
    script(&d.global.join(".hidden"), "echo g", 0o755);
    script(&d.global.join("-dash"), "echo g", 0o755);
    script(&d.global.join("has space"), "echo g", 0o755);
    std::fs::create_dir_all(d.global.join("adir")).unwrap();
    script(&root.join("real"), "echo real", 0o755);
    std::os::unix::fs::symlink(root.join("real"), d.global.join("linked")).unwrap();
    std::os::unix::fs::symlink(root.join("nowhere"), d.global.join("broken")).unwrap();
    let all = scan(&d);
    assert_eq!(
        names(&all),
        [
            ("linked", false),
            ("only-global", false),
            ("same", true),
            ("构建", true)
        ]
    );
    assert_eq!(all[2].path, d.project.join("same"));
    // 删掉就是卸载。
    std::fs::remove_file(d.project.join("same")).unwrap();
    assert_eq!(
        scan(&d)[2],
        Tool {
            name: "same".into(),
            path: d.global.join("same"),
            project: false,
            bundled: false,
        }
    );
    let _ = std::fs::remove_dir_all(&root);
    // 两处都没有的是空的。
    assert!(scan(&dirs(Path::new("/nonexistent/x"))).is_empty());
}

/// 自带的名字（工具说明里的、`apply_patch`、`agent`、删掉的四件、`tool` 的几个词）占着；别的不占。
#[test]
fn built_in_names_are_reserved() {
    for name in [
        "shell",
        "view",
        "schedule_wakeup",
        "jobs",
        "history",
        "subagent",
        "agent",
        "apply_patch",
        "read",
        "write",
        "edit",
        "ask_user",
        "list",
        "search",
        "help",
    ] {
        assert!(reserved(name), "{name}");
    }
    for name in ["mytool", "构建", "jobs2", "Shell"] {
        assert!(!reserved(name), "{name}");
    }
}

/// 增删的比较：头一次只记下；加了、删了、从全局挪到项目各报一次；被盖住的不报。
#[test]
fn changes_are_told_once() {
    let root = scratch("seen");
    let d = dirs(&root);
    script(&d.global.join("old"), "", 0o755);
    let mut seen = Seen::default();
    assert!(seen.again(&d).is_empty());
    assert!(seen.again(&d).is_empty());
    script(&d.project.join("新工具"), "", 0o755);
    script(&d.project.join("jobs"), "", 0o755);
    assert_eq!(
        seen.again(&d),
        [("新工具".to_owned(), true, true, d.project.join("新工具"))]
    );
    assert!(seen.again(&d).is_empty());
    std::fs::remove_file(d.global.join("old")).unwrap();
    assert_eq!(
        seen.again(&d),
        [("old".to_owned(), false, false, d.global.join("old"))]
    );
    // 拿掉执行位等于卸载。
    std::fs::set_permissions(
        d.project.join("新工具"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    assert_eq!(
        seen.again(&d),
        [("新工具".to_owned(), true, false, d.project.join("新工具"))]
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// 随程序装的那一级（CT-10）：只认开着的；优先级最低，两级目录里有同名的被盖住、另交回；不报增删。
#[test]
fn the_bundled_level_is_last_and_only_what_is_on() {
    let root = scratch("bundled");
    let mut d = dirs(&root);
    let b = root.join("b");
    d.bundled = Some(b.clone());
    script(&b.join("web"), "echo 联网😀", 0o755);
    script(&b.join("off"), "echo 关着", 0o755);
    script(&b.join("noexec"), "echo", 0o644);
    let mut seen = Seen::default();
    assert!(seen.again(&d).is_empty());
    // 一件都没开的：不列。
    assert!(scan(&d).is_empty());
    d.on = vec!["web".to_owned(), "noexec".to_owned()];
    let (all, covered) = scan_all(&d);
    assert_eq!(
        all,
        [Tool {
            name: "web".into(),
            path: b.join("web"),
            project: false,
            bundled: true,
        }]
    );
    assert!(covered.is_empty());
    // 全局级放了同名的：以它为准，随程序装的那一件另交回；增删的提示只报全局级那一件。
    script(&d.global.join("web"), "echo 我的", 0o755);
    let (all, covered) = scan_all(&d);
    assert_eq!(names(&all), [("web", false)]);
    assert_eq!(
        (all[0].path.clone(), all[0].bundled),
        (d.global.join("web"), false)
    );
    assert_eq!(covered.len(), 1);
    assert_eq!(
        (covered[0].path.clone(), covered[0].bundled),
        (b.join("web"), true)
    );
    assert_eq!(
        seen.again(&d),
        [("web".to_owned(), false, true, d.global.join("web"))]
    );
    std::fs::remove_file(d.global.join("web")).unwrap();
    assert_eq!(
        seen.again(&d),
        [("web".to_owned(), false, false, d.global.join("web"))]
    );
    assert!(scan_all(&d).0[0].bundled);
    // 目录本身没有的：空的。
    d.bundled = Some(root.join("nowhere"));
    assert!(scan(&d).is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

/// 随程序装的一件的开关：全局的 `features.<名字>`，没写的读旧的 `features.skill-<名字>`，再没写的照 `features."*"`，都没写的算开；
/// 预设也要开着。
#[test]
fn a_bundled_tool_is_on_when_the_switch_and_the_preset_allow_it() {
    let yes = |_: &str| true;
    let on = |text: &str| bundled_on(&crate::toml::parse(text).expect("读得懂"), "web", &yes);
    assert!(on(""));
    assert!(!on("[features]\nweb = false\n"));
    assert!(!on("[features]\nskill-web = false\n"));
    assert!(on("[features]\nweb = true\nskill-web = false\n"));
    assert!(!on("[features]\nweb = false\nskill-web = true\n"));
    assert!(!on("[features]\n\"*\" = false\n"));
    assert!(on("[features]\n\"*\" = false\nskill-web = true\n"));
    // 别的名字的开关不算。
    assert!(on("[features]\nskill-other = false\nmcp-web = false\n"));
    let doc = crate::toml::Doc::default();
    assert!(!bundled_on(&doc, "web", &|f: &str| f != "web"));
    assert!(bundled_on(&doc, "web", &|f: &str| f == "web"));
}

/// Android 上随程序装的那一级由应用经 [`BUNDLED_ENV`] 指（AD-107）：设了、是绝对路径、是目录的才算；没设、空的、相对路径、
/// 不在的、是文件的都是空的。路径里有中文和表情的照样认。
#[test]
fn on_android_the_bundled_level_is_the_directory_the_app_names() {
    let root = scratch("bundled-env");
    let dir = root.join("随应用带的工具😀");
    std::fs::create_dir_all(&dir).expect("建得了");
    script(&dir.join("web"), "echo 联网🌐", 0o755);
    let file = root.join("文件😀");
    std::fs::write(&file, "x").expect("写得进");
    assert_eq!(
        bundled_from(Some(dir.clone().into_os_string())),
        Some(dir.clone())
    );
    assert_eq!(bundled_from(None), None);
    assert_eq!(bundled_from(Some("".into())), None);
    assert_eq!(bundled_from(Some("相对的😀/tools".into())), None);
    assert_eq!(
        bundled_from(Some(root.join("没有😀").into_os_string())),
        None
    );
    assert_eq!(bundled_from(Some(file.into_os_string())), None);
    // 认出来的那一级照随程序装的列：开着的才有。
    let mut d = dirs(&root);
    d.bundled = bundled_from(Some(dir.clone().into_os_string()));
    d.on = bundled_names(&dir);
    assert_eq!(names(&scan(&d)), [("web", false)]);
    assert!(scan(&d)[0].bundled);
    assert_eq!(BUNDLED_ENV, "LITEMIYU_BUNDLED_TOOLS");
    let _ = std::fs::remove_dir_all(&root);
}

/// AD-110（只在 Android 上编）：工具目录里没有执行位、开头是 `#!` 的脚本算一件（项目级、全局级、随程序装的同一个规则），列出、
/// 取说明（`--help` 第一行）、执行三处一致；没有执行位也没有 `#!` 的仍然不算。目录放在 `TMPDIR` 下（模拟器上测试程序的
/// `CARGO_MANIFEST_DIR` 是电脑上的路径，写不进）。
#[cfg(target_os = "android")]
#[test]
fn on_android_a_hash_bang_script_without_the_exec_bit_is_a_tool() {
    let root = std::env::temp_dir().join(format!("lm2-ad110-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut d = dirs(&root);
    script(&d.project.join("行数"), "echo 数行数📏 \"$@\"", 0o660);
    script(&d.global.join("全局"), "echo 全局😀", 0o644);
    script(&d.global.join("exec"), "echo 有执行位", 0o755);
    let bundled = root.join("b");
    script(&bundled.join("web"), "echo 联网🌐", 0o640);
    d.bundled = Some(bundled.clone());
    d.on = bundled_names(&bundled);
    for (name, text) in [("plain", "echo 没有井号叹号😀\n"), ("中文", "你好🙂\n")] {
        let path = d.project.join(name);
        std::fs::write(&path, text).expect("写得进");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o660)).expect("改得了");
    }
    assert_eq!(d.on, ["web"]);
    let all = scan(&d);
    assert_eq!(
        names(&all),
        [
            ("exec", false),
            ("web", false),
            ("全局", false),
            ("行数", true)
        ]
    );
    let paths: Vec<&Path> = all.iter().map(|t| t.path.as_path()).collect();
    let helps = help::all(&paths, &root.join("cache"));
    let firsts: Vec<&str> = helps
        .iter()
        .map(|h| help::first_line(h.as_deref().unwrap_or_default()))
        .collect();
    assert_eq!(firsts, ["有执行位", "联网🌐", "全局😀", "数行数📏 --help"]);
    let out = command(&all[3].path)
        .arg("参数🙂")
        .output()
        .expect("起得来");
    assert_eq!(
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).as_ref()
        ),
        (Some(0), "数行数📏 参数🙂\n")
    );
    let _ = std::fs::remove_dir_all(&root);
}
