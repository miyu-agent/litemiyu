//! `jobs output` 带 `wait`（2026-11-28 帮手六十九，草稿）：假模型放一条 `sleep 1; echo done` 到后台，接着带等待地问一次，一次就拿到
//! `done`，不用一遍遍地问「还在跑吗」。

use std::time::{Duration, Instant};

use crate::cli::{Home, Input, serve, stream};
use crate::replies::{calls, says};

#[test]
fn one_waiting_read_gets_the_output_of_a_background_command() {
    let background = serde_json::json!({
        "command": "sleep 1; echo done",
        "description": "Wait a second",
        "run_in_background": true,
    })
    .to_string();
    let server = serve(vec![
        stream(calls("shell", &background)),
        stream(calls("jobs", r#"{"action":"output","id":"j1","wait":20}"#)),
        stream(says(&["好"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let started = Instant::now();
    let out = home.run(&["ask", "跑一下"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(out.stdout, "好\n");
    let talks = server.talks();
    assert_eq!(
        talks.len(),
        3,
        "放到后台、等着读一次、说完：没有多出来的请求"
    );
    assert!(
        talks[2].contains(r#""role":"tool","tool_call_id":"call_1","content":"done\n""#),
        "等着读的那一次就拿到了 done：{}",
        talks[2]
    );
    assert!(!talks[2].contains("still running"), "{}", talks[2]);
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "命令结束就回，不等满 20 秒"
    );
}
