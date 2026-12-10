//! 开头第二行的进度（2026-11-30 帮手一百零五，已知没修的第三条）：走过的 `●` 暗色、这一步 `◉` 强调色加粗、没到的 `○`，中间
//! ` ── `。放不下的逐级收窄，照 Miyu 终端 `ui/oobe/stage.rs` 的 `bar_line`（2026-10-14 Miyu 的项目主人定）：先把间隔缩成 ` ─ `，
//! 还放不下的只有这一步写名字。LiteMiyu 多两档（九步里有的名字长，40 列连只写这一步的名字那一档也放不下）：只写这一步加
//! 「第几步/共几步」，再放不下的只写这一步。哪一档都不折行，不截这一步的名字（窗口窄到这一步的名字本身都放不下的除外）。

use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

use crate::theme;

/// 进度那一行：一共 `names` 这几步、走到第 `now` 步，照 `width` 列挑放得下的最宽的一档。
#[optimize(size)]
pub fn line(now: usize, names: &[&str], width: usize) -> Line<'static> {
    let levels = [(" ── ", true), (" ─ ", true), (" ─ ", false)];
    for (gap, all_names) in levels {
        let line = marks(now, names, gap, all_names);
        if line.width() <= width {
            return line;
        }
    }
    let here = theme::accent().add_modifier(Modifier::BOLD);
    let name = names.get(now).copied().unwrap_or_default();
    let counted = Line::from(vec![
        Span::styled(format!("◉ {name}"), here),
        Span::styled(format!("  {}/{}", now + 1, names.len()), theme::faint()),
    ]);
    if counted.width() <= width {
        return counted;
    }
    Line::from(Span::styled(format!("◉ {name}"), here))
}

/// 一档：几步之间用 `gap` 隔开；`all_names` 是假的只有这一步写名字。
#[optimize(size)]
fn marks(now: usize, names: &[&str], gap: &str, all_names: bool) -> Line<'static> {
    let mut spans = Vec::new();
    for (i, name) in names.iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled(gap.to_string(), theme::faint()));
        }
        let (mark, style) = match i.cmp(&now) {
            std::cmp::Ordering::Less => ("●", theme::dim()),
            std::cmp::Ordering::Equal => ("◉", theme::accent().add_modifier(Modifier::BOLD)),
            std::cmp::Ordering::Greater => ("○", theme::faint()),
        };
        let text = if all_names || i == now {
            format!("{mark} {name}")
        } else {
            mark.to_string()
        };
        spans.push(Span::styled(text, style));
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::line;

    const ZH: [&str; 9] = [
        "语言",
        "操作方式",
        "图标",
        "模型",
        "配色方案",
        "AI 提示词",
        "用户身份",
        "选择预设",
        "shell 集成",
    ];
    const EN: [&str; 9] = [
        "Language",
        "Controls",
        "Icons",
        "Model",
        "Color scheme",
        "AI prompt",
        "Profile",
        "Preset",
        "Shell integration",
    ];

    fn shown(now: usize, names: &[&str], width: usize) -> String {
        line(now, names, width).to_string()
    }

    #[test]
    fn a_progress_line_narrows_step_by_step_and_never_cuts_the_current_name() {
        // 放得下的照原来的样子（八步、160 列）。
        let eight = &ZH[..8];
        let wide = shown(2, eight, 158);
        assert_eq!(
            wide,
            "● 语言 ── ● 操作方式 ── ◉ 图标 ── ○ 模型 ── ○ 配色方案 ── ○ AI 提示词 ── ○ 用户身份 ── ○ 选择预设"
        );
        // 78 列（80 列的窗口）：九步写全放不下，缩间隔也放不下，只有这一步写名字。
        assert_eq!(
            shown(4, &ZH, 78),
            "● ─ ● ─ ● ─ ● ─ ◉ 配色方案 ─ ○ ─ ○ ─ ○ ─ ○"
        );
        // 英文 38 列（40 列的窗口）：只写这一步那一档 45 列放不下，写「第几步/共几步」。
        assert_eq!(shown(8, &EN, 38), "◉ Shell integration  9/9");
        assert_eq!(shown(4, &EN, 38), "◉ Color scheme  5/9");
        // 再窄的只写这一步。
        assert_eq!(shown(8, &EN, 20), "◉ Shell integration");
        // 每一种宽度下：这一步的名字整个在，一行放得下。
        for names in [&ZH[..], &EN[..], &ZH[..8], &EN[..8]] {
            for width in [78, 58, 48, 38] {
                for now in 0..names.len() {
                    let text = line(now, names, width);
                    assert!(text.width() <= width, "{width} 列：{text}");
                    assert!(
                        text.to_string().contains(&format!("◉ {}", names[now])),
                        "{width} 列：{text}"
                    );
                }
            }
        }
    }
}
