//! shell 集成里换了预设：只留「已切换预设：名字」一句结果（SH-6b，2026-12-07 项目主人定；同会话、模型、思考程度的写法）。正文里
//! 「预设已换成「名字」」那一行旁白（`transcript/apply.rs`）和 `/preset` 框里 `s` 只切换弹的「已切换：名字」在 shell 集成这条路上都不印；
//! 全屏界面照旧。

use super::super::App;

impl App {
    /// 这个会话现在用的预设，给人看的写法（同侧边栏、正文那一行）；还没定的是 `None`。
    pub fn preset_inline(&self) -> Option<String> {
        let pinned = self.talk.preset.as_ref()?;
        Some(super::super::presets::named(pinned, self.config.text()))
    }

    /// 换了预设留了结果那一句以后：`s` 只切换弹的「已切换：名字」、回车（带名字的 `/preset 名字` 也是）弹的「已切换并设为默认：
    /// 名字」那一句提示不再另印（说的是同一件事）；交回去掉的是不是「设为默认」那一句（结果那一句照它说）。别的提示照旧。
    pub fn drop_preset_notice_inline(&mut self, shown: &str) -> bool {
        let words = &self.config.text().presets;
        let (only, default) = (
            words.switched.replace("{name}", shown),
            words.default_set_switched.replace("{name}", shown),
        );
        let said = self.typing.notice.as_ref().map(|n| n.text.clone());
        if said.as_deref().is_some_and(|s| s == only || s == default) {
            self.typing.notice = None;
        }
        said.as_deref() == Some(default.as_str())
    }
}
