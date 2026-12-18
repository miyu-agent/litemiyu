//! 密钥的值只进不出（约定总则；2026-12-03 帮手十一，照终端那边 `no_drawn_row_is_a_secret` 的意思）：带着密钥的请求在各种不收、
//! 没通的路上，回答（连同给人看的 `message`）、供应商列表、目录里都没有密钥的原文。
//!
//! 别的测试每条收尾时也核对听到的回答里没有 [`FAKE_KEY`]（[`super::Talk::finish`]）；这一条专门走出错的路。

use lm2_testkit::{Reply, Server};

use super::{FAKE_KEY, Home, Talk, two_providers};
use crate::json::json;

#[test]
fn no_answer_or_error_message_carries_a_key() {
    // 供应商没通时把请求头原样写进报错的正文（有的中转站会这样）：没通的那一句也不能把它带出来。
    let echo = format!(r#"{{"error":{{"message":"bad key: Bearer {FAKE_KEY}"}}}}"#);
    let listing = Reply::error(401, &[("Content-Type", "application/json")], &echo);
    let talking = Reply::error(401, &[("Content-Type", "application/json")], &echo);
    let server = Server::start_listing(vec![talking], listing);
    let home = Home::new("secrets");
    home.write_config(&two_providers(&server.base_url));
    home.write_secrets(&format!("mine = \"{FAKE_KEY}\"\n"));
    let mut talk = Talk::start(&home);
    let base = server.base_url.as_str();
    let tries = [
        // 地址不对、驱动不认、编号撞了：密钥都给了。
        (
            "_litemiyu/providers/add",
            json!({"custom": {"id": "x1", "baseUrl": "不是地址", "key": FAKE_KEY}}),
        ),
        (
            "_litemiyu/providers/add",
            json!({"custom": {"id": "x2", "baseUrl": base, "driver": "nobody", "key": FAKE_KEY}}),
        ),
        (
            "_litemiyu/providers/add",
            json!({"custom": {"id": "fake", "baseUrl": base, "key": FAKE_KEY}}),
        ),
        // 把密钥填进了「环境变量名」那一格。
        (
            "_litemiyu/providers/add",
            json!({"custom": {"id": "x3", "baseUrl": base, "keyEnv": FAKE_KEY}}),
        ),
        // 两样都给。
        (
            "_litemiyu/providers/add",
            json!({"custom": {"id": "x4", "baseUrl": base, "key": FAKE_KEY, "keyEnv": "K"}}),
        ),
        (
            "_litemiyu/providers/add",
            json!({"catalog": "nobody", "key": FAKE_KEY}),
        ),
        (
            "_litemiyu/providers/update",
            json!({"id": "nobody", "key": FAKE_KEY}),
        ),
        (
            "_litemiyu/providers/update",
            json!({"id": "mine", "driver": "nobody", "key": FAKE_KEY}),
        ),
        // 供应商把密钥写回报错的正文：拉列表、测试连接都没通。
        ("_litemiyu/providers/refresh", json!({"id": "mine"})),
        ("_litemiyu/providers/test", json!({"id": "mine"})),
        (
            "_litemiyu/providers/test",
            json!({"id": "mine", "model": "m2"}),
        ),
        // 设置里填了像密钥的字（不收的、收了的都回那一项）。
        (
            "_litemiyu/settings/set",
            json!({"key": "profile.name", "value": FAKE_KEY.repeat(4)}),
        ),
    ];
    for (method, params) in tries {
        let answer = talk.call(method, params);
        assert!(
            !answer.to_string().contains(FAKE_KEY),
            "{method} 的回答带出了密钥：{answer}"
        );
    }
    let listed = talk.ok("_litemiyu/providers/list", json!({}));
    assert!(!listed.to_string().contains(FAKE_KEY), "{listed}");
    let catalog = talk.ok("_litemiyu/providers/catalog", json!({}));
    assert!(!catalog.to_string().contains(FAKE_KEY), "{catalog}");
    talk.finish();
}
