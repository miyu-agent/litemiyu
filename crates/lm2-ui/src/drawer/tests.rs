//! 读回的提问答了以后留什么（原来的 `what_is_left_behind`，CT-3b 起照问的几道题和读回的回答算，不再经抽屉作答）。

use super::{Answer, Answered, Asked, Decided, Decision, Report};
use crate::config::Config;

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

#[test]
fn what_is_left_behind() {
    let texts = Config::builtin().unwrap().text().drawer.clone();
    // 提问（DR-2）：每一问先写问题的原文（不写短名 `build`），下面「→ 回答」，补充接在后面；一共几问另交。
    let answered = Answered {
        call_id: "c1".into(),
        answers: vec![
            Answer {
                picked: vec!["删掉".into()],
                notes: Some("快点".into()),
                ..Answer::default()
            },
            Answer::default(),
        ],
    };
    assert_eq!(
        super::report(&two(), &answered, &texts),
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
}
