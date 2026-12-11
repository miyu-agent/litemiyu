//! 排着的话的两处补充（WD-2，2026-12-04 项目主人定）：
//!
//! - `Ctrl+Enter` 只在还有没被任何请求带上的排着的话（或者输入框里有字）时才打断这一轮；被在路上的请求带上、模型还没回字的已经
//!   在路上了（随请求发出时就进了正文，QV-1），不打断（打断反而让它们留在被打断的一轮里没人回应），回答照常出来。
//! - 别的会话发来的话排着时退不回（不是你打的）：点它不退回到输入框，它照常交给 AI。

use std::sync::OnceLock;
use std::time::Duration;

use lm2_testkit::{Piece, Reply};

use crate::cli::{serve, stream, until};
use crate::replies::{calls, says, says_then_calls};
use crate::support::{Options, Session, served_by};

const A: &str = "先读一下 a.txt 🙂";
const B: &str = "不用做手机版，中文结尾";
const SAID: &str = "照常的回答 ✅";

fn narrow() -> Options {
    Options {
        cols: Some(100),
        ..Options::default()
    }
}

/// 随请求发出的那一刻就进正文（QV-1，2026-12-11 项目主人）：排队区里没有它，正文里有。
fn in_conversation(session: &Session, words: &str) {
    session.wait_until("带上了：进了正文、不再排着", |s| {
        let screen = s.screen();
        !screen.contains(&format!("↳ {words}"))
            && screen
                .lines()
                .any(|l| l.contains(words) && !l.contains('❯'))
    });
}

#[test]
fn ctrl_enter_does_not_interrupt_for_words_already_on_their_way() {
    // 头一次请求先回半句、停 3 秒再调 `read`，这时说的 B 排着；结果以后的那次请求带上 B，5 秒不回字再答。
    let body = says_then_calls("我先看看 🙂", "read", r#"{"file_path":"a.txt"}"#);
    let cut = body.find("data:").map_or(0, |first| {
        body[first + 5..]
            .find("data:")
            .map_or(0, |at| first + 5 + at)
    });
    let server = serve(vec![
        Reply::stream(vec![
            Piece::Bytes(body.as_bytes()[..cut].to_vec()),
            Piece::Wait(Duration::from_secs(3)),
            Piece::Bytes(body.as_bytes()[cut..].to_vec()),
        ]),
        Reply::stream(vec![
            Piece::Wait(Duration::from_secs(5)),
            Piece::Bytes(says(&[SAID]).into_bytes()),
        ]),
        stream(says(&["不该有这一次"])),
    ]);
    let session = Session::start_with(&server.base_url, &[("a.txt", "文件里的字😀\n")], &narrow());
    session.wait_for("❯", "输入框");
    session.type_text(A);
    session.press_enter();
    session.wait_for("我先看看", "头一次请求回了半句");
    session.type_text(B);
    session.press_enter();
    until("结果以后的那次请求带上了 B", || {
        server.talks().get(1).is_some_and(|t| t.contains(B))
    });
    in_conversation(&session, B);
    // 输入框空着，排着的只有已经在路上的那一句：不打断。
    session.press(b"\x1b[13;5u");
    session.wait_done(SAID, "带上它的那次照常答完");
    let screen = session.screen();
    assert!(!screen.contains("已中断"), "没有打断：\n{screen}");
    assert_eq!(server.talks().len(), 2, "没有另起一次请求");
}

static SLOW: OnceLock<String> = OnceLock::new();

/// 慢的那个窗口：说「慢慢想」的那一次等 8 秒再答；另一个窗口叫她发一句给它。
fn answer(body: &str) -> String {
    let tool = body.contains(r#""role":"tool""#);
    if body.contains("发给慢的那个窗口") {
        return if tool {
            says(&["发过去了。"])
        } else {
            let to = SLOW.get().expect("先记下慢的那个窗口的会话");
            calls(
                "send_message",
                &format!(r#"{{"to":"{to}","message":"别处的话 🙂"}}"#),
            )
        };
    }
    if body.contains("慢慢想") && !body.contains("别处的话") {
        std::thread::sleep(Duration::from_secs(8));
        return says(&["想好了。"]);
    }
    if body.contains("别处的话") {
        return says(&["收到别处的话了。"]);
    }
    says(&["在。"])
}

/// 两下 `Esc` 的规矩（`docs/zh/guide/interface.md`「回答过程中」）：你的话已经随请求发出、模型还没有回应时按两下 `Esc`，这一轮
/// 照样被打断，这句话留在被打断的这一轮里，AI 不回应它（不另开一轮）。AF-4 给 `Ctrl+Enter` 改了这种情形，两下 `Esc` 不跟着变。
#[test]
fn esc_esc_leaves_words_already_on_their_way_in_the_interrupted_turn() {
    const C: &str = "再说一句，表情结尾 🐍";
    const C_SAID: &str = "回的是后来那一句 ✅";
    let body = says_then_calls("我先看看 🙂", "read", r#"{"file_path":"a.txt"}"#);
    let cut = body.find("data:").map_or(0, |first| {
        body[first + 5..]
            .find("data:")
            .map_or(0, |at| first + 5 + at)
    });
    let server = serve(vec![
        Reply::stream(vec![
            Piece::Bytes(body.as_bytes()[..cut].to_vec()),
            Piece::Wait(Duration::from_secs(3)),
            Piece::Bytes(body.as_bytes()[cut..].to_vec()),
        ]),
        Reply::stream(vec![
            Piece::Wait(Duration::from_secs(20)),
            Piece::Bytes(says(&["不该等到这一份"]).into_bytes()),
        ]),
        stream(says(&[C_SAID])),
    ]);
    let session = Session::start_with(&server.base_url, &[("a.txt", "文件里的字😀\n")], &narrow());
    session.wait_for("❯", "输入框");
    session.type_text(A);
    session.press_enter();
    session.wait_for("我先看看", "头一次请求回了半句");
    session.type_text(B);
    session.press_enter();
    until("结果以后的那次请求带上了 B", || {
        server.talks().get(1).is_some_and(|t| t.contains(B))
    });
    in_conversation(&session, B);
    session.press(b"\x1b");
    session.wait_for("再按一次 Esc 中断", "第一下只提示");
    session.press(b"\x1b");
    session.wait_for("已中断", "两下 Esc 打断了这一轮");
    // 接着说一句：只为它开一轮。B 要是另开了一轮，第三份回答就被它拿走了，这一句等不到回答。
    session.type_text(C);
    session.press_enter();
    session.wait_done(C_SAID, "后来那一句答完");
    assert_eq!(server.talks().len(), 3, "B 没有另开一轮");
    let last = server.talks().pop().expect("有请求");
    assert!(
        last.contains(B) && last.contains(C),
        "B 留在日志里，跟着后来那一句带上"
    );
}

#[test]
fn words_from_another_session_cannot_be_taken_back_into_your_input() {
    let base_url = served_by(answer);
    let slow = Session::start_with(&base_url, &[], &narrow());
    slow.wait_for("❯", "输入框");
    slow.type_text("你好");
    slow.press_enter();
    slow.wait_for("在。", "会话开好了");
    let sessions = crate::support::paths::Paths::under(slow.data()).sessions();
    let id = std::fs::read_dir(sessions)
        .expect("会话目录在")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .next()
        .expect("有一个会话");
    SLOW.get_or_init(|| id);
    slow.type_text("慢慢想一下 🐍");
    slow.press_enter();
    let me = slow.another(&[]);
    me.wait_for("❯", "输入框");
    me.type_text("发给慢的那个窗口一句");
    me.press_enter();
    me.wait_for("发过去了。", "那边发出去了");
    // 慢的那个窗口在回答，别处的话排着。
    let row = {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            let screen = slow.screen();
            if let Some(row) = screen
                .lines()
                .position(|l| l.contains('↳') && l.contains("别处的话"))
            {
                break row;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "没等到排着的别处的话：\n{screen}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    slow.click(12, u16::try_from(row).expect("行"));
    slow.wait_done("收到别处的话了。", "别处的话照常交给了 AI");
    let screen = slow.screen();
    assert!(
        !screen
            .lines()
            .any(|l| l.contains('❯') && l.contains("别处的话")),
        "没有退回到输入框：\n{screen}"
    );
}
