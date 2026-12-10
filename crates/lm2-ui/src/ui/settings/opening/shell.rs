//! 画开头的「shell 集成」那一步（`settings/opening/shell.rs`）：标题、说明，下面「安装到 <shell>」「跳过」两行，照操作方式那一步
//! 的样子；装好了的两行换成「下一步 →」，装成、没装成的那一句在这一块最下面（状态行）。说明照项目主人 2026-11-30 写的原话，
//! 里面不再写要改的文件：要改的文件暗色写在「安装到 <shell>」那一行后面（同「选择预设」那一步选项后面的说明）。Miyu 的集成也在、
//! `miyu` 又还在的，那一项换成「停用 Miyu 的集成，安装到 <shell>」，两项下面暗色一句说为什么（2026-12-01 帮手一百二十九）。

use ratatui::text::Span;

use super::content::Content;
use crate::settings::Settings;
use crate::settings::opening::shell::ShellPick;
use crate::theme;

/// 这一步的一块。
#[optimize(size)]
pub fn content(settings: &Settings, pick: &ShellPick, width: u16, height: u16) -> Content {
    let texts = settings.opening_texts();
    let words = &texts.shell;
    let mut c = Content::sized(width, height);
    c.heading(&words.title, &words.sub.replace("{file}", &pick.offer.file));
    if pick.installed {
        c.action(true, &format!("{} →", texts.profile.next));
        return c;
    }
    let install = match &pick.offer.other {
        Some(_) => &words.replace,
        None => &words.install,
    };
    c.row(
        pick.selected == 0,
        vec![
            Span::raw(install.replace("{shell}", &pick.offer.shell)),
            Span::styled(format!("  {}", pick.offer.file), theme::dim()),
        ],
        None,
    );
    c.row(
        pick.selected == 1,
        vec![Span::raw(words.skip.clone())],
        None,
    );
    // Miyu 的集成也在：两项下面空一行，暗色说为什么要先停用它（2026-12-01 帮手一百二十九）。
    if let Some(other) = &pick.offer.other {
        c.blank();
        c.note(&words.other.replace("{file}", other), theme::dim());
    }
    c
}
