//! 「这项功能还没有接上（阶段 N）」（`resources/lm2/<语言>.json` 的 `cli.not_yet`，阶段 1 加的）：搬过来的界面里，调到还没有
//! 接上新主干的地方（缝下面的桩、阶段 3 的外围、阶段 2 块五的写回配置）都照它说。

/// 编进程序的两份：`zh`、`en`。
const TEXTS: [(&str, &str); 2] = [
    (
        "zh",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/lm2/zh.json"
        )),
    ),
    (
        "en",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/lm2/en.json"
        )),
    ),
];

/// `language`（`zh`、`en`，别的当英文）的那一句，`{stage}` 换成 `stage`。编进程序的读不懂（测试守着）的写编号。
pub fn not_yet(language: &str, stage: &str) -> String {
    let json = TEXTS
        .iter()
        .find(|(code, _)| *code == language)
        .map_or(TEXTS[1].1, |(_, json)| json);
    let value: crate::json::Value = crate::json::from_str(json).unwrap_or_default();
    value["cli"]["not_yet"]
        .as_str()
        .unwrap_or("not_yet ({stage})")
        .replace("{stage}", stage)
}

#[cfg(test)]
mod tests {
    #[test]
    fn both_languages_say_it_with_the_stage() {
        assert_eq!(super::not_yet("zh", "2"), "这项功能还没有接上（阶段 2）");
        assert_eq!(
            super::not_yet("en", "3"),
            "This feature is not connected yet (stage 3)"
        );
        assert_eq!(super::not_yet("fr", "3"), super::not_yet("en", "3"));
    }
}
