//! `litemiyu tool agent`（CT-1c，CT-9f2 改）：模型在 shell 里派子代理。命令像 shell 的 `disown`：派出去就打印原生 `subagent` 的
//! 那一句（带任务号）、退出 0，不等子代理；子代理做完的报告照原生派的那条路作为一句别处来的话送到会话、叫醒它，前台、后台跑都
//! 一样，只来一份；`xargs -P 3` 一条命令派三个，各自报回来；杀掉起它的后台命令、外层按 `Esc` 打断都不碍子代理；停它用
//! `tool jobs --action stop`。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::replies::{calls, says};
use crate::support::{Session, served_by};

/// 子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";

/// 请求里全部消息的字连起来（工具结果、说的话；转义解开）。
fn texts(body: &str) -> String {
    fn walk(v: &serde_json::Value, out: &mut String) {
        match v {
            serde_json::Value::String(s) => {
                out.push_str(s);
                out.push('\n');
            }
            serde_json::Value::Array(a) => a.iter().for_each(|v| walk(v, out)),
            serde_json::Value::Object(o) => o.values().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    let mut out = String::new();
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(body) {
        walk(&v["messages"], &mut out);
    }
    out
}

/// 最后一条消息：谁说的、说了什么。
fn last(body: &str) -> (String, String) {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let m = v["messages"]
        .as_array()
        .and_then(|m| m.last())
        .cloned()
        .unwrap_or_default();
    let role = m["role"].as_str().unwrap_or_default().to_owned();
    let mut text = String::new();
    match &m["content"] {
        serde_json::Value::String(s) => text.push_str(s),
        other => text.push_str(&other.to_string()),
    }
    (role, text)
}

/// 原生派的子代理交给模型的那一块（`resources/core/jobs/subagent-open.txt`、`subagent-close.txt`）：编号不定，从它后面比。
fn native_block(title: &str, text: &str) -> String {
    format!("\" title=\"{title}\" reason=\"done\">\n{text}\n</subagent-report>")
}

/// 派出去时命令打印的那一句（原生 `subagent` 的结果，`resources/software/basesystem/agent/started.txt`）。
fn started(job: &str, title: &str) -> String {
    format!(
        "Started subagent {job}: \"{title}\". When it finishes, its report arrives as a message, which starts a new turn if this turn has ended; a reply given before then is followed by that turn."
    )
}

fn shell(command: &str, timeout: Option<u64>, background: bool) -> String {
    let mut args = serde_json::json!({"command": command, "description": "Agent"});
    if let Some(t) = timeout {
        args["timeout"] = t.into();
    }
    if background {
        args["run_in_background"] = true.into();
    }
    calls("shell", &args.to_string())
}

/// 几个子会话各收到过几次请求（照任务里的记号）。
static ASKED: [AtomicUsize; 3] = [
    AtomicUsize::new(0),
    AtomicUsize::new(0),
    AtomicUsize::new(0),
];
const MARKS: [&str; 3] = ["慢慢做TERM", "一直做ESC", "一直做STOP"];

/// 记下后台命令的进程号的文件。
fn pid_file(mark: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("tool-agent-{}-{mark}.pid", std::process::id()))
}

fn child(body: &str) -> String {
    let all = texts(body);
    let tool = last(body).0 == "tool";
    if let Some(n) = MARKS.iter().position(|m| all.contains(m)) {
        ASKED[n].fetch_add(1, Ordering::SeqCst);
        // 头一次请求跑一条要一会儿的命令。被停的那一个（STOP）跑 3 秒，停下以后不会带着结果再来；别的跑完接着说完。
        return match (tool, n) {
            (false, 2) => shell("sleep 3; echo 睡醒了", None, false),
            (false, _) => shell("sleep 1; echo 睡醒了", None, false),
            (true, 2) => says(&["不该再来"]),
            (true, _) => says(&[&format!("做完了{}", MARKS[n])]),
        };
    }
    if all.contains("画一只鹈鹕") {
        std::thread::sleep(Duration::from_secs(3));
        return says(&["鹈鹕画好了😀"]);
    }
    if all.contains("后台的事") {
        return says(&["后台报告😀\n第二行"]);
    }
    for x in ["甲", "乙", "丙"] {
        if all.contains(&format!("任务{x}")) {
            std::thread::sleep(Duration::from_millis(300));
            return says(&[&format!("做完了{x}")]);
        }
    }
    says(&["child: other"])
}

fn answer(body: &str) -> String {
    if body.contains(CHILD) {
        return child(body);
    }
    let all = texts(body);
    let (role, said) = last(body);
    let tool = role == "tool";
    let reported = !tool && all.contains("<subagent-report");
    let bin = "\"$LITEMIYU_BIN\" tool agent";
    if all.contains("要前台") {
        if reported {
            let ok = all.contains("前台派了")
                && all
                    .matches(&native_block("画一只鹈鹕", "鹈鹕画好了😀"))
                    .count()
                    == 1
                && all.matches("<subagent-report").count() == 1;
            return says(&[if ok { "前台:OK" } else { "前台:BAD" }]);
        }
        if !tool {
            return shell(
                &format!("{bin} '画一只鹈鹕' ; echo 退出=$?"),
                Some(2000),
                false,
            );
        }
        // 命令当场返回：结果是派出去的那一句和退出码 0，没有报告（子代理要 3 秒，比 2 秒的时限长，没有被挪到后台）。
        let ok = said.contains(&started("j1", "画一只鹈鹕"))
            && said.contains("退出=0")
            && !said.contains("<subagent-report");
        return says(&[if ok { "前台派了" } else { "前台:BAD1" }]);
    }
    if all.contains("要后台") {
        if !tool && !all.contains("<command-ended") && !reported {
            return shell(&format!("{bin} '后台的事'"), None, true);
        }
        if tool {
            return says(&["等着。"]);
        }
        // 测试等两份回报都进了日志才说「核对后台」：后台命令的输出是派出去的那一句（j1 是那条命令，子代理是 j2）；报告另外作为
        // 一句话来，只一份。
        if all.contains("核对后台") {
            let block = native_block("后台的事", "后台报告😀\n第二行");
            let ok = all.contains(&started("j2", "后台的事"))
                && all.matches(&block).count() == 1
                && all.matches("<subagent-report").count() == 1;
            return says(&[if ok { "后台:OK" } else { "后台:BAD" }]);
        }
        let line = if reported {
            "收到报告。"
        } else {
            "还差。"
        };
        return says(&[line]);
    }
    if all.contains("要三个") {
        if !tool && !reported {
            return shell(
                &format!(
                    "printf '%s\\n' 甲 乙 丙 | xargs -P 3 -I{{}} {bin} '任务{{}}' ; echo 退出=$?"
                ),
                Some(60_000),
                false,
            );
        }
        if tool {
            let ok = said.matches("Started subagent j").count() == 3
                && said.contains("退出=0")
                && !said.contains("<subagent-report");
            return says(&[if ok { "派了三个" } else { "三个:BAD1" }]);
        }
        let counts: Vec<usize> = ["甲", "乙", "丙"]
            .iter()
            .map(|x| {
                all.matches(&native_block(&format!("任务{x}"), &format!("做完了{x}")))
                    .count()
            })
            .collect();
        let line = match (
            counts.iter().any(|&c| c > 1),
            counts.iter().all(|&c| c == 1),
        ) {
            (true, _) => "三个:BAD",
            (false, true) if all.contains("派了三个") => "三个:OK",
            (false, true) => "三个:BAD",
            (false, false) => "还差。",
        };
        return says(&[line]);
    }
    if all.contains("要杀") {
        let mark = MARKS[0];
        if reported {
            let ok = all.contains(&native_block(mark, &format!("做完了{mark}")));
            return says(&[if ok { "杀:OK" } else { "杀:BAD" }]);
        }
        return match (tool, all.contains("<command-ended")) {
            (false, false) => shell(
                &format!(
                    "echo $$ > '{}'; {bin} '{mark}'; exec sleep 30",
                    pid_file(mark).display()
                ),
                None,
                true,
            ),
            (true, _) => says(&["派了。"]),
            (false, true) => says(&["还差。"]),
        };
    }
    if all.contains("要打断") {
        let mark = MARKS[1];
        if reported {
            let ok = all.contains(&native_block(mark, &format!("做完了{mark}")));
            return says(&[if ok { "Esc:OK" } else { "Esc:BAD" }]);
        }
        return match tool {
            false => shell(&format!("{bin} '{mark}'; sleep 20"), Some(60_000), false),
            true => says(&["不该再来"]),
        };
    }
    if said.contains("要停") {
        return shell(
            "\"$LITEMIYU_BIN\" tool jobs --action stop --id j1; echo 退出=$?",
            None,
            false,
        );
    }
    // 停的那一份回报（她自己停的，不叫醒）先落盘，排在这一步的结果前面，所以最后一条不一定是工具结果。
    if all.contains("要停") && all.contains("退出=") {
        let ok = all.contains("退出=0");
        return says(&[if ok { "停了。" } else { "停:BAD" }]);
    }
    if all.contains("要派停") {
        return match (tool, reported) {
            (_, true) => says(&["停:BAD（报回来了）"]),
            (false, false) => shell(&format!("{bin} '{}'", MARKS[2]), None, false),
            (true, false) => says(&["派了。"]),
        };
    }
    says(&["main: other"])
}

#[test]
fn a_foreground_agent_command_returns_at_once_and_the_report_wakes_the_session() {
    let session = Session::start(&served_by(answer), &[]);
    session.wait_for("❯", "输入框");
    session.type_text("要前台");
    session.press_enter();
    session.wait_done(
        "前台:OK",
        "命令当场打印派出去的那一句、退出 0；报告作为一句话来，只一份",
    );
}

/// 主会话的日志：数据目录里有人打的 `said` 的那一份。
fn main_log(session: &Session, said: &str) -> String {
    let sessions = session.data().join("data").join("sessions");
    std::fs::read_dir(sessions)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path().join("log.jsonl")).ok())
        .find(|log| log.contains(said))
        .unwrap_or_default()
}

/// 后台命令只印了派出去的那一句，它结束不叫醒会话（CT-9j），子代理的报告叫醒。两份回报谁先进日志看机器忙不忙：命令先结束的，
/// 报告叫醒的那一次请求两份都带上；报告先到的，那一次请求只带报告，命令结束后来照样记进日志、不再叫醒，由下一次请求带上
/// （2026-12-16 FL-9，帮手 h257 查过：忙的机器上后一种常见，原来的写法要求报告叫醒的那一次就带上两份，等不到就红）。所以等报告
/// 叫醒的那一轮答完、日志里也记下了命令结束，再说一句「核对后台」，照这一次请求核对两样。
#[test]
fn a_background_agent_command_prints_the_job_and_the_report_comes_once() {
    let session = Session::start(&served_by(answer), &[]);
    session.wait_for("❯", "输入框");
    session.type_text("要后台");
    session.press_enter();
    session.wait_done("收到报告。", "子代理的报告叫醒了会话");
    session.wait_until("主会话日志里记下后台命令结束", |s| {
        main_log(s, "要后台").contains("<command-ended")
    });
    session.type_text("核对后台");
    session.press_enter();
    session.wait_done("后台:OK", "后台命令的输出是派出去的那一句，报告另外来一份");
}

#[test]
fn three_agents_from_one_command_each_report_on_their_own() {
    let session = Session::start(&served_by(answer), &[]);
    session.wait_for("❯", "输入框");
    session.type_text("要三个");
    session.press_enter();
    session.wait_done("三个:OK", "xargs -P 3 派的三个各自报回来");
}

/// 子会话的日志：数据目录里有记号 `mark`、又不是主会话（主会话的日志里有人打的字）的那一份。
fn child_log(session: &Session, mark: &str) -> String {
    let sessions = session.data().join("data").join("sessions");
    std::fs::read_dir(sessions)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path().join("log.jsonl")).ok())
        .find(|log| log.contains(mark) && !log.contains("要派停"))
        .unwrap_or_default()
}

/// 等子会话 `n` 收到头一次请求。
fn asked(n: usize) {
    let until = Instant::now() + Duration::from_secs(20);
    while ASKED[n].load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < until, "子代理没派出去");
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(300));
}

#[test]
fn killing_the_command_that_sent_a_subagent_leaves_the_subagent_running() {
    let mark = MARKS[0];
    let file = pid_file(mark);
    let _ = std::fs::remove_file(&file);
    let session = Session::start(&served_by(answer), &[]);
    session.wait_for("❯", "输入框");
    session.type_text("要杀");
    session.press_enter();
    asked(0);
    let pid = std::fs::read_to_string(&file).expect("记下了进程号");
    let pid = pid.trim();
    // 只杀那一个确切的进程：先核对它就是那条后台命令（`tool agent` 已经返回，它 `exec` 成了 `sleep 30`）。命令行照 `ps` 取
    // （support::process::table），不读 `/proc/<pid>/cmdline`：macOS 上没有 `/proc`。
    let cmdline = crate::support::process::table()
        .into_iter()
        .find(|(p, _, _)| p.to_string() == pid)
        .map(|(_, _, line)| line)
        .unwrap_or_default();
    assert!(cmdline.starts_with("sleep 30"), "{cmdline}");
    let killed = std::process::Command::new("kill")
        .args(["-TERM", pid])
        .status()
        .expect("kill 跑得了");
    assert!(killed.success());
    session.wait_done("杀:OK", "子代理照跑完、报告照样到");
    assert_eq!(
        ASKED[0].load(Ordering::SeqCst),
        2,
        "子代理带着命令的结果又来了一次"
    );
    let _ = std::fs::remove_file(&file);
}

#[test]
fn escape_stops_the_outer_shell_but_not_the_subagent() {
    let session = Session::start(&served_by(answer), &[]);
    session.wait_for("❯", "输入框");
    session.type_text("要打断");
    session.press_enter();
    asked(1);
    // 全屏的 Esc 按两下才停（第一下只提示）。
    session.press(b"\x1b");
    session.wait_for("再按一次 Esc", "第一下只提示");
    let pressed = Instant::now();
    session.press(b"\x1b");
    session.wait_for("已中断", "第二下打断了外层");
    assert!(pressed.elapsed() < Duration::from_secs(3), "外层没有当场停");
    session.wait_done("Esc:OK", "子代理照跑完，报告叫醒会话");
}

#[test]
fn jobs_stop_stops_a_subagent_sent_by_the_command() {
    let session = Session::start(&served_by(answer), &[]);
    session.wait_for("❯", "输入框");
    session.type_text("要派停");
    session.press_enter();
    session.wait_done("派了。", "派出去了");
    asked(2);
    session.type_text("要停");
    session.press_enter();
    session.wait_done("停了。", "tool jobs 停掉了它");
    // 子会话停下：日志里这一轮收了尾、`sleep 3` 没跑完；再等 4 秒，它没再发请求。
    let mark = MARKS[2];
    let until = Instant::now() + Duration::from_secs(10);
    while !child_log(&session, mark).contains(r#"{"k":"end""#) {
        assert!(
            Instant::now() < until,
            "子会话没停：\n{}",
            child_log(&session, mark)
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(
        ASKED[2].load(Ordering::SeqCst),
        1,
        "子会话停下以后又发了请求"
    );
    let log = child_log(&session, mark);
    assert!(!log.contains("睡醒了\\n"), "子会话的命令跑完了：\n{log}");
}
