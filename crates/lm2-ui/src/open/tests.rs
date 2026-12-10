use super::open;

#[test]
fn other_schemes_are_refused() {
    assert!(open("javascript:alert(1)").is_err());
    assert!(open("ssh://host").is_err());
}

/// 这个 crate 的目录（绝对路径），和从运行目录走到它的相对路径：测试不靠在哪儿跑（经 `cargo test` 是 crate 目录，直接起测试程序
/// 可能是仓库根或者别处；2026-11-30 帮手一百零四，原来写死 `Cargo.toml`、`src`，在仓库根直接跑时红）。
fn crate_dir() -> (std::path::PathBuf, std::path::PathBuf) {
    use std::path::{Component, Path, PathBuf};
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .canonicalize()
        .unwrap();
    let here = std::env::current_dir().unwrap().canonicalize().unwrap();
    let same = here
        .components()
        .zip(dir.components())
        .take_while(|(a, b)| a == b)
        .count();
    let mut relative: PathBuf = here
        .components()
        .skip(same)
        .map(|_| Component::ParentDir)
        .collect();
    relative.extend(dir.components().skip(same));
    if relative.as_os_str().is_empty() {
        relative.push(".");
    }
    (dir, relative)
}

#[test]
fn local_paths_that_exist_are_opened_as_files() {
    use super::{OpenError, target};
    let (dir, relative) = crate_dir();
    let here = std::env::current_dir().unwrap();
    let file = dir.join("Cargo.toml");
    assert_eq!(
        target(file.to_str().unwrap()).ok(),
        Some(file.display().to_string())
    );
    // 相对路径照运行目录认。
    let near = relative.join("Cargo.toml");
    assert_eq!(
        target(near.to_str().unwrap()).ok(),
        Some(here.join(&near).display().to_string())
    );
    assert_eq!(
        target(dir.join("src").to_str().unwrap()).ok(),
        Some(dir.join("src").display().to_string()),
        "目录也交出去（原来 `local` 那一条测的，2026-12-08 并进这里）"
    );
    assert_eq!(
        target("https://a.com").ok(),
        Some("https://a.com".to_string())
    );
    // 本机的文件不在了、不开的协议：分开说（附件的文件挪走、删了时要说清楚）。
    assert!(matches!(
        target("/没有/这个/文件.png"),
        Err(OpenError::Missing)
    ));
    assert!(matches!(target("mailto:a@b.c"), Err(OpenError::Scheme)));
}
