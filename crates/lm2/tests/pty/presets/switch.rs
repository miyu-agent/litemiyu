// 说过话的会话里当场换预设（2026-11-30 项目主人：「在非空会话运行 /preset 命令，回车从切换默认修改为切换当前预设」）：`presets.rs`
// 末尾 `include!` 它，名字在 `presets` 这一层。回车当场换、设成默认，`s` 只换这个会话；有可压缩的内容的先问（确认、压缩并切换、
// 取消）；回答进行中按的等这一轮说完再换；换了以后请求照新预设的工具、注入的环境信息，重开、撤回照旧是换过的；子代理、MCP 服务
// 照新的。

/// 两个自己定义的预设：「只读😀」只开 `read`、不注入时间；`kids` 开 `read` 和 `subagent`。
const SWITCH: &str = "[presets.\"只读😀\"]\nunlisted = \"off\"\n\n[presets.\"只读😀\".features]\nread = true\nenv-time = false\n\n\
                      [presets.kids]\nunlisted = \"off\"\n\n[presets.kids.features]\nread = true\nsubagent = true\n";

/// 带着 `said` 的请求里最后一个（压缩的摘要请求在说那一句以前）。
fn last_request(server: &Served, said: &str) -> Option<serde_json::Value> {
    server.received().iter().rev().find_map(|body| {
        let value: serde_json::Value = serde_json::from_slice(body).ok()?;
        value["messages"].to_string().contains(said).then_some(value)
    })
}

/// 请求里的工具名（没带工具的是空的）。
fn names(request: &serde_json::Value) -> Vec<String> {
    request["tools"]
        .as_array()
        .map(|tools| {
            tools
                .iter()
                .filter_map(|tool| tool["function"]["name"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// 请求里带着 `said` 的那一条消息（原文）。
fn message_with(request: &serde_json::Value, said: &str) -> String {
    request["messages"]
        .as_array()
        .and_then(|all| all.iter().rev().find(|m| m.to_string().contains(said)))
        .map(ToString::to_string)
        .unwrap_or_default()
}

/// 正文里有几行收尾行（[`crate::support::DONE`] 打头）：多了一行就是又收了一轮尾。只看左边正文那一块（侧边栏的「跳转消息」
/// 「最近会话」里也写着说过的话）；这几条测试的会话都短，一屏放得下。
fn dones(session: &Session) -> usize {
    session.columns(0, 100).matches(crate::support::DONE).count()
}

/// 说一句 `said`，等这一轮收了尾（带着它的请求到了、正文里多了一行收尾行、回答 `answer` 画出来了），交回带着它的请求。
fn say(session: &Session, server: &Served, said: &str, answer: &str) -> serde_json::Value {
    let before = (server.received().len(), dones(session));
    session.type_text(said);
    session.press_enter();
    session.wait_until("这一轮收了尾", |s| {
        server.received().len() > before.0
            && dones(s) > before.1
            && s.columns(0, 100).contains(answer)
    });
    last_request(server, said).expect("带着它的请求到了")
}

/// 开 `/preset` 的框，等列表到了。
fn open_list(session: &Session) -> String {
    session.type_text("/preset");
    session.wait_for("选择、新建、编辑预设", "命令列表");
    session.press_enter();
    session.wait_for("当前会话", "列表到了")
}

/// 在列表里挪到第 `at` 行（自带的两个是第 0、1 行，自己定义的照名字排）：先挪到最上面再往下数。默认预设那一行选中时行首写 `●`、
/// 不写 `❯`，认不出光标，所以照行数挪。按键照先后办，挪完接着按的键就是在它上面按的。
fn pick(session: &Session, at: usize) {
    for _ in 0..6 {
        session.press(b"\x1b[A");
    }
    for _ in 0..at {
        session.press(b"\x1b[B");
    }
}

#[test]
fn a_spoken_session_switches_presets_on_the_spot_and_keeps_them_when_reopened() {
    let server = served(vec![says(&["在。"]); 12]);
    let config = config(&server.base_url, SWITCH);
    let session = Session::launch(Some(&config), &[], &[]);
    session.wait_for("❯", "输入框");
    let first = say(&session, &server, "第一句😀", "在。");
    assert!(names(&first).len() >= 11, "全部功能：{:?}", names(&first));
    // `s`：只换这个会话。会话短，没有可压缩的内容：不问，当场换。
    let screen = open_list(&session);
    assert!(
        screen.contains("s 只切换") && screen.contains("空格 详情"),
        "按键提示：{screen}"
    );
    pick(&session, 3);
    session.type_text("s");
    session.wait_for("预设已换成「只读😀」", "正文一行旁白");
    session.wait_for("预设 只读😀", "侧边栏跟着换");
    session.shot("switch-s");
    assert!(!written(&session).contains("default"), "默认预设没改");
    assert!(session.screen().contains("第一句😀"), "还是这个会话");
    let second = say(&session, &server, "第二句", "在。");
    assert_eq!(names(&second), ["read"], "下一个请求照新预设的工具");
    let said = message_with(&second, "第二句");
    assert!(
        said.contains("<env ") && !said.contains("time="),
        "新预设不注入时间，环境那一行照它重带：{said}"
    );
    // 回车：换过去，同时设成默认。换进「无功能」：一件工具都没有，回合开始什么都不带。
    open_list(&session);
    pick(&session, 1);
    session.press_enter();
    session.wait_for("预设已换成「无功能」", "正文一行旁白");
    session.wait_until("设成了默认", |s| {
        written(s).contains("default = \"bare\"")
    });
    let third = say(&session, &server, "第三句", "在。");
    assert!(names(&third).is_empty(), "{:?}", names(&third));
    assert!(!message_with(&third, "第三句").contains("<env "), "无功能什么都不带");
    // 再换出来：回到全部功能。
    open_list(&session);
    pick(&session, 0);
    session.type_text("s");
    session.wait_for("预设已换成「全部功能」", "正文一行旁白");
    let fourth = say(&session, &server, "第四句", "在。");
    assert_eq!(names(&fourth), names(&first), "和一开始一样");
    session.type_text("/exit");
    session.wait_for("/exit", "打的字");
    session.press_enter();
    assert!(session.wait_exit(), "退出码 0");
    // 重开：补发照日志写那几行旁白，预设照最后换成的。
    let again = session.another(&["-c"]);
    again.wait_for("第一句😀", "补发了");
    for name in ["只读😀", "无功能", "全部功能"] {
        again.wait_for(&format!("预设已换成「{name}」"), "补发的旁白");
    }
    again.wait_for("预设 全部功能", "侧边栏");
    again.shot("switch-reopened");
    let fifth = say(&again, &server, "第五句", "在。");
    assert_eq!(names(&fifth), names(&first));
    assert!(written(&again).contains("default = \"bare\""), "默认预设还是无功能");
}

#[test]
fn undoing_the_turn_after_a_switch_keeps_the_switched_preset() {
    let server = served(vec![says(&["在。"]); 8]);
    let config = config(&server.base_url, SWITCH);
    let session = Session::launch(Some(&config), &[], &[]);
    session.wait_for("❯", "输入框");
    say(&session, &server, "第一句", "在。");
    open_list(&session);
    pick(&session, 3);
    session.type_text("s");
    session.wait_for("预设已换成「只读😀」", "换了");
    let second = say(&session, &server, "换了以后😀", "在。");
    assert_eq!(names(&second), ["read"]);
    // 撤回换了以后的那一轮：预设不跟着撤（同换模型，不在哪一轮里）。那一句放回输入框，再发一次。
    session.type_text("/undo");
    session.press_enter();
    session.wait_for("↶ 已撤回", "撤了");
    session.wait_until("那一句放回输入框", |s| {
        s.screen().lines().any(|l| l.contains("❯ 换了以后😀"))
    });
    let count = server.received().len();
    session.press_enter();
    session.wait_until("又发了一次、答完了", |s| {
        server.received().len() > count
            && s.columns(0, 100).split_once("↶ 已撤回").is_some_and(|(_, rest)| {
                rest.split_once("在。")
                    .is_some_and(|(_, tail)| tail.contains(crate::support::DONE))
            })
    });
    let again = last_request(&server, "换了以后😀").expect("又发了");
    assert_eq!(names(&again), ["read"], "撤回以后还是换过的");
    session.wait_for("预设 只读😀", "侧边栏");
    session.type_text("/exit");
    session.wait_for("/exit", "打的字");
    session.press_enter();
    assert!(session.wait_exit(), "退出码 0");
    let reopened = session.another(&["-c"]);
    reopened.wait_for("预设 只读😀", "重开以后照旧");
    let third = say(&reopened, &server, "重开以后", "在。");
    assert_eq!(names(&third), ["read"]);
}

/// 说一句够长的话（七万个字粘进来，同 `commands.rs` 的压缩测试），这个会话就有可压缩的内容了。
fn say_long(session: &Session, server: &Served, said: &str) {
    let before = (server.received().len(), dones(session));
    session.type_text(said);
    session.paste(&"x".repeat(70_000));
    session.press_enter();
    session.wait_until("这一轮收了尾", |s| {
        server.received().len() > before.0 && dones(s) > before.1
    });
}

/// 等问的那个框：交回屏幕。
fn wait_asked(session: &Session) -> String {
    session.wait_for("会话中切换预设会导致缓存断裂，确认要继续吗？", "问的那个框")
}

#[test]
fn with_something_to_compact_it_asks_first_and_each_answer_does_what_it_says() {
    let server = served(vec![says(&["在。"]); 12]);
    let config = config(&server.base_url, SWITCH);
    let session = Session::launch(Some(&config), &[], &[]);
    session.wait_for("❯", "输入框");
    say_long(&session, &server, "记住紫色😀");
    open_list(&session);
    pick(&session, 3);
    session.press_enter();
    let screen = wait_asked(&session);
    for choice in ["确认", "压缩并切换", "取消", "Enter 确定"] {
        assert!(screen.contains(choice), "{choice}：{screen}");
    }
    assert!(screen.contains("❯ 确认"), "光标停在「确认」：{screen}");
    assert!(!screen.contains("─ 预设 ─"), "框不写标题：{screen}");
    session.shot("switch-ask");
    // `Esc`：回到列表，什么都不变。
    session.press(b"\x1b");
    session.wait_for("s 只切换", "回到列表");
    session.wait_for("❯ 只读😀", "光标停在问的那一个上");
    // 「取消」：同。
    session.press_enter();
    wait_asked(&session);
    session.press(b"\x1b[B");
    session.press(b"\x1b[B");
    session.wait_for("❯ 取消", "挪到「取消」");
    session.press_enter();
    session.wait_for("s 只切换", "回到列表");
    assert!(!session.screen().contains("预设已换成"), "没换");
    assert!(!written(&session).contains("default"), "回车的连默认也不改");
    session.wait_for("预设 全部功能", "侧边栏还是原来的");
    // 「压缩并切换」：先照 `/compact` 压，压完再换、设默认。摘要请求还是原来的工具。
    let before = server.received().len();
    session.press_enter();
    wait_asked(&session);
    session.press(b"\x1b[B");
    session.wait_for("❯ 压缩并切换", "挪到「压缩并切换」");
    session.press_enter();
    session.wait_for("上下文已压缩", "压完了");
    session.wait_for("预设已换成「只读😀」", "压完再换");
    session.wait_until("设成了默认", |s| {
        written(s).contains("default = \"只读😀\"")
    });
    let summary: Vec<serde_json::Value> = server.received()[before..]
        .iter()
        .filter_map(|body| serde_json::from_slice(body).ok())
        .collect();
    assert!(
        summary.iter().any(|r| names(r).len() >= 11),
        "摘要请求照换以前的预设"
    );
    let after = say(&session, &server, "压完以后", "在。");
    assert_eq!(names(&after), ["read"]);
    // 「确认」：当场换，不压。
    say_long(&session, &server, "又一大段");
    open_list(&session);
    pick(&session, 0);
    session.type_text("s");
    wait_asked(&session);
    let before = server.received().len();
    session.press_enter();
    session.wait_for("预设已换成「全部功能」", "当场换了");
    assert_eq!(server.received().len(), before, "没发摘要请求");
    assert!(
        written(&session).contains("default = \"只读😀\""),
        "s 不动默认"
    );
    let last = say(&session, &server, "确认以后", "在。");
    assert!(names(&last).len() >= 11);
}

#[test]
fn a_compaction_that_fails_leaves_the_preset_as_it_was() {
    let error = lm2_testkit::Reply::error(
        400,
        &[("Content-Type", "application/json")],
        r#"{"error":{"message":"摘要请求被拒了😀"}}"#,
    );
    let ok = || lm2_testkit::Reply::stream(vec![lm2_testkit::Piece::Bytes(says(&["在。"]).into_bytes())]);
    let server = crate::support::served_replies(vec![ok(), error, ok(), ok()]);
    let config = config(&server.base_url, SWITCH);
    let session = Session::launch(Some(&config), &[], &[]);
    session.wait_for("❯", "输入框");
    say_long(&session, &server, "记住紫色");
    open_list(&session);
    pick(&session, 3);
    session.press_enter();
    wait_asked(&session);
    session.press(b"\x1b[B");
    session.wait_for("❯ 压缩并切换", "挪到「压缩并切换」");
    session.press_enter();
    session.wait_for("压缩失败", "照压缩自己的说法报原因");
    session.shot("switch-compact-failed");
    assert!(!session.screen().contains("预设已换成"), "没换");
    session.wait_for("预设 全部功能", "侧边栏照旧");
    assert!(!written(&session).contains("default"), "默认预设也没改");
    let after = say(&session, &server, "没换成", "在。");
    assert!(names(&after).len() >= 11, "{:?}", names(&after));
}

#[test]
fn a_switch_pressed_while_answering_waits_for_the_answer() {
    let slow = lm2_testkit::Reply::stream(vec![
        lm2_testkit::Piece::Wait(std::time::Duration::from_secs(6)),
        lm2_testkit::Piece::Bytes(says(&["慢慢说完。"]).into_bytes()),
    ]);
    let ok = || lm2_testkit::Reply::stream(vec![lm2_testkit::Piece::Bytes(says(&["在。"]).into_bytes())]);
    let server = crate::support::served_replies(vec![ok(), slow, ok(), ok()]);
    let config = config(&server.base_url, SWITCH);
    let session = Session::launch(Some(&config), &[], &[]);
    session.wait_for("❯", "输入框");
    say(&session, &server, "第一句", "在。");
    session.type_text("慢一点😀");
    session.press_enter();
    session.wait_until("请求到了", |_| last_request(&server, "慢一点😀").is_some());
    open_list(&session);
    pick(&session, 3);
    session.type_text("s");
    session.wait_until("框关了", |s| !s.screen().contains("s 只切换"));
    assert!(
        !session.screen().contains("慢慢说完。") && !session.screen().contains("预设已换成"),
        "回答还没说完，不换：\n{}",
        session.screen()
    );
    let screen = session.wait_for("预设已换成「只读😀」", "这一轮说完了才换");
    let (said, noted) = (
        screen.find("慢慢说完。").expect("说完了"),
        screen.find("预设已换成「只读😀」").expect("换了"),
    );
    assert!(said < noted, "旁白在回答后面：\n{screen}");
    let slow = last_request(&server, "慢一点😀").expect("到过");
    assert!(names(&slow).len() >= 11, "在路上的那一次照原来的");
    let next = say(&session, &server, "说完以后", "在。");
    assert_eq!(names(&next), ["read"]);
}

/// 子代理的请求（系统提示末尾接着子代理的那一段）照收到的先后记下来（[`for_kids`]）。
static KID_BODIES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// 照请求现回（几个会话的请求谁先到不一定）：子代理说一句；主会话被叫醒的说「看到回报了」，拿到派出去的结果说「派出去了」，
/// 让它派的那一句调 `subagent`，别的说「在。」。
fn for_kids(body: &str) -> String {
    if body.contains("You are a subagent, started by another session") {
        KID_BODIES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(body.to_string());
        return says(&["child: done"]);
    }
    if body.contains("<subagent-report") {
        says(&["看到回报了。"])
    } else if body.contains(r#""role":"tool""#) {
        says(&["派出去了。"])
    } else if body.contains("派一个") {
        crate::replies::calls(
            "subagent",
            r#"{"description":"Look 😀","prompt":"Read the readme."}"#,
        )
    } else {
        says(&["在。"])
    }
}

#[test]
fn a_subagent_sent_after_a_switch_follows_the_new_preset() {
    let base_url = crate::support::served_by(for_kids);
    let config = config(&base_url, SWITCH);
    let session = Session::launch(Some(&config), &[], &[]);
    session.wait_for("❯", "输入框");
    session.type_text("第一句");
    session.press_enter();
    session.wait_done("在。", "这一轮收了尾");
    open_list(&session);
    pick(&session, 2);
    session.type_text("s");
    session.wait_for("预设已换成「kids」", "换了");
    session.type_text("派一个");
    session.press_enter();
    // 等主会话被回报叫醒说完，不等「后台任务完成 · Look 😀」那一行（AF-2，2026-12-07 帮手一百四十六）：子代理和主会话各发各的
    // 请求，谁先回来不一定。机器忙时子代理赶在主会话拿到派出去的结果、说完「派出去了」以前报回来，那一行就记成这一轮时间线里的
    // 一步，这一轮收尾时收进时间线收起的那一行，只在屏幕上露一下。被回报叫醒说的这一句两种先后都会画、画了不收。
    session.wait_done("看到回报了。", "子代理报回来了，主会话被回报叫醒");
    let bodies = KID_BODIES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let kid: serde_json::Value = serde_json::from_str(bodies.first().expect("子代理请求过")).expect("是 JSON");
    let tools = names(&kid);
    assert!(
        tools.contains(&"read".to_string()) && !tools.contains(&"shell".to_string()),
        "子代理照派它时父会话的预设：{tools:?}"
    );
}

/// 配一个 MCP 服务（`bench/fake_mcp.sh`，有一件工具 `echo`），接在假供应商和 `SWITCH` 后面；`quiet` 这个预设关掉它。
fn with_mcp(base_url: &str) -> String {
    let fake = concat!(env!("CARGO_MANIFEST_DIR"), "/../../bench/fake_mcp.sh");
    config(
        base_url,
        &format!(
            "{SWITCH}\n[presets.quiet]\nunlisted = \"on\"\n\n[presets.quiet.features]\n\"mcp-held\" = false\n\n\
             [mcp.held]\ncommand = [\"/bin/sh\", \"{fake}\"]\n"
        ),
    )
}

#[test]
fn an_mcp_server_the_new_preset_turns_off_stops_and_comes_back_with_it() {
    let server = served(vec![says(&["在。"]); 10]);
    let session = Session::launch(Some(&with_mcp(&server.base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    say(&session, &server, "第一句", "在。");
    let pid = session.pid().expect("窗口有进程号");
    let running = || {
        crate::support::process::descendants(pid)
            .iter()
            .any(|(_, line)| line.contains("fake_mcp.sh"))
    };
    session.wait_until("MCP 服务起来了", |_| running());
    let with = say(&session, &server, "服务在", "在。");
    assert!(names(&with).iter().any(|n| n.contains("echo")), "{:?}", names(&with));
    // 换成关了它的预设：当场停掉，请求里没有它的工具。
    open_list(&session);
    pick(&session, 3);
    session.type_text("s");
    session.wait_for("预设已换成「quiet」", "换了");
    session.wait_until("MCP 服务停了", |_| !running());
    let without = say(&session, &server, "服务停了", "在。");
    assert!(!names(&without).iter().any(|n| n.contains("echo")), "{:?}", names(&without));
    // 换回全部功能：它又回来了。
    open_list(&session);
    pick(&session, 0);
    session.type_text("s");
    session.wait_for("预设已换成「全部功能」", "换回来了");
    let back = say(&session, &server, "服务回来", "在。");
    assert!(names(&back).iter().any(|n| n.contains("echo")), "{:?}", names(&back));
}

/// 侧边栏的「缓存断裂」（2026-11-30 帮手一百零五，已知没修的第六条，核对）：换了预设、系统提示和工具真的变了的，下一个请求
/// 计一次；下一句以前换了两次的也只计一次（只有一个请求）；换过去又换回原来的（系统提示、工具其实没变）不计。
#[test]
fn switching_presets_counts_one_cache_break_per_changed_request() {
    let server = served(vec![says(&["在。"]); 8]);
    let config = config(&server.base_url, SWITCH);
    let session = Session::launch(Some(&config), &[], &[]);
    session.wait_for("❯", "输入框");
    say(&session, &server, "第一句😀", "在。");
    // 换成「只读😀」再换回全部功能，再说一句：不计。
    open_list(&session);
    pick(&session, 3);
    session.type_text("s");
    session.wait_for("预设已换成「只读😀」", "换过去");
    open_list(&session);
    pick(&session, 0);
    session.type_text("s");
    session.wait_for("预设已换成「全部功能」", "换回来");
    say(&session, &server, "第二句", "在。");
    assert!(
        !session.screen().contains("缓存断裂"),
        "换回原来的，请求的前缀没变：\n{}",
        session.screen()
    );
    // 下一句以前换了两次（「只读😀」、`kids`）：一个请求，计一次。
    open_list(&session);
    pick(&session, 3);
    session.type_text("s");
    session.wait_for("预设 只读😀", "换过去");
    open_list(&session);
    pick(&session, 2);
    session.type_text("s");
    session.wait_for("预设 kids", "又换一次");
    say(&session, &server, "第三句", "在。");
    session.wait_for("缓存断裂 1 次", "换了预设的那一个请求计一次");
    // 再说一句：前缀接着往后加，不再计。
    say(&session, &server, "第四句🐚", "在。");
    let screen = session.screen();
    assert!(screen.contains("缓存断裂 1 次"), "{screen}");
}
