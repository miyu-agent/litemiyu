// 换了预设以后派的子代理照新的预设（`presets/switch.rs` 的一条，从那里挪出来：那一份超了 500 行）。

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
        crate::replies::spawns(r#"{"description":"Look 😀","prompt":"Read the readme."}"#,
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
    // `kids` 没开 `schedule_wakeup`（CT-4c 起全部功能的子代理有它），子代理的原生工具是 `shell`、`view`：照派它时父会话的预设
    // （全部功能的会有 `schedule_wakeup`）。CT-9b 起请求里不带能经命令用的工具的名字那一行。
    assert_eq!(names(&kid), ["shell", "view"], "子代理照派它时父会话的预设");
    let text = kid["messages"].to_string();
    assert!(!text.contains("litemiyu-tools"), "{text}");
}
