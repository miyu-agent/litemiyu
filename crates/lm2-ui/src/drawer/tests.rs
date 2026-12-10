//! 抽屉（蓝图「确认和提问的抽屉」）：选、勾、进编辑写「其他」、按 n 补充、换题、「确认」页、交回去的形状、
//! 了结以后留什么。要人确认的那一半 2026-12-05 去掉了（RM-1）：旧日志里问过人的确认只留「不允许」那一行（[`super::denied`]）。

use crate::term::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{Answer, Asked, Decided, Decision, Drawer, Drawers, Edit, Item, Outcome, Report, Step};
use crate::config::Config;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn typed(d: &mut Drawer, text: &str) {
    for c in text.chars() {
        d.key(key(KeyCode::Char(c)));
    }
}

/// 核心推的样本（`docs/designs/samples/events/`）：照它的 `body` 读。
fn sample<T: crate::json::FromJson>(jsonl: &str) -> T {
    let event: crate::json::Value = crate::json::from_str(jsonl.lines().next().unwrap()).unwrap();
    crate::json::from_value(event["body"].clone()).unwrap()
}

/// 仓库里的事件样本（`docs/designs/samples/events/`，从 Miyu 搬来）。
fn events(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/designs/samples/events")
        .join(name);
    std::fs::read_to_string(&path).expect("仓库里有这份样本")
}

fn asked() -> Asked {
    sample(&events("question.asked.jsonl"))
}

/// 两道题：第一道单选（带短名），第二道能多选（没有短名）。
fn two() -> Asked {
    crate::json::from_value(crate::json::json!({
        "call_id": "c1",
        "questions": [
            {"header": "build", "question": "删不删？",
             "options": [{"label": "删掉"}, {"label": "保留", "description": "只清缓存", "preview": "┌─┐\n└─┘"}]},
            {"question": "要哪几样？", "multiple": true,
             "options": [{"label": "甲"}, {"label": "乙"}, {"label": "丙"}]}
        ]
    }))
    .unwrap()
}

fn answers(step: Step) -> Vec<Answer> {
    match step {
        Step::Done(Outcome::Answered(a)) => a.answers,
        other => panic!("没交：{other:?}"),
    }
}

fn picked(labels: &[&str]) -> Answer {
    Answer {
        picked: labels.iter().map(|s| (*s).to_string()).collect(),
        ..Answer::default()
    }
}

#[test]
fn the_kernel_samples_read_and_there_is_no_decline() {
    let d = Drawer::question(asked());
    // 两个选项，接着「输入其他答案」；没有「不回答」（第 3 条）。
    assert_eq!(
        d.items(0),
        vec![Item::Choice(0), Item::Choice(1), Item::Other]
    );
    assert!(!d.has_review(), "一道题没有「确认」页");
    assert!(Drawer::question(two()).has_review());
}

#[test]
fn one_question_submits_on_enter_and_the_shape_is_question_answered() {
    let mut d = Drawer::question(asked());
    d.key(key(KeyCode::Down));
    let got = answers(d.key(key(KeyCode::Enter)));
    assert_eq!(got, vec![picked(&["保留"])]);
    // 交给会话的回答：每道题选了哪几项，没写的是空的。
    let reply = super::Answered {
        call_id: "call_77_1".into(),
        answers: got,
    }
    .reply();
    assert_eq!(
        reply,
        crate::compat::event::Answer::Questions(vec![crate::compat::event::Response {
            picked: vec!["保留".into()],
            text: None,
            notes: None,
        }])
    );
}

#[test]
fn several_questions_walk_to_the_review_page_and_submit_there() {
    let mut d = Drawer::question(two());
    assert_eq!(d.key(key(KeyCode::Enter)), Step::Stay);
    assert_eq!(d.tab, 1, "跳到下一道没答的");
    // 能多选：空格勾上甲、丙，Enter 交这一道；都答了，到「确认」页，不直接交。
    d.key(key(KeyCode::Char(' ')));
    d.key(key(KeyCode::Down));
    d.key(key(KeyCode::Down));
    d.key(key(KeyCode::Char(' ')));
    assert_eq!(d.key(key(KeyCode::Enter)), Step::Stay);
    assert!(d.on_review(), "都答了到「确认」页");
    let got = answers(d.key(key(KeyCode::Enter)));
    assert_eq!(got, vec![picked(&["删掉"]), picked(&["甲", "丙"])]);
}

#[test]
fn unanswered_questions_are_submitted_empty_from_the_review_page() {
    let mut d = Drawer::question(two());
    // 第一道不答，直接换到「确认」页交：没答的那道是空的回答。
    d.key(key(KeyCode::Left));
    assert!(d.on_review(), "往左绕到「确认」页");
    let got = answers(d.key(key(KeyCode::Enter)));
    assert_eq!(got, vec![Answer::default(), Answer::default()]);
}

#[test]
fn multiple_with_nothing_checked_is_left_unanswered() {
    // 2026-10-20 项目主人：「我明明什么都没选，它怎么自动推荐了」：一个没勾按 Enter，这一道算没答，接着往下，不交光标那一项。
    let mut d = Drawer::question(two());
    d.key(key(KeyCode::Right));
    d.key(key(KeyCode::Down));
    assert_eq!(d.key(key(KeyCode::Enter)), Step::Stay);
    assert_eq!(d.tab, 0, "第一道还没答：跳回去");
    assert_eq!(d.answers[1], None, "没勾的不替人选");
    // 勾了的照勾的交。
    d.key(key(KeyCode::Right));
    d.key(key(KeyCode::Char(' ')));
    assert_eq!(d.key(key(KeyCode::Enter)), Step::Stay);
    assert_eq!(d.answers[1], Some(picked(&["乙"])));
}

#[test]
fn ticking_a_multiple_choice_answers_it_without_enter() {
    // 2026-10-21 项目主人：「多选题勾选之后就应该算是提交了内容，而不是必须要回车。现在选了内容如果直接切题目，就不算提交」。
    let mut d = Drawer::question(two());
    d.key(key(KeyCode::Right));
    d.key(key(KeyCode::Down));
    d.key(key(KeyCode::Char(' ')));
    assert_eq!(d.answers[1], Some(picked(&["乙"])), "勾上就记下");
    d.key(key(KeyCode::Left));
    assert_eq!(d.tab, 0);
    assert_eq!(d.answers[1], Some(picked(&["乙"])), "切走了照样算答了");
    d.key(key(KeyCode::Right));
    d.key(key(KeyCode::Char(' ')));
    assert_eq!(d.answers[1], None, "全取消了算没答");
}

#[test]
fn other_needs_enter_to_edit_and_enter_saves_it() {
    let mut d = Drawer::question(asked());
    d.key(key(KeyCode::Down));
    d.key(key(KeyCode::Down));
    assert_eq!(d.current(), Some(Item::Other));
    // 没进编辑：打的数字是选第几项，不是字。
    assert_eq!(d.editing, None);
    assert_eq!(d.key(key(KeyCode::Enter)), Step::Stay);
    assert_eq!(d.editing, Some(Edit::Other), "Enter 才进编辑");
    typed(&mut d, "先 2 天");
    d.key(key(KeyCode::Backspace));
    d.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT));
    typed(&mut d, "再说");
    // Esc 只退出编辑，字留着。
    assert_eq!(d.key(key(KeyCode::Esc)), Step::Stay);
    assert_eq!(d.editing, None);
    d.key(key(KeyCode::Enter));
    let got = answers(d.key(key(KeyCode::Enter)));
    assert_eq!(got[0].text.as_deref(), Some("先 2 \n再说"));
    assert!(got[0].picked.is_empty());
}

#[test]
fn n_adds_notes_without_picking_other() {
    let mut d = Drawer::question(asked());
    d.key(key(KeyCode::Char('n')));
    assert_eq!(d.editing, Some(Edit::Notes));
    typed(&mut d, "顺便清 target");
    d.key(key(KeyCode::Enter));
    assert_eq!(d.editing, None, "Enter 保存补充");
    let got = answers(d.key(key(KeyCode::Char('1'))));
    assert_eq!(got[0].picked, vec!["删掉".to_string()]);
    assert_eq!(got[0].notes.as_deref(), Some("顺便清 target"));
}

#[test]
fn escape_while_writing_notes_throws_them_away() {
    // 2026-10-20 项目主人：「esc 之后应该清空补充内容而不是还留着，因为 esc 可能代表着要换选项」。
    let mut d = Drawer::question(asked());
    d.key(key(KeyCode::Char('n')));
    typed(&mut d, "写了一半");
    d.key(key(KeyCode::Esc));
    assert_eq!(d.editing, None);
    let got = answers(d.key(key(KeyCode::Char('1'))));
    assert_eq!(got[0].notes, None, "补充清掉了");
}

#[test]
fn digits_pick_the_nth_item() {
    let mut d = Drawer::question(asked());
    assert_eq!(
        answers(d.key(key(KeyCode::Char('1'))))[0],
        picked(&["删掉"])
    );
    let mut d = Drawer::question(asked());
    assert_eq!(d.key(key(KeyCode::Char('3'))), Step::Stay);
    assert_eq!(d.editing, Some(Edit::Other), "第 3 项是「其他」：进编辑");
    let mut d = Drawer::question(asked());
    assert_eq!(d.key(key(KeyCode::Char('9'))), Step::Stay, "没有第 9 项");
}

#[test]
fn esc_twice_within_the_window_cancels() {
    use std::time::{Duration, Instant};
    let window = Duration::from_millis(1500);
    let t0 = Instant::now();
    let mut d = Drawer::question(asked());
    // 第一下只是准备好，提示再按一次；过了时限再按，重新算第一下。
    assert_eq!(d.key(key(KeyCode::Esc)), Step::Escape);
    assert_eq!(d.escape(t0, window), Step::Stay);
    assert!(d.armed(t0, window));
    let late = t0 + Duration::from_millis(2000);
    assert!(!d.armed(late, window), "过了时限提示消失");
    assert_eq!(d.escape(late, window), Step::Stay);
    // 中间按了别的键：也重新算。
    d.key(key(KeyCode::Down));
    assert!(!d.armed(late, window));
    assert_eq!(d.escape(late, window), Step::Stay);
    let soon = late + Duration::from_millis(300);
    assert_eq!(d.escape(soon, window), Step::Done(Outcome::Cancelled));
    // 编辑时 Esc 先退出编辑，不算第一下。
    let mut d = Drawer::question(asked());
    d.key(key(KeyCode::Char('n')));
    assert_eq!(d.key(key(KeyCode::Esc)), Step::Stay);
    assert_eq!(d.editing, None);
    assert!(!d.armed(t0, window));
}

#[test]
fn drawers_open_one_at_a_time() {
    let mut desk = Drawers::default();
    desk.push(Drawer::question(asked()));
    desk.push(Drawer::question(two()));
    assert!(desk.open() && !desk.current.as_ref().unwrap().has_review());
    assert!(!desk.finish().unwrap().has_review());
    assert!(desk.open(), "排着的下一个打开");
    assert!(desk.current.as_ref().unwrap().has_review());
}

#[test]
fn what_is_left_behind() {
    let texts = Config::builtin().unwrap().text().drawer.clone();
    // 提问（DR-2）：每一问先写问题的原文（不写短名 `build`），下面「→ 回答」，补充接在后面；一共几问另交。
    let mut d = Drawer::question(two());
    d.key(key(KeyCode::Char('n')));
    typed(&mut d, "快点");
    d.key(key(KeyCode::Enter));
    d.key(key(KeyCode::Enter));
    let Step::Done(outcome) = ({
        d.key(key(KeyCode::Right));
        d.key(key(KeyCode::Enter))
    }) else {
        panic!("没交");
    };
    assert_eq!(
        d.report(&outcome, &texts),
        // 头一行「你回答了 N 个问题」由正文那一边加。
        Report::Answers(
            2,
            vec![
                "删不删？".into(),
                "→ 删掉（补充：快点）".into(),
                String::new(),
                "要哪几样？".into(),
                "→ 未回答".into(),
            ]
        )
    );
    // 旧日志里问过人的确认（RM-1 以后只在读回时有）：允许了不留字；不允许红叉，理由带上；没写理由的只写「不允许」。
    let decided = |decision, reason: Option<&str>| Decided {
        call_id: "x".into(),
        decision,
        reason: reason.map(str::to_owned),
    };
    assert_eq!(
        super::denied(&decided(Decision::Once, None), &texts),
        Report::Nothing
    );
    assert_eq!(
        super::denied(&decided(Decision::Deny, Some("不要😀")), &texts),
        Report::Denied("不允许 · 不要😀".into(), String::new())
    );
    assert_eq!(
        super::denied(&decided(Decision::Deny, None), &texts),
        Report::Denied("不允许".into(), String::new())
    );
    // 2026-10-22 项目主人：理由有几行的，那一行露出一串「↵」。只写第一行接「…」，全文点开看。
    assert_eq!(
        super::denied(&decided(Decision::Deny, Some("第一行\n第二行")), &texts),
        Report::Denied("不允许 · 第一行 …".into(), "第一行\n第二行".into())
    );
    // 2026-10-11 项目主人：取消一定顺带打断这一轮，那一步的结果、「已中断」已经说了，不再写「提问已取消」。
    assert_eq!(d.report(&Outcome::Cancelled, &texts), Report::Nothing);
}

#[test]
fn vim_keys_move_and_turn_pages_while_not_typing() {
    // 2026-10-11 项目主人：「问问题抽屉不支持 vimkey 是个问题」。没在写字时 `j` `k` 上下、`h` `l` 换题，同引导。
    let mut d = Drawer::question(two());
    d.key(key(KeyCode::Char('j')));
    assert_eq!(d.cursor[0], 1, "j 往下");
    d.key(key(KeyCode::Char('k')));
    assert_eq!(d.cursor[0], 0, "k 往上");
    d.key(key(KeyCode::Char('l')));
    assert_eq!(d.tab, 1, "l 下一题");
    d.key(key(KeyCode::Char('h')));
    assert_eq!(d.tab, 0, "h 上一题");
    d.key(key(KeyCode::Char('n')));
    typed(&mut d, "jk");
    assert_eq!(d.notes[0], "jk", "写字时照常打字");
}

mod editing;
mod images;
mod paste;
mod submit;
