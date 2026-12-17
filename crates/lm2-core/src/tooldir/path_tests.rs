//! `LITEMIYU_TOOL_PATH`（CT-27）：拆法（绝对路径、空项、相对路径、重复、带空格和中文）和扫的先后（项目级、变量里的照书写顺序、
//! 全局级、随程序装的），同一个目录只扫一次、照先出现的那一级算。拆的函数收值当参数，不碰这个进程的环境。

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::tests::{scratch, script};
use super::*;

fn dirs(root: &Path, extra: &[PathBuf]) -> Dirs {
    Dirs {
        project: root.join("p"),
        global: root.join("g"),
        extra: extra.to_vec(),
        bundled: None,
        on: Vec::new(),
    }
}

/// 名字、在哪个文件。
fn found(d: &Dirs) -> Vec<(String, PathBuf)> {
    scan(d).into_iter().map(|t| (t.name, t.path)).collect()
}

/// 只留绝对路径，照书写的先后；空项、相对路径（`.`、`tools`、`./x`）跳过；重复的留着（扫的时候只扫一次）；带空格、中文的照原样。
#[test]
fn the_value_splits_into_absolute_directories_in_order() {
    let got = path_dirs(Some(OsStr::new(
        "/opt/我的 工具::tools:.:./x:/srv/tools/:/opt/我的 工具:",
    )));
    assert_eq!(
        got,
        [
            PathBuf::from("/opt/我的 工具"),
            PathBuf::from("/srv/tools/"),
            PathBuf::from("/opt/我的 工具"),
        ]
    );
    assert!(path_dirs(None).is_empty());
    assert!(path_dirs(Some(OsStr::new(""))).is_empty());
    assert!(path_dirs(Some(OsStr::new(":::"))).is_empty());
    assert!(path_dirs(Some(OsStr::new("relative/only"))).is_empty());
    // 带换行的一项（`Op::Dirs` 一行一项交不过去）跳过，别的照留。
    assert_eq!(
        path_dirs(Some(OsStr::new("/a\nb:/c"))),
        [PathBuf::from("/c")]
    );
}

/// 同名的先后：项目级、变量里的照书写顺序、全局级、随程序装的；各级独有的都在。
#[test]
fn the_tool_path_sits_between_the_project_and_the_global_level() {
    let root = scratch("path-order");
    let (a, b) = (root.join("变量 目录 甲"), root.join("乙"));
    let mut d = dirs(&root, &[a.clone(), b.clone()]);
    let bundled = root.join("bundled");
    d.bundled = Some(bundled.clone());
    d.on = vec!["四级".to_owned(), "随装".to_owned()];
    for (dir, names) in [
        (&d.project, &["四级", "项目"][..]),
        (&a, &["四级", "三级", "甲"][..]),
        (&b, &["四级", "三级", "二级", "乙"][..]),
        (&d.global, &["四级", "三级", "二级", "一级", "全局"][..]),
        (&bundled, &["四级", "三级", "二级", "一级", "随装"][..]),
    ] {
        for name in names {
            script(&dir.join(name), "echo", 0o755);
        }
    }
    let got = found(&d);
    let want = [
        ("一级", d.global.join("一级")),
        ("三级", a.join("三级")),
        ("乙", b.join("乙")),
        ("二级", b.join("二级")),
        ("全局", d.global.join("全局")),
        ("四级", d.project.join("四级")),
        ("甲", a.join("甲")),
        ("随装", bundled.join("随装")),
        ("项目", d.project.join("项目")),
    ]
    .map(|(n, p)| (n.to_owned(), p));
    assert_eq!(got, want);
    // 变量那一级的不算项目级、不算随程序装的。
    let tools = scan(&d);
    let jia = tools.iter().find(|t| t.name == "甲").expect("有");
    assert!(!jia.project && !jia.bundled);
    // 随程序装的被前面几级盖住的照旧另交回。
    let (_, covered) = scan_all(&d);
    assert_eq!(covered.len(), 1);
    assert_eq!(covered[0].path, bundled.join("四级"));
    let _ = std::fs::remove_dir_all(&root);
}

/// 不存在的、不是目录的、读不了的安静跳过，别的照常。
#[test]
fn missing_and_unreadable_directories_are_skipped() {
    use std::os::unix::fs::PermissionsExt;
    let root = scratch("path-missing");
    let file = root.join("一个文件");
    std::fs::write(&file, "x").expect("写得进");
    let locked = root.join("锁着");
    script(&locked.join("锁里"), "echo", 0o755);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).expect("改得了");
    let ok = root.join("好的");
    script(&ok.join("好"), "echo", 0o755);
    let d = dirs(
        &root,
        &[root.join("没有"), file, locked.clone(), ok.clone()],
    );
    let got = found(&d);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).expect("改得回");
    // 以 root 跑的测试读得了 0 权限的目录：那样「锁里」也在，只核对「好」在、没有报错。
    assert!(got.contains(&("好".to_owned(), ok.join("好"))), "{got:?}");
    assert!(got.len() <= 2, "{got:?}");
    let _ = std::fs::remove_dir_all(&root);
}

/// 同一个目录只扫一次，照先出现的那一级算：变量里写了两遍的、和全局级相同的（经符号链接也算）、和项目级相同的。
#[test]
fn the_same_directory_is_scanned_once_at_its_first_level() {
    let root = scratch("path-same");
    let mut d = dirs(&root, &[]);
    script(&d.project.join("项目的"), "echo", 0o755);
    script(&d.global.join("全局的"), "echo", 0o755);
    let link = root.join("指向全局");
    std::os::unix::fs::symlink(&d.global, &link).expect("建得了链接");
    // 和全局级是同一个目录（经符号链接）：照变量那一级算，文件的位置照变量里的写法。
    d.extra = vec![link.clone(), link.clone()];
    let tools = scan(&d);
    assert_eq!(tools.len(), 2, "{tools:?}");
    let g = tools.iter().find(|t| t.name == "全局的").expect("有");
    assert_eq!(g.path, link.join("全局的"));
    // 和项目级是同一个目录：照项目级算。
    d.extra = vec![d.project.clone(), root.join("p/../p")];
    let tools = scan(&d);
    let p = tools.iter().find(|t| t.name == "项目的").expect("有");
    assert!(p.project);
    assert_eq!(p.path, d.project.join("项目的"));
    assert_eq!(tools.len(), 2, "{tools:?}");
    // 变量里写了随程序装的目录：照变量那一级算，里面的不看开关都在，随程序装的那一级不再扫（没有被盖住的另交回）。
    let bundled = root.join("bundled");
    script(&bundled.join("web"), "echo", 0o755);
    d.bundled = Some(bundled.clone());
    d.on = Vec::new();
    d.extra = vec![bundled.clone()];
    let (all, covered) = scan_all(&d);
    let web = all.iter().find(|t| t.name == "web").expect("有");
    assert!(!web.bundled);
    assert!(covered.is_empty(), "{covered:?}");
    let _ = std::fs::remove_dir_all(&root);
}

/// 增删的比较照位置认：一件从变量里的目录挪到全局级，报一次没了、一次加了；位置是那个文件。
#[test]
fn a_tool_moving_between_levels_is_told_with_its_path() {
    let root = scratch("path-seen");
    let a = root.join("甲 目录");
    let d = dirs(&root, std::slice::from_ref(&a));
    script(&a.join("挪"), "echo", 0o755);
    let mut seen = Seen::default();
    assert!(seen.again(&d).is_empty());
    std::fs::create_dir_all(&d.global).expect("建得了");
    std::fs::rename(a.join("挪"), d.global.join("挪")).expect("挪得了");
    assert_eq!(
        seen.again(&d),
        [
            ("挪".to_owned(), false, false, a.join("挪")),
            ("挪".to_owned(), false, true, d.global.join("挪")),
        ]
    );
    let _ = std::fs::remove_dir_all(&root);
}
