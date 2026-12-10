//! 环境那一行的时区（TZ-2、TZ-3，2026-12-07）：读不出系统的时区时不写 `timezone` 和 `time` 两格（不写成 `UTC+00:00`、也不写
//! UTC 的时刻让模型当真，只剩工作目录）；读得出的
//! （连明说要 UTC 的 `TZ=`）照原样写。经 `litemiyu ask` 走一遍真的程序（全屏界面、ACP 拼这一行走的是同一处
//! `lm2_core::prompt::env_told`）。

use crate::cli::{Home, Input, run, serve, stream};
use crate::replies::says;

/// 设 `TZ=tz` 跑一次 `ask`，交回头一个对话请求里的环境那一行。
fn env_line(tz: &str) -> String {
    let server = serve(vec![
        stream(says(&["好的，结尾是表情🙂"])),
        stream(says(&["标题"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let mut command = home.command(&["ask", "现在几点？中文结尾🙂"]);
    command.env("TZ", tz);
    let out = run(&mut command, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let talks = server.talks();
    let body: serde_json::Value = serde_json::from_str(&talks[0]).expect("请求是 JSON");
    body["messages"]
        .as_array()
        .expect("有 messages")
        .iter()
        .filter_map(|m| m["content"].as_str())
        .find_map(|c| {
            c.lines()
                .find(|l| l.starts_with("<env "))
                .map(str::to_owned)
        })
        .expect("请求里有环境那一行")
}

#[test]
fn an_unreadable_zone_is_left_out_of_the_env_line() {
    // 指到一个不存在的时区文件：读不出。
    let line = env_line(":/不存在的/时区🙂");
    assert!(line.starts_with("<env cwd=\""), "{line}");
    assert!(!line.contains("timezone="), "读不出时不写时区：{line}");
    assert!(!line.contains("time="), "读不出时区时连时间也不写：{line}");
}

#[test]
fn a_readable_zone_is_written_as_before() {
    assert!(env_line("CST-8").contains(" timezone=\"UTC+08:00\" "));
    assert!(
        env_line("").contains(" timezone=\"UTC+00:00\" "),
        "TZ 设了却是空的：明说要 UTC"
    );
}
