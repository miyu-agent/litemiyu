//! 会话改名（2026-12-04 帮手四十二，约定「核心经 ACP 补的几样（续）」第五节）：`_litemiyu/session/rename` 收下的标题照终端
//! `/rename` 的规矩认（`app/rename.rs`：去掉前后空白、空的是去掉、太长的不收），几句给人看的话照终端的字。改名在 `lm2` 的 ACP
//! 会话线程上做（`cli/acp/rename.rs`），这里只放能在本机单元测试守着的那一份。让 AI 起名随主线 MV-3（2026-12-08）删了。

use super::usage::Words;
use crate::compat::event::Said;

/// 不收、没办成：约定里的固定代号、给人看的话。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub reason: &'static str,
    pub message: String,
}

/// 应用给的标题照终端认：去掉前后空白，空的交回 `None`（去掉标题）；超过 `layout.title_max` 个字的（按字算，同终端）不收，
/// 话照终端「标题最多 {max} 个字」。
///
/// # Errors
///
/// 太长：`too_long`。
pub fn title(words: &Words, given: Option<&str>) -> Result<Option<String>, Refused> {
    let Some(title) = given.map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    let max = words.title_max;
    if title.chars().count() > max {
        let message = words
            .texts()
            .rename
            .too_long
            .replace("{max}", &max.to_string());
        return Err(Refused {
            reason: "too_long",
            message,
        });
    }
    Ok(Some(title.to_string()))
}

/// 应用要 AI 起名（`ai: true`）时回的那句话：照终端只打 `/rename` 印的用法（主线 MV-3 以后终端也是这一句）。
pub fn usage(words: &Words) -> String {
    words.texts().rename.usage.clone()
}

/// 「更改标题失败」接原话（写不进 `meta.json` 时，同终端的那一行）。
pub fn unsaved(language: &str, raw: &str) -> String {
    let head = crate::human::Human::load(language)
        .say(&Said::new("core/sessions/retitle-failed"))
        .unwrap_or_else(|| "Failed to change the title".to_string());
    match raw.trim() {
        "" => head,
        raw => format!("{head}{}{raw}", crate::sheet::sep()),
    }
}
