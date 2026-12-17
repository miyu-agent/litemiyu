//! 项目根和键（PM-1）。

use std::path::{Path, PathBuf};

use super::{NAME_BYTES, key, memory_folder, root, stamp, within};

/// 测试用的目录：`target/lm2-test/project/<名>`，建之前清掉。
fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/project"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::canonicalize(&dir).unwrap()
}

/// 键的最后一段（`-` 前面）和指纹（后面 16 位）。
fn split(key: &str) -> (&str, &str) {
    let (name, hash) = key.split_at(key.len() - 17);
    assert_eq!(&hash[..1], "-", "{key}");
    (name, &hash[1..])
}

#[test]
fn keys_of_paths_that_differ_only_in_where_the_dash_is_differ() {
    let one = key(Path::new("/x/a-b/c"));
    let two = key(Path::new("/x/a/b-c"));
    assert_ne!(one, two);
    assert_eq!(split(&one).0, "c");
    assert_eq!(split(&two).0, "b-c");
    assert!(
        split(&one)
            .1
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    );
}

#[test]
fn a_long_chinese_name_ending_in_an_emoji_fits_a_file_name() {
    let last = format!("{}😀", "很长的中文项目名字".repeat(20));
    let path = PathBuf::from("/家/某人").join(&last);
    let key = key(&path);
    let (name, _) = split(&key);
    assert!(name.len() <= NAME_BYTES, "{name}");
    assert!(last.starts_with(name), "按字符边界截：{name}");
    assert!(key.len() <= 255, "{}", key.len());
    // 表情在结尾、放得下的照留；别的符号换成 `_`。
    assert_eq!(split(&super::key(Path::new("/家/项目 😀"))).0, "项目_😀");
    assert_eq!(
        split(&super::key(Path::new("/w/a.b_c-d e$f"))).0,
        "a.b_c-d_e_f"
    );
    assert_eq!(split(&super::key(Path::new("/"))).0, "_");
}

#[test]
fn a_project_reached_through_a_link_has_the_same_key() {
    let s = scratch("link");
    let real = s.join("真的项目😀");
    std::fs::create_dir_all(real.join("src")).unwrap();
    std::fs::create_dir(real.join(".git")).unwrap();
    std::os::unix::fs::symlink(&real, s.join("链接")).unwrap();
    assert_eq!(root(&s.join("链接/src")), real);
    assert_eq!(key(&root(&s.join("链接/src"))), key(&root(&real)));
    let _ = std::fs::remove_dir_all(s);
}

#[test]
fn the_root_is_the_nearest_level_with_a_git_directory() {
    let s = scratch("dir");
    std::fs::create_dir_all(s.join("repo/.git")).unwrap();
    std::fs::create_dir_all(s.join("repo/a/b")).unwrap();
    assert_eq!(root(&s.join("repo/a/b")), s.join("repo"));
    assert_eq!(root(&s.join("repo")), s.join("repo"));
    let _ = std::fs::remove_dir_all(s);
}

#[test]
fn a_git_file_of_a_worktree_marks_the_root_too() {
    let s = scratch("file");
    std::fs::create_dir_all(s.join("repo/.git")).unwrap();
    std::fs::create_dir_all(s.join("repo/wt/sub")).unwrap();
    std::fs::write(s.join("repo/wt/.git"), "gitdir: /nonexistent\n").unwrap();
    assert_eq!(root(&s.join("repo/wt/sub")), s.join("repo/wt"));
    let _ = std::fs::remove_dir_all(s);
}

/// 没有 `.git` 的：工作目录本身（Linux 上放在 `/proc` 下面，往上一路都没有 `.git`；macOS、BSD 没有 `/proc`，用 `/dev`，
/// 往上同样没有）。
#[test]
fn without_git_the_working_directory_is_the_root() {
    #[cfg(target_os = "linux")]
    let cwd = Path::new("/proc/self");
    #[cfg(not(target_os = "linux"))]
    let cwd = Path::new("/dev");
    let real = std::fs::canonicalize(cwd).unwrap();
    assert_eq!(root(cwd), real);
    assert_eq!(
        root(Path::new("/不存在的/目录")),
        Path::new("/不存在的/目录")
    );
}

#[test]
fn the_working_directory_given_as_a_link_is_resolved_first() {
    let s = scratch("cwd-link");
    std::fs::create_dir_all(s.join("plain/inner")).unwrap();
    std::os::unix::fs::symlink(s.join("plain/inner"), s.join("here")).unwrap();
    // 照链接的字面往上找，先碰到的是外面这个仓库的 `.git`；照真实路径往上，先碰到的是 `plain/.git`。
    std::fs::create_dir_all(s.join("plain/.git")).unwrap();
    assert_eq!(root(&s.join("here")), s.join("plain"));
    let _ = std::fs::remove_dir_all(s);
}

/// 一路没有 `.git` 的：最近一层带 `AGENTS.md` 或 `.litemiyu/` 的目录（`top` 限在测试的临时目录里，外面仓库的 `.git` 不算）。
#[test]
fn without_git_the_nearest_agents_md_or_litemiyu_folder_marks_the_root() {
    let s = scratch("marks");
    std::fs::create_dir_all(s.join("p/a/b")).unwrap();
    std::fs::write(s.join("p/AGENTS.md"), "规矩 😀\n").unwrap();
    assert_eq!(within(&s.join("p/a/b"), None, Some(&s)), s.join("p"));
    std::fs::create_dir_all(s.join("p/a/.litemiyu")).unwrap();
    assert_eq!(within(&s.join("p/a/b"), None, Some(&s)), s.join("p/a"));
    // `.litemiyu` 是文件的不算。
    std::fs::create_dir_all(s.join("q/r")).unwrap();
    std::fs::write(s.join("q/.litemiyu"), "").unwrap();
    assert_eq!(within(&s.join("q/r"), None, Some(&s)), s.join("q/r"));
    // 都没有的：工作目录本身。
    std::fs::create_dir_all(s.join("none/x")).unwrap();
    assert_eq!(within(&s.join("none/x"), None, Some(&s)), s.join("none/x"));
    let _ = std::fs::remove_dir_all(s);
}

/// 有 `.git` 的不看第二步：仓库里子目录的 `AGENTS.md` 不把仓库拆开。
#[test]
fn with_git_an_agents_md_below_does_not_split_the_repository() {
    let s = scratch("git-wins");
    std::fs::create_dir_all(s.join("repo/.git")).unwrap();
    std::fs::create_dir_all(s.join("repo/sub/.litemiyu")).unwrap();
    std::fs::write(s.join("repo/sub/AGENTS.md"), "子目录\n").unwrap();
    assert_eq!(within(&s.join("repo/sub"), None, Some(&s)), s.join("repo"));
    let _ = std::fs::remove_dir_all(s);
}

/// 家目录本身带 `AGENTS.md`、`.litemiyu/` 的不算项目根：家目录下没有标记的工作目录还是它自己。
#[test]
fn the_home_directory_itself_is_never_a_marked_root() {
    let s = scratch("home");
    let home = s.join("家");
    std::fs::create_dir_all(home.join("工作/深处")).unwrap();
    std::fs::create_dir_all(home.join(".litemiyu")).unwrap();
    std::fs::write(home.join("AGENTS.md"), "全局\n").unwrap();
    let cwd = home.join("工作/深处");
    assert_eq!(within(&cwd, Some(&home), Some(&s)), cwd);
    assert_eq!(within(&home, Some(&home), Some(&s)), home);
    // 家目录下面一层带标记的照常算。
    std::fs::write(home.join("工作/AGENTS.md"), "项目\n").unwrap();
    assert_eq!(within(&cwd, Some(&home), Some(&s)), home.join("工作"));
    let _ = std::fs::remove_dir_all(s);
}

#[test]
fn origin_is_written_once_the_folder_exists() {
    let s = scratch("origin");
    let (data, work) = (s.join("data"), s.join("work 😀"));
    std::fs::create_dir_all(work.join(".git")).unwrap();
    let (root, folder) = memory_folder(&data, &work);
    assert_eq!(root, work);
    assert_eq!(
        folder.parent().unwrap().parent().unwrap(),
        data.join("projects")
    );
    stamp(&data, &work);
    assert!(!folder.parent().unwrap().exists(), "没建文件夹的不写");
    std::fs::create_dir_all(&folder).unwrap();
    stamp(&data, &work);
    let origin = folder.parent().unwrap().join("origin");
    assert_eq!(
        std::fs::read_to_string(&origin).unwrap(),
        format!("{}\n", work.display())
    );
    let _ = std::fs::remove_dir_all(s);
}
