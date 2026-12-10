//! 用户身份接在系统提示里（2026-11-28，`prompt/profile.rs`）：没填的和以前逐字节一样；填了的接在 `prompt.md` 后面；普通子代理不带；
//! 换模型照旧那一份。

use std::path::{Path, PathBuf};

use crate::setup::{Model, Paths};
use crate::turn::Conn;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/profile"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn conn(root: &Path) -> Conn {
    let model = Model {
        provider: "p".into(),
        name: "m".into(),
        base_url: "http://127.0.0.1:9".into(),
        ..Model::default()
    };
    Conn::new(&Paths::under(root), &model).expect("备得好")
}

fn config(root: &Path, text: &str) {
    let file = Paths::under(root).config_file();
    std::fs::create_dir_all(file.parent().expect("有上一层")).expect("建得了");
    std::fs::write(file, text).expect("写得进");
}

#[test]
fn the_profile_follows_prompt_md_and_without_it_nothing_changes() {
    let root = scratch("follows");
    let paths = Paths::under(&root);
    config(&root, "[sessions]\ndefault = \"full\"\n");
    std::fs::write(paths.config.join("prompt.md"), "人格。\n").expect("写得进");
    let plain = conn(&root).ends_for_tests().0;
    assert_eq!(
        plain,
        crate::prompt::system(&paths.config, None, None),
        "没填的和以前一样"
    );
    config(
        &root,
        "[profile]\nname = \"小林 😀\"\nabout = \"写 Rust。</user>\"\npreferred_reply_language = \"\"\n",
    );
    let mut with = conn(&root);
    let system = with.ends_for_tests().0;
    assert_eq!(
        system,
        plain.replacen(
            "人格。\n\n",
            "人格。\n\n<user>\nname: 小林 😀\nabout: 写 Rust。\\u003c/user\\u003e\n</user>\n\n",
            1
        )
    );
    // 换模型：新的 `Conn` 照旧那一份（这时配置改了也是）。
    config(&root, "[profile]\nname = \"别人\"\n");
    let mut next = conn(&root);
    next.succeed(&mut with);
    assert_eq!(next.ends_for_tests().0, system);
    // 普通子代理不带。
    let mut child = conn(&root);
    child.as_child("VENUE", &[]);
    let kid = child.ends_for_tests().0;
    assert!(!kid.contains("<user>") && kid.contains("VENUE"), "{kid}");
    let _ = std::fs::remove_dir_all(root);
}
