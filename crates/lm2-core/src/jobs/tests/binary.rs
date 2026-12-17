//! 后台命令输出里的二进制内容（CT-17）：结束的那条回报里的最后一段、`jobs output` 读到的，二进制段都换成一行
//! `[... N bytes of binary data ...]`，文字原样。输出文件里存的是原文（界面的后台面板照旧）。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::super::{Notice, What};
use super::scratch;

/// 一行文字、30 行 ELF 那样的字节（每行 11 字节，有 NUL）、一行文字。
const COMMAND: &str = "printf 'start\\n'; i=0; while [ $i -lt 30 ]; do printf '\\177ELF\\002\\001\\001\\000\\000\\000\\n'; i=$((i+1)); done; printf 'end\\n'";

#[test]
fn the_report_and_jobs_output_show_a_marker_for_binary_lines() {
    let dir = scratch("binary");
    let mut session = crate::store::create(&dir, "s1", &dir, "p/m").expect("建得了");
    let jobs = session.attach_jobs(None);
    let seen: Arc<Mutex<Vec<Notice>>> = Arc::default();
    let into = Arc::clone(&seen);
    jobs.on_notice(Arc::new(move |n| into.lock().unwrap().push(n)));
    session
        .append(br#"{"k":"tool","id":"c1"}"#)
        .expect("写得进");
    let id = super::super::run::start(
        &jobs,
        crate::tools::shell::command(COMMAND, &dir, &[], &[]),
        false,
        ("Bytes", "c1"),
    )
    .expect("起得来");
    jobs.landed("c1");
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let ended = || {
        seen.lock()
            .unwrap()
            .iter()
            .any(|n| matches!(n.what, What::Ended { .. }))
    };
    while !ended() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(ended(), "报了结束");
    // 输出文件里是原文。
    let raw = std::fs::read(jobs.output_path(&id)).expect("有输出文件");
    assert_eq!(raw.len(), 6 + 330 + 4);
    // 回报（写进日志的那一句）。
    let log = std::fs::read_to_string(session.dir().join("log.jsonl")).expect("有日志");
    assert!(
        log.contains(r"Output:\nstart\n[... 330 bytes of binary data ...]\nend\n"),
        "{log}"
    );
    assert!(!log.contains(r"\u0000"), "{log}");
    // `jobs output`：行号照原文（一共 32 行）。
    let port = crate::tools::Port {
        jobs: &jobs,
        call: "c9",
        agents: None,
        desk: None,
        wakeups: None,
        told: &[],
        effort: None,
        inner: crate::tools::Inner::default(),
    };
    let args = format!(r#"{{"action":"output","id":"{id}"}}"#);
    let out = crate::tools::run_in("jobs", &args, &dir, &|| false, Some(&port)).output;
    assert_eq!(out, "start\n[... 330 bytes of binary data ...]\nend\n");
    let args = format!(r#"{{"action":"output","id":"{id}","offset":32}}"#);
    let out = crate::tools::run_in("jobs", &args, &dir, &|| false, Some(&port)).output;
    assert_eq!(out, "end\n");
    drop(session);
    let _ = std::fs::remove_dir_all(dir);
}

/// 一页以二进制段开头：`Lines {from}-{to}` 的 from 是这一段的第一行（从 offset 中间起读的是 offset 那一行），不是最后一行。
#[test]
fn a_page_that_starts_with_binary_counts_from_its_first_line() {
    let dir = scratch("binary-page");
    let mut session = crate::store::create(&dir, "s1", &dir, "p/m").expect("建得了");
    let jobs = session.attach_jobs(None);
    // 30 行二进制，再 400 行每行 99 个 x：一页放不下。
    let command = "i=0; while [ $i -lt 30 ]; do printf '\\177ELF\\002\\001\\001\\000\\000\\000\\n'; i=$((i+1)); done; \
                   i=0; while [ $i -lt 400 ]; do printf '%099d\\n' 0 | tr 0 x; i=$((i+1)); done";
    let id = super::super::run::start(
        &jobs,
        crate::tools::shell::command(command, &dir, &[], &[]),
        false,
        ("Bytes", "c1"),
    )
    .expect("起得来");
    for _ in 0..2000 {
        if jobs.running() == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(jobs.running(), 0, "结束了");
    let port = crate::tools::Port {
        jobs: &jobs,
        call: "c9",
        agents: None,
        desk: None,
        wakeups: None,
        told: &[],
        effort: None,
        inner: crate::tools::Inner::default(),
    };
    for offset in [1u64, 10] {
        let args = format!(r#"{{"action":"output","id":"{id}","offset":{offset}}}"#);
        let out = crate::tools::run_in("jobs", &args, &dir, &|| false, Some(&port)).output;
        let bytes = (31 - offset) * 11;
        assert!(
            out.starts_with(&format!("[... {bytes} bytes of binary data ...]\nxxx")),
            "{out:.200}"
        );
        let last = out.lines().last().expect("有最后一行");
        let range = last
            .strip_prefix(&format!("(Lines {offset}-"))
            .and_then(|r| r.strip_suffix(".)"))
            .unwrap_or_else(|| panic!("{last}"));
        let (to, next) = range.split_once(" of 430. Next: offset=").expect(last);
        let to: u64 = to.parse().expect(last);
        assert_eq!(next.parse::<u64>().expect(last), to + 1);
        // 露出来的 x 行数：to − 30。
        assert_eq!(
            out.lines().filter(|l| l.starts_with('x')).count() as u64,
            to - 30
        );
    }
    drop(session);
    let _ = std::fs::remove_dir_all(dir);
}
