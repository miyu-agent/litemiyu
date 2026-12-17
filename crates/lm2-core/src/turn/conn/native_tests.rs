//! 交给模型的原生工具只有三件（CT-3）：全部功能、自己定义的预设、普通子代理的请求里只有 `shell`、`view`、`schedule_wakeup`
//! （照各自开着的），无功能的一件都没有；别的工具在「允许用的」那一份里（只经命令用），预设关掉的、子代理裁掉的不在。

use std::path::{Path, PathBuf};

use crate::presets::{Chosen, Pin};
use crate::setup::{Model, Paths};
use crate::turn::Conn;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/native"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// 能收图片的模型（CT-7c 起看不了图、也没配转述的模型的会话不给 `view`，`view_tests.rs`）。
fn conn(root: &Path) -> Conn {
    let model = Model {
        provider: "p".into(),
        name: "m".into(),
        base_url: "http://127.0.0.1:9".into(),
        inputs: Some(vec!["text".into(), "image".into()]),
        ..Model::default()
    };
    Conn::new(&Paths::under(root), &model).expect("备得好")
}

/// 工具说明数组里的名字，照先后。
fn names(tools: &str) -> Vec<String> {
    let mut out = Vec::new();
    lm2_json::raw::elements(tools.as_bytes(), &mut |raw| {
        let text = std::str::from_utf8(raw).unwrap_or_default();
        out.push(crate::presets::name_of(text).unwrap_or_default().to_owned());
        Ok(())
    })
    .expect("读得懂");
    out
}

#[test]
fn the_request_carries_only_shell_view_and_schedule_wakeup() {
    let root = scratch("three");
    // 全部功能：三件都有，别的都在允许用的那一份里。
    let full = conn(&root);
    let (_, request) = full.ends_for_tests();
    assert_eq!(names(&request), ["schedule_wakeup", "shell", "view"]);
    for name in [
        "jobs",
        "history",
        "sessions",
        "send_message",
        "session_usage",
        "subagent",
    ] {
        assert!(full.lists(name) && !full.offered(name), "{name}");
    }
    // 自己定义的：名单外关着、只开 `shell`、`view` 和 `jobs`。
    let mut custom = conn(&root);
    let features = [("view", true), ("jobs", true), ("shell", true)]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
    custom.set_preset(Chosen::Custom(Pin {
        name: "自己的😀".into(),
        unlisted: false,
        features,
    }));
    let (_, request) = custom.ends_for_tests();
    assert_eq!(names(&request), ["shell", "view"]);
    assert!(custom.lists("jobs") && !custom.lists("history") && !custom.lists("schedule_wakeup"));
    // 名单外关着、没写 `shell` 的照旧没有 shell（2026-12-14 项目主人定：`shell` 同别的功能照 `unlisted`）。
    let mut quiet = conn(&root);
    quiet.set_preset(Chosen::Custom(Pin {
        name: "q".into(),
        unlisted: false,
        features: [("view".to_owned(), true)].into_iter().collect(),
    }));
    let (_, request) = quiet.ends_for_tests();
    assert_eq!(names(&request), ["view"]);
    // 普通子代理：CT-4c（2026-12-14 项目主人改主意）起有 `schedule_wakeup`，列会话的 `sessions` 裁掉了。
    let mut child = conn(&root);
    crate::agents::as_child(&mut child, 1);
    let (_, request) = child.ends_for_tests();
    assert_eq!(names(&request), ["schedule_wakeup", "shell", "view"]);
    assert!(!child.lists("sessions") && child.lists("jobs") && child.lists("subagent"));
    // fork 的子代理（决定 3，2026-12-14；CT-4c 起不再去掉 `schedule_wakeup`）：照父会话一字不变；照编号重开的也一样。
    let mut fork = conn(&root);
    crate::agents::as_fork(&mut fork);
    let (_, request) = fork.ends_for_tests();
    assert_eq!(names(&request), ["schedule_wakeup", "shell", "view"]);
    assert!(fork.lists("sessions") && fork.lists("subagent") && fork.venue().is_none());
    let mut reopened = conn(&root);
    let meta = crate::store::Meta {
        parent: "父".into(),
        fork: Some(3),
        depth: 1,
        ..crate::store::Meta::default()
    };
    crate::agents::as_kid(&mut reopened, &meta);
    assert_eq!(
        names(&reopened.ends_for_tests().1),
        ["schedule_wakeup", "shell", "view"]
    );
    // 无功能：一件都没有，请求里不写 `tools`。
    let mut bare = conn(&root);
    bare.set_preset(Chosen::Bare);
    let (_, request) = bare.ends_for_tests();
    assert_eq!(request, "[]");
    assert!(!bare.lists("jobs") && !bare.offered("shell"));
    let _ = std::fs::remove_dir_all(root);
}

/// CT-3b：`apply_patch` 只做成命令，开关照预设里它自己的键；旧配置里管改文件的 `edit` 读成它（两个都写了的照新的），`read`、
/// `write`、`ask_user` 的键不再管什么。
#[test]
fn apply_patch_has_its_own_switch_and_the_old_edit_switch_counts_for_it() {
    let root = scratch("patch-switch");
    let pin = |features: &[(&str, bool)], unlisted: bool| {
        let mut features: std::collections::BTreeMap<String, bool> = features
            .iter()
            .map(|(k, v)| ((*k).to_owned(), *v))
            .collect();
        crate::presets::renamed(&mut features);
        Chosen::Custom(Pin {
            name: "x".into(),
            unlisted,
            features,
        })
    };
    let allows = |preset: Chosen| {
        let mut c = conn(&root);
        c.set_preset(preset);
        crate::turn::inner::allows(&c, "apply_patch")
    };
    assert!(
        !allows(pin(&[("shell", true), ("apply_patch", false)], true)),
        "自己的开关关了"
    );
    assert!(
        allows(pin(&[("shell", true), ("apply_patch", true)], false)),
        "自己的开关开着"
    );
    assert!(
        !allows(pin(&[("shell", true), ("edit", false)], true)),
        "旧的 edit 关了照它"
    );
    assert!(
        allows(pin(&[("shell", true), ("edit", true)], false)),
        "旧的 edit 开着照它"
    );
    assert!(
        allows(pin(
            &[("shell", true), ("edit", false), ("apply_patch", true)],
            false
        )),
        "两个都写了的照新的"
    );
    assert!(
        allows(pin(
            &[
                ("shell", true),
                ("read", false),
                ("write", false),
                ("ask_user", false)
            ],
            true
        )),
        "read、write、ask_user 的键不管 apply_patch"
    );
    let _ = std::fs::remove_dir_all(root);
}
