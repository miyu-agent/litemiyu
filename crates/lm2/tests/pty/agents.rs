//! 后台命令和子代理（Miyu 蓝图 `tui.md`「后台命令、子代理和侧边栏」，L5 界面 二、三）：底栏的后台按钮、后台面板（展开看
//! 输出、停掉一个），正文里结束的那一行；子代理跑以前叫高危的命令（删远端仓库）照常交给 shell、不进抽屉，跑完报回来
//! （2026-11-28 起高危命令不问人、直接拒，2026-12-07 起整个不拦，HZ-3）。
//!
//! 后台命令只跑无害、自己会结束的（`sh -c 'sleep 30'`；不写 GNU 的 `timeout`，macOS 上没有，LM-7）：测试停不掉它也在 30 秒里
//! 退出，不留进程。

use std::os::unix::fs::PermissionsExt;

use crate::replies::{calls, says};
use crate::support::{Options, Session, served_by};

/// 子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";

/// 放假 `gh` 的目录名：子代理的命令先核对 shell 找到的 `gh` 在这个目录里才跑，真的 `gh` 一次也不会被调。
const FAKES: &str = "lm2-fake-bin";

/// 假 `gh` 跑了打的那一行。
const RAN: &str = "fake gh ran 😀";

/// 照请求现回：两个会话的请求谁先到不一定。子会话先要删远端仓库（拿掉拦截以前拦着的一种；交给的是排在 `PATH` 最前面的假 `gh`），
/// 拿到假 `gh` 打的那一行说「child: ran」，拿到拒的那一句说「child: refused」，别的说「child: other」；主会话派子代理，派出去说一句，
/// 看到回报说一句。
fn risky(body: &str) -> String {
    let tool = body.contains(r#""role":"tool""#);
    if body.contains(CHILD) {
        return if tool && body.contains(RAN) {
            says(&["child: ran"])
        } else if tool && body.contains("Not run") {
            says(&["child: refused"])
        } else if tool {
            says(&["child: other"])
        } else {
            let command = format!(
                "case $(command -v gh) in */{FAKES}/gh) gh repo delete nobody-lm2-test/no-such-repo --yes;; esac"
            );
            calls(
                "shell",
                &serde_json::json!({"command": command, "description": "Push"}).to_string(),
            )
        };
    }
    if body.contains("<subagent-report") {
        says(&["看到回报了。"])
    } else if tool {
        says(&["派出去了。"])
    } else {
        calls(
            "subagent",
            r#"{"description":"Push it","prompt":"Delete the remote repository."}"#,
        )
    }
}

#[test]
fn a_subagents_once_risky_command_runs_without_a_drawer_and_it_reports_back() {
    // 假 `gh`：记下自己被怎么调的、打一行字，别的什么都不做。
    let root = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("agents-hz3-{}", std::process::id()));
    let bin = root.join(FAKES);
    std::fs::create_dir_all(&bin).expect("建得了目录");
    let log = root.join("calls.log");
    let gh = bin.join("gh");
    std::fs::write(
        &gh,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"gh $*\" >> '{}'\necho '{RAN}'\n",
            log.display()
        ),
    )
    .expect("写得进");
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).expect("改得了");
    let base_url = served_by(risky);
    let options = Options {
        more_env: vec![(
            "PATH".to_owned(),
            format!("{}:/usr/bin:/bin", bin.display()).into(),
        )],
        ..Options::default()
    };
    let session = Session::start_with(&base_url, &[], &options);
    session.wait_for("❯", "输入框");
    let mark = session.mark();
    session.type_text("派个子代理删一下");
    session.press_enter();
    // 子代理报回来和主会话这一轮收尾谁先到不一定：等被回报叫醒说完，回报那一行两种先后都找（AF-3，`Session::report_row`）。
    session.wait_done(
        "看到回报了。",
        "子代理跑完命令接着走完、报回来了，主会话被回报叫醒",
    );
    session.wait_until("它报完了，子代理状态行收起", |s| {
        !s.screen().contains("○ Push it")
    });
    assert!(
        !session
            .frames_since(mark)
            .iter()
            .any(|frame| frame.contains("在问") || frame.contains("允许本次")),
        "没开确认的抽屉"
    );
    assert_eq!(
        std::fs::read_to_string(&log).unwrap_or_default(),
        "gh repo delete nobody-lm2-test/no-such-repo --yes\n",
        "命令交给了 shell，shell 调的是假的 gh"
    );
    // 结束那一行点开看它交回来的报告全文（「后台命令、子代理和侧边栏」第 5 条，界面线第六趟）。
    assert!(
        !session.screen().contains("child: ran"),
        "收着看不到报告：\n{}",
        session.screen()
    );
    let row = session.report_row(
        "后台任务完成 · Push it",
        &["1 个后台任务完成", "1 background task finished"],
    );
    session.click(10, row);
    session.wait_for("child: ran", "点开看到报告全文：子代理拿到的是命令跑的结果");
    session.shot("report");
    drop(std::fs::remove_dir_all(&root));
}

/// 照请求现回：她派后台命令以后、人停了它叫醒她的（后台命令结束的回报 `<command-ended`）各回各的。
fn background(body: &str) -> String {
    if body.contains("<command-ended") {
        return says(&["停好了。"]);
    }
    if body.contains(r#""role":"tool""#) {
        return says(&["开着了。"]);
    }
    let args = serde_json::json!({
        "command": "echo hello-out; sh -c 'sleep 30'",
        "description": "Wait",
        "run_in_background": true
    });
    calls("shell", &args.to_string())
}

#[test]
fn the_jobs_button_opens_the_panel_which_shows_output_and_stops_a_command() {
    let base_url = served_by(background);
    let session = Session::start(&base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("跑一个后台命令");
    session.press_enter();
    session.wait_for("开着了。", "派出去以后她说的");
    session.wait_for("1 个后台命令", "底栏的后台按钮");
    // 输入框空着按 ↓ 焦点停到后台按钮上，Enter 开后台面板（同 Miyu `tests/job_output.rs`），一条一行写命令和在跑的用时。
    session.press(b"\x1b[B");
    session.press_enter();
    session.wait_for("（运行中", "面板里在跑的那一条");
    session.press_enter();
    session.wait_for("hello-out", "展开看输出");
    session.type_text("x");
    session.wait_for("后台命令已停止 · echo hello-out", "停掉以后正文里那一行");
    session.wait_for("（已停止）", "面板里跟着变");
    session.press(b"\x1b");
    // 等 Esc 办完（面板关了）再点：Esc 和后面点击的头一个 ESC 一起读到时，终端那头的解析把两个 ESC 当成一下 Esc，点击剩下的
    // `[<0;…M` 当字打进了输入框（全仓并发跑时红过，输入框里留着 `[<0;11;12M`）。
    session.wait_until("Esc 关了面板", |s| !s.screen().contains("（已停止）"));
    session.wait_for("停好了。", "回报叫醒她");
    let screen = session.screen();
    assert!(
        !screen.contains("1 个后台命令"),
        "没有在跑的，按钮不在：\n{screen}"
    );
    // 结束那一行点开看命令和它的输出（Miyu `announce` 的 `detail`、`fill_job`，「后台命令、子代理和侧边栏」第 5 条）。
    let row = session
        .row_of(0, "后台命令已停止 · echo hello-out")
        .expect("那一行在屏幕上");
    session.click(10, row);
    session.wait_until("点开看到命令和输出", |s| {
        let screen = s.screen();
        screen.contains("    echo hello-out; sh -c 'sleep 30'") && screen.contains("    hello-out")
    });
}
