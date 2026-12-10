//! 撤回一轮中途插进去的话（UN-1）：正文里那一句和这一轮在它后面的条目藏起来，这一轮开头那句话、它前面的步留着；撤销说明写那一句。
//! 再撤整轮、恢复整轮以后，中途撤着的那一段照旧藏着；再恢复它才显示回来。

use super::super::{Kind, Transcript};
use super::apply;
use crate::core::{Block, EndReason, Push};

fn step(seen: u64, text: &str) -> Vec<Push> {
    vec![
        Push::Heard(seen),
        Push::BlockStart {
            index: 0,
            block: Block::Reasoning,
        },
        Push::Delta {
            index: 0,
            text: text.into(),
        },
        Push::BlockEnd(0),
    ]
}

/// 看得见的你说的话、撤销说明。
fn said(t: &Transcript) -> Vec<(Kind, String)> {
    (t.entries.iter())
        .filter(|e| !e.hidden && !e.queued && matches!(e.kind, Kind::User | Kind::Undo))
        .map(|e| (e.kind.clone(), e.text.clone()))
        .collect()
}

fn reverted(turn: u64, seq: u64) -> Push {
    Push::Reverted {
        turns: vec![turn],
        seq,
        cause: None,
    }
}

#[test]
fn undoing_words_said_mid_turn_hides_them_and_what_followed_only() {
    let mut t = Transcript::default();
    t.user("先跑一下 🙂".into(), Vec::new());
    apply(
        &mut t,
        vec![Push::UserMessage(1), Push::TurnStarted(1, Some(1))],
    );
    apply(&mut t, step(1, "第一步"));
    t.user("顺便看看 README，中文结尾".into(), Vec::new());
    apply(&mut t, vec![Push::UserMessage(4)]);
    apply(&mut t, step(4, "第二步"));
    apply(&mut t, vec![Push::TurnEnded(EndReason::Completed)]);
    let steps = |t: &Transcript| {
        (t.entries.iter())
            .filter(|e| !e.hidden && e.kind == Kind::Steps)
            .count()
    };
    assert_eq!(steps(&t), 2);
    // 撤插话：它、后面那段步、收尾行藏起来；开头那句和第一段步留着。
    apply(&mut t, vec![reverted(4, 8)]);
    assert_eq!(
        said(&t),
        [
            (Kind::User, "先跑一下 🙂".to_string()),
            (Kind::Undo, "顺便看看 README，中文结尾".to_string()),
        ]
    );
    assert_eq!(steps(&t), 1, "插话以前的那段步留着");
    assert!(
        !t.entries.iter().any(|e| !e.hidden && e.kind == Kind::Done),
        "收尾行在插话后面，跟着藏"
    );
    // 再撤整轮，恢复整轮：插话那一段照旧藏着。
    apply(&mut t, vec![reverted(1, 9)]);
    assert_eq!(steps(&t), 0);
    apply(&mut t, vec![Push::Unreverted(vec![1])]);
    assert_eq!(steps(&t), 1, "整轮回来了，中途撤着的照旧藏着");
    assert!(
        !said(&t)
            .iter()
            .any(|(k, s)| *k == Kind::User && s.contains("README"))
    );
    // 再恢复插话：都回来了，撤销说明去掉。
    apply(&mut t, vec![Push::Unreverted(vec![4])]);
    assert_eq!(steps(&t), 2);
    assert_eq!(
        said(&t),
        [
            (Kind::User, "先跑一下 🙂".to_string()),
            (Kind::User, "顺便看看 README，中文结尾".to_string()),
        ]
    );
    // 重做、编辑认的「最近发出的那一句」是插话。
    assert_eq!(
        t.last_said().map(|e| e.text.as_str()),
        Some("顺便看看 README，中文结尾")
    );
}
