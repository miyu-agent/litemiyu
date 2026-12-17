//! 子代理自己的后台命令还在跑时，报告什么时候交（CT-21 甲法「等」）：子代理这一轮结束时自己放到后台的命令还在跑，先不交；
//! 命令结束叫醒它、它看过结果再答的那一轮交上去（同 `ask` 自己等后台命令，`ask/reports.rs` 的 `wait`）。这时父会话的
//! `jobs` 照在跑列它；父会话停它，交一份 `stopped`（正文是它最后说的那句）；它起了不会结束的命令就一直不交，`ask` 到时限收尾，
//! 命令一起停掉，不卡住。`ask` 和全屏界面各一遍。
//!
//! 数据目录、家目录都在临时目录里，模型是本机的假服务器（照请求现回，`served_by`）。

use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::cli::{Home, Input, processes_with, until};
use crate::replies::{agent_front, calls, runs, says};
use crate::support::{Session, served_by};

/// 子会话的 system 末尾接的那一段（`subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";

/// 子代理放到后台的命令的输出（命令里拆成两半写，请求里出现整句的只有命令的回报）、它等构建时说的、看过结果说的。
const BUILT: &str = "构建好了🎉";
const WAITING: &str = "child: 构建在后台跑，等它⏳";
const DONE: &str = "child: 构建好了，校验值 5a5a✅";

/// 主会话派它的那一步：前台的 `tool agent`，派出去就返回。
fn order() -> String {
    calls(
        "shell",
        &agent_front(
            r#"{"description":"构建","prompt":"构建一下，告诉我校验值。"}"#,
            "Build",
        ),
    )
}

/// 子代理这一边：命令的回报到了说做完了；起过命令了说在等；头一回把 `command` 放到后台。
fn child(body: &str, command: &str) -> String {
    if body.contains(BUILT) {
        return says(&[DONE]);
    }
    if body.matches(r#""role":"tool""#).count() > 0 {
        return says(&[WAITING]);
    }
    let args = serde_json::json!({ "command": command, "description": "build", "run_in_background": true });
    calls("shell", &args.to_string())
}

/// 主会话这一边（等到最后那一份的几遍）：看到做完的说收到；看到别的报告说收到报告；派出去了说一句；头一回派。
fn main_side(body: &str) -> String {
    if body.contains(DONE) {
        return says(&["收到最终报告。"]);
    }
    if body.contains("<subagent-report") {
        return says(&["收到报告。"]);
    }
    if body.contains("Started subagent j1") {
        return says(&["派出去了。"]);
    }
    order()
}

/// 构建：两秒后打出 [`BUILT`]。
const BUILD: &str = "sleep 2; printf '%s%s\\n' 构建 好了🎉";

/// 主会话的请求里有几份子代理的报告（每次请求带着以前所有的，取最后一次）。
fn reports(main: &[String]) -> usize {
    main.last()
        .map_or(0, |b| b.matches("<subagent-report").count())
}

static ASK_MAIN: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn asking(body: &str) -> String {
    if body.contains(CHILD) {
        return child(body, BUILD);
    }
    ASK_MAIN.lock().unwrap().push(body.to_owned());
    main_side(body)
}

#[test]
fn a_subagent_reports_after_its_background_command_ends() {
    let base_url = served_by(asking);
    let home = Home::new(Some(&base_url));
    let started = Instant::now();
    let out = home.run(&["ask", "派一个子代理去构建"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(started.elapsed() < Duration::from_secs(60), "{out:?}");
    assert!(out.stdout.contains("收到最终报告。"), "{out:?}");
    let main = ASK_MAIN.lock().unwrap().clone();
    assert!(
        !main.iter().any(|b| b.contains(WAITING)),
        "等构建时说的那句没有当报告交上去：{main:#?}"
    );
    assert_eq!(reports(&main), 1, "{main:#?}");
    let last = main.last().expect("有");
    assert!(
        last.contains(r#"<subagent-report job=\"j1\" title=\"构建\" reason=\"done\">"#),
        "{last}"
    );
}

static LIST_MAIN: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// 主会话：派一个（命令 30 秒）；等 2 秒（它说完这一轮）；`jobs` 列；停掉它；说一句。
fn listing(body: &str) -> String {
    if body.contains(CHILD) {
        return child(body, "sleep 30; printf '%s%s\\n' 构建 好了🎉");
    }
    LIST_MAIN.lock().unwrap().push(body.to_owned());
    match body.matches(r#""role":"tool""#).count() {
        0 => order(),
        1 => calls("shell", r#"{"command":"sleep 2","description":"wait"}"#),
        2 => runs("jobs", r#"{"action":"list"}"#),
        3 => runs("jobs", r#"{"action":"stop","id":"j1"}"#),
        _ => says(&["停掉了。"]),
    }
}

#[test]
fn while_it_waits_the_parent_sees_it_running_and_can_stop_it() {
    let base_url = served_by(listing);
    let home = Home::new(Some(&base_url));
    let started = Instant::now();
    let out = home.run(&["ask", "派一个，看一眼，再停掉"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.contains("停掉了。"), "{out:?}");
    assert!(
        started.elapsed() < Duration::from_secs(25),
        "没等那条 30 秒的命令：{out:?}"
    );
    let main = LIST_MAIN.lock().unwrap().clone();
    let listed = main.get(3).unwrap_or_else(|| panic!("{main:#?}"));
    assert!(
        listed.contains(r#"j1 agent \"构建\": running"#),
        "它说完了这一轮、命令还在跑：照在跑列：{listed}"
    );
    assert!(!listed.contains("<subagent-report"), "{listed}");
    let last = main.last().expect("有");
    assert!(
        last.contains(r#"reason=\"stopped\""#) && last.contains(WAITING),
        "停它交的那一份带着它最后说的：{last}"
    );
    assert!(!last.contains(r#"reason=\"done\""#), "{last}");
}

static NEVER_MAIN: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// 不会自己结束的命令（命令行里的记号认得出它）。
const FOREVER: &str = "sleep 6171";

fn never(body: &str) -> String {
    if body.contains(CHILD) {
        return child(body, FOREVER);
    }
    NEVER_MAIN.lock().unwrap().push(body.to_owned());
    main_side(body)
}

/// 子代理起了不会结束的命令、说完了：一直不交（这个改法的代价）；`ask` 到时限收尾，命令一起停掉。
#[test]
fn a_command_that_never_ends_holds_the_report_until_the_session_closes() {
    let base_url = served_by(never);
    let home = Home::new(Some(&base_url));
    let started = Instant::now();
    let out = home.run(
        &["ask", "--timeout", "4", "派一个子代理去起服务"],
        Input::Null,
    );
    assert_eq!(out.code, Some(3), "到时限：{out:?}");
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "没卡住：{out:?}"
    );
    let main = NEVER_MAIN.lock().unwrap().clone();
    assert!(
        !main.iter().any(|b| b.contains("<subagent-report")),
        "一直没交：{main:#?}"
    );
    until("命令跟着停掉", || processes_with(FOREVER).is_empty());
}

static TUI_MAIN: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn tui(body: &str) -> String {
    if body.contains(CHILD) {
        return child(body, BUILD);
    }
    TUI_MAIN.lock().unwrap().push(body.to_owned());
    main_side(body)
}

#[test]
fn the_full_screen_subagent_reports_after_its_background_command_ends() {
    let base_url = served_by(tui);
    let session = Session::start(&base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("派一个子代理去构建");
    session.press_enter();
    session.wait_for("收到最终报告。", "命令结束叫醒子代理，它再答的那一轮交上来");
    let main = TUI_MAIN.lock().unwrap().clone();
    assert!(!main.iter().any(|b| b.contains(WAITING)), "{main:#?}");
    assert_eq!(reports(&main), 1, "{main:#?}");
}
