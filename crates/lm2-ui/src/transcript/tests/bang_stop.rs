//! 打断你用 `!` 打的命令（U-5，2026-12-07 协调人定）：进程起来了（引擎推了那一次空的 `ShellLive`）就算这一轮做了事，两下
//! `Esc`、`Ctrl+C` 打断时不撤回；还没起来的（刚开轮、还没 fork）照旧撤得回。

use super::super::Transcript;
use super::apply;
use crate::core::{Push, ShellRan};

/// 你打了 `!sleep 30`，开了第 1 轮，还没起进程。
fn asked() -> Transcript {
    let mut t = Transcript::default();
    apply(
        &mut t,
        vec![
            Push::Said {
                seq: 1,
                text: "sleep 30".into(),
            },
            Push::ShellAsked(1),
            Push::TurnStarted(1, Some(1)),
        ],
    );
    t
}

#[test]
fn a_bang_whose_process_has_not_started_can_still_be_taken_back() {
    let t = asked();
    assert!(t.untouched().is_some(), "还没起进程：两下 Esc 照旧撤回");
}

#[test]
fn a_bang_whose_process_started_counts_as_work_done() {
    let mut t = asked();
    apply(
        &mut t,
        vec![Push::ShellLive {
            message: 1,
            text: String::new(),
        }],
    );
    assert_eq!(t.untouched(), None, "进程起来了：不撤回");
    assert_eq!(t.takeback(), None, "Ctrl+C 也不撤回");
    apply(
        &mut t,
        vec![Push::ShellRan(ShellRan {
            message: 1,
            exit: None,
            signal: Some(15),
            duration_ms: Some(2000),
            text: String::new(),
            reason: Some("interrupted".into()),
        })],
    );
    assert_eq!(t.untouched(), None, "跑完（被打断）了也照样算做了事");
}
