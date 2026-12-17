//! 画「预设」页（LM-29、LM-33）：主菜单里有它；列表写清哪个是自带的、哪个是默认预设，不写说明；预设的窗浮在页上，名字
//! 一行，下面三组排成两列（窄了排一列），全局开关关着的、已经没有的各有说明；改名在窗里那一行改。

use crate::term::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::{Scratch, press, screen};
use crate::settings::{Extra, Outcome, PresetTarget, Settings, View};
use crate::ui::frame::Frame;

const CONFIG: &str = "[sessions]\ndefault = \"web\"\n\n[presets.web]\nunlisted = \"off\"\n\n[presets.web.features]\nview = true\nmcp-files = true\nold_tool = true\n\n[mcp.files]\ncommand = [\"true\"]\n\n[features]\nmcp-files = false\n";

fn opened(name: &str) -> (Settings, Scratch) {
    let scratch = Scratch::new(name);
    std::fs::write(scratch.paths().config_file(), CONFIG).unwrap();
    let settings = Settings::at(scratch.paths(), "zh", Outcome::Back).unwrap();
    (settings, scratch)
}

/// 照 `width` 列、`height` 行画一帧，交回一行行的字（宽字后面那一格跳过）。
fn sized(settings: &Settings, width: u16, height: u16) -> String {
    let mut buffer = Buffer::empty(Rect::new(0, 0, width, height));
    super::super::draw(&mut Frame::new(&mut buffer), settings);
    (0..height)
        .map(|y| {
            let mut line = String::new();
            let mut skip = false;
            for x in 0..width {
                if skip {
                    skip = false;
                    continue;
                }
                let symbol = buffer[(x, y)].symbol();
                skip = unicode_width::UnicodeWidthStr::width(symbol) > 1;
                line.push_str(symbol);
            }
            line.trim_end().to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_menu_has_a_presets_page_and_its_list_says_which_is_built_in_and_default() {
    let (mut settings, _scratch) = opened("presets-list");
    let (text, _) = screen(&settings);
    assert!(
        text.contains("新建、编辑、删除"),
        "主菜单里有预设页：{text}"
    );
    let entry = (0..settings.entries())
        .find(|&e| settings.extra(e) == Some(Extra::Presets))
        .expect("有这一页");
    let mcp = (0..settings.entries())
        .find(|&e| settings.extra(e) == Some(Extra::Mcp))
        .expect("配了服务，有 MCP 页");
    assert!(entry < mcp, "预设页排在 MCP 页前面");
    settings.view = View::Menu(entry);
    press(&mut settings, KeyCode::Enter);
    let (text, _) = screen(&settings);
    assert!(text.contains("● 配置 — ◉ 预设"), "{text}");
    let line = |name: &str| {
        text.lines()
            .find(|line| line.trim_start_matches(['┃', ' ']).starts_with(name))
            .unwrap_or_else(|| panic!("有 {name} 那一行：{text}"))
            .to_string()
    };
    assert!(line("全部功能").contains("自带"), "{text}");
    assert!(line("无功能").contains("自带"), "{text}");
    let web = line("web");
    assert!(web.contains("默认"), "{web}");
    assert!(!web.contains("项"), "不写开了几项：{web}");
    // 同 Miyu 预设页的按键：Enter 打开、a 新建、d 删除、Esc 返回，没有「设为默认」。
    assert!(
        text.contains("Enter 打开") && text.contains("a 新建") && text.contains("d 删除"),
        "按键提示：{text}"
    );
    assert!(!text.contains("设为默认"), "{text}");
    assert!(text.contains("1/3"), "右下角第几个：{text}");
}

#[test]
fn the_window_floats_over_the_list_in_two_columns_and_explains_what_cannot_work() {
    let (mut settings, _scratch) = opened("presets-form");
    settings.open_preset(PresetTarget::Edit("web".to_string()));
    let (text, _) = screen(&settings);
    // 底下还是列表那一页（面包屑、列表的按键提示），窗盖在上面。窗多了「注入环境信息」那一组（2026-11-29）以后高了，30 行的
    // 屏幕上面包屑被窗盖住，换一块高的屏幕看。
    let tall = sized(&settings, 100, 60);
    assert!(tall.contains("◉ 预设"), "{tall}");
    // 「开」压在窗的左边上，截掉（LM-38：框边上的宽字截成空格，不压进窗里）。
    assert!(text.contains("Enter 打"), "页底下照旧是列表的提示：{text}");
    for said in ["名称  web", "可用的工具  1/9", "MCP 服务  1/1", "技能  0/0"] {
        assert!(text.contains(said), "{said}：{text}");
    }
    // EG-1 起「注入环境信息」多了一项，窗又高了一行：技能那一组排到左列最下面，「还没有技能」在 30 行的屏幕上露不出来，照高的屏幕看。
    assert!(tall.contains("还没有技能"), "{tall}");
    // 两列：工具在左，照两列行数最接近的地方分（2026-11-28 多了「注入环境信息」那一组，MCP 服务排到了左列工具下面）；EG-1 起
    // 「注入环境信息」八项，技能也排到了左列，右边从注入环境信息起，和工具排在同一行上。
    let row = text
        .lines()
        .find(|line| line.contains("可用的工具"))
        .expect("有组名");
    assert!(row.contains("注入环境信息  8/8"), "两列：{text}");
    // 2026-11-30 起「记忆的索引」并进了排在它后面的「记忆」那一组：这一组七项；EG-1 起多了「工具使用教学」，八项。
    assert!(text.contains("注入环境信息  8/8"), "{text}");
    assert!(
        tall.contains("记忆  1/1") && tall.contains("[*] 记忆"),
        "{tall}"
    );
    let view = text
        .lines()
        .find(|line| line.contains("多模态"))
        .expect("有 view 那一项（CT-9b 起叫「多模态」）");
    assert!(view.contains("[*] 多模态"), "{view}");
    let history = text
        .lines()
        .find(|line| line.contains("翻历史"))
        .expect("history");
    assert!(history.contains("[ ] 翻历史"), "{history}");
    // 窗高了：MCP 那一项在 30 行的屏幕上露不出来，也照高的屏幕看。
    assert!(
        tall.contains("[*] files  已在 MCP 页关闭"),
        "全局开关关着的说清：{tall}"
    );
    // 多了「记忆」那一组（2026-11-30）以后窗又高了两行，已经没有的那一组在 30 行的屏幕上露不出来，照高的屏幕看。
    assert!(
        tall.contains("[*] old_tool  已不存在，Enter 移除"),
        "{tall}"
    );
    // 出厂是 Vim 按键：箭头写成 j/k、h/l。
    for hint in [
        "j/k 选择",
        "h/l 换列",
        "空格 开关",
        "Ctrl+A 全开/全关",
        "d 删除",
        "Esc 关闭",
    ] {
        assert!(text.contains(hint), "窗的按键提示 {hint}：{text}");
    }
    // 光标挪到一项上：右上角暗色写它的工具名。
    press(&mut settings, KeyCode::Down);
    let (text, _) = screen(&settings);
    assert!(
        text.lines()
            .any(|line| line.contains("web") && line.trim_end().ends_with("view")),
        "标题那一行：{text}"
    );
    // 窄的窗口排成一列，没有「换列」。
    let narrow = sized(&settings, 50, 40);
    let row = narrow
        .lines()
        .find(|line| line.contains("可用的工具"))
        .expect("有组名");
    assert!(!row.contains("MCP 服务"), "一列：{narrow}");
    assert!(narrow.contains("MCP 服务"), "{narrow}");
    assert!(!narrow.contains("换列"), "{narrow}");
}

#[test]
fn renaming_happens_in_the_name_row_of_the_window() {
    let (mut settings, _scratch) = opened("presets-rename");
    settings.open_preset(PresetTarget::Edit("web".to_string()));
    press(&mut settings, KeyCode::Enter);
    settings.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    for c in "新名".chars() {
        press(&mut settings, KeyCode::Char(c));
    }
    let (text, caret) = screen(&settings);
    assert!(text.contains("名称  新名"), "字写在窗里那一行：{text}");
    assert!(text.contains("可用的工具"), "窗还在：{text}");
    assert!(text.contains("Enter 保存"), "按键提示换成改字的：{text}");
    assert!(caret.is_some(), "输入光标在那一行");
}
