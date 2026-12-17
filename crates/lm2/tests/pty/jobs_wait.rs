//! `jobs` 没有 `wait`（CT-9f2）：后台任务、子代理结束时本来就叫醒会话交结果，固定时间再看用 `schedule_wakeup`。模型照旧写
//! `--wait` 的，命令照不认识的参数报错、退出 2，不等；不带 `--wait` 的 `jobs output` 照旧当场读。

use std::time::{Duration, Instant};

use crate::cli::{Home, Input, serve, stream};
use crate::replies::{calls, says};

#[test]
fn a_wait_is_an_unknown_parameter_and_output_reads_at_once() {
    let background = serde_json::json!({
        "command": "echo 开始😀; sleep 30",
        "description": "Long",
        "run_in_background": true,
    })
    .to_string();
    let read = serde_json::json!({
        "command": "\"$LITEMIYU_BIN\" tool jobs --action output --id j1 --wait 20; echo 退出=$?; \
                    \"$LITEMIYU_BIN\" tool jobs --action output --id j1; echo 退出=$?; \
                    \"$LITEMIYU_BIN\" tool jobs --action stop --id j1",
        "description": "Read",
    })
    .to_string();
    let server = serve(vec![
        stream(calls("shell", &background)),
        stream(calls("shell", &read)),
        stream(says(&["好"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let started = Instant::now();
    let out = home.run(&["ask", "跑一下"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let talks = server.talks();
    assert_eq!(talks.len(), 3, "{talks:#?}");
    let result: serde_json::Value = serde_json::from_str(&talks[2]).expect("是 JSON");
    let messages = result["messages"].as_array().expect("有");
    let text = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "tool")
        .and_then(|m| m["content"].as_str())
        .unwrap_or_default()
        .to_owned();
    let (wait, rest) = text.split_once("退出=").expect("有退出码");
    assert!(wait.contains("unknown parameter --wait for jobs"), "{text}");
    assert!(rest.starts_with('2'), "{text}");
    assert!(
        rest.contains("开始😀\n(j1 is still running.)\n退出=0"),
        "{text}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "没有等：{:?}",
        started.elapsed()
    );
}
