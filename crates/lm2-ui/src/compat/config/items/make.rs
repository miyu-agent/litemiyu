//! 造一项的几个办法（从 `items.rs` 拆出来：那一份到了 500 行，2026-12-01 帮手一百二十六加「动画刷新间隔」时拆）。

use std::borrow::Cow;

use super::super::{Applies, Control, Item, Kind, Layer, Ui, Value};

pub(super) const SYSTEM: &[Layer] = &[Layer::System];

/// 照旧的 `settings!` 宏展开的样子造一项。
#[optimize(size)]
pub(super) const fn item(
    key: &'static str,
    kind: Kind,
    default: Option<Value>,
    applies: Applies,
    page: &'static str,
    group: &'static str,
    control: Control,
) -> Item {
    Item {
        key,
        kind,
        default,
        layers: SYSTEM,
        env: None,
        applies,
        ui: Ui {
            page,
            group,
            common: false,
            control,
            hidden: false,
        },
    }
}

/// 设置页不画的一项（技能、MCP 的开关、预设）。
#[optimize(size)]
pub(super) const fn hidden(key: &'static str, kind: Kind, applies: Applies) -> Item {
    Item {
        key,
        kind,
        default: None,
        layers: SYSTEM,
        env: None,
        applies,
        ui: HIDDEN,
    }
}

#[optimize(size)]
pub(super) const fn text(value: &'static str) -> Option<Value> {
    Some(Value::Text(Cow::Borrowed(value)))
}

#[optimize(size)]
pub(super) const fn flag(on: bool) -> Option<Value> {
    Some(Value::Bool(on))
}

#[optimize(size)]
pub(super) const fn int(number: i64) -> Option<Value> {
    Some(Value::Int(number))
}

/// 价格、倍率那几格：小数，界面不画。
#[optimize(size)]
pub(super) const fn price(key: &'static str, max: i64) -> Item {
    item(
        key,
        Kind::Float { min: 0, max },
        None,
        Applies::NextTurn,
        "models",
        "providers",
        Control::Number,
    )
}

/// 用户身份那三格（Miyu `ProfileSettings`，`lm2_core::prompt::profile`）：新会话生效，「提示词」页。
#[optimize(size)]
pub(super) const fn profile(key: &'static str, kind: Kind) -> Item {
    item(
        key,
        kind,
        None,
        Applies::NewSession,
        "user",
        "profile",
        Control::Text,
    )
}

/// 只给人看的那几格（技能、MCP 的开关、预设）：设置页不照清单画。
const HIDDEN: Ui = Ui {
    page: "",
    group: "",
    common: false,
    control: Control::Text,
    hidden: true,
};
