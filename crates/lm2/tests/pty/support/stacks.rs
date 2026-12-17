//! 数线程栈有没有留着要的两样（TS-1、TS-2，2026-12-05）：进程里没有文件名的可读写映射一共多少，和一个一次派一批子代理、每个
//! 一步就报回来的假模型。全屏（`agents_stacks.rs`）和 ACP（`acp/stacks.rs`）共用。

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::replies::says;

/// 起被测程序时加的环境变量：glibc 编的测试程序不缓存线程栈、只用一个分配区（2026-12-14，FL-4）。数的是「没有文件名的可读写
/// 映射」，glibc 有两样东西也算在里面，又和这两条测试要看的毛病无关：
///
/// - 线程栈的缓存：可以 join 的线程 join 了、放手的线程退出了，栈并不拆，放进 C 库自己的缓存（上限 40 MiB），留给下一条线程用。
///   缓存里留几份，看的是同一时刻最多有几条线程活着，机器忙的时候子代理的线程挤在一起，多留几份（每份 132～516 kB）。
/// - 分配区：每条线程头一次分配时可能另开一个分配区（各约 132 kB 起），开过不收。
///
/// 机器占满时，ACP 这一条 60 遍红过 12 遍（`after` 比限度多 4～1628 kB），全屏那一条 40 遍红过 4 遍，红的那几遍线程数都和绿的
/// 一样，多出来的全在栈的缓存里。关掉缓存、只用一个分配区以后，派以前和派完的差稳定在几百 kB；真留着的栈（没 join 也没放手）不进
/// 缓存，照样每个多 512 KiB，原来的毛病照样红。发行的程序用 musl 编，没有这两样，这两个变量对它不起作用。
pub const QUIET_LIBC: (&str, &str) = (
    "GLIBC_TUNABLES",
    "glibc.pthread.stack_cache_size=0:glibc.malloc.arena_max=1",
);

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
                "function": { "name": "shell", "arguments": crate::replies::agent_shell(&arguments) }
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
