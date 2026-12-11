//! 排着的话随请求发出的那一刻就进正文（QV-1，2026-12-11 项目主人：「排队的消息已经发出去了，那么就不应该还是排队的样子了」）：
//! `model.called` 的 `seen` 够着它的序号，前面那段时间线收起，它接在后面，接着的步另起一段；排队区只剩还没发出的。模型还没回字
//! 的那一阵它照旧退得回（WD-1），回了头一段以后照原来「听到了」的样子记着（`takeback`）。

use super::super::{Kind, Transcript};
use super::apply;
use crate::core::{Block, EndReason, Push, ToolStatus};

/// 一次请求发出去了，带上了第 `seen` 条为止。
fn sent(seen: u64) -> Push {
    Push::Sent {
        seen,
        changed: false,
        summary: false,
    }
}

/// 第一句（第 1 条）开了第 2 轮，第一次请求想了一下。
fn started() -> Transcript {
    let mut t = Transcript::default();
    t.user("先跑一下 🙂".into(), Vec::new());
    apply(
        &mut t,
        vec![
            Push::UserMessage(1),
            Push::TurnStarted(2, Some(1)),
            sent(1),
            Push::Heard(1),
            Push::BlockStart {
                index: 0,
                block: Block::Reasoning,
            },
            Push::Delta {
                index: 0,
                text: "第一步".into(),
            },
            Push::BlockEnd(0),
        ],
    );
    t
}

/// 看得见的你说的话（不算排着的），照先后。
fn said(t: &Transcript) -> Vec<String> {
    t.entries
        .iter()
        .filter(|e| e.kind == Kind::User && !e.queued && !e.hidden)
        .map(|e| e.text.clone())
        .collect()
}

/// 排队区里的几句。
fn queued(t: &Transcript) -> Vec<String> {
    t.queued().map(|e| e.text.clone()).collect()
}

#[test]
fn words_go_into_the_conversation_when_a_request_carries_them_请求带上就进正文() {
    let mut t = started();
    t.user("顺便看看 README，中文结尾".into(), Vec::new());
    apply(&mut t, vec![Push::UserMessage(5)]);
    assert_eq!(
        queued(&t),
        ["顺便看看 README，中文结尾"],
        "还没被带上：排着"
    );
    // 下一次请求带上了它，模型还一个字没回。
    apply(&mut t, vec![sent(5)]);
    assert!(queued(&t).is_empty(), "排队区空了");
    assert_eq!(said(&t), ["先跑一下 🙂", "顺便看看 README，中文结尾"]);
    let kinds: Vec<(Kind, Option<bool>)> = t
        .entries
        .iter()
        .map(|e| (e.kind.clone(), e.segment.as_ref().map(|s| s.finished)))
        .collect();
    assert_eq!(
        kinds,
        [
            (Kind::User, None),
            (Kind::Steps, Some(true)),
            (Kind::User, None)
        ],
        "前面那段时间线收起，这句接在后面"
    );
    let entry = t.entries.last().expect("有这一句");
    assert_eq!(entry.turn, Some(2), "归到在跑的这一轮");
    assert!(!t.unsent_queued(), "没有还没发出的");
    // 回了字：接着的步另起一段，这句不挪。
    apply(
        &mut t,
        vec![
            Push::Heard(5),
            Push::BlockStart {
                index: 0,
                block: Block::Reasoning,
            },
            Push::BlockEnd(0),
        ],
    );
    let kinds: Vec<Kind> = t.entries.iter().map(|e| e.kind.clone()).collect();
    assert_eq!(kinds, [Kind::User, Kind::Steps, Kind::User, Kind::Steps]);
}

#[test]
fn only_words_not_yet_sent_stay_queued_只剩没发出的排着() {
    let mut t = started();
    t.user("带上的这句 🐍".into(), Vec::new());
    apply(&mut t, vec![Push::UserMessage(5), sent(5)]);
    t.user("晚了一步的这句".into(), Vec::new());
    apply(&mut t, vec![Push::UserMessage(7)]);
    assert_eq!(queued(&t), ["晚了一步的这句"], "排队区只剩还没发出的");
    assert!(t.unsent_queued(), "`Ctrl+Enter` 为它打断");
    assert_eq!(said(&t), ["先跑一下 🙂", "带上的这句 🐍"]);
}

#[test]
fn a_later_request_puts_the_words_after_what_the_earlier_one_did_第二次请求带上的在第一次做的事后面()
 {
    let mut t = started();
    t.user("补充一句 ✅".into(), Vec::new());
    apply(&mut t, vec![Push::UserMessage(5)]);
    // 在路上的第一次请求接着说了话、调了工具，结果回来以后第二次请求才带上它。
    apply(
        &mut t,
        vec![
            Push::BlockStart {
                index: 1,
                block: Block::Text,
            },
            Push::Delta {
                index: 1,
                text: "我先看看".into(),
            },
            Push::BlockEnd(1),
            Push::BlockStart {
                index: 2,
                block: Block::ToolCall("shell".into()),
            },
            Push::BlockEnd(2),
            Push::Calls(vec!["c1".into()]),
            Push::ToolResult {
                call_id: "c1".into(),
                status: ToolStatus::Ok,
                text: "a.txt".into(),
                said: None,
                display: Default::default(),
                detail: None,
            },
            sent(5),
        ],
    );
    let shown: Vec<(Kind, String)> = t
        .entries
        .iter()
        .filter(|e| !e.queued)
        .map(|e| (e.kind.clone(), e.text.clone()))
        .collect();
    assert_eq!(
        shown,
        [
            (Kind::User, "先跑一下 🙂".to_string()),
            (Kind::Steps, String::new()),
            (Kind::Reply, "我先看看".to_string()),
            (Kind::Steps, String::new()),
            (Kind::User, "补充一句 ✅".to_string()),
        ],
        "第一次请求说的、做的在它上面"
    );
    assert!(
        t.entries
            .iter()
            .filter_map(|e| e.segment.as_ref())
            .all(|s| s.finished),
        "前面的时间线都收起了"
    );
}

#[test]
fn words_carried_by_a_resent_request_join_the_ones_already_carried_撤掉重发又带上一句拼成一段() {
    // 第一次请求带上了第一句、一个字没回；又说了一句，撤掉重发带上两句。同两句一起被听到（重放时也是这样）：拼成一段。
    let mut t = started();
    t.user("第一句补充".into(), Vec::new());
    apply(&mut t, vec![Push::UserMessage(5), sent(5)]);
    t.user("第二句补充 🎉".into(), Vec::new());
    apply(&mut t, vec![Push::UserMessage(6), sent(6)]);
    assert!(queued(&t).is_empty());
    assert_eq!(said(&t), ["先跑一下 🙂", "第一句补充\n第二句补充 🎉"]);
}

#[test]
fn taking_back_carried_words_removes_them_from_the_conversation_退回带上了的话从正文里拿掉() {
    // WD-1：带上了、模型还没回字的退得回（`Ctrl+C`、`/undo`），字回到输入框，正文里撤掉。拼成一段的拆得开。
    let mut t = started();
    t.user("第一句补充".into(), Vec::new());
    t.user("第二句补充 🎉".into(), Vec::new());
    apply(
        &mut t,
        vec![Push::UserMessage(5), Push::UserMessage(6), sent(6)],
    );
    assert_eq!(said(&t), ["先跑一下 🙂", "第一句补充\n第二句补充 🎉"]);
    // `/undo` 退最新的那一句。
    apply(&mut t, vec![Push::Withdrawn(vec![6])]);
    let back: Vec<String> = t.take_returned().into_iter().map(|r| r.text).collect();
    assert_eq!(back, ["第二句补充 🎉"]);
    assert_eq!(said(&t), ["先跑一下 🙂", "第一句补充"], "留下的那句还在");
    // `Ctrl+C` 退回剩下的。
    apply(&mut t, vec![Push::Withdrawn(vec![5])]);
    let back: Vec<String> = t.take_returned().into_iter().map(|r| r.text).collect();
    assert_eq!(back, ["第一句补充"]);
    assert_eq!(said(&t), ["先跑一下 🙂"], "正文里撤掉了");
    assert!(queued(&t).is_empty());
}

#[test]
fn ctrl_c_returns_carried_and_queued_words_in_order_带上的和排着的一起退回照先后() {
    let mut t = started();
    t.user("带上的 🙂".into(), Vec::new());
    apply(&mut t, vec![Push::UserMessage(5), sent(5)]);
    t.user("排着的".into(), Vec::new());
    apply(
        &mut t,
        vec![Push::UserMessage(6), Push::Withdrawn(vec![5, 6])],
    );
    let back: Vec<String> = t.take_returned().into_iter().map(|r| r.text).collect();
    assert_eq!(back, ["带上的 🙂", "排着的"]);
    assert_eq!(said(&t), ["先跑一下 🙂"]);
    assert!(queued(&t).is_empty());
}

#[test]
fn carried_words_count_as_opening_only_once_the_model_answers_回了头一段才算开口的那几句() {
    // 守原来的 `takeback`：带上了、还没回字时它们由核心退回（`message.withdrawn`），不当成开这一段的话撤这一轮；回了头一段
    // （只在想也算没开口）以后照原来「听到了」时的样子记着。
    let mut t = started();
    t.user("插的一句 🐍".into(), Vec::new());
    apply(&mut t, vec![Push::UserMessage(5), sent(5)]);
    assert!(t.holding(), "还退得回：算排着的");
    assert_eq!(t.takeback(), None, "没回字：不撤这一轮");
    apply(
        &mut t,
        vec![
            Push::Heard(5),
            Push::BlockStart {
                index: 0,
                block: Block::Reasoning,
            },
        ],
    );
    assert!(!t.holding(), "回了头一段：退不回了");
    let back: Vec<String> = t
        .takeback()
        .expect("只在想：还没开口")
        .into_iter()
        .map(|r| r.text)
        .collect();
    assert_eq!(back, ["插的一句 🐍"]);
}

#[test]
fn a_late_sequence_number_carries_the_words_without_hearing_them_序号晚到的照样进正文() {
    // 请求带上它的推送比它落盘的序号先到：配上序号就进正文；那次请求还没回字，照旧退得回。
    let mut t = started();
    t.user("序号晚到的一句".into(), Vec::new());
    apply(&mut t, vec![sent(5), Push::UserMessage(5)]);
    assert!(queued(&t).is_empty());
    assert_eq!(said(&t), ["先跑一下 🙂", "序号晚到的一句"]);
    assert_eq!(t.takeback(), None, "还没回字：不当成开口的那几句");
    assert!(t.holding());
}

#[test]
fn carried_words_stay_in_a_turn_that_ends_before_speaking_没出字就结束的留在这一轮() {
    // 2026-10-23 的场景照旧：带上它的那次请求没出字就被打断，它在这一轮里、收尾那一行上面，不再退得回。
    let mut t = started();
    t.user("插的".into(), Vec::new());
    apply(
        &mut t,
        vec![
            Push::UserMessage(5),
            sent(5),
            Push::TurnEnded(EndReason::Interrupted),
        ],
    );
    let kinds: Vec<Kind> = t.entries.iter().map(|e| e.kind.clone()).collect();
    assert_eq!(kinds, [Kind::User, Kind::Steps, Kind::User, Kind::Done]);
    assert!(!t.holding());
    assert!(t.entries.iter().all(|e| !e.queued));
}

#[test]
fn replaying_a_carried_message_draws_the_same_as_live_重放和现场一样() {
    // 重放（分段载入、`/jump` 读回）里一次请求是「发出去了」紧跟「听到了」：画出来和现场发出时就挪进正文的一样。
    let live = {
        let mut t = started();
        t.user("补充 🙂".into(), Vec::new());
        apply(&mut t, vec![Push::UserMessage(5), sent(5), Push::Heard(5)]);
        t
    };
    let old = {
        let mut t = started();
        t.user("补充 🙂".into(), Vec::new());
        apply(&mut t, vec![Push::UserMessage(5), Push::Heard(5)]);
        t
    };
    let look = |t: &Transcript| -> Vec<(Kind, String, Option<u64>, bool)> {
        t.entries
            .iter()
            .map(|e| (e.kind.clone(), e.text.clone(), e.turn, e.queued))
            .collect()
    };
    assert_eq!(look(&live), look(&old));
    assert_eq!(live.takeback(), old.takeback());
}
