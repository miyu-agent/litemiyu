//! 正文跟着最新的回答走（2026-11-30 帮手九十六，新写的）：帮手七十的 `follow.py`（改窗口大小以后后面的回答画在看得见的区域
//! 下面）、长剧本里「滚轮往上翻再按 Ctrl+End 回不到底」。
//!
//! 两样都是「长回答停在开头」（`tui.md`「正文」第 1 条）在不该停的时候停了：写完了的回答，原来只要上一帧它的开头露着、
//! 这一帧长过视口就停回开头，没看它是不是真的又长了。于是
//! - 一口气整段到的回答开头落在视口最上面两行里时，头一帧跟着最新的，随便哪一帧重画（改窗口大小、读回放掉的段、计时器）都把它
//!   停回开头，收尾那一行落到看不见的地方；
//! - 往上翻过最新那段的开头再按 Ctrl+End，下一帧照「上一帧开头露着」又停回它的开头。
//!
//! 这里不靠回答流得快慢碰：回答都是打开旧会话时整段读回来的（[`make_replies`]），停不停只看画了哪几帧；按一下键以后等它的
//! 效果画出来再看、再按下一下（滚轮那一格翻过去、Ctrl+End 到了底、打的字出现在输入框里），改大小以后等画完的那一帧
//! （[`Session::frame_at`]）。人自己往上翻着的时候新来的字不许把视口拉走，用停住的回答（闸门）钉死先后。
//!
//! 不能只等「按键以后画完的一帧」（RL-2，2026-12-09 帮手一百七十一）：机器忙的时候，那一帧可能是按键以前就开始画的、还没有
//! 这一下的效果；不等效果就接着按的，几下排在程序后面，等测试记下画面以后才处理。原来往上翻时每看一眼没到就再按一格，翻到了
//! 还有一格排着，记下「翻到的地方」以后视口又往上走了 3 行，看着像新来的字把视口拉走了；Ctrl+End 以后拿到的也可能是按以前的那一帧。

use std::sync::{Arc, Barrier};

use lm2_testkit::{Piece, Reply};

use crate::replies::says;
use crate::support::made::make_replies;
use crate::support::{DONE, Options, Session, served, served_replies};

/// 没有侧边栏的宽度：屏幕上只有正文、输入框。
const COLS: u16 = 100;

/// 不在最底下时浮着的那一行（`ui/bottom_button.rs`，界面文字 `to_bottom`）。
const TO_BOTTOM: &str = "跳转到底部";

/// 滚轮往上一格（SGR 鼠标，指针在正文上）。
const WHEEL_UP: &[u8] = b"\x1b[<64;30;5M";

/// Ctrl+End。
const CTRL_END: &[u8] = b"\x1b[1;5F";

/// 最后一轮回答的条目带的字（前几轮带「前k轮」，认得出是哪一段）。
const LAST: &str = "末轮";

/// 一段 `n` 条的回答：每条一行、带编号好认，最后一条以表情结尾。
fn items(tag: &str, n: usize) -> String {
    (1..=n)
        .map(|i| {
            if i == n {
                format!("- {tag}第 {i} 条：到这里为止 🎉")
            } else {
                format!("- {tag}第 {i} 条：链接顺序照依赖倒过来排")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 最后一条（屏幕上认它）。
fn last(tag: &str, n: usize) -> String {
    format!("{tag}第 {n} 条：到这里为止 🎉")
}

/// 在最底下：最后一条露着、没有「跳转到底部」。
fn at_bottom(screen: &str, end: &str) -> bool {
    screen.contains(end) && !screen.contains(TO_BOTTOM)
}

/// 造好的会话：前面三轮各 12 条（内容比视口多，跟着最新的时贴着底边），最后一轮 `n` 条。交回会话所在的数据根。
fn seed(name: &str, n: usize) -> std::path::PathBuf {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("litemiyu-pty-follow-{name}-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&root));
    let mut replies: Vec<String> = (1..=3).map(|k| items(&format!("前{k}轮"), 12)).collect();
    replies.push(items(LAST, n));
    make_replies(&root, &replies);
    root
}

/// 打开造好的会话（`-c`），`rows` 行高，等最后一轮画出来、收了尾。
fn open(root: &std::path::Path, base_url: &str, rows: u16, end: &str) -> Session {
    let options = Options {
        cols: Some(COLS),
        rows: Some(rows),
        ..Options::default()
    };
    let session = Session::seeded_with(root, base_url, &options, &["-c"]);
    session.wait_until("打开会话、最后一轮画出来", |s| {
        let screen = s.screen();
        screen.contains(end) && screen.contains(DONE)
    });
    session
}

/// 视口顶上那一截（运行状态行在下面，一轮结束时收起，不比）。
fn top(session: &Session) -> String {
    session
        .body()
        .lines()
        .take(20)
        .collect::<Vec<_>>()
        .join("\n")
}

/// 滚轮往上翻一格，等这一格翻过去（视口顶上那一截变了）再交回。
fn wheel_up(session: &Session) {
    let was = top(session);
    session.press(WHEEL_UP);
    session.wait_until("滚轮这一格翻过去", |s| top(s) != was);
}

/// 按 Ctrl+End，等它回到最底下（最后一条 `end` 露着、没有「跳转到底部」），交回那时的屏幕。
fn ctrl_end(session: &Session, end: &str) -> String {
    session.press(CTRL_END);
    session.wait_until("Ctrl+End 回到最底下", |s| at_bottom(&s.screen(), end));
    session.screen()
}

/// 输入框那一行（`❯` 后面的字）。
fn typed(session: &Session) -> String {
    session
        .screen()
        .lines()
        .find(|line| line.contains('❯'))
        .unwrap_or_default()
        .to_owned()
}

/// 输入框里打的那个字：轮换的小贴士里没有的（「拖选正文」里有「文」，删掉以后露出来的贴士会被当成还没删）。
const MARK: char = 'Ж';

/// 只让程序再画两帧，正文什么都不变：输入框里打一个字、等它画出来，再删掉、等它没了。交回那时的屏幕。
fn redraw(session: &Session) -> String {
    session.press(MARK.to_string().as_bytes());
    session.wait_until("输入框里打的字画出来", |s| {
        typed(s).contains(MARK)
    });
    session.press(b"\x7f");
    session.wait_until("输入框里打的字删掉", |s| !typed(s).contains(MARK));
    session.screen()
}

/// 第几行（从 0 数）有这段字。
fn row_with(screen: &str, text: &str) -> Option<usize> {
    screen.lines().position(|l| l.contains(text))
}

#[test]
fn a_reply_that_just_fits_stays_at_the_bottom_when_the_window_is_redrawn_or_resized() {
    let n = 20;
    let end = last(LAST, n);
    let first_item = format!("{LAST}第 1 条：");
    let root = seed("fit", n);
    let server = served(Vec::new());
    // 先在 45 行高的窗口里量最后一轮的第一条画在第几行。跟着最新的时视口贴着底边，窗口矮一行它往上挪一行：照它算出几个窗口
    // 高度，让第一条依次落在屏幕第 4、3、2、1 行（正文区从第 1 行起，上面空一行），回答的开头必定有一回落在视口最上面两行里
    // （不管回答头上有没有空行）。
    let probe = open(&root, &server.base_url, 45, &end);
    let screen = probe.screen();
    assert!(at_bottom(&screen, &end), "回答放得下，在最底下：\n{screen}");
    let at = row_with(&screen, &first_item).expect("第一条画着");
    assert!(at >= 5, "量的窗口里第一条离顶上还有几行：\n{screen}");
    drop(probe);
    let mut landed = Vec::new();
    for want in [4, 3, 2, 1] {
        let rows = 45 - u16::try_from(at - want).expect("行号");
        let session = open(&root, &server.base_url, rows, &end);
        // 只是再画几帧（输入框里打一个字再删掉）：照旧在最底下。
        for k in 0..2 {
            let screen = redraw(&session);
            assert!(
                at_bottom(&screen, &end),
                "{rows} 行高，第 {k} 回重画以后还在最底下：\n{screen}"
            );
        }
        // 照 `follow.py` 改窗口大小：窄一列再改回来，整屏重画。
        for cols in [COLS - 1, COLS] {
            let mark = session.written();
            session.resize(cols, rows);
            session.frame_at(mark, cols);
            let screen = redraw(&session);
            assert!(
                at_bottom(&screen, &end),
                "{rows} 行高，改成 {cols} 列以后还在最底下：\n{screen}"
            );
        }
        landed.push(row_with(&session.screen(), &first_item));
    }
    drop(std::fs::remove_dir_all(&root));
    // 量的那一招成立：第一条真的依次落在第 4、3、2、1 行。
    assert_eq!(
        landed,
        [Some(4), Some(3), Some(2), Some(1)],
        "第一条落在哪一行"
    );
}

#[test]
fn ctrl_end_after_scrolling_above_the_last_reply_lands_at_the_bottom() {
    let n = 60;
    let end = last(LAST, n);
    let root = seed("ctrl-end", n);
    let server = served(vec![says(&["第五轮：接着跟到最底下 ✅"])]);
    let session = open(&root, &server.base_url, 45, &end);
    drop(std::fs::remove_dir_all(&root));
    assert!(
        at_bottom(&session.screen(), &end),
        "长回答整段读回来，跟着最新的：\n{}",
        session.screen()
    );
    // 滚轮往上翻，翻过最后一轮的开头（屏幕上露出前一轮的回答）。
    loop {
        let screen = session.screen();
        if screen.contains("前3轮第 12 条") && screen.contains(TO_BOTTOM) {
            break;
        }
        wheel_up(&session);
    }
    ctrl_end(&session, &end);
    let screen = redraw(&session);
    assert!(at_bottom(&screen, &end), "再画一帧也还在最底下：\n{screen}");
    // 接着说一轮：跟着新的回答走。
    session.type_text("第五问：再说一句");
    session.press_enter();
    let screen = session.wait_done("第五轮：接着跟到最底下 ✅", "第五轮答完");
    assert!(
        !screen.contains(TO_BOTTOM),
        "新的回答跟着最新的：\n{screen}"
    );
}

#[test]
fn scrolled_up_stays_put_while_the_reply_comes_and_follows_again_after_ctrl_end() {
    let root = seed("stay", 12);
    // 第五轮的回答先到三条（放得下），停住；人往上翻以后放行，后面四十条和收尾才到。第六轮是一句短的。
    let head =
        says(&["- 第五轮第 1 条：先到的\n- 第五轮第 2 条：先到的\n- 第五轮第 3 条：先到的\n"]);
    let cut = head
        .rfind(r#"data: {"choices":[{"index":0,"delta":{},"#)
        .expect("有收尾那一段");
    let tail = says(&[&items("第五轮后段", 40)]);
    let gate = Arc::new(Barrier::new(2));
    let server = served_replies(vec![
        Reply::stream(vec![
            Piece::Bytes(head.as_bytes()[..cut].to_vec()),
            Piece::Gate(Arc::clone(&gate)),
            Piece::Bytes(tail.into_bytes()),
        ]),
        Reply::stream(vec![Piece::Bytes(
            says(&["第六轮：短短一句，跟着最新的 ✅"]).into_bytes(),
        )]),
    ]);
    let end = last(LAST, 12);
    let session = open(&root, &server.base_url, 45, &end);
    drop(std::fs::remove_dir_all(&root));
    session.type_text("第五问：慢慢说");
    session.press_enter();
    session.wait_for("第五轮第 3 条：先到的", "先到的三条");
    // 人往上翻（回答还在写）：直到「跳转到底部」浮出来、先到的那几条翻出视口。
    loop {
        let screen = session.screen();
        if screen.contains(TO_BOTTOM) && !screen.contains("第五轮第 3 条") {
            break;
        }
        wheel_up(&session);
    }
    let before = top(&session);
    gate.wait();
    // 后面四十条、收尾都到了（会话日志里记了这一轮收尾）以后再画几帧：看着的地方不动。
    session.wait_until("第五轮收尾记进日志", |s| ended(s) == 5);
    let screen = redraw(&session);
    assert_eq!(
        top(&session),
        before,
        "往上翻着，新来的字不把视口拉走：\n{screen}"
    );
    assert!(
        screen.contains(TO_BOTTOM),
        "还浮着「跳转到底部」：\n{screen}"
    );
    let tail_end = last("第五轮后段", 40);
    ctrl_end(&session, &tail_end);
    let screen = redraw(&session);
    assert!(
        at_bottom(&screen, &tail_end),
        "再画一帧也还在最底下：\n{screen}"
    );
    // 回到底以后接着跟：下一轮的回答画在最底下。
    session.type_text("第六问：再来一句");
    session.press_enter();
    let screen = session.wait_done("第六轮：短短一句，跟着最新的 ✅", "第六轮答完");
    assert!(!screen.contains(TO_BOTTOM), "回到底以后接着跟：\n{screen}");
}

/// 会话日志里收了尾的轮数（`end` 那一条）。
fn ended(session: &Session) -> usize {
    let dir = crate::support::paths::Paths::under(session.data()).sessions();
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(|e| std::fs::read_to_string(e.ok()?.path().join("log.jsonl")).ok())
                .map(|log| {
                    log.lines()
                        .filter(|l| l.starts_with(r#"{"k":"end""#))
                        .count()
                })
                .max()
                .unwrap_or(0)
        })
        .unwrap_or(0)
}
