// 从 `presets.rs` 挪出来（那一份 626 行，超过门禁的 500 行）：`presets.rs` 末尾 `include!` 它，测试还在 `presets` 这一层，名字不变。
// 下面一字未改（旧 `presets.rs` 第 468 行到结尾）。

/// `/status` 框里「预设」那一行写着 `name`：名字一列对齐，「预设」后面空好几格才是值（侧边栏写的是「预设 名字」，只空一格）。
fn status_says(session: &Session, name: &str) -> bool {
    session.screen().lines().any(|line| {
        line.split_once("预设  ")
            .is_some_and(|(_, rest)| rest.trim_start().starts_with(name))
    })
}

/// 开 `/status`，等「预设」那一行写着 `name`，再 `Esc` 关掉。
fn status_shows(session: &Session, name: &str, shot: &str) {
    session.type_text("/status");
    session.wait_for("/status", "打的字");
    session.press_enter();
    session.wait_for("当前工作目录", "状态框");
    session.wait_until("状态框里写着预设", |s| status_says(s, name));
    session.shot(shot);
    session.press(b"\x1b");
    session.wait_until("状态框关了", |s| !s.screen().contains("当前工作目录"));
}

/// 预设名写在哪（LM-33，2026-11-21 项目主人：「切换预设之后底部没有必要出现预设信息。预设信息应该出现在/status面板中」）：
/// 输入框下面那一行不写；`/status` 第一段写这个会话用的（还没开会话的写下一个新会话会用的）；宽窗口的侧边栏照旧写。`cols`
/// 列宽的窗口走一遍：130 列开了会话有侧边栏，90 列没有。
fn the_preset_is_named_where_it_can_be_seen(cols: u16) {
    let server = served(vec![says(&["在。"]); 4]);
    let config = config(
        &server.base_url,
        &format!("[sessions]\ndefault = \"web\"\n\n{TWO}"),
    );
    let options = Options {
        cols: Some(cols),
        ..Options::default()
    };
    let session = Session::launch_with(Some(&config), &[], &[], &options);
    session.wait_for("❯", "输入框");
    session.wait_for("m1 fake", "输入框下面那一行");
    // 首页：输入框下面不写预设名，`/status` 里写新会话会用的默认预设。
    assert!(
        !session.screen().contains("fake · web"),
        "{}",
        session.screen()
    );
    status_shows(&session, "web", &format!("status-default-{cols}"));
    // `/new bare`：还没开的会话换了预设，`/status` 跟着换。
    session.type_text("/new bare");
    session.wait_for("/new bare", "打的字");
    session.press_enter();
    session.wait_until("命令执行了", |s| !s.screen().contains("/new bare"));
    status_shows(&session, "无功能", &format!("status-bare-{cols}"));
    assert!(
        !session.screen().contains("· 无功能"),
        "{}",
        session.screen()
    );
    session.type_text("/new web-lite");
    session.wait_for("/new web-lite", "打的字");
    session.press_enter();
    session.wait_until("命令执行了", |s| !s.screen().contains("/new web-lite"));
    session.type_text("头一句");
    session.press_enter();
    session.wait_for("在。", "她回了");
    assert_eq!(wait_tools(&session, &server, "头一句"), ["read"]);
    match cols >= 120 {
        // 宽窗口：侧边栏会话那一段写着。
        true => {
            session.wait_for("预设 web-lite", "侧边栏");
        }
        // 窄窗口没有侧边栏。
        false => {
            assert!(!session.screen().contains("预设 web-lite"), "没有侧边栏");
        }
    }
    assert!(
        !session.screen().contains("fake · web-lite"),
        "输入框下面不写：{}",
        session.screen()
    );
    session.shot(&format!("session-{cols}"));
    // 会话开了：`/status` 写它钉着的那一个。
    status_shows(&session, "web-lite", &format!("status-session-{cols}"));
}

#[test]
fn a_wide_window_names_the_preset_in_status_and_the_sidebar_not_under_the_input_box() {
    the_preset_is_named_where_it_can_be_seen(130);
}

#[test]
fn a_narrow_window_names_the_preset_in_status_not_under_the_input_box() {
    the_preset_is_named_where_it_can_be_seen(90);
}

/// 屏幕上写着 `text` 的那一行，和 `text` 从第几列起（宽字算两列）。
fn place_of(session: &Session, cols: u16, text: &str) -> Option<(u16, u16)> {
    let row = session.row_of(0, text)?;
    let all = session.columns(0, cols);
    let line = all.lines().nth(usize::from(row))?;
    let before = &line[..line.find(text)?];
    let col: usize = before
        .chars()
        .map(|c| {
            if c.is_ascii() || "│●❯╭╰─·".contains(c) {
                1
            } else {
                2
            }
        })
        .sum();
    Some((u16::try_from(col).ok()?, row))
}

/// `/preset` 的框里点一行等于在它上面按回车（同 `/model`、`/sessions` 的框）：设为默认预设，会话还没开的同时切过去。
fn clicking_a_row_sets_the_default(cols: u16) {
    let server = served(vec![says(&["在。"]); 4]);
    let config = config(&server.base_url, TWO);
    let options = Options {
        cols: Some(cols),
        ..Options::default()
    };
    let session = Session::launch_with(Some(&config), &[], &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text("/preset");
    session.wait_for("选择、新建、编辑预设", "命令列表");
    session.press_enter();
    session.wait_for("自带 · 默认 · 当前会话", "列表到了");
    session.shot(&format!("click-before-{cols}"));
    let (col, row) = place_of(&session, cols, "web-lite").expect("列表里有 web-lite");
    session.click(col + 1, row);
    session.wait_for("已切换并设为默认：web-lite", "点一下就办了");
    session.wait_until("写进了配置", |s| {
        written(s).contains("default = \"web-lite\"")
    });
    session.shot(&format!("click-after-{cols}"));
    assert!(!session.screen().contains("s 只切换"), "框关了");
    session.type_text("点了以后");
    session.press_enter();
    session.wait_for("在。", "她回了");
    assert_eq!(wait_tools(&session, &server, "点了以后"), ["read"]);
    // 会话开了以后点一行：同回车，当场把这个会话换过去、设成默认（2026-11-30 起；原来只改默认），会话还是这一个。
    session.wait_done("在。", "这一轮收了尾");
    session.type_text("/preset");
    session.wait_for("选择、新建、编辑预设", "命令列表");
    session.press_enter();
    session.wait_for("web-lite  默认 · 当前会话", "列表到了");
    let (col, row) = place_of(&session, cols, "无功能  自带").expect("列表里有无功能");
    session.click(col + 1, row);
    session.wait_for("已切换并设为默认：无功能", "点一下就换了");
    session.wait_for("预设已换成「无功能」", "正文一行旁白");
    session.wait_until("写进了配置", |s| {
        written(s).contains("default = \"bare\"")
    });
    session.shot(&format!("click-fixed-{cols}"));
    assert!(session.screen().contains("点了以后"), "还是这个会话");
}

#[test]
fn clicking_a_preset_in_the_list_is_enter_on_it_in_a_wide_window() {
    clicking_a_row_sets_the_default(130);
}

#[test]
fn clicking_a_preset_in_the_list_is_enter_on_it_in_a_narrow_window() {
    clicking_a_row_sets_the_default(90);
}
