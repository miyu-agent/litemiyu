//! MD-1（2026-12-03 项目主人定）：全屏界面里回答用链接语法写的链接只画标题，不画 ` <地址>`；指针停在标题上时底栏写地址，
//! 回答还在出字时也写，移开以后底栏照旧；点标题交给打开的程序（`PATH` 最前面放假的 `xdg-open`、`open`，不起真的浏览器）。
//! 裸地址、独占一行的「标题 (地址)」照原样画。shell 集成里照旧画地址，见 `shellhook/links.rs`。

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use lm2_testkit::{Piece, Reply};

use crate::replies::says;
use crate::support::{Options, Session, served_replies};

/// 打开程序的名字（`src/open.rs` 的 `opener`）。
const OPENER: &str = if cfg!(target_os = "macos") {
    "open"
} else {
    "xdg-open"
};

/// 回答的前一截（列表里一串「[标题](地址)（来源，日期）：说明」，同项目主人截图里那种）；出完它停一会儿再出后一截。
const HEAD: &str = "找到几篇资料：\n\n- [Rust 官方文档😀](https://example.invalid/rust-docs)（官网，2026-11）：入门和标准库\n- [中文社区](https://example.invalid/community)（社区，2025-10）：讨论\n\n";
const TAIL: &str = "裸地址 https://example.invalid/bare 照写。\n\n官网 (https://example.invalid/titled)\n\n| 名称 | 链接 |\n|---|---|\n| 甲 | [表里的链接😀](https://example.invalid/table) |\n\n说完了😀";
const DOCS: &str = "https://example.invalid/rust-docs";

/// 两截之间停 `pause`：前一截画出来以后，测试有空在出字的时候悬停。
fn slow(pause: Duration) -> Reply {
    let body = says(&[HEAD, TAIL]);
    let first = body
        .find("裸地址")
        .map(|at| body[..at].rfind("data:").expect("有前一条"))
        .expect("有后一截");
    Reply::stream(vec![
        Piece::Bytes(body.as_bytes()[..first].to_vec()),
        Piece::Wait(pause),
        Piece::Bytes(body.as_bytes()[first..].to_vec()),
    ])
}

/// 假的打开程序：把收到的地址写进 `log`（先写旁边再改名，读的一方读到的是整份）。
fn opener(dir: &std::path::Path, log: &std::path::Path) {
    let script = format!(
        "#!/bin/sh\nprintf '%s' \"$1\" > '{0}.part'\nmv '{0}.part' '{0}'\n",
        log.display()
    );
    let path = dir.join(OPENER);
    std::fs::write(&path, script).expect("写得进");
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("改得了权限");
}

/// 第一个写着 `text` 的格子（列、行，都从 0 数）。
fn cell_of(screen: &str, text: &str) -> Option<(u16, u16)> {
    screen.lines().enumerate().find_map(|(row, line)| {
        let at = line.find(text)?;
        let col = unicode_width::UnicodeWidthStr::width(&line[..at]);
        Some((u16::try_from(col).ok()?, u16::try_from(row).ok()?))
    })
}

/// 指针挪到第 `col` 列、第 `row` 行（SGR 鼠标的移动）。
fn hover(session: &Session, (col, row): (u16, u16)) {
    session.press(format!("\x1b[<35;{};{}M", col + 1, row + 1).as_bytes());
}

/// 写着 `text` 的那一行是第几行。
fn row_of(screen: &str, text: &str) -> Option<usize> {
    screen.lines().position(|line| line.contains(text))
}

#[test]
fn a_link_shows_its_title_its_address_on_hover_and_opens_on_click() {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "lm-titles-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(dir.join("bin")).expect("建得了目录");
    let log = dir.join("opened");
    opener(&dir.join("bin"), &log);
    let path = format!("{}:/usr/bin:/bin", dir.join("bin").display());
    let options = Options {
        more_env: vec![("PATH".into(), OsString::from(path))],
        ..Options::default()
    };
    let server = served_replies(vec![slow(Duration::from_secs(4))]);
    let session = Session::start_with(&server.base_url, &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text("找几篇资料😀");
    session.press_enter();
    // 前一截画出来了：标题在，地址不在。
    let screen = session.wait_for("中文社区", "列表里的链接");
    assert!(!screen.contains("example.invalid/rust-docs"), "{screen}");
    assert!(!screen.contains("<https://"), "{screen}");
    assert!(
        screen.contains("（官网，2026-11）：入门和标准库"),
        "{screen}"
    );
    // 出字的时候悬停：底栏写地址，在输入框下面。
    let title = cell_of(&screen, "Rust 官方文档").expect("标题画出来了");
    hover(&session, (title.0 + 2, title.1));
    let screen = session.wait_for(DOCS, "悬停时底栏写的地址");
    assert!(!screen.contains("说完了😀"), "还在出字：{screen}");
    let footer = row_of(&screen, DOCS).expect("有一行");
    let input = row_of(&screen, "❯").expect("输入框");
    assert!(footer > input, "地址写在输入框下面的底栏：\n{screen}");
    assert!(session.underlined(title.1, title.0 + 2), "标题加了下划线");
    // 后一截到了：标题没挪，底栏照旧写着它的地址；裸地址、「标题 (地址)」照写，表格里只画标题。
    let screen = session.wait_done("说完了😀", "回答说完");
    assert_eq!(cell_of(&screen, "Rust 官方文档"), Some(title), "{screen}");
    assert!(screen.contains(DOCS), "出完字以后底栏还是它：\n{screen}");
    assert!(
        screen.contains("裸地址 https://example.invalid/bare 照写。"),
        "{screen}"
    );
    assert!(
        screen.contains("官网 (https://example.invalid/titled)"),
        "{screen}"
    );
    assert!(screen.contains("表里的链接😀"), "{screen}");
    assert!(!screen.contains("example.invalid/table"), "{screen}");
    assert!(!screen.contains("example.invalid/community"), "{screen}");
    // 移开：底栏照旧。
    let plain = cell_of(&screen, "找到几篇资料").expect("开头那句");
    hover(&session, plain);
    session.wait_until("移开以后底栏不再写地址", |s| {
        !s.screen().contains(DOCS)
    });
    // 点标题：交给打开的程序，收到的是地址。
    session.click(title.0 + 2, title.1);
    session.wait_until("假的打开程序记下了", |_| log.exists());
    assert_eq!(std::fs::read_to_string(&log).expect("读得了"), DOCS);
    drop(session);
    let _ = std::fs::remove_dir_all(&dir);
}
