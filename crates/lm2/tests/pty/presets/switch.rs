// 说过话的会话里当场换预设（2026-11-30 项目主人：「在非空会话运行 /preset 命令，回车从切换默认修改为切换当前预设」）：`presets.rs`
// 末尾 `include!` 它，名字在 `presets` 这一层。回车当场换、设成默认，`s` 只换这个会话；有可压缩的内容的先问（确认、压缩并切换、
// 取消）；回答进行中按的等这一轮说完再换；换了以后请求照新预设的工具、注入的环境信息，重开、撤回照旧是换过的；子代理、MCP 服务
// 照新的。

/// 两个自己定义的预设：「只读😀」只开 `view`、不注入时间；`kids` 开 `shell`、`view` 和 `subagent`。CT-3：原来是「只读😀」只开
/// `read`，`kids` 开 `read` 和 `subagent`；`read` 不再是交给模型的工具，换成 `view`；子代理经 shell 里的命令派，`kids` 要开 `shell`。
const SWITCH: &str = "[presets.\"只读😀\"]\nunlisted = \"off\"\n\n[presets.\"只读😀\".features]\nview = true\nenv-time = false\n\n\
                      [presets.kids]\nunlisted = \"off\"\n\n[presets.kids.features]\nshell = true\nview = true\nsubagent = true\n";

/// 全部功能交给模型的工具（CT-3：只有原生的三件）。
const FULL: [&str; 3] = ["schedule_wakeup", "shell", "view"];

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
    assert_eq!(names(&first), FULL, "全部功能");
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
    assert_eq!(names(&second), ["view"], "下一个请求照新预设的工具");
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
    assert_eq!(names(&second), ["view"]);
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
    assert_eq!(names(&again), ["view"], "撤回以后还是换过的");
    session.wait_for("预设 只读😀", "侧边栏");
    session.type_text("/exit");
    session.wait_for("/exit", "打的字");
    session.press_enter();
    assert!(session.wait_exit(), "退出码 0");
    let reopened = session.another(&["-c"]);
    reopened.wait_for("预设 只读😀", "重开以后照旧");
    let third = say(&reopened, &server, "重开以后", "在。");
    assert_eq!(names(&third), ["view"]);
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
        summary.iter().any(|r| names(r) == FULL),
        "摘要请求照换以前的预设"
    );
    let after = say(&session, &server, "压完以后", "在。");
    assert_eq!(names(&after), ["view"]);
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
    assert_eq!(names(&last), FULL);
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
    assert_eq!(names(&after), FULL);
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
    assert_eq!(names(&slow), FULL, "在路上的那一次照原来的");
    let next = say(&session, &server, "说完以后", "在。");
    assert_eq!(names(&next), ["view"]);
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

/// 有 MCP 服务的那几句（CT-3：MCP 服务的工具经命令 `litemiyu tool held.echo` 用，不在请求的工具里）：说「服务…」的那一句先经
/// 命令调一次 `echo`；看到结果的，调得通的说「调到了。」，这个会话没有这条命令的说「没有它。」；别的说「在。」。
fn held(body: &str) -> lm2_testkit::Reply {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let last = v["messages"]
        .as_array()
        .and_then(|m| m.last())
        .cloned()
        .unwrap_or_default();
    let answer = if last["role"] == "tool" {
        match last["content"].to_string().contains("this session has no command") {
            true => says(&["没有它。"]),
            false => says(&["调到了。"]),
        }
    } else if last.to_string().contains("服务") {
        crate::replies::runs("held.echo", r#"{"text":"hi😀"}"#)
    } else {
        says(&["在。"])
    };
    crate::cli::stream(answer)
}

/// 同 [`say`]，服务器是 [`held`] 那一份。
fn say_held(session: &Session, server: &crate::cli::Served, said: &str, answer: &str) -> serde_json::Value {
    let before = (server.talks().len(), dones(session));
    session.type_text(said);
    session.press_enter();
    session.wait_until("这一轮收了尾", |s| {
        server.talks().len() > before.0
            && dones(s) > before.1
            && s.columns(0, 100).contains(answer)
    });
    server
        .talks()
        .iter()
        .rev()
        .find(|b| b.contains(said))
        .and_then(|b| serde_json::from_str(b).ok())
        .expect("带着它的请求到了")
}

#[test]
fn an_mcp_server_the_new_preset_turns_off_stops_and_comes_back_with_it() {
    let server = crate::cli::serve_by(held);
    let session = Session::launch(Some(&with_mcp(&server.base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    say_held(&session, &server, "第一句", "在。");
    let pid = session.pid().expect("窗口有进程号");
    let running = || {
        crate::support::process::descendants(pid)
            .iter()
            .any(|(_, line)| line.contains("fake_mcp.sh"))
    };
    session.wait_until("MCP 服务起来了", |_| running());
    // CT-3：MCP 服务的工具不在请求的工具里，经命令调；原来照请求的工具里有没有 `echo` 看。
    let with = say_held(&session, &server, "服务在", "调到了。");
    assert_eq!(names(&with), FULL);
    // 换成关了它的预设：当场停掉，经命令调不到它。
    open_list(&session);
    pick(&session, 3);
    session.type_text("s");
    session.wait_for("预设已换成「quiet」", "换了");
    session.wait_until("MCP 服务停了", |_| !running());
    let without = say_held(&session, &server, "服务停了", "没有它。");
    assert_eq!(names(&without), FULL);
    // 换回全部功能：它又回来了。
    open_list(&session);
    pick(&session, 0);
    session.type_text("s");
    session.wait_for("预设已换成「全部功能」", "换回来了");
    let back = say_held(&session, &server, "服务回来", "调到了。");
    assert_eq!(names(&back), FULL);
    assert!(running(), "调过以后服务在跑");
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
