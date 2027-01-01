//! 手机应用和别的图形界面看到的字：和界面写的一样的，由界面画它们的那几个函数写，这里只转交；界面里没有的几句另有一份。属于 head 层。

pub use super::super::timeline::phone::{Cause, cause, moments, turn};
pub use super::super::{app::doing, jobs::Ended};
use super::super::{footer, jobs, opt, text, tx};
use super::*;
use crate::base::fmt::Arg::S;
use crate::head::cost::Spent;

#[allow(dead_code)] // 清单里几个取字的写法，这几句用不到
pub mod say;

/// 界面底栏里累计的两段：`Σ29.7k(C80%)`、`$0.42`；没有的是空的。`used` 是累计的输入、输出、缓存命中。
#[lean]
pub fn total([input, output, cache]: [u64; 3], cost: &Spent) -> [String; 2] {
    let (_, mut all, at) = footer::cells(&footer::Usage { input, output, cache, ..Default::default() }, 0, cost);
    let paid = all.split_off(at);
    [all, paid.strip_prefix(sep()).unwrap_or(&paid).into()]
}

/// 模型正在写一次 `name` 的调用。
#[lean]
pub fn preparing(name: &str) -> String {
    let mut out = String::new();
    let known = table::index("shell\nview\nschedule_wakeup\n", b'\n', name);
    tx::PREPARE.at(known.unwrap_or(3)).put(&[S(name)], &mut out);
    out
}

/// 少了的一样（它的那句原文在 [`tx::FAULTS`] 里存成 `key`），只说少了什么：怎么填由那个图形界面自己说。
#[lean]
pub fn lacks(key: u32, name: &str) -> Option<String> {
    let n = LACKS.iter().position(#[cold] |&l| l == key)?;
    let tier = (1..=3).find(#[cold] |&n| Core::tier_name(n, None).strip_prefix('@') == Some(name));
    let mut out = String::new();
    match tier {
        Some(t) if n == 0 => say::NO_TIER.put(&[S(super::tier(t))], &mut out),
        _ => say::LACKS.at(n).put(&[S(name)], &mut out),
    }
    Some(out)
}

/// 后台面板里在跑的一条后面写的：`（运行中 2s）`。
#[cold]
pub fn running(ms: u64) -> String {
    jobs::timed(tx::RUNNING, ms).0
}

/// 结束了的怎么写：`（完成 3s）`、`（失败 · 退出码 1）`、`（已停止）`；子代理的同后台命令一样写。
#[lean]
pub fn ended(e: &Ended) -> String {
    if !e.agent {
        return e.state().0;
    }
    match e.how() {
        0 if e.ms != jobs::NONE => return jobs::timed(tx::DONE, e.ms).0,
        0 => jobs::state(tx::DONE.get()),
        1 => jobs::state(tx::STATE_FAILED.get()),
        _ => {
            let mut said = String::from(tx::STATE_STOPPED.get());
            super::super::timeline::because(if e.reason == "stopped" { "" } else { "aborted" }, &mut said);
            jobs::state(&said)
        }
    }
}

/// 开了一个循环：多少秒一次（0 是由模型定下一次）、做什么（空的是也由模型定）。
#[lean]
pub fn repeats(every: u64, prompt: &str) -> String {
    let (mut out, mut when) = (String::from(tx::LOOPING.get()), String::new());
    if every > 0 {
        say::EVERY.put(&[S(&crate::base::fmt::span_text(u32::try_from(every).unwrap_or(u32::MAX)))], &mut when);
    } else {
        when.push_str(tx::LOOPS_DO.at(2 * !prompt.is_empty() as usize).get());
    }
    let mut flat = String::new();
    crate::base::fmt::put(&mut out, &[sep(), &when, if prompt.is_empty() { "" } else { sep() }, text::one_line(prompt, &mut flat)]);
    out
}

/// 重开的会话里，挂着的循环（或者定时）没有恢复，同 `App::say_stopped`。
#[lean]
pub fn left(looped: bool) -> String {
    let mut out = String::from(if looped { tx::LOOP_STOPPED } else { tx::WAKEUP_STOPPED }.get());
    super::super::timeline::because("aborted", &mut out);
    if looped {
        crate::base::fmt::put(&mut out, &[sep(), tx::LOOP_AGAIN.get()]);
    }
    out
}

/// 状态去掉两边的括号。
#[lean]
pub fn bare(label: &str) -> &str {
    let (open, shut) = tx::STATE.get().split_once('%').unwrap_or_default();
    label.strip_prefix(open).and_then(#[cold] |l| l.strip_suffix(shut)).unwrap_or(label)
}

/// 人给会话起的名字，同 `/rename` 那样收拾：写成一行，两头不留空白。太长的交回最多几个字。
#[lean]
pub fn named(name: &str) -> Result<String, String> {
    let (most, mut buf, mut why) = (opt::NAME_CHARS.get(), String::new(), String::new());
    let name = text::one_line(name, &mut buf).trim();
    if name.chars().count() > most as usize {
        tx::NAME_TOO_LONG.num(most as u64, &mut why);
        return Err(why);
    }
    Ok(name.into())
}
