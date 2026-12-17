//! 预设里的「记忆」开关（2026-11-30，[`super::MEMORY`]）：没写的开着（`unlisted = "off"` 的也是）；写了 `false` 的关着；这一步以前
//! 「注入环境信息」里「记忆的索引」的旧键 `env-memory` 读进来当成它，两个都写了的照新的；会话的 `meta.json` 里记着旧键的也一样。

use super::{BARE, Chosen, Fact, MEMORY, OLD_MEMORY, Pin, listed};

fn doc(text: &str) -> crate::toml::Doc {
    crate::toml::parse(text).expect("写法对")
}

fn only(text: &str) -> Pin {
    let (_, mut custom) = listed(&doc(text));
    assert_eq!(custom.len(), 1, "{custom:?}");
    custom.remove(0)
}

#[test]
fn memory_is_on_unless_switched_off_and_the_old_key_reads_as_the_new_one() {
    assert!(Chosen::Full.remembers());
    assert!(!Chosen::Bare.remembers());
    // 没写：开着，`unlisted = "off"` 的也是（这一步以前的预设照旧有记忆）。
    let quiet = only("[presets.\"只读😀\"]\nunlisted = \"off\"\nfeatures.read = true\n");
    assert!(quiet.remembers() && !quiet.on("shell"));
    // CT-3（2026-12-14 项目主人定）：`shell` 同别的功能照 `unlisted`：`unlisted = "off"` 没写的没有 shell（上面那一个）；
    // `unlisted = "on"` 没写的有；写了 `false` 的没有。（没写 `unlisted` 的整个预设不算，`presets.rs` 的测试。）
    assert!(only("[presets.x]\nunlisted = \"on\"\nfeatures.read = true\n").on("shell"));
    let no_shell = only("[presets.x]\nunlisted = \"on\"\nfeatures.shell = false\n");
    assert!(!no_shell.on("shell"));
    // 新的键。
    let off = only("[presets.x]\nunlisted = \"on\"\nfeatures.memory = false\n");
    assert!(!off.remembers());
    assert!(
        Fact::ALL.into_iter().all(|f| off.tells(f)),
        "环境信息照旧全注入"
    );
    // 旧的键（PS-1 落盘的写法：`[presets.<名字>.features]` 里的 `env-memory = false`）：当成「记忆」关着，名单里换成新的键。
    let old = only("[presets.x]\nunlisted = \"on\"\n\n[presets.x.features]\nenv-memory = false\n");
    assert!(!old.remembers());
    assert_eq!(old.features.get(MEMORY), Some(&false));
    assert!(!old.features.contains_key(OLD_MEMORY), "{old:?}");
    assert!(Fact::ALL.into_iter().all(|f| old.tells(f)));
    // 旧的写了开着：同没写。
    assert!(only("[presets.x]\nunlisted = \"off\"\nfeatures.env-memory = true\n").remembers());
    // 两个都写了：照新的。
    let both = only(
        "[presets.x]\nunlisted = \"on\"\nfeatures.env-memory = false\nfeatures.memory = true\n",
    );
    assert!(both.remembers());
    assert_eq!(both.features.len(), 1, "{both:?}");
    for fact in Fact::ALL {
        assert_ne!(fact.key(), MEMORY);
        assert_ne!(fact.key(), OLD_MEMORY);
    }
    assert_eq!(Fact::of_key(OLD_MEMORY), None, "旧的键不再是环境信息");
}

/// 会话的 `meta.json` 里记着旧键的（2026-11-28 到这一步之间开的会话）：读回来当成「记忆」关着，再写照新的键。
#[test]
fn a_session_pinned_with_the_old_key_reads_memory_off_and_writes_the_new_key() {
    let read = |json: &str| {
        let mut back = None;
        let mut src = json.as_bytes();
        lm2_json::Reader::new(&mut src)
            .object(&mut |k, r| match k {
                "preset" => Chosen::read(r).map(|c| back = Some(c)),
                _ => r.skip(),
            })
            .unwrap();
        back.expect("有预设")
    };
    let old = read(
        r#"{"preset":{"name":"记事😀","unlisted":true,"features":{"env-memory":false,"env-time":false}}}"#,
    );
    assert!(!old.remembers() && !old.tells(Fact::Time) && old.tells(Fact::Model));
    let mut out = Vec::new();
    {
        let mut w = lm2_json::Writer::new(&mut out);
        w.begin_object().unwrap();
        old.write(&mut w).unwrap();
        w.end_object().unwrap();
    }
    let text = String::from_utf8(out).unwrap();
    assert!(
        text.contains(r#""memory":false"#) && !text.contains(OLD_MEMORY),
        "{text}"
    );
    assert_eq!(read(&text), old, "再读回来一样");
    let bare = read(&format!(r#"{{"preset":{{"name":"{BARE}"}}}}"#));
    assert!(!bare.remembers());
}
