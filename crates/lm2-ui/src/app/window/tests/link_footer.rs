//! MD-1（2026-12-03 项目主人定）：全屏界面里回答的链接只画标题；指针停在标题上时底栏整行写它的地址，指针移开、内容被滚轮
//! 滚走以后底栏照旧。

use crate::term::event::{KeyModifiers, MouseEvent, MouseEventKind};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::app::App;
use crate::config::Config;
use crate::core::Core;
use crate::transcript::Kind;

const URL: &str =
    "https://example.invalid/docs/a-long-path-that-goes-on/and-on-and-on/to-the-end?q=%E4%B8%AD";
const WIDTH: u16 = 80;
const HEIGHT: u16 = 24;

/// 一个界面：你说一句，回答是 `before` 段垫话、一段带链接的话、`after` 段垫话。
fn app_with(before: usize, after: usize) -> App {
    let mut app = App::new(
        Config::builtin().expect("出厂的配置读得懂"),
        Core::new(|_| true),
    );
    let pad = |n: usize, what: &str| -> String {
        (0..n)
            .map(|i| format!("{what}第 {i} 段垫话😀\n\n"))
            .collect()
    };
    let reply = format!(
        "{}前面的字 [甲方文档😀]({URL}) 后面的字。\n\n{}",
        pad(before, "前"),
        pad(after, "后")
    );
    app.talk.transcript.note(Kind::User, "给几个链接".into());
    app.talk.transcript.note(Kind::Reply, reply);
    app
}

fn draw(app: &mut App) -> Buffer {
    let mut buffer = Buffer::empty(Rect::new(0, 0, WIDTH, HEIGHT));
    crate::ui::draw(&mut crate::ui::Frame::new(&mut buffer), app);
    buffer
}

/// 第 `y` 行的字：宽字后面那一格（画面库放的空格）跳过，和终端上看到的一样。
fn row(buffer: &Buffer, y: u16) -> String {
    let mut out = String::new();
    let mut x = 0;
    while x < WIDTH {
        let symbol = buffer[(x, y)].symbol();
        out.push_str(symbol);
        let wide = unicode_width::UnicodeWidthStr::width(symbol);
        x += u16::try_from(wide.max(1)).unwrap_or(1);
    }
    out
}

/// 底栏那一块写的字（从它的左边起）。
fn footer(app: &App, buffer: &Buffer) -> String {
    let area = app.screen.areas.footer;
    (area.x..area.right())
        .map(|x| buffer[(x, area.y)].symbol())
        .collect()
}

fn all(buffer: &Buffer) -> String {
    (0..HEIGHT).map(|y| row(buffer, y) + "\n").collect()
}

/// 第一个写着 `glyph` 的格子。
fn cell_of(buffer: &Buffer, glyph: &str) -> Option<(u16, u16)> {
    (0..HEIGHT)
        .flat_map(|y| (0..WIDTH).map(move |x| (x, y)))
        .find(|&(x, y)| buffer[(x, y)].symbol() == glyph)
}

fn mouse(app: &mut App, kind: MouseEventKind, (column, row): (u16, u16)) {
    app.mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    });
}

#[test]
fn hovering_a_title_writes_its_address_in_the_footer_until_the_pointer_leaves() {
    let mut app = app_with(0, 0);
    let buffer = draw(&mut app);
    let screen = all(&buffer);
    assert!(screen.contains("甲方文档"), "{screen}");
    assert!(!screen.contains("https://"), "正文里只画标题：{screen}");
    let before = footer(&app, &buffer);
    let title = cell_of(&buffer, "甲").expect("标题画出来了");
    mouse(&mut app, MouseEventKind::Moved, title);
    let buffer = draw(&mut app);
    let shown = footer(&app, &buffer);
    assert!(
        shown.starts_with("https://example.invalid/docs/"),
        "底栏写地址、主机名在前：{shown:?}"
    );
    assert!(shown.trim_end().ends_with('…'), "放不下的截后面：{shown:?}");
    assert!(
        buffer[title]
            .modifier
            .contains(ratatui::style::Modifier::UNDERLINED)
    );
    // 挪到同一行不是链接的字上：底栏照旧。
    let plain = cell_of(&buffer, "前").expect("前面的字");
    mouse(&mut app, MouseEventKind::Moved, plain);
    let buffer = draw(&mut app);
    assert_eq!(footer(&app, &buffer), before, "移开以后底栏照旧");
    // 再停回去、挪到输入框上：照旧。
    mouse(&mut app, MouseEventKind::Moved, title);
    draw(&mut app);
    let input = app.screen.areas.frame;
    mouse(&mut app, MouseEventKind::Moved, (input.x + 2, input.y + 1));
    let buffer = draw(&mut app);
    assert_eq!(footer(&app, &buffer), before, "挪到输入框上以后底栏照旧");
}

#[test]
fn scrolling_the_title_away_from_the_pointer_gives_the_footer_back() {
    let mut app = app_with(4, 30);
    let mut buffer = draw(&mut app);
    let before = footer(&app, &buffer);
    let body = app.screen.areas.body;
    let middle = (body.x + 4, body.y + body.height / 2);
    // 跟着最新的：链接在上面看不见，往上滚到看得见为止。
    let mut found = cell_of(&buffer, "甲");
    for _ in 0..40 {
        if found.is_some() {
            break;
        }
        mouse(&mut app, MouseEventKind::ScrollUp, middle);
        buffer = draw(&mut app);
        found = cell_of(&buffer, "甲");
    }
    let title = found.expect("滚到看得见");
    mouse(&mut app, MouseEventKind::Moved, title);
    let buffer = draw(&mut app);
    assert!(footer(&app, &buffer).starts_with("https://example.invalid/"));
    // 指针不动、滚轮往下滚一格（三行）：指针下面换成了别的字，底栏照旧。
    mouse(&mut app, MouseEventKind::ScrollDown, title);
    let buffer = draw(&mut app);
    assert_ne!(buffer[title].symbol(), "甲", "内容滚走了：{}", all(&buffer));
    assert_eq!(footer(&app, &buffer), before, "{}", all(&buffer));
    assert_eq!(app.screen.view.hover_link, None);
}

/// 和 Miyu 终端对齐（2026-12-03 协调人转达）：底栏的地址是暗色；界面自己挂的地址（这里是你说的话里的图片块，点了打开文件）悬停时
/// 照旧加下划线、指针变手，底栏不写。
#[test]
fn only_links_in_her_answer_write_the_footer_and_it_is_dim() {
    let mut app = app_with(0, 0);
    let user = app
        .talk
        .transcript
        .entries
        .iter_mut()
        .find(|e| e.kind == Kind::User)
        .expect("你说的话");
    user.text = "看这张 [图片 1] 图😀".into();
    user.pasted = vec![crate::transcript::Chip {
        label: "[图片 1]".into(),
        full: "[图片 1]".into(),
        image: true,
        file: Some(std::path::PathBuf::from("/nonexistent/猫.png")),
    }];
    let buffer = draw(&mut app);
    let before = footer(&app, &buffer);
    let chip = cell_of(&buffer, "图").expect("图片块画出来了");
    mouse(&mut app, MouseEventKind::Moved, chip);
    let buffer = draw(&mut app);
    assert!(
        app.screen.view.hover_link.is_some(),
        "图片块照旧是能点的：{}",
        all(&buffer)
    );
    assert_eq!(footer(&app, &buffer), before, "界面自己挂的地址不写底栏");
    let title = cell_of(&buffer, "甲").expect("回答里的标题");
    mouse(&mut app, MouseEventKind::Moved, title);
    let buffer = draw(&mut app);
    let area = app.screen.areas.footer;
    assert!(footer(&app, &buffer).starts_with("https://example.invalid/"));
    assert_eq!(
        buffer[(area.x, area.y)].fg,
        crate::theme::dim().fg.expect("暗色有字色")
    );
}

/// 回答里能点开的本机路径（写的是相对路径）：悬停时底栏写展开以后的绝对路径，就是点了交给打开程序的那一个（和 Miyu 终端一致）。
#[test]
fn a_relative_path_in_her_answer_shows_where_it_really_points() {
    let _sync = crate::local::sync::here();
    let dir = std::env::temp_dir().join(format!("lm2-md1-path-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("建得了目录");
    let file = dir.join("notes.txt");
    std::fs::write(&file, "x").expect("写得进");
    // 从工作目录走到这个文件的相对路径：先退到根，再接上它（不在仓库里建文件）。
    let cwd = std::env::current_dir().expect("有工作目录");
    let up = "../".repeat(cwd.components().count().saturating_sub(1));
    let relative = format!("{up}{}", file.display().to_string().trim_start_matches('/'));
    let opened = cwd.join(&relative).display().to_string();
    let mut app = App::new(
        Config::builtin().expect("出厂的配置读得懂"),
        Core::new(|_| true),
    );
    app.talk.transcript.note(Kind::User, "文件在哪".into());
    app.talk
        .transcript
        .note(Kind::Reply, format!("看文件 {relative} 这里"));
    let buffer = draw(&mut app);
    // 路径长，折到了下一行：停在它开头的 `.` 上。
    let at = cell_of(&buffer, ".").expect("路径画出来了");
    mouse(&mut app, MouseEventKind::Moved, at);
    let buffer = draw(&mut app);
    assert_eq!(
        app.screen.view.hover_link.as_deref(),
        Some(opened.as_str()),
        "{}",
        all(&buffer)
    );
    let width = usize::from(app.screen.areas.footer.width);
    let want = crate::cells::clip(&opened, width);
    assert_eq!(footer(&app, &buffer).trim_end(), want.trim_end());
    std::fs::remove_dir_all(&dir).expect("删得了");
}
