//! 子代理定时醒来（CT-4c，2026-12-14 项目主人改主意：子代理也有 `schedule_wakeup`）：子代理这一轮定了下一次、说完了，照
//! `scheduled` 报；这一份同原生派的一样作为一句别处来的话到父会话（CT-9f2 起前台的 `litemiyu tool agent` 派出去就返回，不再
//! 拿到它），到点子代理自己开下一轮，做完的那一份同样作为一句话到父会话、叫醒它。`ask`（普通的、fork 的）和全屏界面各一遍；父会话用 `tool jobs stop` 停掉它，定时一起取消，
//! 以后不再有它的请求。
//!
//! 60 秒的下限照测试的口子 `LITEMIYU_TEST_WAKEUP_SECOND_MS` 换成 20 毫秒一秒（1.2 秒），不真等。数据目录、家目录都在临时
//! 目录里，模型是本机的假服务器（照请求现回，`served_by`）。

use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::cli::{Home, Input};
use crate::replies::{agent_front, calls, runs, says};
use crate::support::{Options, Session, served_by};

/// 换掉「一秒」：60 秒的下限成了 1.2 秒。
const SECOND_MS: (&str, &str) = ("LITEMIYU_TEST_WAKEUP_SECOND_MS", "20");

/// 普通子代理的 system 末尾接的那一段（`subagent-venue.txt`）、fork 的交代前面那一段（`fork-directive.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";
const FORK: &str = "You are a fork of the agent above";

/// 子代理定下一次以后说的、醒来以后做完说的。
const LATER: &str = "child: CI 还在跑，到点再看🚀";
const DONE: &str = "child: CI 过了✅";

/// 子代理这一边：到点交来的那一句在的说做完了；定好了的说到点再看；头一回定下一次。
fn child(body: &str) -> String {
    if body.contains("<scheduled-task") {
        return says(&[DONE]);
    }
    if body.contains("Next iteration at") {
        return says(&[LATER]);
    }
    calls(
        "schedule_wakeup",
        r#"{"delay_seconds":60,"prompt":"再看一次 CI 😀","reason":"等 CI"}"#,
    )
}

/// 主会话这一边：看到最后那一份说收到；看到 `scheduled` 说等它；命令派出去了说一句；头一回在前台派。
fn main_side(body: &str, fork: bool) -> String {
    if body.contains(DONE) {
        return says(&["收到最终报告。"]);
    }
    if body.contains(r#"reason=\"scheduled\""#) {
        return says(&["等它到点。"]);
    }
    if body.contains("Started subagent j1") {
        return says(&["派出去了。"]);
    }
    let order = match fork {
        true => r#"{"description":"盯 CI","prompt":"盯着 CI，过了告诉我。","fork":true}"#,
        false => r#"{"description":"盯 CI","prompt":"盯着 CI，过了告诉我。"}"#,
    };
    calls("shell", &agent_front(order, "Watch CI"))
}

static PLAIN_MAIN: Mutex<Vec<String>> = Mutex::new(Vec::new());
static PLAIN_KID: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn plain(body: &str) -> String {
    if body.contains(CHILD) {
        PLAIN_KID.lock().unwrap().push(body.to_owned());
        return child(body);
    }
    PLAIN_MAIN.lock().unwrap().push(body.to_owned());
    main_side(body, false)
}

static FORK_MAIN: Mutex<Vec<String>> = Mutex::new(Vec::new());
static FORK_KID: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn forked(body: &str) -> String {
    if body.contains(FORK) {
        FORK_KID.lock().unwrap().push(body.to_owned());
        return child(body);
    }
    FORK_MAIN.lock().unwrap().push(body.to_owned());
    main_side(body, true)
}

/// 跑一次 `ask`，「一秒」换成 20 毫秒。
fn ask(base_url: &str, prompt: &str) -> crate::cli::Out {
    let home = Home::new(Some(base_url));
    let mut command = home.command(&["ask", prompt]);
    command.env(SECOND_MS.0, SECOND_MS.1);
    crate::cli::run(&mut command, Input::Null)
}

/// 请求里的工具名（照先后）。
fn tools(body: &str) -> Vec<String> {
    let v: serde_json::Value = serde_json::from_str(body).expect("是 JSON");
    v["tools"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| t["function"]["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// 主会话的几次请求：第二次是前台的命令派出去就返回了（结果是派出去的那一句），`scheduled` 那一份作为一句话到了（子代理定好
/// 以后说的话在里面），最后一次是做完的那一份作为一句别处来的话到了。
fn check_main(main: &[String]) {
    let second = main.get(1).unwrap_or_else(|| panic!("{main:#?}"));
    assert!(
        second.contains(r#"Started subagent j1: \"盯 CI\". When it finishes, its report arrives as a message, which starts a new turn if this turn has ended; a reply given before then is followed by that turn."#),
        "命令派出去就返回：{second}"
    );
    let scheduled = main
        .iter()
        .find(|b| b.contains(r#"reason=\"scheduled\""#))
        .unwrap_or_else(|| panic!("{main:#?}"));
    assert!(scheduled.contains(LATER), "{scheduled}");
    assert!(!scheduled.contains(DONE), "这时还没做完：{scheduled}");
    let last = main.last().expect("有");
    assert!(last.contains(r#"reason=\"done\""#), "{last}");
    assert!(last.contains(DONE), "{last}");
}

/// 子代理的几次请求：定下一次、定好了说一句、到点醒来的那一轮（交进去的是定的那句话）。
fn check_kid(kid: &[String]) {
    assert_eq!(kid.len(), 3, "{kid:#?}");
    assert!(
        tools(&kid[0]).iter().any(|t| t == "schedule_wakeup"),
        "子代理有 schedule_wakeup：{}",
        kid[0]
    );
    assert!(
        kid[2].contains(r#"<scheduled-task id=\"t1\">\n再看一次 CI 😀\n</scheduled-task>"#),
        "到点交进去的那一句：{}",
        kid[2]
    );
}

#[test]
fn a_scheduled_subagent_frees_the_command_then_wakes_and_reports() {
    let base_url = served_by(plain);
    let started = Instant::now();
    let out = ask(&base_url, "派一个盯 CI 的子代理");
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(
        out.stdout.contains("收到最终报告。"),
        "ask 等到了最后那一份：{out:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(60), "{out:?}");
    check_main(&PLAIN_MAIN.lock().unwrap());
    check_kid(&PLAIN_KID.lock().unwrap());
}

#[test]
fn a_fork_can_schedule_a_wakeup_too() {
    let base_url = served_by(forked);
    let out = ask(&base_url, "fork 一个盯 CI 的");
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.contains("收到最终报告。"), "{out:?}");
    let main = FORK_MAIN.lock().unwrap().clone();
    check_main(&main);
    let kid = FORK_KID.lock().unwrap().clone();
    check_kid(&kid);
    assert_eq!(
        tools(&kid[0]),
        tools(&main[0]),
        "fork 的工具和父会话一样（缓存共用）"
    );
}

static STOP_MAIN: Mutex<Vec<String>> = Mutex::new(Vec::new());
static STOP_KID: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// 主会话：派一个；`scheduled` 那一份到了用 `tool jobs stop` 停掉它；再在前台等 3 秒（够到点两次）；说一句。
fn stopping(body: &str) -> String {
    if body.contains(CHILD) {
        STOP_KID.lock().unwrap().push(body.to_owned());
        return child(body);
    }
    STOP_MAIN.lock().unwrap().push(body.to_owned());
    let scheduled = body.contains(r#"reason=\"scheduled\""#);
    match (scheduled, body.matches(r#""role":"tool""#).count()) {
        (false, 0) => main_side(body, false),
        (false, _) => says(&["派出去了。"]),
        (true, 0 | 1) => runs("jobs", r#"{"action":"stop","id":"j1"}"#),
        (true, 2) => calls("shell", r#"{"command":"sleep 3","description":"wait"}"#),
        _ => says(&["停掉了。"]),
    }
}

#[test]
fn stopping_a_scheduled_subagent_cancels_its_wakeup() {
    let base_url = served_by(stopping);
    let out = ask(&base_url, "派一个，再停掉");
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.contains("停掉了。"), "{out:?}");
    let main = STOP_MAIN.lock().unwrap().clone();
    assert!(
        main.iter().any(|b| b.contains(r#"reason=\"scheduled\""#)),
        "{main:#?}"
    );
    let kid = STOP_KID.lock().unwrap().clone();
    assert_eq!(kid.len(), 2, "停掉以后没再醒来：{kid:#?}");
    assert!(
        !main.iter().any(|b| b.contains(DONE)),
        "停掉以后没有最后那一份：{main:#?}"
    );
}

static TUI_MAIN: Mutex<Vec<String>> = Mutex::new(Vec::new());
static TUI_KID: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn tui(body: &str) -> String {
    if body.contains(CHILD) {
        TUI_KID.lock().unwrap().push(body.to_owned());
        return child(body);
    }
    TUI_MAIN.lock().unwrap().push(body.to_owned());
    main_side(body, false)
}

#[test]
fn the_full_screen_subagent_wakes_on_its_own_and_reports() {
    let base_url = served_by(tui);
    let options = Options {
        env: vec![SECOND_MS],
        ..Options::default()
    };
    let session = Session::start_with(&base_url, &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text("派一个盯 CI 的子代理");
    session.press_enter();
    session.wait_for("收到最终报告。", "子代理到点醒来、做完报回来，主会话被叫醒");
    // 输入框上面那一行（钟的记号后面跟着下一次的时刻，同 `looping_idle.rs`）：子代理定的不画在主会话这里。
    let screen = session.screen();
    let clock = screen.match_indices("\u{f017} ").any(|(at, mark)| {
        screen[at + mark.len()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit())
    });
    assert!(!clock, "{screen}");
    check_main(&TUI_MAIN.lock().unwrap());
    check_kid(&TUI_KID.lock().unwrap());
}

static HALT_MAIN: Mutex<Vec<String>> = Mutex::new(Vec::new());
static HALT_KID: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn halting(body: &str) -> String {
    if body.contains(CHILD) {
        HALT_KID.lock().unwrap().push(body.to_owned());
        return child(body);
    }
    HALT_MAIN.lock().unwrap().push(body.to_owned());
    main_side(body, false)
}

/// 全屏界面里 `/stop` 全停：报了 `scheduled` 的子代理同在跑的一起停，定时一起取消，等过好几次到点也不再有它的请求。
#[test]
fn stop_in_full_screen_cancels_the_wakeup_of_a_scheduled_subagent() {
    let base_url = served_by(halting);
    let options = Options {
        env: vec![("LITEMIYU_TEST_WAKEUP_SECOND_MS", "100")],
        ..Options::default()
    };
    let session = Session::start_with(&base_url, &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text("派一个盯 CI 的子代理");
    session.press_enter();
    session.wait_for("等它到点。", "scheduled 那一份到了");
    session.type_text("/stop");
    session.press_enter();
    // 到点是 6 秒以后；等 9 秒。
    std::thread::sleep(Duration::from_secs(9));
    assert_eq!(HALT_KID.lock().unwrap().len(), 2, "停掉以后没再醒来");
    assert!(
        !HALT_MAIN.lock().unwrap().iter().any(|b| b.contains(DONE)),
        "没有最后那一份"
    );
}
