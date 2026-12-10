//! 打开旧会话还没补完时说的话（2026-11-28 帮手七十九，LM-22）：原来输入框照常能发，那时说的话落进正在打开的那个会话（引擎一条条
//! 照先后办命令，`Open` 以后办的都对着它），屏幕上却先画在原来那个会话的正文里，换上来以后这句话不见了、只剩模型对它的回答。
//! 不变式：一句话进了哪个会话的日志，换上来以后就在那个会话的屏幕上看得见；补完以前回车不发，字留在输入框里。
//!
//! 打开要一阵子：造一个很长的旧会话（`support/made.rs`），选中它回车以后不等它画出来，紧接着打一句回车。

use crate::replies::says;
use crate::support::made::{make, said};
use crate::support::{Options, Session, served};

/// 造的旧会话有几轮（几十 MB 的日志，补发要几百毫秒以上）。
const TURNS: usize = 40_000;

/// 打开的时候打的那一句：中文、表情放在开头、中间、结尾。
const SAID: &str = "🙂这句话是打开的时候打的😀后面还有字🎉";

/// 数据目录里每个会话的日志。
fn logs(session: &Session) -> Vec<String> {
    let dir = crate::support::paths::Paths::under(session.data()).sessions();
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(|e| std::fs::read_to_string(e.ok()?.path().join("log.jsonl")).ok())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn what_is_said_while_an_old_session_opens_does_not_vanish_into_it() {
    let seed = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("litemiyu-pty-open-typing-{}", std::process::id()));
    make(&seed, TURNS);
    let server = served(vec![
        says(&["B 会话的回答。"]),
        says(&["回答了打开的时候打的那一句。"]),
    ]);
    let session = Session::seeded(&seed, &server.base_url, &Options::default());
    drop(std::fs::remove_dir_all(&seed));
    session.wait_for("❯", "输入框");
    // 新会话 B 里先说一句。
    session.type_text("B 会话第一句🙂");
    session.press_enter();
    session.wait_for("B 会话的回答。", "B 有回答");
    // 列表里第二行是造好的那个（正在用的 B 在第一行）：选中回车，不等它画出来就打一句回车。
    session.type_text("/sessions");
    session.press_enter();
    session.wait_for("未打开", "列表里有造好的那个会话");
    session.press(b"\x1b[B");
    session.press_enter();
    session.type_text(SAID);
    session.press_enter();
    // 开几十 MB 的日志在没优化的测试编法下要几十秒：等得宽一些。
    let last = said(TURNS);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(300);
    while !session.screen().contains(&last) {
        assert!(
            std::time::Instant::now() < deadline,
            "没打开：\n{}",
            session.screen()
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    // 补完以后再等一会儿：发出去了的话这时回答也到了。
    std::thread::sleep(std::time::Duration::from_millis(500));
    let screen = session.screen();
    let flat: String = screen.split_whitespace().collect();
    let logged = logs(&session)
        .iter()
        .filter(|log| log.contains(SAID))
        .count();
    let asked = server
        .received()
        .iter()
        .filter(|body| String::from_utf8_lossy(body).contains(SAID))
        .count();
    if logged > 0 || asked > 0 {
        // 补完以前回车的（这时不该发）不会到这里；补完以后才回车的照常发：要画在屏幕上。
        assert!(
            flat.contains(&SAID.split_whitespace().collect::<String>()),
            "那句话进了日志（{logged} 个会话）、发给了模型（{asked} 次），换上来的会话里却看不见：\n{screen}"
        );
        assert!(
            !screen.contains(&format!("❯ {SAID}")),
            "发出去了的不该还在输入框里：\n{screen}"
        );
    }
}
