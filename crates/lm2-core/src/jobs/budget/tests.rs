//! 一个会话的后台输出过了总量（2026-11-28 帮手八十五，审计戊 1）：删最早的、结束了的，在跑的不删；删了的 `jobs list`、
//! `jobs output` 照实说，不报成没有输出。

use std::sync::Arc;
use std::time::Duration;

use super::super::Jobs;

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/jobs-budget"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("建得了");
    dir
}

fn start(jobs: &Arc<Jobs>, dir: &std::path::Path, command: &str, call: &str) -> String {
    super::super::run::start(
        jobs,
        crate::tools::shell::command(command, dir, &[]),
        false,
        ("输出🙂", call),
    )
    .expect("起得来")
}

fn tool(jobs: &Arc<Jobs>, dir: &std::path::Path, args: &str) -> String {
    let port = crate::tools::Port {
        jobs,
        call: "c9",
        agents: None,
        desk: None,
        wakeups: None,
        told: &[],
    };
    crate::tools::run_in("jobs", args, dir, &|| false, Some(&port), None).output
}

#[test]
fn the_oldest_finished_outputs_go_first_and_say_so() {
    let dir = scratch("trim");
    let mut session = crate::store::create(&dir, "s1", &dir, "p/m").expect("建得了");
    let jobs = session.attach_jobs(None);
    // 每条 1000 行「第几行：中文🙂」，约 2 万字节。
    let lines = "i=0; while [ $i -lt 1000 ]; do echo \"第$i行：中文🙂\"; i=$((i+1)); done";
    let first = start(&jobs, &dir, lines, "c1");
    let second = start(&jobs, &dir, lines, "c2");
    for _ in 0..500 {
        if jobs.running() == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(jobs.running(), 0, "两条都结束了");
    let running = start(&jobs, &dir, "echo 还在跑🎉; sleep 30", "c3");
    let size = |job: &str| std::fs::metadata(jobs.output_path(job)).map_or(0, |m| m.len());
    let one = size(&first);
    assert!(one > 10_000, "{one}");
    // 总量只够一条：删最早的那一条，第二条、在跑的留着。
    assert_eq!(jobs.trim_outputs(one + 1000), 1);
    assert!(!jobs.output_path(&first).exists());
    assert!(jobs.cleared(&first) && !jobs.cleared(&second) && !jobs.cleared(&running));
    assert!(jobs.output_path(&second).exists() && jobs.output_path(&running).exists());
    // 总量是 0：结束了的都删，在跑的照样不删。
    assert_eq!(jobs.trim_outputs(0), 1);
    assert!(jobs.cleared(&second) && jobs.output_path(&running).exists());
    assert_eq!(jobs.trim_outputs(0), 0, "删过的不再算");
    // 模型去要：照实说删了、为什么。
    let said = tool(
        &jobs,
        &dir,
        &format!(r#"{{"action":"output","id":"{first}"}}"#),
    );
    assert_eq!(
        said,
        format!(
            "The output of {first} was deleted: this session keeps at most 500 MiB of background command output and deletes the oldest finished outputs first.\n"
        )
    );
    let listed = tool(&jobs, &dir, r#"{"action":"list"}"#);
    assert!(
        listed.contains(&format!("{first} command \"输出🙂\": exited, "))
            && listed.contains("ms, output deleted\n"),
        "{listed}"
    );
    assert!(
        !listed.contains(&format!(
            "{running} command \"输出🙂\": running, 0 ms, output deleted"
        )),
        "{listed}"
    );
    // 在跑的那一条照常读得到（等它的 `echo` 写进文件）。
    let mut tail = String::new();
    for _ in 0..500 {
        tail = tool(
            &jobs,
            &dir,
            &format!(r#"{{"action":"output","id":"{running}"}}"#),
        );
        if tail.contains("还在跑🎉") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(tail.contains("还在跑🎉"), "{tail}");
    // 重开会话（照日志重建的表）也认得删过的。
    session
        .append(br#"{"k":"tool","id":"c1"}"#)
        .expect("写得进");
    jobs.close();
    drop(jobs);
    let again = Jobs::new(Arc::clone(session.log()), session.dir(), None, None);
    assert!(again.cleared(&first));
    drop(session);
    let _ = std::fs::remove_dir_all(dir);
}
