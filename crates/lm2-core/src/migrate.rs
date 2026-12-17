//! 只给旧会话的迁移工具（`crates/lm2-migrate`，程序名 `litemiyu-migrate`，阶段 4）用的几个薄入口：把主干里只在本 crate 里可见的
//! 写法交出去，迁移工具写出来的记录和主程序写的一个字节都不差。主程序不调这里的任何一个函数（链接时整块丢掉，程序不变大）。
//!
//! 日志、`meta.json` 的两个写入口在 [`crate::store::log_at`]、[`crate::store::write_meta`]，技能列表那一条在
//! [`crate::prompt::skills_record`]；别的记录照旧用 [`crate::record`] 里公开的那些。

use std::time::Duration;

use crate::jobs::render::{self, Why};
use crate::jobs::run::Ended;
use crate::jobs::{Batch, Report};

/// 一条后台命令结束的回报（旧程序 `job.reported` 的几格）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JobEnded<'a> {
    /// `exited`、`stopped`、`undone`、`restarted`、`aborted`、`timed_out`、`too_large`、`too_chatty`。
    pub reason: &'a str,
    /// 是她自己用 `jobs` 停的（只跟着 `stopped`）。
    pub by_model: bool,
    pub exit: Option<i32>,
    pub signal: Option<i32>,
    pub ms: u64,
    /// 整份输出有多少个字、最后一段（旧程序存下了输出的才有）。
    pub chars: Option<u64>,
    pub tail: Option<String>,
}

/// 后台命令结束写进日志的那一条（同主程序 `jobs/render.rs` 的 `report`）；`hidden` 是派它的那一轮撤掉了（记成 `job`，不进请求）。
/// 认不出的原因交回 `None`。
#[optimize(size)]
pub fn job_report(job: &str, title: &str, ended: &JobEnded<'_>, hidden: bool) -> Option<Vec<u8>> {
    // 新主干没有「核心崩了」这一种（`aborted`）：照「有计划地停下」拼好，再把标签里、记录里的原因换回来（这一种只差这两处）。
    let (why, swap) = match ended.reason {
        "exited" => (Why::Exited, false),
        "stopped" => (
            Why::Stopped {
                by_model: ended.by_model,
            },
            false,
        ),
        "undone" => (Why::Undone, false),
        "restarted" => (Why::Restarted, false),
        "aborted" => (Why::Restarted, true),
        "timed_out" => (Why::TimedOut, false),
        "too_large" => (Why::TooLarge, false),
        "too_chatty" => (Why::TooChatty, false),
        _ => return None,
    };
    let how = Ended {
        why,
        exit: ended.exit,
        signal: ended.signal,
        took: Duration::from_millis(ended.ms),
        chars: ended.chars,
        tail: ended.tail.clone(),
        shown: None,
    };
    let line = render::report(job, title, &how, hidden, how.why.wakes());
    if !swap {
        return Some(line);
    }
    let text = String::from_utf8(line).ok()?;
    Some(
        text.replacen(r#"reason=\"restarted\""#, r#"reason=\"aborted\""#, 1)
            .replacen(r#""report":"restarted""#, r#""report":"aborted""#, 1)
            .into_bytes(),
    )
}

/// 监视的命令出的一批行写进日志的那一条（同主程序 `jobs/render.rs` 的 `lines`）。
#[optimize(size)]
pub fn job_lines(job: &str, title: &str, text: &str, lines: u64, omitted: u64) -> Vec<u8> {
    let batch = Batch {
        text: text.to_owned(),
        lines,
        omitted,
    };
    render::lines(job, title, &batch)
}

/// 子代理回报写进日志的那一条（同主程序 `jobs/agents.rs` 的 `hand_agent`）：`reason` 是 `done`、`stopped`、`undone`、`aborted`。
/// 认不出的原因交回 `None`。
#[optimize(size)]
pub fn agent_report(
    (job, title, session): (&str, &str, &str),
    (reason, text): (&str, &str),
    (truncated, person, by_model): (bool, bool, bool),
    hidden: bool,
) -> Option<Vec<u8>> {
    let reason = ["done", "stopped", "undone", "aborted"]
        .into_iter()
        .find(|r| *r == reason)?;
    let report = Report {
        reason,
        text: text.to_owned(),
        truncated,
        person,
        by_model,
    };
    Some(crate::jobs::report_line(
        job, title, session, &report, hidden,
    ))
}

/// 子代理给父会话的一句留言写进日志的那一条（同主程序 [`crate::jobs::Jobs::agent_message`]）。
#[optimize(size)]
pub fn agent_message(job: &str, title: &str, text: &str, session: &str, hidden: bool) -> Vec<u8> {
    crate::jobs::message_line(job, title, text, session, hidden)
}

/// 回复写到一半断了、接着再来以前记的那一条（主程序 `turn/request.rs` 的 `REPLY_CUT`）。
#[optimize(size)]
pub fn reply_cut() -> &'static [u8] {
    crate::turn::request::REPLY_CUT
}

/// 写到输出上限、截掉了调用的那一条（主程序 `turn/truncated.rs` 的 `OUTPUT_LIMIT`）。
#[optimize(size)]
pub fn output_limit() -> &'static [u8] {
    crate::turn::truncated::OUTPUT_LIMIT
}

/// 压完重读的一个文件在摘要那一块里的样子（旧程序 `assemble/render.rs` 的 `checkpoint_block`：接在代码写的几段后面）。新主干压缩时
/// 不重读文件，迁移工具把旧检查点重读的那几份照旧程序的样子接进 `notes`，拼出来的请求和旧程序一样。
#[optimize(size)]
pub fn restored_block(path: &str, text: &str) -> String {
    let open = include_str!("../../../resources/core/compaction/restored-open.txt");
    let close = include_str!("../../../resources/core/compaction/restored-close.txt");
    let end = include_str!("../../../resources/core/checkpoint-end.txt");
    let mut block = render::fill(open, &[("path", path)]);
    block.push_str(&crate::bang::defuse(text, &format!("{close}{end}")));
    block.push_str(close);
    block
}

/// 旧会话里替看不了图的模型看过的一张图（`image.described`）写成新主干的那一条（`turn/sight.rs`）：blob、模型（`供应商/模型`）、转述。
#[optimize(size)]
pub fn described(blob: &str, model: &str, text: &str) -> Vec<u8> {
    crate::turn::sight::described_record(blob, model, text)
}
