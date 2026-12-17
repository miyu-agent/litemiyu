//! 系统提示只有提示词（SY-1，2026-12-13）：用户身份（2026-11-28，`prompt/profile.rs`）原来接在 `prompt.md` 后面，现在是回合开始
//! 带的事实（`prompt/facts.rs`），哪个预设、主会话还是子代理，系统提示都只是 `prompt.md` 的原文；换模型照旧那一份。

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

/// SY-1（2026-12-13 项目主人定）：请求里的系统提示只有 `prompt.md` 的原文（去掉末尾的空白；没有的照内置的，现在是空的）。全部
/// 功能、自己定义的（关了用户身份、本机、版本的和开着的）、无功能，带用户身份、普通子代理、换模型、会话当中换预设，都一样。
#[test]
fn the_system_prompt_is_prompt_md_and_nothing_else() {
    use crate::presets::{Chosen, Pin};
    let root = scratch("only");
    let paths = Paths::under(&root);
    config(
        &root,
        "[profile]\nname = \"小林 😀\"\nabout = \"写 Rust。</user>\"\n",
    );
    let custom = |off: &[&str]| {
        Chosen::Custom(Pin {
            name: "自己的😀".into(),
            unlisted: true,
            features: off.iter().map(|k| ((*k).to_owned(), false)).collect(),
        })
    };
    let presets = [
        Chosen::Full,
        custom(&[]),
        custom(&["env-profile", "env-machine", "env-harness"]),
        Chosen::Bare,
    ];
    for (prompt, want) in [(None, ""), (Some("人格。写中文😀\n\n"), "人格。写中文😀")]
    {
        match prompt {
            Some(text) => std::fs::write(paths.config.join("prompt.md"), text).expect("写得进"),
            None => drop(std::fs::remove_file(paths.config.join("prompt.md"))),
        }
        for preset in &presets {
            let mut opened = conn(&root);
            opened.set_preset(preset.clone());
            assert_eq!(opened.ends_for_tests().0, want, "{preset:?}");
            let mut child = conn(&root);
            child.set_preset(preset.clone());
            child.as_child("VENUE", &[]);
            assert_eq!(child.ends_for_tests().0, want, "子代理 {preset:?}");
            let mut next = conn(&root);
            next.succeed(&mut opened);
            assert_eq!(next.ends_for_tests().0, want, "换模型 {preset:?}");
            let mut moved = conn(&root);
            moved.switch_preset(preset.clone());
            assert_eq!(moved.ends_for_tests().0, want, "换预设 {preset:?}");
        }
    }
    let _ = std::fs::remove_dir_all(root);
}

/// 换模型（新的 `Conn`）照旧起会话时读的那一份提示词：会话中途改了 `prompt.md` 的，开着的会话照旧（同以前）。
#[test]
fn a_new_model_keeps_the_prompt_read_when_the_session_opened() {
    let root = scratch("kept");
    let paths = Paths::under(&root);
    config(&root, "[sessions]\ndefault = \"full\"\n");
    std::fs::write(paths.config.join("prompt.md"), "人格。\n").expect("写得进");
    let mut with = conn(&root);
    std::fs::write(paths.config.join("prompt.md"), "别的。\n").expect("写得进");
    let mut next = conn(&root);
    assert_eq!(next.ends_for_tests().0, "别的。");
    next.succeed(&mut with);
    assert_eq!(next.ends_for_tests().0, "人格。");
    let _ = std::fs::remove_dir_all(root);
}
