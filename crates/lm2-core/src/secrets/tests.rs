//! 密钥文件：名字的写法（照 litemiyu `02f0b081` 的 `config/secret/tests.rs`）；写错的一行不收；存一个只加一行、撞了名字接
//! `-2`、文件 0600；报错、`Debug` 里没有密钥。

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::*;

/// 一眼看得出是假的 key。
const FAKE: &str = "sk-FAKE-KEY-FOR-TESTS-0001";
const FAKE_2: &str = "sk-FAKE-KEY-FOR-TESTS-0002";

#[test]
fn names_follow_the_name_rules() {
    for good in ["deepseek", "bigmodel-2", "a", "a_b-c9", &"a".repeat(64)] {
        assert!(valid_name(good), "{good}");
    }
    for bad in [
        "",
        "Deepseek",
        "2deepseek",
        "-a",
        "_a",
        "deep seek",
        "深度",
        "a.b",
        &"a".repeat(65),
    ] {
        assert!(!valid_name(bad), "{bad}");
    }
}

#[test]
fn a_file_is_read_line_by_line_and_never_shown() {
    let stored = parse(&format!(
        "# 手写的\ndeepseek = \"  {FAKE}\\n\"\nBad = \"x\"\nempty = \"  \"\nnumber = 3\n[table]\nx = \"y\"\n"
    ))
    .unwrap();
    assert_eq!(stored.get("deepseek"), Some(FAKE), "去掉前后空白");
    assert_eq!(stored.names().len(), 1, "写错的几行不收：{stored:?}");
    assert!(!format!("{stored:?}").contains(FAKE));
    let broken = parse(&format!("deepseek = \"{FAKE}")).unwrap_err();
    assert!(matches!(broken, Error::Broken(Some(1))));
    assert!(!broken.to_string().contains(FAKE), "报的话里没有原文");
}

#[test]
fn storing_adds_a_line_picks_a_free_name_and_keeps_the_file_private() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/lm2-test")
        .join(format!("secrets-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let paths = Paths::under(&root);
    assert_eq!(store(&paths, "deepseek", FAKE).unwrap(), "deepseek");
    let file = paths.secrets_file();
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        format!("deepseek = \"{FAKE}\"\n")
    );
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let before = format!("# 我的密钥\ndeepseek = \"{FAKE}\" # 旧的\n");
    std::fs::write(&file, &before).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(store(&paths, "deepseek", FAKE_2).unwrap(), "deepseek-2");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        format!("{before}deepseek-2 = \"{FAKE_2}\"\n"),
        "只多出一行"
    );
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600,
        "写一次收回 0600"
    );
    assert_eq!(get(&paths, "deepseek-2").as_deref(), Some(FAKE_2));
    assert!(matches!(store(&paths, "Bad", FAKE), Err(Error::BadName)));
    std::fs::write(&file, format!("deepseek = \"{FAKE}")).unwrap();
    let broken = store(&paths, "other", FAKE_2).unwrap_err();
    assert!(!broken.to_string().contains(FAKE));
    assert!(!format!("{broken:?}").contains(FAKE));
    assert_eq!(
        free_name("a", |name| name == "a" || name == "a-2").as_deref(),
        Some("a-3")
    );
    assert_eq!(free_name(&"a".repeat(64), |_| true), None);
    let _ = std::fs::remove_dir_all(&root);
}
