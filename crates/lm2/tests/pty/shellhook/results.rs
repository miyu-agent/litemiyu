//! shell 里斜杠命令办完留下的那一行只写结果（SH-6，2026-12-07 项目主人：「切换会话的时候只需要提示已切换会话：<会话 title> 就可以了，
//! 其他命令也是同理」）；换了思考程度的也留一行（原来什么都不说）。

use super::{nothing, say, terminal};
use crate::cli::{Home, serve, stream};
use crate::replies::says;

/// 一个带三档思考程度的模型。
fn with_efforts(base_url: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\nreasoning = [\"low\", \"medium\", \"high\"]\n\n[models]\nchat = \"fake/m1\"\n\n\
         [tui]\nkeys = \"arrows\"\n"
    )
}

#[test]
fn switching_sessions_new_sessions_and_efforts_leave_only_the_result() {
    let server = serve(vec![
        stream(says(&["第一句的回答"])),
        stream(says(&["第二句的回答"])),
        stream(says(&["换了思考程度以后的回答"])),
    ]);
    let home = Home::new(None);
    home.write_config(&with_efforts(&server.base_url));
    let token = terminal("results");
    let said = say(&home, &home.work, ("头一句话", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let said = say(
        &home,
        &home.work,
        ("/rename 修打包脚本😀", &token, None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);

    // `/new`：只说开了新会话。
    let said = say(&home, &home.work, ("/new", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let lines = said.lines(120);
    assert!(
        lines.iter().any(|l| l.trim() == "已开始新会话"),
        "{lines:#?}"
    );
    assert!(
        !lines.join("\n").contains("下一句话"),
        "不带解释：{lines:#?}"
    );
    let said = say(
        &home,
        &home.work,
        ("新会话里的话", &token, None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);

    // `/sessions 名字`：只说切到了哪个会话。
    let said = say(
        &home,
        &home.work,
        ("/sessions 修打包脚本😀", &token, None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let lines = said.lines(120);
    assert!(
        lines.iter().any(|l| l.trim() == "已切换会话：修打包脚本😀"),
        "{lines:#?}"
    );
    assert!(
        !lines.join("\n").contains("接着说的话"),
        "不带解释：{lines:#?}"
    );

    // `/effort high`：原来什么都不说，现在留一行结果；接着说的话照新的一档发。
    let said = say(
        &home,
        &home.work,
        ("/effort high", &token, None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let lines = said.lines(120);
    assert!(
        lines.iter().any(|l| l.trim() == "已切换思考程度：high"),
        "{lines:#?}"
    );
    let said = say(&home, &home.work, ("接着说", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let talks = server.talks();
    assert_eq!(talks.len(), 3, "斜杠命令都没有发请求");
    assert!(
        talks[2].contains("\"high\""),
        "换了以后发的是 high：{}",
        talks[2]
    );
}

#[test]
fn switching_presets_leaves_only_the_result() {
    // SH-6b：换了预设只留「已切换预设：名字」一句；正文那一行旁白（「预设已换成「名字」」）、`s` 弹的「已切换：名字」都不另印。
    let server = serve(vec![
        stream(says(&["第一句的回答"])),
        stream(says(&["换了预设以后的回答😀"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let token = terminal("preset-result");
    let said = say(&home, &home.work, ("头一句话", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let said = say(
        &home,
        &home.work,
        ("/preset bare", &token, None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let lines = said.lines(120);
    let all = lines.join("\n");
    // 带名字的 `/preset 名字` 同回车：切换并设为默认，结果那一句照它说。
    assert!(
        lines
            .iter()
            .any(|l| l.trim() == "已切换预设并设为默认：无功能"),
        "{lines:#?}"
    );
    assert!(
        !all.contains("预设已换成"),
        "正文那一行旁白不印：{lines:#?}"
    );
    assert!(
        !all.contains("已切换：无功能") && !all.contains("已切换并设为默认"),
        "提示不另印：{lines:#?}"
    );
    let said = say(&home, &home.work, ("接着说", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert!(
        !said.lines(120).join("\n").contains("预设已换成"),
        "下一句也不补印那一行：{:?}",
        said.shown
    );
}
