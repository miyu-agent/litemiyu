//! `/undo`、`/restore` 和底栏用量那一格：撤回以后上下文当场是撤回点的数（剩下的最后一次回答报的用量），恢复以后是恢复点的；
//! 累计、花费不变（撤回不退钱）。原来上下文停在撤回以前的数，要等下一句话的回答才变。数据在临时目录，模型是本机的假服务器。

use crate::ask_compact::{compacting_config, costing};
use crate::cli::{serve, stream};
use crate::replies::says;
use crate::support::{Options, Session};

/// 底栏用量那一格所在的那一行（只有它写 `/200k(`）。
fn footer(session: &Session) -> String {
    session
        .screen()
        .lines()
        .find(|line| line.contains("/200k("))
        .map(str::to_owned)
        .unwrap_or_default()
}

/// 底栏上下文那一截（`2.1k/200k(1.1%)` 这样的一个词）。
fn context(session: &Session) -> String {
    footer(session)
        .split_whitespace()
        .find(|w| w.contains("/200k("))
        .unwrap_or_default()
        .to_owned()
}

/// 底栏里累计和花费那两截（`Σ…` 起到行尾的字，去掉右边的空白和侧边栏）。
fn totals(line: &str) -> String {
    let at = line.find('Σ').expect("有累计");
    line[at..]
        .split('│')
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned()
}

#[test]
fn undo_and_restore_show_the_context_of_that_point_at_once() {
    // 第一轮报输入 1000（上下文 1012，写 1k），第二轮报 2100（2112，写 2.1k）。
    let server = serve(vec![
        stream(costing(says(&["第一轮的回答🙂"]), 1_000)),
        stream(costing(says(&["第二轮的回答😀"]), 2_100)),
    ]);
    let config = compacting_config(
        &server.base_url,
        "window = 200000\nprice = { input = 2.0, output = 8.0 }",
        "prepare = false",
    );
    let session = Session::launch_with(Some(&config), &[], &[], &Options::default());
    session.wait_for("❯", "输入框");
    session.type_text("第一句：记住紫色🙂");
    session.press_enter();
    session.wait_done("第一轮的回答🙂", "第一轮答完");
    session.wait_until("底栏写上第一轮的数", |s| {
        context(s).starts_with("1k/200k(")
    });
    session.type_text("第二句：再记住蓝色😀");
    session.press_enter();
    session.wait_done("第二轮的回答😀", "第二轮答完");
    session.wait_until("底栏写上第二轮的数", |s| {
        context(s).starts_with("2.1k/200k(")
    });
    // 账交过来以后再记累计和花费（标题请求这类辅助请求也算在里面）。
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let before = totals(&footer(&session));
    assert!(before.contains('$'), "{before}");

    session.type_text("/undo");
    session.press_enter();
    session.wait_for("↶ 已撤回", "撤了第二轮");
    // 不再按任何键：上下文当场是撤回点（第一轮）的数，累计、花费不变。
    session.wait_until("底栏换成撤回点的数", |s| {
        context(s).starts_with("1k/200k(")
    });
    let line = footer(&session);
    assert_eq!(totals(&line), before, "撤回不退钱：{line}");

    // 放回来的那句全选着：打 `/restore` 换掉它。
    session.type_text("/restore");
    session.press_enter();
    session.wait_until("撤销说明那一行去掉了", |s| {
        !s.screen().contains("↶ 已撤回")
    });
    session.wait_until("底栏换回恢复点的数", |s| {
        context(s).starts_with("2.1k/200k(")
    });
    let line = footer(&session);
    assert_eq!(totals(&line), before, "恢复不加钱：{line}");
    assert_eq!(server.talks().len(), 2, "撤回、恢复都没有请求模型");
}

#[test]
fn redo_shows_the_context_of_the_undone_point_while_the_resent_words_wait() {
    // `/redo` 撤掉第二轮、原样重发：重发的那一次请求停住不回，这时底栏的上下文已经是撤回点（第一轮）的数。
    let server = serve(vec![
        stream(costing(says(&["第一轮的回答🙂"]), 1_000)),
        stream(costing(says(&["第二轮的回答😀"]), 2_100)),
        lm2_testkit::Reply::stream(vec![lm2_testkit::Piece::Stall]),
    ]);
    let config = compacting_config(&server.base_url, "window = 200000", "prepare = false");
    let session = Session::launch_with(Some(&config), &[], &[], &Options::default());
    session.wait_for("❯", "输入框");
    session.type_text("第一句🙂");
    session.press_enter();
    session.wait_done("第一轮的回答🙂", "第一轮答完");
    session.type_text("第二句😀");
    session.press_enter();
    session.wait_done("第二轮的回答😀", "第二轮答完");
    session.wait_until("底栏写上第二轮的数", |s| {
        context(s).starts_with("2.1k/200k(")
    });
    session.type_text("/redo");
    session.press_enter();
    session.wait_until("重发的那一次请求发出去了", |_| {
        server.talks().len() == 3
    });
    session.wait_until("底栏换成撤回点的数", |s| {
        context(s).starts_with("1k/200k(")
    });
}

#[test]
fn reopening_after_an_undo_shows_the_context_of_the_undone_point() {
    // 撤回第二轮、退出，再 `-c` 打开：补发照先后收了第二轮的用量，上下文那一格照旧是撤回点（第一轮）的数。
    let server = serve(vec![
        stream(costing(says(&["第一轮的回答🙂"]), 1_000)),
        stream(costing(says(&["第二轮的回答😀"]), 2_100)),
    ]);
    let config = compacting_config(&server.base_url, "window = 200000", "prepare = false");
    let first = Session::launch_with(Some(&config), &[], &[], &Options::default());
    first.wait_for("❯", "输入框");
    first.type_text("第一句🙂");
    first.press_enter();
    first.wait_done("第一轮的回答🙂", "第一轮答完");
    first.type_text("第二句😀");
    first.press_enter();
    first.wait_done("第二轮的回答😀", "第二轮答完");
    first.type_text("/undo");
    first.press_enter();
    first.wait_for("↶ 已撤回", "撤了第二轮");
    first.wait_until("底栏换成撤回点的数", |s| {
        context(s).starts_with("1k/200k(")
    });
    // 放回来的那句全选着：打 `/exit` 换掉它。
    first.type_text("/exit");
    first.press_enter();
    assert!(first.wait_exit(), "退出码 0");
    let again = first.another(&["-c"]);
    again.wait_for("↶ 已撤回", "补发了撤销说明");
    again.wait_until("重开以后底栏是撤回点的数", |s| {
        context(s).starts_with("1k/200k(")
    });
}
