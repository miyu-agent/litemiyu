// 预设里的「记忆」开关（2026-11-30 项目主人：「预设里加上记忆功能的开关。记忆功能先不改。」）：`presets.rs` 末尾 `include!` 它，
// 名字在 `presets` 这一层（用得上 `switch.rs` 的 `pick`、`dones`）。在 `/preset` 的框里新建一个预设，在它的窗里「记忆」那一组关掉
// 「记忆」，用它说一句：请求里没有记忆的目录那一块，假模型调 `view` 读记忆文件夹里的文件照样读得到（OP-1，2026-12-17 主人：
// 「记忆本质上是一个文件，如果AI想，它是可以读的。」原来这里被拒）；当场换成全部功能：下一个请求带上那一块；再换回来：这一句前面
// 不再带那一块，文件照样读得到。全部功能开的新会话照常。

/// 记忆文件夹里的两份：目录、一条记忆。
const MEMORY_INDEX: &str = "- [偏好](偏好😀.md) — 喜欢紫色 😀\n";
const MEMORY_NOTE: &str = "喜欢紫色 😀\n";

/// 假模型读的那一份：照工作目录（`<临时目录>/work`）写的相对路径，指到数据根（`<临时目录>/litemiyu`）里的记忆文件夹。
const READ_MEMORY: &str = r#"{"path":"../litemiyu/data/memory/偏好😀.md"}"#;

/// 两条测试各记各的请求（假模型照请求现回，几条测试同时跑）。
static OFF_BODIES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
static FULL_BODIES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn off_answers(body: &str) -> String {
    memory_answer(&OFF_BODIES, body)
}

fn full_answers(body: &str) -> String {
    memory_answer(&FULL_BODIES, body)
}

/// 记下请求；最后一条是工具结果的说「看到了。」，是带「读记忆」的那一句的调 `view` 读那一条记忆，别的说「在。」。
fn memory_answer(bodies: &std::sync::Mutex<Vec<String>>, body: &str) -> String {
    bodies
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(body.to_string());
    let value: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let last = value["messages"]
        .as_array()
        .and_then(|all| all.last())
        .cloned()
        .unwrap_or_default();
    match last["role"].as_str() {
        Some("tool") => says(&["看到了。"]),
        Some("user") if last["content"].as_str().is_some_and(|c| c.contains("读记忆")) => {
            crate::replies::calls("view", READ_MEMORY)
        }
        _ => says(&["在。"]),
    }
}

fn recorded(bodies: &std::sync::Mutex<Vec<String>>) -> Vec<serde_json::Value> {
    bodies
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .filter_map(|body| serde_json::from_str(body).ok())
        .collect()
}

/// 在数据根里放好记忆文件夹。
fn keep_memories(session: &Session) {
    let folder = crate::support::paths::Paths::under(session.data())
        .data
        .join("memory");
    std::fs::create_dir_all(&folder).expect("建得了记忆文件夹");
    std::fs::write(folder.join("MEMORY.md"), MEMORY_INDEX).expect("写得进");
    std::fs::write(folder.join("偏好😀.md"), MEMORY_NOTE).expect("写得进");
}

/// 说一句 `said`（带「读记忆」：模型调一次 `read`，再说「看到了。」），等这一轮收了尾。交回这一句（连前面带的几块）和 `read` 的
/// 结果。
fn ask_memory(
    session: &Session,
    bodies: &std::sync::Mutex<Vec<String>>,
    said: &str,
) -> (String, String) {
    let before = (recorded(bodies).len(), dones(session));
    session.type_text(said);
    session.press_enter();
    session.wait_until("调了 read、又说完了", |s| {
        recorded(bodies).len() >= before.0 + 2 && dones(s) > before.1
    });
    let all = recorded(bodies);
    let user = all[before.0..]
        .iter()
        .find_map(|body| {
            body["messages"]
                .as_array()?
                .iter()
                .filter(|m| m["role"] == "user")
                .filter_map(|m| m["content"].as_str())
                .find(|c| c.ends_with(said))
                .map(str::to_string)
        })
        .expect("带着这一句的请求");
    let result = all[before.0..]
        .iter()
        .rev()
        .find_map(|body| {
            let last = body["messages"].as_array()?.last()?;
            (last["role"] == "tool").then(|| last["content"].as_str().unwrap_or_default().to_string())
        })
        .expect("带着 read 结果的请求");
    (user, result)
}

/// 预设的窗里标题（预设名 `title`）那一行右上角写着的编号（同 `env_facts.rs` 的 `at`）。
fn memory_at(session: &Session, title: &str) -> String {
    session
        .screen()
        .lines()
        .find_map(|line| {
            let mut words = line.split_whitespace();
            let first = words.next()?;
            let last = words.last()?;
            (first == title && last != title).then(|| last.to_owned())
        })
        .unwrap_or_default()
}

/// 从名字那一行按 `j` 进左列、`l` 到右列，再按 `j` 走到「记忆」（它在最后一组，右列最下面）。
fn walk_to_memory(session: &Session, title: &str) {
    session.press(b"j");
    session.wait_until("进了左列", |s| !memory_at(s, title).is_empty());
    let before = memory_at(session, title);
    session.press(b"l");
    session.wait_until("换到右列", |s| memory_at(s, title) != before);
    for _ in 0..40 {
        let now = memory_at(session, title);
        if now == "memory" {
            return;
        }
        session.press(b"j");
        session.wait_until("光标往下挪了", |s| memory_at(s, title) != now);
    }
    panic!("走不到记忆：\n{}", session.screen());
}

/// 原来拒的那一句（OP-1 起不再有）。
const REFUSED: &str = "is inside LiteMiyu's own data, which no tool can read or change.";

#[test]
fn a_preset_with_memory_off_hands_no_index_but_the_folder_still_reads() {
    let base_url = crate::support::served_by(off_answers);
    let session = Session::launch(Some(&config(&base_url, "")), &[], &[]);
    session.wait_for("❯", "输入框");
    keep_memories(&session);
    // 新建「不记😀」：一开始全开，「记忆」那一组 1/1；关掉它。
    session.type_text("/preset");
    session.wait_for("选择、新建、编辑预设", "命令列表");
    session.press_enter();
    session.wait_for("自带 · 默认 · 当前会话", "列表到了");
    session.type_text("a");
    session.wait_for("新建预设：名称", "填名字的窗");
    session.type_text("不记😀");
    session.wait_for("不记😀", "打的名字");
    session.press_enter();
    session.wait_for("已新建「不记😀」", "建好了");
    session.wait_for("记忆  1/1", "记忆那一组开着");
    let screen = session.wait_for("注入环境信息  8/8", "注入环境信息那一组八项（EG-1 起多了工具使用教学）");
    assert!(!screen.contains("记忆的索引"), "{screen}");
    walk_to_memory(&session, "不记😀");
    session.type_text(" ");
    session.wait_until("关了记忆", |s| written(s).contains("memory = false"));
    session.wait_for("记忆  0/1", "关了");
    assert!(!written(&session).contains("env-memory"), "{}", written(&session));
    session.shot("preset-memory-off-zh");
    // 回到框里，`s` 只切换这个（还没说过话的）会话。
    session.press(b"\x1b");
    session.wait_for("❯ 不记😀", "回到了 /preset 的框");
    session.type_text("s");
    session.wait_for("已切换：不记😀", "切过去了");
    // 关着：没有记忆的目录那一块，读记忆文件夹照样读得到；别的几块照旧。
    let (said, result) = ask_memory(&session, &OFF_BODIES, "读记忆😀");
    assert!(!said.contains("<memory") && !said.contains("喜欢紫色"), "{said}");
    // SY-1：头一句前面先是本机、版本两行。
    assert!(
        said.starts_with("The local machine runs ")
            && said.contains(".\n<env ")
            && said.contains("<session id="),
        "{said}"
    );
    assert!(result.contains("喜欢紫色 😀") && !result.contains(REFUSED), "{result}");
    session.wait_for("预设 不记😀", "侧边栏");
    // 当场换成全部功能：下一个请求带上那一块，照样读得到。
    open_list(&session);
    pick(&session, 0);
    session.type_text("s");
    session.wait_for("预设已换成「全部功能」", "换了");
    let (said, result) = ask_memory(&session, &OFF_BODIES, "读记忆二");
    assert!(
        said.contains("<memory folder=\"") && said.contains(MEMORY_INDEX.trim_end()),
        "{said}"
    );
    assert!(result.contains("喜欢紫色 😀") && !result.contains(REFUSED), "{result}");
    // 再换回来：这一句前面不再带那一块（前面带过的留在历史里），文件照样读得到。
    open_list(&session);
    pick(&session, 2);
    session.type_text("s");
    session.wait_for("预设已换成「不记😀」", "换回来了");
    let (said, result) = ask_memory(&session, &OFF_BODIES, "读记忆三");
    assert!(!said.contains("<memory"), "{said}");
    assert!(result.contains("喜欢紫色 😀") && !result.contains(REFUSED), "{result}");
}

#[test]
fn the_full_preset_hands_the_index_and_reads_the_folder_as_before() {
    let base_url = crate::support::served_by(full_answers);
    let session = Session::launch(Some(&config(&base_url, "")), &[], &[]);
    session.wait_for("❯", "输入框");
    keep_memories(&session);
    let (said, result) = ask_memory(&session, &FULL_BODIES, "读记忆😀");
    assert!(
        said.contains("<memory folder=\"")
            && said.contains("/litemiyu/data/memory\" scope=\"all projects\">\n")
            && said.contains(&format!("MEMORY.md:\n{MEMORY_INDEX}</memory>\n")),
        "{said}"
    );
    assert!(result.contains("喜欢紫色 😀"), "{result}");
}
