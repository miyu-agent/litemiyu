//! 切不进子会话时引擎回话（清单甲 5，2026-11-28 帮手八十三）：这个窗口里没有它、它的日志也读不了的，交
//! [`Update::Unviewable`]，不再什么都不交（界面原来一直停在「正在切换会话」）。读法换成测试的，不碰真的数据目录。

use std::sync::{Arc, Mutex};

use super::super::{Engine, children};
use crate::core::Update;

fn engine(seen: &Arc<Mutex<Vec<Update>>>) -> Engine {
    let seen = Arc::clone(seen);
    let deliver: crate::core::Deliver =
        Arc::new(move |update: Update| seen.lock().map(|mut s| s.push(update)).is_ok());
    Engine {
        activity: super::super::activity::Activity::new(deliver.clone()),
        deliver,
        not_yet: crate::later::not_yet("zh", "2"),
        language: "zh".to_owned(),
        live: None,
        parked: Vec::new(),
        view: None,
        pending: Default::default(),
        catalog_tried: Default::default(),
        told_ignored: std::cell::RefCell::new(false),
        next_preset: None,
        default_missing: false,
        kids: children::Kids::default(),
        viewing: None,
    }
}

fn gone(_: &str) -> Result<Arc<lm2_core::store::Log>, String> {
    Err("no such session".to_owned())
}

#[test]
fn a_child_that_cannot_be_read_is_answered_with_unviewable_切不进去() {
    let seen = Arc::default();
    let mut engine = engine(&seen);
    engine.view_with(Some("子会话-01😀".to_owned()), gone);
    let seen = seen.lock().expect("拿得到");
    assert!(
        matches!(
            seen.as_slice(),
            [Update::Unviewable { session, message }]
                if session == "子会话-01😀" && message == "no such session"
        ),
        "只交一条「切不进去」：{seen:?}"
    );
    assert!(engine.viewing.is_none(), "照旧看着主会话");
}
