//! 读回的提问记在哪（蓝图「确认和提问的抽屉」第 1、6 条）：问过的几道题照调用编号留一份（读到回答时写结果要用它的题目），了结过的
//! 调用记下（先来了结、后来问的不记）。调用编号只在一个会话里唯一，一律连问的会话一起认。旧日志里问过人的确认（RM-1 以后只在读回
//! 时有）只记问过。2026-12-14 起只有读回旧会话时才有（CT-3b 删了 `ask_user`）。

use std::collections::{HashMap, HashSet};

use super::Asked;

/// 哪个会话（整个编号）的哪次调用。
type Key = (String, String);

/// 问过的、了结过的。
#[derive(Debug, Default)]
pub struct Asks {
    known: HashMap<Key, Asked>,
    /// 旧日志里问过人、还没定的确认。
    before: HashSet<Key>,
    settled: HashSet<Key>,
}

fn key(owner: &str, call_id: &str) -> Key {
    (owner.to_string(), call_id.to_string())
}

impl Asks {
    /// 会话 `owner` 来了一问：了结过的不记。
    pub fn asked(&mut self, owner: &str, asked: Asked) {
        let key = key(owner, &asked.call_id);
        if !self.settled.contains(&key) {
            self.known.insert(key, asked);
        }
    }

    /// 这一次调用了结了；交回问的那几道题（写结果用）。
    pub fn settle(&mut self, owner: &str, call_id: &str) -> Option<Asked> {
        let key = key(owner, call_id);
        self.settled.insert(key.clone());
        self.before.remove(&key);
        self.known.remove(&key)
    }

    /// 旧日志里问过人的一次确认：了结过的不记。
    pub fn asked_before(&mut self, owner: &str, call_id: &str) {
        let key = key(owner, call_id);
        if !self.settled.contains(&key) {
            self.before.insert(key);
        }
    }

    /// 旧日志里的确认定了：了结这一次调用，交回问过没有（问过的才写结果）。
    pub fn decided(&mut self, owner: &str, call_id: &str) -> bool {
        let key = key(owner, call_id);
        self.settled.insert(key.clone());
        self.known.remove(&key);
        self.before.remove(&key)
    }

    /// 会话 `owner` 开了新的一轮：它了结过的调用编号不再挡着（先了结后问只在同一轮里）。
    pub fn new_turn(&mut self, owner: &str) {
        self.settled.retain(|(who, _)| who != owner);
    }
}

#[cfg(test)]
mod tests {
    use super::Asks;
    use crate::drawer::Asked;

    fn asked(call: &str) -> Asked {
        crate::json::from_value(crate::json::json!({
            "call_id": call, "questions": [{"question": "好吗？", "options": [{"label": "好"}]}]
        }))
        .unwrap()
    }

    #[test]
    fn a_settled_call_is_not_asked_again() {
        let mut asks = Asks::default();
        asks.asked("s1", asked("c1"));
        assert!(asks.settle("s1", "c1").is_some(), "写结果要用它的题目");
        asks.asked("s1", asked("c1"));
        assert!(asks.settle("s1", "c1").is_none(), "先了结、后问的不记");
        assert!(asks.settle("s1", "c2").is_none());
        asks.asked("s2", asked("c1"));
        assert!(asks.settle("s2", "c1").is_some(), "别的会话同一个编号照记");
    }
}
