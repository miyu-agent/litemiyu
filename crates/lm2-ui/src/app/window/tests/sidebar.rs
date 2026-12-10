//! 侧边栏「跳转消息」和只留几屏（`transcript/jumps.rs`）：最近几句话所在的段放掉了，侧边栏照小账照样列、箭头照样指、点了照样
//! 跳到（先读回那一段）；撤掉几轮以后往前补上的、撤销说明写的那一句，和全留的一样。

use crate::term::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

use super::{Ui, session};
use crate::app::Spot;
use crate::compat::event::Undid;
use crate::core::{Push, Update};
use crate::transcript::Kind;

/// 宽到画侧边栏的窗口。
const WIDE: (u16, u16) = (160, 40);

/// 点侧边栏「跳转消息」第 `row` 行（标题下面从 0 数），画稳。
fn click_jump(ui: &mut Ui, row: u16) -> Vec<String> {
    let area = ui.app.screen.areas.jumps;
    assert!(row < area.height, "跳转消息有第 {row} 行：{area:?}");
    let click = |kind| MouseEvent {
        kind,
        column: area.x + 3,
        row: area.y + row,
        modifiers: KeyModifiers::NONE,
    };
    ui.app.mouse(click(MouseEventKind::Down(MouseButton::Left)));
    ui.app.mouse(click(MouseEventKind::Up(MouseButton::Left)));
    ui.settle()
}

/// 视口第一行那一条的种类和字。
fn top(ui: &Ui) -> Option<(Kind, String)> {
    let view = &ui.app.screen.view;
    let id = view.rows.entry_at(view.first)?;
    let entries = &ui.app.talk.transcript.entries;
    let entry = entries.iter().find(|e| e.id == id)?;
    Some((entry.kind.clone(), entry.text.clone()))
}

/// 常驻的你说的话有几句。
fn resident_said(ui: &Ui) -> usize {
    let entries = &ui.app.talk.transcript.entries;
    entries.iter().filter(|e| e.kind == Kind::User).count()
}

#[test]
fn sentences_in_shed_pieces_are_still_listed_and_a_click_jumps_to_them() {
    let events = session(60);
    let mut full = Ui::open(&events, usize::MAX, WIDE.0, WIDE.1);
    let mut kept = Ui::open(&events, super::super::SCREENS, WIDE.0, WIDE.1);
    assert_eq!(full.draw(), kept.draw(), "打开以后一样（连侧边栏）");
    let count = kept.app.config.layout.sidebar_jumps;
    assert_eq!(kept.app.screen.jumps.len(), count, "列满了");
    assert!(
        resident_said(&kept) < count,
        "最近几句话不是整段常驻：常驻的只有 {} 句",
        resident_said(&kept)
    );
    let noted = |ui: &Ui| {
        let jumps = &ui.app.screen.jumps;
        jumps.iter().filter(|s| matches!(s, Spot::Said(_))).count()
    };
    assert!(noted(&kept) > 0, "有几行是照小账列的");
    // 一行行点过去（最旧的先点），每一下都和全留的一样：那一句顶到视口第一行（最后几句贴着底，顶不上去，和全留的一样停在底）。
    let mut read_back = 0;
    for row in 0..u16::try_from(count).unwrap_or(0) {
        let shed = matches!(kept.app.screen.jumps[usize::from(row)], Spot::Said(_));
        let (a, b) = (click_jump(&mut full, row), click_jump(&mut kept, row));
        assert_eq!(a, b, "点了第 {row} 行");
        assert_eq!(
            top(&full),
            top(&kept),
            "点了第 {row} 行：视口第一行是同一条"
        );
        if shed && top(&kept).is_some_and(|(kind, _)| kind == Kind::User) {
            read_back += 1;
        }
    }
    assert!(read_back > 0, "点过放掉的段里的一句，读回来顶到了第一行");
    // 回到底：放掉的那几段又放掉，侧边栏照旧。
    let (a, b) = (full.key(KeyCode::End), kept.key(KeyCode::End));
    assert_eq!(a, b, "回到底");
    assert!(noted(&kept) > 0, "回到底以后又照小账列");
}

#[test]
fn undoing_turn_after_turn_lists_the_same_sentences_as_keeping_it_all() {
    let events = session(40);
    let mut full = Ui::open(&events, usize::MAX, WIDE.0, WIDE.1);
    let mut kept = Ui::open(&events, super::super::SCREENS, WIDE.0, WIDE.1);
    let turns: Vec<u64> = events
        .iter()
        .filter(|e| e.line.starts_with(r#"{"k":"user""#))
        .map(|e| e.seq.get())
        .collect();
    let after = events.last().map_or(0, |e| e.seq.get());
    // 从最后一轮起一轮轮撤掉，撤到比侧边栏列的还多：放掉的段里的那几句跟着藏，往前的补上；撤销说明写的是撤掉的那一句。
    for (k, &turn) in turns.iter().rev().take(12).enumerate() {
        let seq = after + k as u64 + 1;
        for ui in [&mut full, &mut kept] {
            ui.app.core(Update::Push(Push::Reverted {
                turns: vec![turn],
                seq,
                cause: None,
            }));
            ui.app.core(Update::Undone {
                restore: false,
                undid: Undid::default(),
            });
        }
        let (a, b) = (full.settle(), kept.settle());
        assert_eq!(a, b, "撤掉第 {k} 下以后一样（连侧边栏）");
        let said = |ui: &Ui| ui.app.typing.input.editor.text().to_string();
        assert_eq!(said(&full), said(&kept), "撤掉第 {k} 下放回输入框的那一句");
        assert!(!said(&kept).is_empty(), "撤掉第 {k} 下放回了那一句");
        for ui in [&mut full, &mut kept] {
            let _taken = ui.app.typing.input.editor.take();
        }
    }
    assert_eq!(kept.app.screen.jumps.len(), full.app.screen.jumps.len());
    super::undo::page_up_and_back(&mut full, &mut kept);
}

/// 2026-11-27 帮手三十九：会话写好 `meta.json`（[`Update::Saved`]）以后「最近会话」记着旧了，画下一帧时重列；只交「一轮结束了」
/// 那一次重列的时候 `meta.json` 可能还没写，列出来的还是旧的先后。
#[test]
fn a_written_meta_makes_the_recent_list_ask_again() {
    let mut ui = Ui::open(&session(1), usize::MAX, WIDE.0, WIDE.1);
    ui.app.core(Update::Sessions {
        listed: Ok(Vec::new()),
        parked: Vec::new(),
    });
    ui.draw();
    assert!(!ui.app.talk.recent.stale, "刚列过的不旧");
    ui.app.core(Update::Saved);
    assert!(ui.app.talk.recent.stale, "写好了 meta.json，列表旧了");
    ui.draw();
    assert!(!ui.app.talk.recent.stale, "看得到侧边栏的那一帧重列了");
}

/// 2026-11-28 帮手六十三：重列回来的会话只差上次有动静的时刻、轮数（每轮写好 `meta.json` 以后侧边栏重列一次，多半就是这样）：
/// 主循环不为它画一帧（`app/quiet.rs`）；照样画一帧，屏幕上一行都不变。标题变了的、手上那一份旧了的、会话列表的框开着的照画。
#[test]
fn a_relisting_that_differs_only_in_time_and_turns_needs_no_frame() {
    use crate::compat::session::{Listed, SessionId};
    use crate::incoming::Incoming;
    use crate::time::Timestamp;
    let one = |minute: i64, turns: u64, title: &str| Listed {
        id: SessionId::parse("0192f3a0-1111-7abc-8def-0000aaaaaaaa").expect("编号的写法"),
        title: title.to_string(),
        cwd: "/w".to_string(),
        last_active: Timestamp::from_unix_millis(1_800_000_000_000 + minute * 60_000)
            .expect("在范围里"),
        turns,
        open: false,
        busy: false,
        preview: String::new(),
    };
    let listing = |minute, turns, title| {
        Incoming::Core(Update::Sessions {
            listed: Ok(vec![one(minute, turns, title)]),
            parked: Vec::new(),
        })
    };
    let mut ui = Ui::open(&session(1), usize::MAX, WIDE.0, WIDE.1);
    ui.app.core(Update::Sessions {
        listed: Ok(vec![one(0, 1, "甲")]),
        parked: Vec::new(),
    });
    let before = ui.settle();
    assert!(
        before.iter().any(|row| row.contains('甲')),
        "侧边栏列着它：{before:#?}"
    );
    let later = listing(5, 2, "甲");
    assert!(ui.app.quiet(&later), "只差时刻、轮数：不用画");
    let Incoming::Core(update) = later else {
        unreachable!()
    };
    ui.app.core(update);
    assert_eq!(ui.settle(), before, "照样画一帧，一行都不变");
    assert!(!ui.app.quiet(&listing(5, 2, "乙")), "标题变了：要画");
    ui.app.core(Update::Saved);
    assert!(
        !ui.app.quiet(&listing(5, 2, "甲")),
        "手上那一份旧了：要画（画的那一帧重列）"
    );
    ui.settle();
    ui.app.boxes.sessions = Some(crate::session_list::SessionList::default());
    assert!(
        !ui.app.quiet(&listing(9, 3, "甲")),
        "会话列表的框开着（框里写时刻、轮数）：要画"
    );
}
