//! 数线程栈有没有留着要的两样（TS-1、TS-2，2026-12-05）：进程里没有文件名的可读写映射一共多少，和一个一次派一批子代理、每个
//! 一步就报回来的假模型。全屏（`agents_stacks.rs`）和 ACP（`acp/stacks.rs`）共用。

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::replies::says;

/// 子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";
/// 子会话回的那一句里带的记号：主会话的请求里有几个，就收到过几份回报（系统提示里本来就提到 `<subagent-report`，不能数它）。
const MARK: &str = "child-done-mark";

/// 进程里没有文件名的可读写映射一共多少 kB（虚拟的；线程栈、分配器单独映射的大块都在里面，`[heap]`、`[stack]` 不算）。看虚拟的
/// 总量，不看常驻：栈只碰过几十 kB，常驻的涨幅混在分配器的起伏里；虚拟的每个多 512 KiB。也不数段数：glibc 编的程序里线程栈和
/// 别的匿名映射会并成一段（musl 编的发行程序一个栈一段）。
pub fn anon_rw_kb(pid: u32) -> u64 {
    let maps = std::fs::read_to_string(format!("/proc/{pid}/maps")).expect("进程在");
    maps.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let (range, perms) = (parts.next()?, parts.next()?);
            if !perms.starts_with("rw") || parts.nth(3).is_some() {
                return None;
            }
            let (lo, hi) = range.split_once('-')?;
            let (lo, hi) = (
                u64::from_str_radix(lo, 16).ok()?,
                u64::from_str_radix(hi, 16).ok()?,
            );
            Some((hi - lo) / 1024)
        })
        .sum()
}

/// 调一次 `subagent`，调用编号各不相同（第 `n` 个）；说明里带中文和表情。
fn spawn_call(n: usize) -> String {
    let arguments = serde_json::json!({
        "description": format!("看一眼 {n} 🧵"),
        "prompt": format!("说一句「好了 {n}」🙂"),
    })
    .to_string();
    let first = serde_json::json!({
        "choices": [{ "index": 0, "delta": {
            "role": "assistant",
            "tool_calls": [{
                "index": 0,
                "id": format!("call_{n}"),
                "type": "function",
                "function": { "name": "subagent", "arguments": arguments }
            }]
        }, "finish_reason": null }]
    });
    format!(
        "data: {first}\n\ndata: {}\n\ndata: [DONE]\n\n",
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#
    )
}

/// 一次派一批的假模型：子会话一步就报；主会话的请求里有 `ask` 那一句的，一步派一个、派满 `many` 个说一句；别的（热身、回报
/// 叫醒她的、起标题的）答「热身好了。」。主会话的请求里见过的回报份数记进 `reports`（取最多的）。
pub fn batch(body: &str, ask: &str, many: usize, reports: &AtomicUsize) -> String {
    if body.contains(CHILD) {
        return says(&["孩子：好了 ✅ child-done-mark"]);
    }
    reports.fetch_max(body.matches(MARK).count(), Ordering::SeqCst);
    if !body.contains(ask) {
        return says(&["热身好了。"]);
    }
    let spawned = body.matches("\"tool_call_id\"").count();
    match spawned < many {
        true => spawn_call(spawned + 1),
        false => says(&["都派出去了 🎉"]),
    }
}
