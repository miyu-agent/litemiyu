//! 切进子会话没切成时出得来（清单甲 5，2026-11-28 帮手八十三）。`app/window/tests/child.rs` 那两条还关着（等阶段 3 的子代理），
//! 这里只用界面本身、不画整屏。

use crate::config::Config;
use crate::core::{Core, Push, Update};
use crate::term::event::{Event, KeyCode, KeyEvent, KeyModifiers};

use super::App;

const CHILD: &str = "01a1d25e-0c1d-7a3a-b0c2-5d8e0f7a1b2c";

fn app() -> App {
    let mut app = App::new(Config::builtin().expect("出厂的配置读得懂"), Core::idle());
    app.core(Update::Ready("主会话-甲😀".to_string()));
    app
}

fn viewed(pushes: Vec<Push>, first: bool, done: lm2_core::mpsc::Sender<()>) -> Update {
    Update::Viewed {
        session: CHILD.to_string(),
        pushes,
        first,
        done,
    }
}

/// 清单甲 5：引擎没回话（读得很慢，或者底里找不到时什么都不交）时，输入框空着按 `Esc` 不切了，回主会话；晚到的那几块不要。
#[test]
fn esc_gets_out_of_a_switch_the_engine_never_answers_按esc出来() {
    let mut app = app();
    app.enter_child(CHILD.to_string());
    assert!(app.switching(), "在切：命令先不发");
    app.handle(Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
    assert!(app.talk.entering.is_none(), "按 Esc 不切了");
    assert!(!app.switching(), "之后说话不再被挡回");
    let (done, back) = lm2_core::mpsc::channel();
    app.core(viewed(Vec::new(), true, done));
    assert!(back.try_recv().is_ok(), "照样回一声，读日志的那头不卡");
    let (done, _) = lm2_core::mpsc::channel();
    app.core(viewed(vec![Push::Clock(None)], false, done));
    assert!(app.talk.child.is_none(), "没有切进去");
    assert_eq!(
        app.talk.transcript.session.as_deref(),
        Some("主会话-甲😀"),
        "还是主会话"
    );
}

/// 清单甲 5：切进一个引擎找不到的子会话（目录被删了），引擎回「切不进去」，界面不再停在「正在切换会话」：弹一句为什么，
/// 之后说话不再被挡回。别的子会话的「切不进去」不管。
#[test]
fn a_child_the_engine_cannot_find_does_not_leave_the_switch_hanging_切不进去() {
    let mut app = app();
    app.enter_child(CHILD.to_string());
    app.core(Update::Unviewable {
        session: "别的子会话".to_string(),
        message: "no such session".to_string(),
    });
    assert!(app.talk.entering.is_some(), "别人的不算");
    app.core(Update::Unviewable {
        session: CHILD.to_string(),
        message: "no such session".to_string(),
    });
    assert!(app.talk.entering.is_none(), "不切了");
    let note = app.typing.notice.as_ref().map(|n| n.text.clone());
    assert_eq!(
        note.as_deref(),
        Some("无法打开此会话：会话不存在"),
        "弹一句为什么"
    );
    assert!(
        !app.switching(),
        "说话、`/sessions`、`/model` 不再被「正在切换会话」挡回"
    );
    assert!(app.talk.child.is_none(), "照旧看着主会话");
}
