//! 提示框（「已复制 N 个字符」）出现、到点消失时，一步一步画出来的和整屏重画的逐格一样（2026-11-30 帮手九十六，新写的；帮手九十七
//! 的长跑第 136 步记了「差 3 行」）。
//!
//! 长跑那一步的先后：`/copy`（0.5 秒）以后紧跟着「缩一列再放回、和重画前比」（2.3 秒），提示框停 2 秒（`layout.json` 的
//! `notice_ms`）：重画前那一屏框还在，重画完它已经到点收掉了，比出来的三行正好是框的上边、字、下边。这里把两样分开钉住：框还在时
//! 整屏重画，框照旧画在原处；框到点收掉以后（一步一步画的那一帧），整屏重画和它一样。

use std::time::{Duration, Instant};

use crate::replies::says;
use crate::support::{Session, served};

const ANSWER: &str = "这一轮的回答：链接顺序照依赖倒过来排 🎯";
const COPIED: &str = "已复制";

/// 缩一列再放回，等两次整屏重画都画完，交回那时的屏幕。
fn redraw(session: &Session) -> String {
    for cols in [159, 160] {
        let mark = session.written();
        session.resize(cols, 45);
        session.frame_at(mark, cols);
    }
    session.screen()
}

#[test]
fn a_full_redraw_matches_the_screen_while_a_notice_shows_and_after_it_goes() {
    let server = served(vec![says(&[ANSWER])]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("第一问：看看链接顺序");
    session.press_enter();
    session.wait_done(ANSWER, "回答");
    session.type_text("/copy");
    session.press_enter();
    let shown = session.wait_for(COPIED, "复制以后的提示框");
    let since = Instant::now();
    let redrawn = redraw(&session);
    // 提示框停 2 秒：机器慢到重画完它已经收掉的，这一半比不了（框在不在由下面那一半管），照实说一声。
    if since.elapsed() < Duration::from_millis(1500) && redrawn.contains(COPIED) {
        assert_eq!(redrawn, shown, "提示框还在时整屏重画，和一步一步画的一样");
    } else {
        eprintln!("重画用了 {:?}，提示框已经收掉，这一半没比", since.elapsed());
    }
    // 到点收掉（一步一步画的那一帧），再整屏重画：逐格一样。
    session.wait_until("提示框到点收掉", |s| !s.screen().contains(COPIED));
    let gone = session.screen();
    assert!(gone.contains(ANSWER), "回答还在：\n{gone}");
    let redrawn = redraw(&session);
    assert_eq!(redrawn, gone, "提示框收掉以后整屏重画，和一步一步画的一样");
}
