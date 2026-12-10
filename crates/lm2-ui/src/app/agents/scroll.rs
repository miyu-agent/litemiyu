//! 子代理状态行能滚（2026-11-28，项目主人：派了十几个子代理，`↓` 到列出来的最后一个就下不去了）：焦点一路走到每一个，
//! 窗口跟着滚，上下各写还有几个；列表变了焦点还在同一个子代理上；滚轮、点提示行滚列表；窗口矮、只有一个、名字宽都不乱。
//! 不发命令（`Enter` 切进去、点子代理那一行要引擎线程，伪终端测试 `tests/pty/agents_scroll.rs` 守着）。

use crate::term::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};

use crate::app::{AgentRow, App};
use crate::config::Config;
use crate::core::{ChildEnd, Core, JobStart};
use crate::focus::Focus;

fn app() -> App {
    let mut app = App::new(
        Config::builtin().expect("出厂的配置读得懂"),
        Core::new(|_| true),
    );
    app.talk.transcript.user("派很多子代理".into(), Vec::new());
    app
}

fn agent(app: &mut App, job: &str, title: &str) {
    let start = JobStart {
        call_id: format!("call_{job}"),
        job: job.into(),
        agent: true,
        title: title.into(),
        session: Some(format!("s-{job}")),
        fork: false,
        at: None,
    };
    app.talk
        .jobs
        .start(&start, title.into(), std::time::Instant::now());
}

/// 派 `n` 个：任务编号 `j1`…，名字 `活1`…。
fn many(n: usize) -> App {
    let mut app = app();
    for i in 1..=n {
        agent(&mut app, &format!("j{i}"), &format!("活{i}"));
    }
    app
}

fn end(app: &mut App, i: usize) {
    let end = ChildEnd {
        job: format!("j{i}"),
        session: format!("s-j{i}"),
        reason: "done".into(),
        text: String::new(),
        at: None,
    };
    app.talk.jobs.report(&end, std::time::Instant::now());
}

/// 照 `width` × `height` 画一帧，交回每一行的字（去掉行尾空白）。
fn draw(app: &mut App, width: u16, height: u16) -> Vec<String> {
    let mut buffer = Buffer::empty(Rect::new(0, 0, width, height));
    crate::ui::draw(&mut crate::ui::Frame::new(&mut buffer), app);
    (0..height)
        .map(|y| {
            let mut row = String::new();
            let mut x = 0;
            while x < width {
                let symbol = buffer[(x, y)].symbol();
                row.push_str(symbol);
                let wide = unicode_width::UnicodeWidthStr::width(symbol);
                x += u16::try_from(wide.max(1)).unwrap_or(1);
            }
            row.trim_end().to_string()
        })
        .collect()
}

fn key(app: &mut App, code: KeyCode) {
    app.key(KeyEvent::new(code, KeyModifiers::NONE));
}

/// 这一块画出来的：焦点那一行的名字、窗口里的名字、「上面还有」「还有」各写的几个。
#[derive(Debug, Default)]
struct Block {
    focused: Option<String>,
    names: Vec<String>,
    above: Option<usize>,
    below: Option<usize>,
    main_row: usize,
}

fn count(text: &str) -> usize {
    text.chars()
        .filter(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .expect("写着几个")
}

fn block(rows: &[String]) -> Block {
    let main_row = rows
        .iter()
        .position(|r| r.contains("主会话"))
        .expect("主会话那一行");
    let mut out = Block {
        main_row,
        ..Block::default()
    };
    if rows[main_row].starts_with("❯ ") {
        out.focused = Some("主会话".into());
    }
    for row in &rows[main_row + 1..] {
        let body = row.strip_prefix("❯ ").unwrap_or(row.trim_start());
        if let Some(rest) = body.strip_prefix("上面还有") {
            out.above = Some(count(rest));
        } else if let Some(rest) = body.strip_prefix("还有") {
            out.below = Some(count(rest));
        } else if let Some(name) = body
            .strip_prefix("○ ")
            .or_else(|| body.strip_prefix("● "))
            .and_then(|r| r.split_whitespace().next())
        {
            if row.starts_with("❯ ") {
                out.focused = Some(name.to_string());
            }
            out.names.push(name.to_string());
        }
    }
    out
}

#[test]
fn down_reaches_every_one_of_twenty_agents_and_up_comes_back_to_the_main_session() {
    let mut app = many(20);
    key(&mut app, KeyCode::Down);
    let first = block(&draw(&mut app, 60, 20));
    assert_eq!(first.focused.as_deref(), Some("主会话"));
    assert_eq!(first.below, Some(15), "同原来：列 5 个，下面还有 15 个");
    for k in 1..=20 {
        key(&mut app, KeyCode::Down);
        assert_eq!(app.typing.focus, Focus::Agent(k));
        let rows = draw(&mut app, 60, 20);
        let b = block(&rows);
        let want = format!("活{k}");
        assert_eq!(b.focused.as_ref(), Some(&want), "第 {k} 个：{rows:#?}");
        assert_eq!(
            b.main_row, first.main_row,
            "主会话那一行钉着、这一块不变高：{rows:#?}"
        );
        let at = |name: &str| count(name);
        let (top, bottom) = (at(&b.names[0]), at(b.names.last().expect("画了")));
        assert_eq!(b.above.unwrap_or(0), top - 1, "上面没画的：{rows:#?}");
        assert_eq!(b.below.unwrap_or(0), 20 - bottom, "下面没画的：{rows:#?}");
        let lines = b.names.len() + usize::from(b.above.is_some()) + usize::from(b.below.is_some());
        assert_eq!(lines, 6, "子代理加提示行一共 6 行：{rows:#?}");
    }
    let last = block(&draw(&mut app, 60, 20));
    assert_eq!((last.above, last.below), (Some(15), None), "{last:?}");
    for _ in 0..3 {
        key(&mut app, KeyCode::Down);
    }
    assert_eq!(app.typing.focus, Focus::Agent(20), "到最后一个就停，不绕回");
    for k in (1..20).rev() {
        key(&mut app, KeyCode::Up);
        let b = block(&draw(&mut app, 60, 20));
        assert_eq!(b.focused, Some(format!("活{k}")), "往回第 {k} 个：{b:?}");
    }
    key(&mut app, KeyCode::Up);
    let b = block(&draw(&mut app, 60, 20));
    assert_eq!(b.focused.as_deref(), Some("主会话"));
    assert_eq!(
        b.names.first().map(String::as_str),
        Some("活1"),
        "回到最上面"
    );
    key(&mut app, KeyCode::Up);
    assert_eq!(app.typing.focus, Focus::Input, "主会话往上回输入框");
}

#[test]
fn the_focus_stays_on_the_same_agent_when_the_list_changes() {
    let mut app = many(20);
    for _ in 0..=10 {
        key(&mut app, KeyCode::Down);
    }
    let focused = |app: &mut App| block(&draw(app, 60, 20)).focused;
    assert_eq!(focused(&mut app).as_deref(), Some("活10"));
    end(&mut app, 3);
    end(&mut app, 4);
    assert_eq!(focused(&mut app).as_deref(), Some("活10"), "前面报完了两个");
    assert_eq!(app.typing.focus, Focus::Agent(8));
    agent(&mut app, "j21", "活21");
    assert_eq!(focused(&mut app).as_deref(), Some("活10"), "新派了一个");
    end(&mut app, 10);
    assert_eq!(
        focused(&mut app).as_deref(),
        Some("活11"),
        "它自己报完了：落到原来的下一个"
    );
    // 一路到最后一个，它报完了落到上一个。
    for _ in 0..30 {
        key(&mut app, KeyCode::Down);
    }
    assert_eq!(focused(&mut app).as_deref(), Some("活21"));
    end(&mut app, 21);
    assert_eq!(
        focused(&mut app).as_deref(),
        Some("活20"),
        "最后一个没了：落到上一个"
    );
    // 按键之前也找回：x 停的是焦点所在的那一个（这里只看焦点，不发命令）。
    end(&mut app, 19);
    key(&mut app, KeyCode::Up);
    assert_eq!(focused(&mut app).as_deref(), Some("活18"));
    for i in 1..=20 {
        end(&mut app, i);
    }
    let rows = draw(&mut app, 60, 20);
    assert!(!rows.iter().any(|r| r.contains("主会话")), "{rows:#?}");
    assert_eq!(app.typing.focus, Focus::Input, "一个都不列了：回输入框");
    agent(&mut app, "j30", "活30");
    draw(&mut app, 60, 20);
    assert_eq!(app.typing.focus, Focus::Input, "又派了：焦点不自己跳回去");
}

fn mouse(app: &mut App, kind: MouseEventKind, row: u16) {
    let event = MouseEvent {
        kind,
        column: 4,
        row,
        modifiers: KeyModifiers::NONE,
    };
    assert!(app.agents_mouse(event, Position::new(4, row)), "归这一块");
}

#[test]
fn the_wheel_and_the_hint_rows_scroll_the_list_without_moving_the_focus() {
    let mut app = many(20);
    draw(&mut app, 60, 20);
    let area = app.screen.areas.agent_rows;
    assert_eq!(area.height, 7, "主会话、5 个、「还有」都能点");
    assert_eq!(app.screen.agent_rows.last(), Some(&AgentRow::Below));
    mouse(&mut app, MouseEventKind::ScrollDown, area.y + 2);
    let b = block(&draw(&mut app, 60, 20));
    assert_eq!((b.above, b.below), (Some(1), Some(15)), "滚一格：{b:?}");
    assert_eq!(b.names.first().map(String::as_str), Some("活2"));
    assert_eq!(app.typing.focus, Focus::Input, "焦点不挪");
    // 点「还有 N 个」：往下翻一页（窗口里画几个翻几个）。
    let below = area.y + u16::try_from(app.screen.agent_rows.len() - 1).expect("几行");
    mouse(
        &mut app,
        MouseEventKind::Down(crate::term::event::MouseButton::Left),
        below,
    );
    let b = block(&draw(&mut app, 60, 20));
    assert_eq!(b.names.first().map(String::as_str), Some("活6"), "{b:?}");
    assert_eq!(app.screen.agent_rows[1], AgentRow::Above);
    assert_eq!(
        app.screen.agent_rows[2],
        AgentRow::Agent("s-j6".into()),
        "点子代理那一行照滚以后的位置切"
    );
    // 点「上面还有 N 个」：往上翻一页。
    mouse(
        &mut app,
        MouseEventKind::Down(crate::term::event::MouseButton::Left),
        area.y + 1,
    );
    let b = block(&draw(&mut app, 60, 20));
    assert_eq!(b.names.first().map(String::as_str), Some("活2"), "{b:?}");
    for _ in 0..40 {
        mouse(&mut app, MouseEventKind::ScrollDown, area.y + 2);
    }
    let b = block(&draw(&mut app, 60, 20));
    assert_eq!((b.above, b.below), (Some(15), None), "滚到底就停：{b:?}");
    for _ in 0..40 {
        mouse(&mut app, MouseEventKind::ScrollUp, area.y + 2);
    }
    let b = block(&draw(&mut app, 60, 20));
    assert_eq!((b.above, b.below), (None, Some(15)), "滚到顶就停：{b:?}");
    // 焦点进来：窗口照焦点摆，滚轮滚开了也不跳回去，再按 ↓ 才跟回焦点。
    for _ in 0..13 {
        key(&mut app, KeyCode::Down);
    }
    let b = block(&draw(&mut app, 60, 20));
    assert_eq!(b.focused.as_deref(), Some("活12"), "{b:?}");
    for _ in 0..40 {
        mouse(&mut app, MouseEventKind::ScrollUp, area.y + 2);
    }
    let b = block(&draw(&mut app, 60, 20));
    assert_eq!(b.focused, None, "滚开了：焦点那一行不在窗口里：{b:?}");
    key(&mut app, KeyCode::Down);
    let b = block(&draw(&mut app, 60, 20));
    assert_eq!(b.focused.as_deref(), Some("活13"), "按 ↓ 跟回焦点：{b:?}");
}

#[test]
fn short_windows_tiny_limits_and_tiny_lists_do_not_break() {
    for limit in [0, 1, 2, 5] {
        for n in [0, 1, 2, 20] {
            for height in [1, 3, 5, 8, 20] {
                let mut app = many(n);
                app.config.layout.agent_rows = limit;
                for step in 0..25 {
                    key(&mut app, KeyCode::Down);
                    draw(&mut app, 40, height);
                    if step % 7 == 0 {
                        end(&mut app, step / 7 + 1);
                    }
                }
                let area = app.screen.areas.agent_rows;
                for row in area.y..area.y + area.height {
                    mouse(&mut app, MouseEventKind::ScrollDown, row);
                    draw(&mut app, 40, height);
                }
                for _ in 0..25 {
                    key(&mut app, KeyCode::Up);
                    draw(&mut app, 40, height);
                }
                assert_eq!(app.typing.focus, Focus::Input, "{limit} {n} {height}");
            }
        }
    }
}

#[test]
fn wide_names_keep_the_columns_aligned_while_scrolling() {
    let mut app = app();
    let names = [
        "读取🙂表情",
        "ＡＢＣ全角",
        "abc",
        "中文名字很长的一个",
        "e\u{301}组合",
        "🙂",
        "末尾是中文",
    ];
    for (i, name) in names.iter().enumerate() {
        agent(&mut app, &format!("j{i}"), name);
    }
    for _ in 0..names.len() + 1 {
        key(&mut app, KeyCode::Down);
        let rows = draw(&mut app, 60, 20);
        let b = block(&rows);
        let agents: Vec<&String> = rows[b.main_row + 1..]
            .iter()
            .filter(|r| r.ends_with("0s"))
            .collect();
        assert!(!agents.is_empty(), "{rows:#?}");
        let width = |r: &str| unicode_width::UnicodeWidthStr::width(r);
        for r in &agents {
            assert_eq!(width(r), width(agents[0]), "用时那一列对齐：{rows:#?}");
        }
    }
    let b = block(&draw(&mut app, 60, 20));
    assert_eq!(b.focused.as_deref(), Some("末尾是中文"), "{b:?}");
}
