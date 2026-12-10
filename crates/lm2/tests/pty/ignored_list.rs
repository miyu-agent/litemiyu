//! 被忽略的配置项全部列在配置界面主菜单最下面（2026-11-30 帮手一百零五，已知没修的第二条）：第一句话以后的那条提示只写前
//! 两个名字加「等 N 个」，剩下的原来没有地方看。现在主菜单最下面红字一项一句（哪一项、为什么），提示末尾接一句「详情请查看
//! /config」。数据根、家目录都在临时目录里，模型是本机的假服务器。

use crate::replies::says;
use crate::support::{Options, Session, served};

/// 下的字节。
const DOWN: &[u8] = b"\x1b[B";

/// 写错的五样：不认识的 `ui.nope`、`ui."名字🐚"`，值不对的 `providers.typo.local`，名字写法不对的 `providers."Bad Name"`，
/// 默认预设写的名字没有了。
const BAD: &str = "[ui]\nnope = 1\n\"名字🐚\" = 2\n\n[providers.typo]\nbase_url = \"http://127.0.0.1:9\"\nlocal = \"yes\"\n\n\
                   [providers.\"Bad Name\"]\nbase_url = \"http://127.0.0.1:9\"\n\n[sessions]\ndefault = \"不见了🐚\"\n";

/// 主菜单最下面那几行（窄的窗口里折行；比的时候去掉空白接起来看）。
const LISTED: [&str; 5] = [
    "config.toml 中的配置项 ui.nope 无效，已忽略（没有这个配置项）",
    "config.toml 中的配置项 ui.\"名字🐚\" 无效，已忽略（没有这个配置项）",
    "config.toml 中的配置项 providers.typo.local 无效，已忽略（值的类型或取值不符合要求）",
    "config.toml 中的配置项 providers.\"Bad Name\" 无效，已忽略（名字的写法不符合要求）",
    "config.toml 中的配置项 sessions.default 无效，已忽略（没有名为「不见了🐚」的预设）",
];

/// 去掉空白接起来的整屏。
fn joined(screen: &str) -> String {
    screen.chars().filter(|c| !c.is_whitespace()).collect()
}

/// 去掉空白的一句。
fn squeezed(text: &str) -> String {
    joined(text)
}

fn config(base_url: &str, more: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\n\n[models]\nchat = \"fake/m1\"\n\n{more}"
    )
}

fn sized(cols: u16, rows: u16) -> Options {
    Options {
        cols: Some(cols),
        rows: Some(rows),
        ..Options::default()
    }
}

#[test]
fn the_main_menu_lists_every_ignored_setting_and_why() {
    let server = served(vec![]);
    let session = Session::launch_with(
        Some(&config(&server.base_url, BAD)),
        &[],
        &["config"],
        &sized(100, 45),
    );
    session.wait_for("● 配置", "主菜单");
    session.wait_until("主菜单最下面五项都列出来", |s| {
        let all = joined(&s.screen());
        LISTED.iter().all(|line| all.contains(&squeezed(line)))
    });
    let screen = session.screen();
    // 五项都在各页下面。
    let last = screen.rfind("config.toml").expect("有");
    let pages = screen.find("技能的说明").expect("主菜单有技能那一页");
    assert!(pages < last, "列在各页下面：\n{screen}");
    session.shot("ignored-menu-100");
    assert!(server.requests().is_empty(), "配置界面不发请求");
}

#[test]
fn nothing_ignored_lists_nothing() {
    let server = served(vec![]);
    let session = Session::launch_with(
        Some(&config(&server.base_url, "")),
        &[],
        &["config"],
        &sized(100, 45),
    );
    session.wait_for("● 配置", "主菜单");
    std::thread::sleep(std::time::Duration::from_millis(300));
    let screen = session.screen();
    assert!(!screen.contains("已忽略"), "没有被忽略的不列：\n{screen}");
}

#[test]
fn a_narrow_window_wraps_them_and_scrolls_down_to_them() {
    // 40 列：一句折成几行，不截掉原因；30 行高、光标走到最后一页时往下露到底。
    let server = served(vec![]);
    let session = Session::launch_with(
        Some(&config(&server.base_url, BAD)),
        &[],
        &["config"],
        &sized(40, 30),
    );
    session.wait_for("● 配置", "主菜单");
    for _ in 0..30 {
        session.press(DOWN);
    }
    session.wait_until("走到最后一页，五项都露出来", |s| {
        let all = joined(&s.screen());
        LISTED.iter().all(|line| all.contains(&squeezed(line)))
    });
    let screen = session.screen();
    assert!(screen.contains('┃'), "选中的那一页照旧看得到：\n{screen}");
    session.shot("ignored-menu-40");
}

#[test]
fn the_notice_after_the_first_sentence_says_where_to_look() {
    let server = served(vec![says(&["好的。"])]);
    let session = Session::launch_with(
        Some(&config(&server.base_url, BAD)),
        &[],
        &[],
        &Options::default(),
    );
    session.wait_for("❯", "输入框");
    session.type_text("在吗");
    session.press_enter();
    session.wait_for("好的。", "回答");
    session.wait_for(
        "以下内容无效，已忽略：配置项 ui.nope、ui.\"名字🐚\" 等 5 个。详情请查看 /config",
        "提示点名前两个，末尾接去哪看",
    );
}
