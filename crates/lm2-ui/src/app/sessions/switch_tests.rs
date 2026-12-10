//! 会话的进出那几处先后（2026-11-28 帮手七十九，LM-22、丁 2 第 1～3 处）。不变式：发给引擎的话、对着会话的命令，只在屏幕上
//! 看到的会话就是引擎那头对着的会话时才发；会话线程推来的只画进它自己的那一份正文。
//!
//! 引擎不起（`Core::idle`，发的命令丢掉），引擎的回话照它的样子一条条交给界面。

use crate::app::App;
use crate::app::sessions::Opening;
use crate::config::Config;
use crate::core::{Core, Push, Update};
use crate::input::Draft;
use crate::transcript::Kind;

/// 打开旧会话时说的那一句：中文、表情放在开头、中间、结尾。
const SAID: &str = "🙂这句话是打开的时候打的😀，后面还有字🎉";

/// 开着会话 `session` 的界面。
fn app_in(session: &str) -> App {
    let mut app = App::new(Config::builtin().expect("出厂的配置读得懂"), Core::idle());
    app.core(Update::Ready(session.to_string()));
    app
}

/// 正文里你说的话。
fn said(app: &App) -> Vec<String> {
    app.talk
        .transcript
        .entries
        .iter()
        .filter(|e| e.kind == Kind::User)
        .map(|e| e.text.clone())
        .collect()
}

fn typed(app: &App) -> String {
    app.typing.input.draft().text
}

/// 日志里一行你说的话补发成的推送。
fn user_pushes(text: &str) -> Vec<Push> {
    let line = format!(r#"{{"k":"user","text":"{text}","at":1}}"#);
    crate::core::replay_lines([(0, line.as_bytes())], false)
        .into_iter()
        .filter(|p| !matches!(p, Push::Clock(_)))
        .collect()
}

#[test]
fn what_is_said_while_a_session_is_opening_is_not_sent_and_stays_in_the_input() {
    // 看着 B，要开 A：引擎那头已经对着 A，屏幕上还是 B。
    let mut app = app_in("b");
    app.open_session("a".to_string());
    app.typing.input.editor.set_draft(Draft::plain(SAID));
    let draft = app.typing.input.editor.take_draft();
    app.submit(draft);
    assert!(
        said(&app).is_empty(),
        "没画进 B 的正文（也没发）：{:?}",
        said(&app)
    );
    assert_eq!(typed(&app), SAID, "字留在输入框里");
    let notice = app.typing.notice.as_ref().map(|n| n.text.clone());
    assert_eq!(notice.as_deref(), Some("正在切换会话"));
    // `/new`、打断也一样不发。
    app.typing.input.editor.take_draft();
    app.typing.input.editor.set_draft(Draft::plain("/new"));
    let draft = app.typing.input.editor.take_draft();
    app.submit(draft);
    assert_eq!(
        app.talk.opening,
        Opening::Asked("a".into()),
        "还在开 A，没换成新会话"
    );
    assert_eq!(typed(&app), "/new", "命令放回输入框");
    // 开好了：没发的那句照输入框的规矩归屏幕上原来那个会话（B），换上来的 A 的输入框是它自己的。
    app.typing.input.editor.take_draft();
    app.typing.input.editor.set_draft(Draft::plain(SAID));
    app.core(Update::Opened("a".into()));
    assert_eq!(typed(&app), "", "A 自己的输入框");
    assert_eq!(
        app.typing
            .drafts
            .get("b")
            .map(|d| d.text.clone())
            .as_deref(),
        Some(SAID),
        "那句留作 B 的草稿，切回 B 还在"
    );
    // 补完以前（屏幕上照旧是上一帧）回车也不发；补完了照常发进 A、画在 A 里。
    app.typing.input.editor.set_draft(Draft::plain(SAID));
    let draft = app.typing.input.editor.take_draft();
    app.submit(draft);
    assert!(said(&app).is_empty(), "补完以前不发");
    app.core(Update::Push(Push::Clock(None)));
    assert_eq!(app.talk.opening, Opening::None, "补完了");
    let draft = app.typing.input.editor.take_draft();
    app.submit(draft);
    assert_eq!(
        said(&app),
        vec![SAID.to_string()],
        "补完以后照常发，画在 A 里"
    );
}

#[test]
fn starting_a_session_with_c_sends_what_was_typed_once_it_has_opened() {
    // `-c`、`-s` 起来时还没有原来那个会话：这句话只可能进正在开的那个。补完以前回车不发、字留在框里排着；补完了照常发，画在
    // 它的正文里。
    let mut app = App::new(Config::builtin().expect("出厂的配置读得懂"), Core::idle());
    app.open_session("a".to_string());
    app.typing.input.editor.set_draft(Draft::plain(SAID));
    let draft = app.typing.input.editor.take_draft();
    app.submit(draft);
    assert!(said(&app).is_empty(), "补完以前没发");
    assert_eq!(typed(&app), SAID, "字留在框里");
    app.core(Update::Opened("a".into()));
    assert!(said(&app).is_empty(), "开好了、还在补，没发");
    app.core(Update::Push(Push::Clock(None)));
    assert_eq!(
        said(&app),
        vec![SAID.to_string()],
        "补完了照常发，画在 A 里"
    );
    assert_eq!(typed(&app), "", "发出去了");
    // 开不成的：不发，字留在框里。
    let mut app = App::new(Config::builtin().expect("出厂的配置读得懂"), Core::idle());
    app.open_session("a".to_string());
    app.typing.input.editor.set_draft(Draft::plain(SAID));
    let draft = app.typing.input.editor.take_draft();
    app.submit(draft);
    app.core(Update::OpenFailed {
        taken: true,
        unavailable: false,
        message: String::new(),
    });
    app.core(Update::Push(Push::Clock(None)));
    assert!(said(&app).is_empty(), "开不成的不发");
    assert_eq!(typed(&app), SAID, "字留在框里");
}

#[test]
fn new_from_a_child_session_goes_back_to_the_main_one_first() {
    // 看着子会话时 `/new`：先回主会话再开新的，不然停放着的主会话那一份第一句话以后又换回来。
    let mut app = app_in("main");
    app.enter_child("kid".to_string());
    let (done, _acks) = lm2_core::mpsc::channel();
    app.viewed("kid", (vec![Push::Clock(None)], true), &done);
    assert_eq!(app.talk.viewing(), Some("kid"), "看着子会话");
    app.new_session(None);
    assert!(app.talk.child.is_none(), "回了主会话、换成新的");
    assert_eq!(app.talk.transcript.session, None, "新会话还没开");
    app.core(Update::Ready("new".into()));
    assert_eq!(app.talk.main_session().as_deref(), Some("new"));
    assert!(app.talk.child.is_none(), "没有停放着的旧主会话");
}

#[test]
fn pushes_of_a_session_left_behind_are_not_drawn_into_the_new_one() {
    // `/new` 以后通道里还排着 B 的推送（引擎收到 `New` 才关 B 的闸）：不画进新的那一份。原来推送不带编号
    // （`Update::Push`），照收到的画进当时的正文。
    let mut app = app_in("b");
    app.new_session(None);
    for push in user_pushes("B 的旧话🙂") {
        app.core(Update::PushOf {
            session: "b".into(),
            push,
        });
    }
    assert!(
        said(&app).is_empty(),
        "B 的推送没画进新会话：{:?}",
        said(&app)
    );
    // 新会话自己的照常画（`Ready` 前后都认）。
    for push in user_pushes("新会话的第一句😀") {
        app.core(Update::PushOf {
            session: "new".into(),
            push,
        });
    }
    app.core(Update::Ready("new".into()));
    for push in user_pushes("新会话的第二句🎉") {
        app.core(Update::PushOf {
            session: "new".into(),
            push,
        });
    }
    assert!(
        said(&app).contains(&"新会话的第二句🎉".to_string()),
        "新会话自己的照画：{:?}",
        said(&app)
    );
    // 切到 A 的那一刻：B（还在屏幕上）的照画，A 开好以后 B 的不画。
    let mut app = app_in("b");
    app.open_session("a".to_string());
    for push in user_pushes("B 还在屏幕上😀") {
        app.core(Update::PushOf {
            session: "b".into(),
            push,
        });
    }
    assert_eq!(said(&app).len(), 1, "B 还在屏幕上时 B 的照画");
    app.core(Update::Opened("a".into()));
    for push in user_pushes("B 切走以后🙂") {
        app.core(Update::PushOf {
            session: "b".into(),
            push,
        });
    }
    assert!(
        said(&app).is_empty(),
        "A 开好以后 B 的不画：{:?}",
        said(&app)
    );
}

#[test]
fn laid_out_rows_of_the_old_session_are_let_go_on_the_home_page() {
    // 审计 L-1：首页不画正文，原来那一份排好的行要留到下一次画正文才放；一条几 MB 的回答就是几十 MB。
    let mut app = app_in("a");
    let long: String = (0..300)
        .map(|k| format!("第{k}段，很长的回答😀\n\n"))
        .collect();
    app.talk.transcript.note(Kind::User, "😀问一句".into());
    app.talk
        .transcript
        .note(Kind::Reply, format!("😀开头{long}结尾是中文😀"));
    let id = app.talk.transcript.entries.last().unwrap().id;
    let mut buffer = ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, 80, 20));
    crate::ui::draw(&mut crate::ui::Frame::new(&mut buffer), &mut app);
    assert!(
        app.media.row_cache.borrow().rows_of(id).is_some(),
        "画过：记着"
    );
    assert_eq!(app.media.md_cache.borrow().len(), 1, "画过：记着");
    app.new_session(None);
    let mut buffer = ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, 80, 20));
    crate::ui::draw(&mut crate::ui::Frame::new(&mut buffer), &mut app);
    assert!(app.talk.home(), "回到首页");
    assert_eq!(
        app.media.row_cache.borrow().rows_of(id),
        None,
        "排好的行放掉了"
    );
    assert_eq!(app.media.md_cache.borrow().len(), 0, "回答的行放掉了");
}
