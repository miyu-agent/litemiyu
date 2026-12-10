//! 文件工具怎么碰文件：换真实的位置、自己的数据目录不让碰（照 litemiyu `tests/fs/resolve.rs`、`session/guard/tests.rs` 的情形写，
//! 2026-11-27 帮手三十九）。打开、整体换掉的测试在 `nofollow/tests.rs`、`replace/tests.rs`。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::*;

/// 一个用完就删的临时目录，换成了真实的位置。放在 `target/lm2-test/` 下（同这个 crate 别的测试），里面先放一个指向不存在的
/// 地方的 `.git` 文件：`target/` 在仓库里面，git 找到它就停下，认不到外面真的仓库（同伪终端测试的 `Scratch::new`）。链接只在
/// 这里面造、只指这里面的东西。
pub(crate) struct Scratch(pub(crate) PathBuf);

impl Scratch {
    pub(crate) fn new(name: &str) -> Scratch {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/lm2-test")
            .join(format!("fs-{name}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(".git"), "gitdir: /nonexistent/lm2-fs-tests\n").unwrap();
        Scratch(fs::canonicalize(dir).unwrap())
    }

    /// 目录里有些什么（不算那个 `.git`），照名字排。
    pub(crate) fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name != ".git")
            .collect();
        names.sort();
        names
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn relative_tilde_and_missing_paths_resolve_like_the_old_program() {
    let s = Scratch::new("resolve");
    let (work, home) = (s.0.join("work"), s.0.join("home"));
    fs::create_dir_all(work.join("src")).unwrap();
    fs::create_dir_all(&home).unwrap();
    assert_eq!(
        resolve(&work, None, "src/a.rs").unwrap(),
        work.join("src/a.rs")
    );
    assert_eq!(
        resolve(&work, None, "./src/../src/a.rs").unwrap(),
        work.join("src/a.rs")
    );
    assert_eq!(
        resolve(&work, Some(&home), "~/n.txt").unwrap(),
        home.join("n.txt")
    );
    assert_eq!(
        resolve(&work, Some(&home), "~//n.txt").unwrap(),
        home.join("n.txt")
    );
    assert_eq!(resolve(&work, Some(&home), "~").unwrap(), home);
    assert!(matches!(
        resolve(&work, None, "~/n.txt"),
        Err(ResolveError::NoHome)
    ));
    assert_eq!(
        resolve(&work, Some(&home), "~alice").unwrap(),
        work.join("~alice")
    );
    assert!(matches!(
        resolve(&work, None, "new/../x"),
        Err(ResolveError::ParentOfMissing)
    ));
    // 链接照它指的地方算；指向不存在处的链接不认。
    std::os::unix::fs::symlink(&home, work.join("to-home")).unwrap();
    assert_eq!(
        resolve(&work, None, "to-home/n.txt").unwrap(),
        home.join("n.txt")
    );
    std::os::unix::fs::symlink(s.0.join("nowhere"), work.join("dangling")).unwrap();
    assert!(matches!(
        resolve(&work, None, "dangling/x"),
        Err(ResolveError::DanglingLink)
    ));
}

fn paths_under(root: &Path) -> crate::setup::Paths {
    crate::setup::Paths {
        config: root.join("config"),
        data: root.join("data"),
        cache: root.join("cache"),
        state: root.join("state"),
    }
}

/// 同旧程序 `the_own_data_is_refused_but_memory_is_not`、`the_skills_folder_is_open_and_the_shipped_skills_are_read_only`：
/// 自己的四处不让碰，记忆、人放技能的文件夹能读能写，自带技能写出来的那一处只许读；目录还没建、上级是链接的照样拦。
#[test]
fn the_own_data_is_refused_but_memory_and_skills_are_not() {
    let s = Scratch::new("own");
    let real_root = s.0.join("real");
    fs::create_dir_all(&real_root).unwrap();
    std::os::unix::fs::symlink(&real_root, s.0.join("via")).unwrap();
    // 数据目录照经过链接的写法给，都还没建。
    let own = Own::of(&paths_under(&s.0.join("via")));
    let at = |rel: &str| real_root.join(rel);
    assert!(forbidden(&own, &at("config/config.toml"), false));
    assert!(forbidden(&own, &at("data/sessions/x/log.jsonl"), true));
    assert!(forbidden(&own, &at("state"), false));
    assert!(!forbidden(&own, &at("data/memory/MEMORY.md"), true));
    assert!(!forbidden(&own, &at("config/skills/mine/SKILL.md"), true));
    assert!(!forbidden(
        &own,
        &at("cache/skills/skill-creator/SKILL.md"),
        false
    ));
    assert!(forbidden(
        &own,
        &at("cache/skills/skill-creator/SKILL.md"),
        true
    ));
    assert!(forbidden(&own, &at("cache/models/models-dev.json"), false));
    assert!(!forbidden(&own, &s.0.join("elsewhere.txt"), true));
    // 照字面一段一段比：名字只是前缀相同的不算在里面。
    assert!(!forbidden(&own, &at("configs/x"), true));
}

/// 预设关了记忆的（2026-11-30，[`Own::without_memory`]）：记忆的文件夹读、写都同数据目录里别的地方一样拦，经过链接给的、
/// 还没建的也是；人放技能的文件夹、自带技能那一处照旧，数据目录以外的照旧。
#[test]
fn without_memory_the_memory_folder_is_refused_like_the_rest_of_the_data() {
    let s = Scratch::new("own-forgetting");
    let real_root = s.0.join("real");
    fs::create_dir_all(&real_root).unwrap();
    std::os::unix::fs::symlink(&real_root, s.0.join("via")).unwrap();
    let own = Own::of(&paths_under(&s.0.join("via"))).without_memory();
    let at = |rel: &str| real_root.join(rel);
    for write in [false, true] {
        assert!(forbidden(&own, &at("data/memory/MEMORY.md"), write));
        assert!(forbidden(&own, &at("data/memory/偏好😀.md"), write));
        assert!(forbidden(&own, &at("data/memory"), write));
    }
    assert!(!forbidden(&own, &at("config/skills/mine/SKILL.md"), true));
    assert!(!forbidden(
        &own,
        &at("cache/skills/skill-creator/SKILL.md"),
        false
    ));
    assert!(!forbidden(&own, &s.0.join("memory/MEMORY.md"), true));
    // 开着的照旧放开。
    let open = Own::of(&paths_under(&s.0.join("via")));
    assert!(!forbidden(&open, &at("data/memory/偏好😀.md"), true));
}
