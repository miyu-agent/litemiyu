//! shell 里 `/model 名字`、`/effort 档位`（PK-2，2026-12-05 项目主人：照 `shell.md` 写的做）：名字只对上一个的不弹框、直接换
//! （同回车：也设为默认），留下的那一行照旧；对不上、对上多个的弹框，`/model` 把这个词带进搜索。

use super::{nothing, say, terminal};
use crate::cli::{Home, serve, stream, until};
use crate::replies::says;

/// 两家：`fake` 有 `m1`（默认，三档思考程度）、`m2`、`深度😀`；`other` 也有一个 `m1`。
fn config(base_url: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\nreasoning = [\"low\", \"medium\", \"high\"]\n\n\
         [providers.fake.models.\"m2\"]\nwindow = 64000\n\n[providers.fake.models.\"深度😀\"]\nwindow = 32000\n\n\
         [providers.other]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.other.models.\"m1\"]\nwindow = 128000\n\n[models]\nchat = \"fake/m1\"\n\n[tui]\nkeys = \"arrows\"\n"
    )
}

fn written(home: &Home) -> String {
    std::fs::read_to_string(home.data.join("config/config.toml")).expect("读得了")
}

fn model_of(talks: &[String], at: usize) -> String {
    let json: serde_json::Value = serde_json::from_str(&talks[at]).expect("请求体是 JSON");
    json["model"].as_str().unwrap_or_default().to_string()
}

#[test]
fn a_name_that_matches_one_model_switches_without_a_box() {
    let server = serve(vec![
        stream(says(&["一。"])),
        stream(says(&["二。"])),
        stream(says(&["三。"])),
    ]);
    let home = Home::new(None);
    home.write_config(&config(&server.base_url));
    let token = terminal("named");
    let said = say(&home, &home.work, ("头一句", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    // 不带供应商、大小写不同的模型名，只对上 `fake/m2`。
    let said = say(&home, &home.work, ("/model M2", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let lines = said.lines(120);
    assert!(!lines.iter().any(|l| l.contains('╭')), "没弹框：{lines:#?}");
    assert!(
        lines
            .iter()
            .any(|l| l.contains("已切换模型：") && l.contains("m2")),
        "留下的那一行照旧：{lines:#?}"
    );
    assert!(
        written(&home).contains("chat = \"fake/m2\""),
        "同回车：也设为默认"
    );
    let said = say(&home, &home.work, ("第二句", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    // 中文带表情的名字。
    let said = say(
        &home,
        &home.work,
        ("/model 深度😀", &token, None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert!(!said.lines(120).iter().any(|l| l.contains('╭')));
    let said = say(&home, &home.work, ("第三句", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let talks = server.talks();
    assert_eq!(model_of(&talks, 1), "m2");
    assert_eq!(model_of(&talks, 2), "深度😀");
}

#[test]
fn a_name_that_matches_none_or_several_opens_the_box_with_it_in_the_search() {
    let server = serve(vec![stream(says(&["一。"]))]);
    let home = Home::new(None);
    home.write_config(&config(&server.base_url));
    let token = terminal("named-box");
    let said = say(&home, &home.work, ("头一句", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    for (word, count) in [("m1", "2 个"), ("没有这个😀", "0 个")] {
        let line = format!("/model {word}");
        let said = say(
            &home,
            &home.work,
            (&line, &token, None),
            &[],
            |keys, shown| {
                until("框开了，带着这个词", || {
                    let shown = shown();
                    shown.contains("搜索：") && shown.contains(count)
                });
                keys.write_all(b"\x1b").expect("敲得进");
                keys.flush().expect("敲得进");
            },
        );
        assert_eq!(said.code, Some(0), "{word}：{:?}", said.shown);
    }
    assert!(written(&home).contains("chat = \"fake/m1\""), "什么都没换");
}

#[test]
fn an_effort_level_switches_without_a_box_and_an_unknown_one_opens_it() {
    let server = serve(vec![stream(says(&["一。"]))]);
    let home = Home::new(None);
    home.write_config(&config(&server.base_url));
    let token = terminal("named-effort");
    let said = say(&home, &home.work, ("头一句", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let said = say(
        &home,
        &home.work,
        ("/effort High", &token, None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert!(!said.lines(120).iter().any(|l| l.contains('╭')), "没弹框");
    until("写进了 m1 的默认", || {
        written(&home).contains("effort = \"high\"")
    });
    let said = say(
        &home,
        &home.work,
        ("/effort 最高😀", &token, None),
        &[],
        |keys, shown| {
            // 第一行「默认」（提示行里的「Enter 设默认」不算，CT-9c 改了名）。
            until("框开了", || {
                shown()
                    .lines()
                    .any(|l| l.contains("默认") && !l.contains("设默认"))
            });
            keys.write_all(b"\x1b").expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
}
