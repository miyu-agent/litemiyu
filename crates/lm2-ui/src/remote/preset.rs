//! 会话用的是哪个预设（2026-12-04 帮手五十四，手机应用的约定「核心经 ACP 补的几样（四续）」第十四节）：开会话、载入会话的回答里
//! 带上它的编号、给人看的名字、和这一刻配置里同名的那一张比的样子，应用的「这个会话」面板照它写（终端 `/status`、侧边栏那一行）。
//! 名字照终端那一份（[`crate::app::presets::named`]：自带的两个照界面语言，改过了、删了的带上说明），比法同终端
//! （`core/engine/presets.rs` 的 `tell_preset`）。只有 Android 的程序（和本机的单元测试）用它。

use lm2_core::presets::Chosen;
use lm2_core::setup::Paths;

use super::usage::Words;
use crate::json::Value;

/// `{"id", "name", "state"}`：`id` 是预设的编号（自带的 `full`、`bare`，自己定义的是它在配置里的名字），`name` 是终端写的名字，
/// `state` 是 `same`、`changed`、`gone`。应急模式不说（同终端）：`None`。
#[must_use]
pub fn shown(words: &Words, paths: &Paths, chosen: &Chosen) -> Option<Value> {
    // 规矩挪进两边都编的 `acp_ext/presets.rs`（会话里换预设的回答、通知也照它，2026-12-07 帮手一百一十四），字、比法没变。
    crate::acp_ext::presets::shown(words.texts(), paths, chosen)
}

#[cfg(test)]
mod tests {
    use lm2_core::presets::{Chosen, Pin};
    use lm2_core::setup::Paths;

    use super::shown;
    use crate::remote::usage::Words;

    #[test]
    fn the_preset_reads_like_the_status_box() {
        let dir = std::env::temp_dir().join(format!("litemiyu-preset-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = Paths::under(&dir);
        std::fs::create_dir_all(paths.config_file().parent().expect("有上一级")).expect("建得了");
        let zh = Words::load("zh").expect("编进程序的字");
        let en = Words::load("en").expect("编进程序的字");
        let full = shown(&zh, &paths, &Chosen::Full).expect("说");
        assert_eq!(
            (
                full["id"].as_str(),
                full["name"].as_str(),
                full["state"].as_str()
            ),
            (Some("full"), Some("全部功能"), Some("same"))
        );
        let bare = shown(&en, &paths, &Chosen::Bare).expect("说");
        assert_eq!(bare["id"], "bare");
        assert_eq!(bare["name"], "No features");
        // 自己定义的、配置里已经没有了：带上「已删除」。
        let mine = Chosen::Custom(Pin {
            name: "只读📖".into(),
            unlisted: false,
            features: std::collections::BTreeMap::new(),
        });
        let gone = shown(&zh, &paths, &mine).expect("说");
        assert_eq!(
            (
                gone["id"].as_str(),
                gone["name"].as_str(),
                gone["state"].as_str()
            ),
            (Some("只读📖"), Some("只读📖（已删除）"), Some("gone"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
