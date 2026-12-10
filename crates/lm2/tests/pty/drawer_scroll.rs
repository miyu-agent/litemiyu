//! 抽屉开着时往上滚（DR-1，2026-12-07 项目主人：「是我向上滚，就又会出现footer」）：抽屉整个滑出去让开以后，原来框下面那一行
//! （底栏：模型、用量、后台按钮）和运行状态行又画了出来、点得动，容易误点。现在抽屉开着时不管正文滚到哪，那一块都照抽屉开着的
//! 样子：不画、点了没有反应；抽屉关了以后照原样回来。

use crate::replies::{calls, says};
use crate::support::{Options, Session, served};

/// 终端多宽、多高。
const COLS: u16 = 90;
const ROWS: u16 = 30;

/// 滚轮往上一格（SGR 鼠标，第 30 列第 5 行）。
const WHEEL_UP: &[u8] = b"\x1b[<64;30;5M";

/// 屏幕最下面那一行不空的字（底栏）。
fn bottom_line(screen: &str) -> String {
    screen
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// 底栏打头的那一截（模型名，后面的用量会跟着变）：屏幕上有没有哪一行以它打头。
fn shows_footer(screen: &str, mark: &str) -> bool {
    screen.lines().any(|l| l.trim_start().starts_with(mark))
}

#[test]
fn scrolling_up_with_the_drawer_open_does_not_bring_the_footer_back() {
    let asked = r#"{"questions":[{"question":"用哪种颜色？🎨","header":"颜色","options":[{"label":"紫色"},{"label":"绿色"}]}]}"#;
    let server = served(vec![
        says(&["第一句的回答😀"]),
        calls("ask_user", asked),
        says(&["好，用紫色。"]),
    ]);
    // 窄一些，不开侧边栏：最下面那一行只有底栏。
    let session = Session::start_with(
        &server.base_url,
        &[],
        &Options {
            cols: Some(COLS),
            rows: Some(ROWS),
            ..Options::default()
        },
    );
    session.wait_for("❯", "输入框");
    session.type_text("你好");
    session.press_enter();
    let screen = session.wait_for("第一句的回答😀", "第一句答完");
    let footer = bottom_line(&screen);
    assert!(
        !footer.is_empty() && !footer.contains('❯'),
        "底栏：{footer}\n{screen}"
    );
    // 模型名那两段（「m1 fake」）：用量那一段会变，不拿来比。
    let mark: String = footer
        .split_whitespace()
        .take(2)
        .collect::<Vec<_>>()
        .join(" ");
    session.type_text("挑个颜色");
    session.press_enter();
    let screen = session.wait_for("用哪种颜色？", "提问的抽屉");
    assert!(
        !shows_footer(&screen, &mark),
        "抽屉开着时底栏让开：\n{screen}"
    );
    for _ in 0..8 {
        session.press(WHEEL_UP);
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
    let screen = session.screen();
    assert!(
        !screen.contains("用哪种颜色？"),
        "滚上去以后抽屉滑出去让开了（第 4a 条）：\n{screen}"
    );
    assert!(
        !shows_footer(&screen, &mark),
        "抽屉滑出去以后底栏也不回来：\n{screen}"
    );
    // 原来底栏那一行整行点一遍：什么都不开（用量那一格点了是 `/status`）。
    for col in (0..COLS).step_by(6) {
        session.click(col, ROWS - 1);
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
    let after = session.screen();
    assert!(
        !after.contains("工作目录"),
        "点原来底栏的位置没有开 /status：\n{after}"
    );
    // 回到底部：抽屉回原位，照常作答；答完底栏照原样回来。
    session.press(b"\x1b[1;5F");
    session.wait_for("用哪种颜色？", "抽屉回原位");
    session.press(b"\x1b[1;5F");
    session.type_text("1");
    session.wait_for("好，用紫色。", "答了以后模型接着说");
    session.wait_until("底栏回来了", |s| shows_footer(&s.screen(), &mark));
    let screen = session.screen();
    assert!(
        bottom_line(&screen).starts_with(&mark),
        "关了以后底栏照原样在最下面：\n{screen}"
    );
}
