//! 外层 `shell` 下面的内层调用（CT-1d；CT-5 起照原生工具的样子写标题，「列出会话 · 没有别的会话」「后台任务 · list」，原来是「调用了 X」）：
//! 模型在 shell 里跑 `litemiyu tool …`，每一次调用在那一步下面一行；后台命令里的
//! （会话闲着时办的）挂回起它的那一步；人用 `!` 打的命令里的挂在那一条命令下面；重开会话照日志一样画；中文、英文各一遍。
//! 没有内层调用的步骤照旧，不多出行。

use crate::replies::{calls, says};
use crate::support::{Options, Session, served_by};

fn shell(command: &str, background: bool) -> String {
    let mut args = serde_json::json!({"command": command, "description": "Run"});
    if background {
        args["run_in_background"] = true.into();
    }
    calls("shell", &args.to_string())
}

/// 最后一条消息是不是工具的结果；最近一条人说的话（工具结果前面那一条）。
fn last(body: &str) -> (bool, String) {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let messages = v["messages"].as_array().cloned().unwrap_or_default();
    let tool = messages.last().is_some_and(|m| m["role"] == "tool");
    let said = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(|m| m["content"].to_string())
        .unwrap_or_default();
    (tool, said)
}

fn answer(body: &str) -> String {
    let (tool, said) = last(body);
    let bin = "\"$LITEMIYU_BIN\" tool";
    if said.contains("command-ended") {
        return says(&["后台完了。"]);
    }
    if said.contains("要内层") {
        return match tool {
            false => shell(
                &format!(
                    "{bin} sessions >/dev/null && {bin} session_usage >/dev/null && echo 查好了😀"
                ),
                false,
            ),
            true => says(&["内层完了。"]),
        };
    }
    if said.contains("要后台") {
        return match tool {
            false => shell(
                &format!("sleep 1; {bin} jobs --action list >/dev/null"),
                true,
            ),
            true => says(&["后台开了。"]),
        };
    }
    if said.contains("要原生") {
        return match tool {
            false => shell("echo 原生的", false),
            true => says(&["原生完了。"]),
        };
    }
    says(&["别的。"])
}

fn config(url: &str, english: bool) -> String {
    let ui = if english {
        "\n[ui]\nlanguage = \"en\"\n"
    } else {
        ""
    };
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\n\n[models]\nchat = \"fake/m1\"\n\n[tui]\ntimeline_fold = false\n{ui}"
    )
}

/// 内层调用那几行的标题（显示名接 ` · `，CT-5）和它对应的命令名。
/// 内层调用那几行的标题里显示名后面接的（结果那一句、对象前面的分隔）。
const SEP: &str = " · ";

const NAMES: [(&str, &str, &str); 3] = [
    ("列出会话", "List sessions", "sessions"),
    ("查用量", "Usage", "session_usage"),
    ("后台任务", "Background jobs", "jobs"),
];

/// 屏幕上每一行内层调用的标题对应的命令名，照先后。
fn called(screen: &str, english: bool) -> Vec<String> {
    screen
        .lines()
        .filter_map(|l| {
            NAMES.iter().find_map(|(zh, en, name)| {
                let shown = if english { en } else { zh };
                l.contains(&format!("{shown}{SEP}"))
                    .then(|| (*name).to_owned())
            })
        })
        .collect()
}

fn walk(english: bool) {
    let options = Options {
        rows: Some(50),
        ..Options::default()
    };
    let session = Session::launch_with(
        Some(&config(&served_by(answer), english)),
        &[],
        &[],
        &options,
    );
    session.wait_for("❯", "输入框");
    // 没有内层调用的那一步：不多出行。
    session.type_text("要原生");
    session.press_enter();
    session.wait_done("原生完了。", "原生的 shell 跑完");
    assert!(
        called(&session.screen(), english).is_empty(),
        "{}",
        session.screen()
    );
    // 前台：两次内层调用，一个一行，在外层那一步下面、她的回答上面。
    session.type_text("要内层");
    session.press_enter();
    let screen = session.wait_done("内层完了。", "外层 shell 跑完");
    assert_eq!(
        called(&screen, english),
        ["sessions", "session_usage"],
        "{screen}"
    );
    let row = |screen: &str, text: &str| screen.lines().position(|l| l.contains(text));
    assert!(
        row(
            &screen,
            &format!("{}{SEP}", if english { "Usage" } else { "查用量" })
        ) < row(&screen, "内层完了。"),
        "{screen}"
    );
    // 后台命令里的：会话闲着时办，挂回起它的那一步。
    session.type_text("要后台");
    session.press_enter();
    session.wait_done("后台完了。", "后台命令结束叫醒她");
    session.wait_until("后台那一步下面也有一行", |s| {
        called(&s.screen(), english) == ["sessions", "session_usage", "jobs"]
    });
    // 人用 `!` 打的命令里的：挂在那一条命令下面。
    session.type_text("!");
    session.wait_until("跑命令的模式", |s| {
        s.screen().contains("输入要运行的命令") || s.screen().contains("Type a command to run")
    });
    session.type_text("\"$LITEMIYU_BIN\" tool jobs --action list >/dev/null; echo 跑完了");
    session.press_enter();
    session.wait_until("`!` 命令下面一行", |s| {
        called(&s.screen(), english) == ["sessions", "session_usage", "jobs", "jobs"]
    });
    let live = session.screen();
    session.shot(if english { "inner-en" } else { "inner-zh" });
    session.type_text("/exit");
    session.wait_for("/exit", "打的字");
    session.press_enter();
    assert!(session.wait_exit(), "退出码 0");
    // 重开：照日志里的内层记录画得一样。
    let again = session.another_with(&["-c"], &options);
    again.wait_for("跑完了", "补发了");
    again.wait_until("重开以后一样", |s| {
        called(&s.screen(), english) == ["sessions", "session_usage", "jobs", "jobs"]
    });
    again.shot(if english {
        "inner-en-reopened"
    } else {
        "inner-zh-reopened"
    });
    let reopened = again.screen();
    let rows = |screen: &str| -> Vec<String> {
        screen
            .lines()
            .filter(|l| !called(l, english).is_empty())
            // 只比正文那一栏（右边的侧边栏另画，`│` 隔开）。
            .map(|l| {
                l.split('│')
                    .next()
                    .unwrap_or_default()
                    .trim_end()
                    .to_owned()
            })
            .collect()
    };
    assert_eq!(
        rows(&reopened),
        rows(&live),
        "重开前后这几行一样：\n{live}\n----\n{reopened}"
    );
}

#[test]
fn inner_calls_show_one_row_each_under_the_outer_step_in_chinese() {
    walk(false);
}

#[test]
fn inner_calls_show_one_row_each_under_the_outer_step_in_english() {
    walk(true);
}
