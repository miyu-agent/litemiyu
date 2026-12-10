//! 画开头的「选择预设」那一步（`settings/opening/preset.rs`）：标题、说明，下面一行一个选项（名字、后面暗色的一句，照操作方式
//! 那一步的样子）；新建的、只看的预设的窗照配置界面预设页的窗盖在上面（`ui/settings/presets.rs` 的 `window`）。

use ratatui::layout::{Position, Rect};
use ratatui::text::Span;

use super::content::Content;
use crate::settings::opening::Opening;
use crate::settings::opening::preset::PresetRow;
use crate::settings::{Popup, Settings, Target, Window};
use crate::theme;
use crate::ui::frame::Frame;

/// 这一步的一块。
#[optimize(size)]
pub fn content(settings: &Settings, opening: &Opening, width: u16, height: u16) -> Content {
    let words = &settings.opening_texts().preset;
    let mut c = Content::sized(width, height);
    c.heading(&words.title, &words.sub);
    let rows = settings.preset_rows();
    let at = opening.preset.min(rows.len() - 1);
    let current = settings.preset_shown(settings.presets_listed().effective_default());
    for (i, row) in rows.iter().enumerate() {
        let [name, note] = match row {
            PresetRow::Keep => &words.keep,
            PresetRow::Full => &words.full,
            PresetRow::New => &words.new,
        };
        let note = note.replace("{name}", &current);
        c.row(
            i == at,
            vec![
                Span::raw(name.clone()),
                Span::styled(format!("  {note}"), theme::dim()),
            ],
            None,
        );
    }
    c
}

/// 预设的窗开着（新建的、只看的）：照配置界面预设页画在上面，改名字的字写在窗里那一行；别的窗（删除先问的）盖在它上面。
/// 没开着的交回 `None`。
#[optimize(size)]
pub fn window(
    frame: &mut Frame,
    block: Rect,
    settings: &Settings,
    vim: bool,
) -> Option<Option<Position>> {
    if !settings.preset_window_open() {
        return None;
    }
    let renaming = settings.popup.as_ref().and_then(|open| match open {
        Popup {
            window: Window::Edit(edit),
            target: Target::PresetRename(_),
        } => Some(edit),
        _ => None,
    });
    let caret = super::super::presets::window(frame, settings, renaming, vim);
    if renaming.is_some() {
        return Some(caret);
    }
    let over = settings.popup.as_ref().and_then(|open| {
        super::super::popup::draw(frame, block, (open, &settings.hits), (&settings.texts, vim))
    });
    Some(over.or(caret))
}
