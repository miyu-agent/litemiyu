//! 报完了的子代理歇下、再叫起来时接着用的（2026-11-28 帮手七十五，`lm2-ui` 的 `core/engine/live/rest.rs`）：照日志重建不出来的
//! 那一样（原来还有交过哪几份子目录的项目说明，2026-11-29 去掉了自动带项目说明，跟着没了）。看过的文件、技能列表、转述过的图、各条的长度照日志重建；思考强度、模型照日志里的设置那几条。

use super::Conn;

/// 歇下的子代理留着的：上一次主请求的形状（界面照它说前缀变没变）。
#[derive(Default)]
pub struct Carried {
    shape: Option<(u64, Vec<u64>)>,
}

impl Conn {
    /// 交出 [`Carried`]（这一份 `Conn` 接着就放下）。
    pub fn carried(&self) -> Carried {
        Carried {
            shape: self.shape.borrow_mut().take(),
        }
    }

    /// 叫起来以后换上歇下时交出的那一份（同一个会话、新备的 `Conn`）。
    pub fn carry_on(&self, carried: Carried) {
        *self.shape.borrow_mut() = carried.shape;
    }
}
