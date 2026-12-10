//! shell 里 `/sessions 名字`、`/preset 名字`（PK-3）：只对上一个的不弹框、直接办，留下的那一行照旧；对不上的弹框。

use super::{nothing, say, terminal};
use crate::cli::{Home, serve, until};
use crate::replies::says;

/// 照请求回：起标题的回标题；接着第一个终端的会话说的回「接上了。」；别的回「回答。」。
fn answer(body: &str) -> String {
    if !body.contains("\"tools\"") {
        return says(&["标题"]);
    }
    if body.contains("接着说") && body.contains("第一个终端的话") {
        return says(&["接上了。"]);
    }
    says(&["回答。"])
}

#[test]
fn a_session_title_switches_this_terminal_to_it_without_a_box() {
    let base_url = crate::support::served_by(answer);
    let home = Home::new(Some(&base_url));
    let one = terminal("named-one");
    let two = terminal("named-two");
    let said = say(
        &home,
        &home.work,
        ("第一个终端的话", &one, None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let said = say(
        &home,
        &home.work,
        ("/rename 修打包脚本😀", &one, None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let said = say(
        &home,
        &home.work,
        ("第二个终端的话", &two, None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    // 第二个终端带名字切到第一个终端的那个会话。
    let said = say(
        &home,
        &home.work,
        ("/sessions 修打包脚本😀", &two, None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let lines = said.lines(120);
    assert!(!lines.iter().any(|l| l.contains('╭')), "没弹框：{lines:#?}");
    assert!(
        lines
            .iter()
            .any(|l| l.contains("已切换会话：") && l.contains("修打包脚本")),
        "留下的那一行照旧：{lines:#?}"
    );
    let said = say(&home, &home.work, ("接着说", &two, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert!(
        said.lines(120).iter().any(|l| l.contains("接上了。")),
        "接着说的是那个会话：{:?}",
        said.shown
    );
}

#[test]
fn a_preset_name_sets_it_without_a_box_and_an_unknown_one_opens_it() {
    let server = serve(vec![]);
    let home = Home::new(Some(&server.base_url));
    let token = terminal("named-preset");
    let said = say(
        &home,
        &home.work,
        ("/preset 无功能", &token, None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert!(!said.lines(120).iter().any(|l| l.contains('╭')), "没弹框");
    until("设成了默认", || {
        std::fs::read_to_string(home.data.join("config/config.toml"))
            .is_ok_and(|t| t.contains("default = \"bare\""))
    });
    let said = say(
        &home,
        &home.work,
        ("/preset 没有这个😀", &token, None),
        &[],
        |keys, shown| {
            until("弹框", || shown().contains("全部功能"));
            keys.write_all(b"\x1b").expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
}
