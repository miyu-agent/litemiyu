//! 报完了的子代理不留着（2026-11-28 审计第一批第 3 条）：一个主会话连着派 [`MANY`] 个子代理、每个一步就报回来，都报完以后，
//! 进程的线程数、描述符数（连同套接字）回到派以前附近。原来每个报完的子代理一直留着自己的会话线程、锁和日志的描述符、一份连
//! 供应商要的，直到主会话停下（macOS 默认 256 个描述符，派到六七十个就开不了文件）。
//!
//! 只在 Linux 上数（`/proc/<pid>/task`、`/proc/<pid>/fd`）。匿名内存（`RssAnon`）照样记下来报出来，只看它没有随个数涨上去：
//! 分配器留着的空闲页不一定还给系统，不和派以前硬比。
#![cfg(target_os = "linux")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::replies::says;
use crate::support::{Session, served_by};

/// 派多少个。
const MANY: usize = 40;
/// 子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";
/// 主会话的请求里最多带过几份回报。
static REPORTS: AtomicUsize = AtomicUsize::new(0);

/// 调一次 `subagent`，调用编号各不相同（第 `n` 个）。
fn spawn_call(n: usize) -> String {
    let arguments = serde_json::json!({
        "description": format!("Look {n}"),
        "prompt": format!("Say done {n}."),
    })
    .to_string();
    let first = serde_json::json!({
        "choices": [{ "index": 0, "delta": {
            "role": "assistant",
            "tool_calls": [{
                "index": 0,
                "id": format!("call_{n}"),
                "type": "function",
                "function": { "name": "shell", "arguments": crate::replies::agent_shell(&arguments) }
            }]
        }, "finish_reason": null }]
    });
    format!(
        "data: {first}\n\ndata: {}\n\ndata: [DONE]\n\n",
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#
    )
}

/// 子会话一步就报；主会话热身那一句答一句，派的那一轮一步派一个、派满了说一句，回报叫醒她的答一句。
fn answer(body: &str) -> String {
    if body.contains(CHILD) {
        return says(&["child: done"]);
    }
    let reports = body.matches("<subagent-report").count();
    REPORTS.fetch_max(reports, Ordering::SeqCst);
    if !body.contains("派一批子代理") {
        return says(&["热身好了。"]);
    }
    let spawned = body.matches("\"tool_call_id\"").count();
    match spawned < MANY {
        true => spawn_call(spawned + 1),
        false => says(&["都派出去了。"]),
    }
}

/// 进程这时的线程数、描述符数、其中的套接字数、匿名内存（kB）。
fn counts(pid: u32) -> (usize, usize, usize, u64) {
    let threads = std::fs::read_dir(format!("/proc/{pid}/task"))
        .expect("进程在")
        .count();
    let fds: Vec<String> = std::fs::read_dir(format!("/proc/{pid}/fd"))
        .expect("进程在")
        .filter_map(Result::ok)
        .filter_map(|fd| std::fs::read_link(fd.path()).ok())
        .map(|to| to.to_string_lossy().into_owned())
        .collect();
    let sockets = fds.iter().filter(|to| to.starts_with("socket:")).count();
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    let anon = status
        .lines()
        .find_map(|l| l.strip_prefix("RssAnon:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
        .unwrap_or(0);
    (threads, fds.len(), sockets, anon)
}

#[test]
fn subagents_that_have_reported_give_back_their_threads_and_descriptors() {
    let base_url = served_by(answer);
    let session = Session::start(&base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("先热个身");
    session.press_enter();
    session.wait_for("热身好了。", "主会话开好了");
    let pid = session.pid().expect("有进程号");
    // 热身那一轮收尾、刷盘都办完了再数。
    std::thread::sleep(Duration::from_millis(500));
    let before = counts(pid);
    session.type_text("派一批子代理");
    session.press_enter();
    let deadline = Instant::now() + Duration::from_secs(600);
    while REPORTS.load(Ordering::SeqCst) < MANY {
        assert!(
            Instant::now() < deadline,
            "十分钟里只收到 {} 份回报：\n{}",
            REPORTS.load(Ordering::SeqCst),
            session.screen()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    // 最后几个歇下、收尾要一会儿：等数目落下来，最多 30 秒。
    let settled = Instant::now() + Duration::from_secs(30);
    let after = loop {
        let now = counts(pid);
        if (now.0 <= before.0 + 2 && now.1 <= before.1 + 4) || Instant::now() >= settled {
            break now;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    eprintln!(
        "派以前（线程、描述符、套接字、匿名内存 kB）：{before:?}；派完 {MANY} 个以后：{after:?}"
    );
    assert!(
        after.0 <= before.0 + 2,
        "线程从 {} 个涨到 {} 个",
        before.0,
        after.0
    );
    assert!(
        after.1 <= before.1 + 4,
        "描述符从 {} 个涨到 {} 个",
        before.1,
        after.1
    );
    assert!(
        after.2 <= before.2 + 2,
        "套接字从 {} 个涨到 {} 个",
        before.2,
        after.2
    );
}
