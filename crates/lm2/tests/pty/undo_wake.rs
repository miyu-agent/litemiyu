//! 撤回后台命令的回报叫醒的那一轮（2026-11-30 帮手九十六，新写的；帮手九十七的长跑第 111 步）：撤的是最近那一轮（回报叫醒的，
//! 她回了一句），正文里藏起那一轮；别的轮里你说过的话不跟着藏，撤销说明不写它，也不放回输入框。
//!
//! 长跑里的先后：很早以前有一句话一开轮就自动压缩了（日志里 `user` 紧跟着 `compact`、`trigger` 是 `auto`）；后来切到别的会话再切回
//! 来，正文照日志读回（`replay.rs`）；最后一轮是后台命令的回报叫醒的；这时 `/undo`。原来读回时那一轮照压缩那一条单开、不带开它的
//! 那句话，那句话一直没归到哪一轮，回报叫醒的那一轮配不上开它的话，就把它认了去：撤回时它被藏起来，撤销说明写它、输入框里放回它。
//! 这里直接造那样的日志，用 `-c` 打开（同切回来时那样读回）。

use crate::support::made::make_log;
use crate::support::{DONE, Options, Session, served};

const FIRST: &str = "第一问：压缩以后再看看链接顺序 🔗";
const SECOND: &str = "第二问：放到后台跑一下";
const SECOND_DONE: &str = "放到后台了，第二轮做完了 🎉";
const WOKE: &str = "收到了后台的回报 ✅";

fn text(s: &str) -> String {
    serde_json::Value::from(s).to_string()
}

/// 那样的日志：第一轮一开就自动压缩；第二轮把一条命令放到后台；命令了结的回报叫醒第三轮。
fn log() -> Vec<String> {
    let at = 1_796_000_000_000u64;
    let usage = r#"{"input":300,"output":20,"cache_read":0,"cache_write":0}"#;
    let args = text(
        r#"{"command":"sleep 1; echo bg","description":"后台跑一下","run_in_background":true}"#,
    );
    vec![
        format!(r#"{{"k":"user","text":{},"at":{at}}}"#, text(FIRST)),
        format!(
            r#"{{"k":"compact","upto":0,"trigger":"auto","summary":"摘要：先前说过的几句","before":120000,"after":9000,"at":{}}}"#,
            at + 10
        ),
        format!(
            r#"{{"k":"assistant","text":"第一轮做完了。","usage":{usage},"model":"fake/m1","at":{}}}"#,
            at + 20
        ),
        format!(r#"{{"k":"end","reason":"completed","at":{}}}"#, at + 20),
        format!(
            r#"{{"k":"user","text":{},"at":{}}}"#,
            text(SECOND),
            at + 1000
        ),
        format!(
            r#"{{"k":"assistant","calls":[{{"id":"bg1","name":"shell","args":{args}}}],"usage":{usage},"model":"fake/m1","at":{}}}"#,
            at + 1010
        ),
        format!(
            r#"{{"k":"tool","id":"bg1","name":"shell","ok":true,"output":"Started j1 in the background.","said":{{"key":"shell/background","fields":{{"job":"j1"}}}},"at":{}}}"#,
            at + 1020
        ),
        format!(
            r#"{{"k":"assistant","text":{},"usage":{usage},"model":"fake/m1","at":{}}}"#,
            text(SECOND_DONE),
            at + 1030
        ),
        format!(r#"{{"k":"end","reason":"completed","at":{}}}"#, at + 1030),
        format!(
            r#"{{"k":"user","text":"<command-ended job=\"j1\" title=\"后台跑一下\" reason=\"exited\">\nExit code 0\n</command-ended>","job":"j1","report":"exited","exit":0,"ms":1003,"at":{}}}"#,
            at + 2040
        ),
        format!(
            r#"{{"k":"assistant","text":{},"usage":{usage},"model":"fake/m1","at":{}}}"#,
            text(WOKE),
            at + 2050
        ),
        format!(r#"{{"k":"end","reason":"completed","at":{}}}"#, at + 2050),
    ]
}

#[test]
fn undoing_the_turn_a_job_report_woke_leaves_earlier_words_alone() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("litemiyu-pty-undo-wake-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&root));
    make_log(&root, &log());
    let server = served(Vec::new());
    // 没有侧边栏的宽度：侧边栏的「跳转消息」也列你说的话，屏幕上只留正文和输入框里的。
    let options = Options {
        cols: Some(100),
        ..Options::default()
    };
    let session = Session::seeded_with(&root, &server.base_url, &options, &["-c"]);
    drop(std::fs::remove_dir_all(&root));
    session.wait_until("打开会话、最后一轮画出来", |s| {
        let screen = s.screen();
        screen.contains(WOKE) && screen.contains(DONE) && screen.contains(FIRST)
    });
    session.type_text("/undo");
    session.press_enter();
    session.wait_for("已撤回", "撤销那一行");
    session.wait_until("叫醒的那一轮藏起来", |s| {
        !s.screen().contains(WOKE)
    });
    let screen = session.screen();
    let undo_line = screen
        .lines()
        .find(|l| l.contains("已撤回"))
        .expect("撤销那一行");
    assert!(
        !undo_line.contains("第一问"),
        "撤销说明不写别的轮里说的话：{undo_line:?}\n{screen}"
    );
    assert!(
        screen.contains(FIRST),
        "第一轮你说的话还在正文里：\n{screen}"
    );
    assert!(screen.contains(SECOND_DONE), "第二轮没撤，还在：\n{screen}");
    let input: Vec<&str> = screen.lines().filter(|l| l.contains('❯')).collect();
    assert!(
        input.iter().all(|l| !l.contains("第一问")),
        "输入框里没有放回别的轮里说的话：{input:?}\n{screen}"
    );
}
