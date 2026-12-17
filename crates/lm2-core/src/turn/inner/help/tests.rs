use super::{MODEL, model};

/// 编进程序的 `subagent` 说明里有那一段原文（换不掉就是说明改了，这里要跟着改）。
#[test]
fn the_builtin_subagent_spec_has_the_model_parameter_to_replace() {
    let all = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/tools-0b.json"));
    assert_eq!(all.matches(MODEL).count(), 1);
}

/// 只列填了的几档，每档写模型；模型名里的引号、中文、表情照 JSON 转义；一档都没填的去掉这个参数。
#[test]
fn only_filled_tiers_are_listed_with_their_models() {
    let got = model(
        &[
            ("normal", "deepseek-v4.1-flash".into()),
            ("lite", "小\"模型\"😀".into()),
        ],
        "gpt-5",
    );
    assert_eq!(
        got,
        r#","model":{"type":"string","enum":["normal","lite"],"description":"Model for the subagent: normal (deepseek-v4.1-flash), lite (小\"模型\"😀, fastest, cheapest). Default: your model (gpt-5)."}"#
    );
    assert_eq!(model(&[], "gpt-5"), "");
}

/// 三档都填了：原来有形容词的（flagship、lite）模型名后面接着写，normal 原来没有、不加（CT-7a2）。
#[test]
fn each_tier_keeps_its_old_words_after_the_model() {
    let got = model(
        &[
            ("flagship", "gpt-5".into()),
            ("normal", "m1".into()),
            ("lite", "x".into()),
        ],
        "m1",
    );
    assert!(
        got.contains(r#""Model for the subagent: flagship (gpt-5, most capable), normal (m1), lite (x, fastest, cheapest). Default: your model (m1).""#),
        "{got}"
    );
}
