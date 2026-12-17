//! 开头一起来（从 `settings/opening.rs` 拆出来，500 行的门禁）。

use super::super::Settings;
use super::*;

impl Settings {
    /// 进开头：写下没走完的记号（写不了的不管，下次照没有配置文件认），读常用的几家。
    #[optimize(size)]
    pub fn start_opening(&mut self) {
        let mark = crate::settings::startup::opening_mark(self.service.paths());
        // 写不进（目录只读）的不碍事：没有配置文件的下次照样进开头。
        if let Some(dir) = mark.parent()
            && lm2_core::private::dirs(dir).is_ok()
        {
            lm2_core::private::write(&mark, b"").unwrap_or_default();
        }
        // 目录读一次（缓存里取来的，LM-9：没有的是空的，走到接模型那一步时再去取）：常用的几家列在接模型那一步，「更多
        // 供应商…」也照它。
        // 提示词那一步看到的是写好的那一句（SY-2）：还没有 `prompt.md` 的这时写上；写不进的不碍事，照旧跟着内置的（空的）。
        lm2_core::prompt::own::seed(&self.prompt_dir).unwrap_or_default();
        let catalog = self.catalog();
        self.models = Some(crate::settings::models::Models::open(
            &self.snapshot,
            catalog,
            self.lists.clone(),
        ));
        let keys = KEY_MODES
            .iter()
            .position(|mode| self.text_value("tui.keys") == *mode)
            .unwrap_or(1);
        let icons = ICON_SETS
            .iter()
            .position(|set| self.text_value("tui.icons") == *set)
            .unwrap_or(0);
        let texts = &self.texts.opening;
        let opening = Opening {
            step: Step::Keys,
            keys: Pick::new(
                vec![texts.controls.arrows.clone(), texts.controls.vim.clone()],
                keys,
            ),
            icons: Pick::new(vec![texts.icons.yes.clone(), texts.icons.no.clone()], icons),
            model: ModelStep::new(self),
            prompt: super::prompt::PromptSlot::Field,
            profile: super::profile::ProfileSlot::Field(0),
            preset: 0,
            preset_making: false,
            preset_saving: false,
            shell: self.shell_pick(),
        };
        self.opening = Some(opening);
        self.status = None;
        // 已经配好一家的（重走开头）：照 Miyu 引导模型那一步，在后台把列表拉一遍（配置 五）；不出声（2026-11-30：人停在第一步，
        // 看到「连接成功，已获取 N 个模型」不知道是哪来的）。
        self.refresh_lists_quietly();
    }
}
