//! 文件工具怎么碰文件：换真实的位置（照 litemiyu `tests/fs/resolve.rs`、`session/guard/tests.rs` 的情形写，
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
