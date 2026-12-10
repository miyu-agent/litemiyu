//! 第一句话以后查出的被忽略的几样（旧 `lm-engine/src/checkup.rs` 的 `Ignored`，阶段 3 的 P12）：引擎那一头查
//! （`core/engine/checkup.rs`），界面汇成一条提示（`app/checkup.rs`）。

/// 被忽略的配置项、MCP 服务、技能。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ignored {
    /// 配置项。
    pub settings: Vec<String>,
    /// MCP 服务。
    pub mcp: Vec<String>,
    /// 技能。
    pub skills: Vec<String>,
}

impl Ignored {
    /// 一样都没有。
    #[optimize(size)]
    pub fn is_empty(&self) -> bool {
        self.settings.is_empty() && self.mcp.is_empty() && self.skills.is_empty()
    }
}
