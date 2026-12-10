//! 终端自己的几项（`tui.*`，照 Miyu 终端 `tui/package.toml`）换到界面上：按键模式、时间线、侧边栏、动画刷新间隔、明暗、铺底色、图标。
//! 启动时照 `config.toml` 写了的换（`startup.rs` 读），配置界面存了照读回的最终值当场换（`app/settings.rs`）；没写的照
//! `layout.json`、`timeline.json` 出厂的（和 Miyu 的出厂值一样；按键模式 2026-11-13 项目主人定出厂 Vim，引擎登记的出厂值已改，
//! `layout.json` 那一格归界面线改）。

use crate::compat::config::{ITEMS, Value};

use crate::config::Config;
use crate::theme::{self, Choice, Mode};

/// 照 `value`（键 → 值，没写的是 `None`）换到 `config` 和配色上。认不得的值（手改坏了的）不换。
#[optimize(size)]
pub fn apply(config: &mut Config, value: impl Fn(&str) -> Option<Value>) {
    let text = |key: &str| match value(key) {
        Some(Value::Text(text)) => Some(text.into_owned()),
        _ => None,
    };
    let flag = |key: &str| match value(key) {
        Some(Value::Bool(on)) => Some(on),
        _ => None,
    };
    let count = |key: &str| match value(key) {
        Some(Value::Int(n)) => usize::try_from(n).ok(),
        _ => None,
    };
    match text("tui.keys").as_deref() {
        Some("vim") => config.layout.vim = true,
        Some("arrows") => config.layout.vim = false,
        _ => {}
    }
    if let Some(name) = text("tui.icons")
        && name != config.icons.name
        && let Ok(icons) = crate::config::named_icons(&name)
    {
        config.icons = icons;
        config.layout.icons = name;
    }
    let timeline = &mut config.timeline;
    let flags = [
        ("tui.timeline_fold", &mut timeline.fold),
        ("tui.timeline_expand_thought", &mut timeline.expand.thought),
        ("tui.timeline_expand_command", &mut timeline.expand.command),
        ("tui.timeline_expand_edit", &mut timeline.expand.edit),
        ("tui.timeline_limit_live", &mut timeline.limit_live),
    ];
    for (key, field) in flags {
        if let Some(on) = flag(key) {
            *field = on;
        }
    }
    let counts = [
        ("tui.timeline_thought_rows", &mut timeline.thought_rows),
        ("tui.timeline_preview_rows", &mut timeline.preview_rows),
        ("tui.sidebar_sessions", &mut config.layout.sidebar_sessions),
        ("tui.sidebar_jumps", &mut config.layout.sidebar_jumps),
    ];
    for (key, field) in counts {
        if let Some(n) = count(key) {
            *field = n;
        }
    }
    // 动画刷新间隔（2026-12-01 项目主人定）：转圈、运行状态行的流光和跳秒、压缩那一行的动画都照 `timeline.spinner_ms` 走。照登记的
    // 范围认，范围外的不换（`config.toml` 里的读的时候已经丢掉了；这里再守一道，0 进不来，读的几处不会除零、不会空转）。
    if let Some(Value::Int(ms)) = value(ANIMATION).filter(|v| registered(ANIMATION, v))
        && let Ok(ms) = u64::try_from(ms)
    {
        config.timeline.spinner_ms = ms;
    }
    let mode = text("tui.theme_mode").and_then(|mode| Mode::read(&mode));
    let ground = flag("tui.theme_background");
    if mode.is_some() || ground.is_some() {
        theme::choose(Choice {
            mode: mode.unwrap_or(Choice::DEFAULT.mode),
            ground: ground.unwrap_or(Choice::DEFAULT.ground),
        });
    }
}

/// 「动画刷新间隔」的键。
const ANIMATION: &str = "tui.animation_interval_ms";

/// `value` 合不合 `key` 登记的类型和范围。
#[optimize(size)]
fn registered(key: &str, value: &Value) -> bool {
    ITEMS
        .iter()
        .find(|item| item.key == key)
        .is_some_and(|item| item.kind.check(value).is_ok())
}

#[cfg(test)]
mod tests {
    use crate::compat::config::Value;

    use super::apply;
    use crate::config::Config;

    #[test]
    fn written_items_change_the_interface_and_unknown_values_are_left_alone() {
        let mut config = Config::builtin().unwrap();
        apply(&mut config, |key| match key {
            "tui.keys" => Some(Value::Text("vim".into())),
            "tui.icons" => Some(Value::Text("plain".into())),
            "tui.timeline_fold" => Some(Value::Bool(false)),
            "tui.timeline_preview_rows" => Some(Value::Int(4)),
            "tui.sidebar_jumps" => Some(Value::Int(0)),
            "tui.sidebar_sessions" => Some(Value::Int(-1)),
            _ => None,
        });
        assert!(config.layout.vim);
        assert_eq!(config.icons.name, "plain");
        assert!(!config.timeline.fold);
        assert_eq!(config.timeline.preview_rows, 4);
        assert_eq!(config.layout.sidebar_jumps, 0);
        assert_eq!(config.layout.sidebar_sessions, 8, "负数不换");
        apply(&mut config, |key| {
            (key == "tui.keys").then(|| Value::Text("arrows".into()))
        });
        assert!(!config.layout.vim, "改回方向键");
        apply(&mut config, |key| {
            (key == "tui.keys").then(|| Value::Text("emacs".into()))
        });
        assert!(!config.layout.vim, "认不得的值不换");
    }

    /// 帮手一百二十六：「动画刷新间隔」写了范围里的数就换到转圈的间隔上；范围外的（39、1001、0、负数）、不是整数的不换。
    #[test]
    fn the_animation_interval_sets_the_spinner_and_bad_values_are_left_alone_动画刷新间隔() {
        let mut config = Config::builtin().unwrap();
        let set = |config: &mut Config, value: Value| {
            apply(config, |key| {
                (key == "tui.animation_interval_ms").then(|| value.clone())
            });
        };
        set(&mut config, Value::Int(80));
        assert_eq!(config.timeline.spinner_ms, 80);
        for bad in [
            Value::Int(39),
            Value::Int(1001),
            Value::Int(0),
            Value::Int(-120),
            Value::Text("120毫秒😀".into()),
            Value::Bool(true),
        ] {
            set(&mut config, bad.clone());
            assert_eq!(config.timeline.spinner_ms, 80, "{bad:?} 不换");
        }
        set(&mut config, Value::Int(40));
        assert_eq!(config.timeline.spinner_ms, 40, "下限");
        set(&mut config, Value::Int(1000));
        assert_eq!(config.timeline.spinner_ms, 1000, "上限");
    }

    /// 登记的出厂值和 `timeline.json`、`layout.json` 出厂的一样：没写配置的界面、配置页里「默认」那一档、恢复默认以后，说的是同一个数。
    #[test]
    fn registered_defaults_match_the_built_in_interface_登记的出厂值和界面的一样() {
        let config = Config::builtin().unwrap();
        let registered = |key: &str| {
            crate::compat::config::ITEMS
                .iter()
                .find(|item| item.key == key)
                .and_then(|item| item.default.clone())
        };
        let numbers = [
            (
                "tui.animation_interval_ms",
                config.timeline.spinner_ms as i64,
            ),
            (
                "tui.timeline_thought_rows",
                config.timeline.thought_rows as i64,
            ),
            (
                "tui.timeline_preview_rows",
                config.timeline.preview_rows as i64,
            ),
            (
                "tui.sidebar_sessions",
                config.layout.sidebar_sessions as i64,
            ),
            ("tui.sidebar_jumps", config.layout.sidebar_jumps as i64),
        ];
        for (key, built_in) in numbers {
            assert_eq!(registered(key), Some(Value::Int(built_in)), "{key}");
        }
        assert_eq!(
            config.timeline.spinner_ms, 120,
            "出厂 120 毫秒（2026-12-01 项目主人定）"
        );
    }
}
