//! 前台干等的认法（2026-10-26）：顶层的、不短于门槛的 `sleep` 拒；管道、循环体、后台、短停、引号里的照跑。
//!
//! 2026-11-28 帮手六十九：门槛从 2 秒改成 30 秒（[`SHORTEST`]，项目主人定），正好 30 秒的照旧拒（「不短于」）。原来拒的
//! `sleep 2`、`sleep 5`、`sleep 10` 这几格挪到照跑的那一边（这是要改的规矩本身，不是凑绿）；另加拒的时候交回哪一段、多少秒。

use std::time::Duration;

use super::{SHORTEST, Waited, seconds, waiting, waits};

#[test]
fn a_foreground_wait_is_caught() {
    for command in [
        "sleep 30",
        "sleep 45",
        "sleep 1m",
        "sleep 15 15",
        "sleep 0.5m",
        "sleep $DELAY",
        "  sleep 60  ",
        "echo start; sleep 30",
        "sleep 30 && cat out.log",
        "make || sleep 31",
        "cd /tmp\nsleep 60",
        "sleep 30 & sleep 30",
        "server & sleep 3; sleep 40; cat log",
    ] {
        assert!(waits(command), "{command}");
    }
}

#[test]
fn other_commands_run() {
    for command in [
        "sleep 1",
        "sleep 2",
        "sleep 10",
        "sleep 20",
        "sleep 29.999",
        "sleep 0.5; echo ok",
        "sleep 30 &",
        "sleep 30 & echo $! > pid",
        "while true; do sleep 5; done",
        "for i in 1 2; do sleep 3; done",
        "until test -f done; do sleep 1; done",
        "echo 'sleep 30'",
        "echo \"a; sleep 30\"",
        "(sleep 30; echo late) &",
        "yes | sleep 30",
        "sh -c 'sleep 20'",
        "timeout 5 sleep 30",
        "sleeper 30",
        "",
        // 跑分里被拒过的写法（起服务、等几秒、看日志；20 秒的那一次）：每一段都不到 30 秒，照跑。几段各算各的，不加在一起。
        "cd /app && nohup python3 server.py > server.log 2>&1 &\nsleep 3; cat server.log",
        "service mailman3 start 2>&1; sleep 5; service mailman3 status",
        "kill 197; sleep 2; if [ -d /proc/197 ]; then echo alive; fi",
        "sleep 20; cd /tmp && python3 - <<'EOF'\nprint(1)\nEOF",
        "sleep 20; ls; sleep 20; ls",
    ] {
        assert!(!waits(command), "{command}");
    }
}

#[test]
fn the_refusal_names_the_segment_and_its_length() {
    assert_eq!(
        waiting("echo 准备好了 && sleep 45 && echo 完成 🎉"),
        Some(Waited {
            segment: "sleep 45".to_owned(),
            length: Some(Duration::from_secs(45)),
        })
    );
    // 一段里几个时长加起来；头一段超了门槛的就是它。
    assert_eq!(
        waiting("sleep 1m 30s; sleep 99"),
        Some(Waited {
            segment: "sleep 1m 30s".to_owned(),
            length: Some(Duration::from_secs(90)),
        })
    );
    // 看不出多长的：没有时长。
    assert_eq!(
        waiting("等一下；echo 中文\nsleep $WAIT_秒"),
        Some(Waited {
            segment: "sleep $WAIT_秒".to_owned(),
            length: None,
        })
    );
    assert_eq!(waiting("echo 开始；sleep 60"), None, "全角分号不算切开");
}

#[test]
fn seconds_are_written_plainly() {
    assert_eq!(seconds(SHORTEST), "30");
    assert_eq!(seconds(Duration::from_secs(90)), "90");
    assert_eq!(seconds(Duration::from_millis(32_500)), "32.5");
    assert_eq!(seconds(Duration::from_secs_f64(0.5 * 60.0 + 0.25)), "30.25");
}

#[test]
fn the_refusal_says_what_wakes_this_session() {
    let dir = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/no-sleep"
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("建得了");
    let args = r#"{"command":"echo 你好 && sleep 1m && echo 完成","description":"等"}"#;
    // 会话外面、`ask`、ACP、子代理：收不到别的会话发来的话，只说后台任务。
    let done = crate::tools::run("shell", args, &dir, &|| false);
    assert!(!done.ok);
    assert_eq!(
        done.output,
        "Not run: the foreground `sleep 1m` waits 60 seconds and the limit is 30 seconds, so no part of the command ran. \
         Finished background jobs wake you after this turn ends. jobs output with wait returns as soon as the job ends, \
         after at most 120 seconds.\n"
    );
    // 全屏界面（开着收件目录）：别的会话发来的话也会叫醒她。
    let desk = std::sync::Arc::new(crate::peers::desk::Desk::new(
        dir.clone(),
        "s1".into(),
        None,
        Box::new(|_, _, _| {}),
    ));
    let mut session = crate::store::create(&dir.join("data"), "s1", &dir, "p/m").expect("建得了");
    let jobs = session.attach_jobs(None);
    let port = crate::tools::Port {
        jobs: &jobs,
        call: "c1",
        agents: None,
        desk: Some(&desk),
        wakeups: None,
        told: &[],
    };
    let args = r#"{"command":"sleep $DELAY","description":"等"}"#;
    let done = crate::tools::run_in("shell", args, &dir, &|| false, Some(&port), None);
    assert_eq!(
        done.output,
        "Not run: the foreground `sleep $DELAY` waits for a time that cannot be read from the command and the limit is \
         30 seconds, so no part of the command ran. Finished background jobs and replies from other sessions wake you \
         after this turn ends. jobs output with wait returns as soon as the job ends, after at most 120 seconds.\n"
    );
}

/// 时长大得放不进 `Duration` 的（2026-11-28 帮手八十八，LM-38）：原来在 `from_secs_f64` 和相加上 panic；现在算最长的，照样是干等。
/// 写不成数的（`inf`、`nan`、负数、`1e400` 读成无穷大）和原来一样看不出多长、当长的。
#[test]
fn a_wait_too_long_for_a_duration_is_caught_not_a_panic() {
    for command in [
        "sleep 1e20",
        "sleep 99999999999999999999",
        "sleep 1e19 1e19",
        "sleep 1e15d",
        "sleep 1e20d",
        "sleep 1.8e19",
        "sleep 1e308d",
        "sleep 1e400",
        "sleep inf",
        "sleep infinity",
        "sleep nan",
        "sleep -5",
        "sleep 1e20 # 等一会儿😴",
        "echo 你好; sleep 1e20",
        "sleep 1e20 && echo 好了🎉",
    ] {
        assert!(waits(command), "{command}");
    }
    for command in ["sleep 1e20 &", "sleep 0", "sleep 0e400", "sleep 1e-400"] {
        assert!(!waits(command), "{command}");
    }
}
