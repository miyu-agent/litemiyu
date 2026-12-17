//! 会话当中换预设（2026-11-30，[`Conn::switch_preset`]）：换过去以后系统提示、工具清单和一开始就用它开的会话逐字节一样；换回全部
//! 功能的和从没换过的一样。系统提示只有提示词（SY-1），用户身份是回合开始带的事实。

use std::path::{Path, PathBuf};

use crate::presets::{Chosen, Pin};
use crate::setup::{Model, Paths};
use crate::turn::Conn;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/switch"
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

/// 一张自己定义的预设：名单外关着，开着 `on` 那几项，关着 `off` 那几项。
fn pin(name: &str, on: &[&str], off: &[&str]) -> Chosen {
    let mut features: std::collections::BTreeMap<String, bool> = std::collections::BTreeMap::new();
    for id in on {
        features.insert((*id).to_owned(), true);
    }
    for id in off {
        features.insert((*id).to_owned(), false);
    }
    Chosen::Custom(Pin {
        name: name.to_owned(),
        unlisted: false,
        features,
    })
}

#[test]
fn a_switched_session_asks_exactly_like_one_opened_with_that_preset() {
    let root = scratch("same");
    let paths = Paths::under(&root);
    let file = paths.config_file();
    std::fs::create_dir_all(file.parent().expect("有上一层")).expect("建得了");
    std::fs::write(&file, "[profile]\nname = \"小林 😀\"\n").expect("写得进");
    std::fs::write(paths.config.join("prompt.md"), "人格。写中文😀\n").expect("写得进");
    let quiet = pin(
        "安静😀",
        &["read"],
        &["env-profile", "env-machine", "env-harness"],
    );
    let reading = pin("只读😀", &["read", "shell"], &[]);
    for preset in [Chosen::Bare, quiet.clone(), reading.clone(), Chosen::Full] {
        let mut opened = conn(&root);
        if preset != Chosen::Full {
            opened.set_preset(preset.clone());
        }
        // 先换到一个关了用户身份的，再换过来：用户身份照这时的配置读回来。
        let mut moved = conn(&root);
        moved.switch_preset(quiet.clone());
        moved.switch_preset(preset.clone());
        assert_eq!(
            moved.ends_for_tests(),
            opened.ends_for_tests(),
            "{preset:?}"
        );
        assert_eq!(moved.preset(), &preset);
    }
    // 换走再换回全部功能：和从没换过的一样。
    let plain = conn(&root).ends_for_tests();
    let mut round = conn(&root);
    round.switch_preset(Chosen::Bare);
    assert_eq!(round.ends_for_tests().1, "[]", "无功能一件工具都没有");
    round.switch_preset(reading);
    round.switch_preset(Chosen::Full);
    assert_eq!(round.ends_for_tests(), plain);
    // SY-1：用户身份是回合开始带的事实，不进系统提示。
    assert_eq!(plain.0, "人格。写中文😀", "全部功能的系统提示也只有提示词");
    let _ = std::fs::remove_dir_all(root);
}
