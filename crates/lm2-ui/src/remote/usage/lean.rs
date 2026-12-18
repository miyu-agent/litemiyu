//! 用量明细的账读旧日志时交给终端的 `Replay` 的那一份记录（`lean`）。只有 Android 的程序（和本机的单元测试）编它。

use lm2_core::record::ASK_USER;
use lm2_core::record::read::Record;

/// 交给终端的 `Replay` 记账的那一份（2026-12-05 帮手七十八，主线 P1 以后 `Replay::read` 按值收记录、把大段的字挪进推送）：账只认
/// 用量、时钟、轮的起止、等人的几样推送（[`super::Book::push`]），不看字。所以大段的字（你说的话、粘贴的块、回答、思考、工具和命令的
/// 输出、后台任务交回的输出、压缩的摘要和留言、调用的参数）先从 `rec` 挪开，照剩下的抄一份，再挪回 `rec`：不为记账多拷一份字。
/// 留着的只有问人的那件调用（`ask_user`）的参数：`Replay` 照它读题，算等人的那一段不计进用时；它很短。字空了，`Replay` 只是少推
/// 几块正文（连同块前后报的时刻），这一行末尾照它落盘的时刻再报一次，账一样（`tests.rs` 拿同一份日志对着终端的正文核对）。
pub(super) fn lean(rec: &mut Record) -> Record {
    use std::mem::take;
    let args: Vec<String> = (rec.calls.iter_mut())
        .map(|call| {
            if call.name == ASK_USER {
                String::new()
            } else {
                take(&mut call.args)
            }
        })
        .collect();
    let out = rec.job.as_mut().map(|job| take(&mut job.out));
    let big = [
        take(&mut rec.text),
        take(&mut rec.reasoning),
        take(&mut rec.output),
        take(&mut rec.context),
        take(&mut rec.summary),
        take(&mut rec.notes),
    ];
    let pasted = take(&mut rec.pasted);
    let lean = rec.clone();
    [
        rec.text,
        rec.reasoning,
        rec.output,
        rec.context,
        rec.summary,
        rec.notes,
    ] = big;
    rec.pasted = pasted;
    if let (Some(job), Some(out)) = (rec.job.as_mut(), out) {
        job.out = out;
    }
    for (call, args) in rec.calls.iter_mut().zip(args) {
        if call.name != ASK_USER {
            call.args = args;
        }
    }
    lean
}

/// RFC 3339，带本地时区的偏移：`2026-12-03T19:46:02+08:00`（2026-12-07 帮手一百一十四从 `usage.rs` 挪来腾行数）。
pub(super) fn rfc3339(at: &crate::time::Zoned) -> String {
    let offset = at.offset_seconds();
    let sign = if offset < 0 { '-' } else { '+' };
    let minutes = offset.unsigned_abs() / 60;
    format!(
        "{}{sign}{:02}:{:02}",
        at.strftime("%Y-%m-%dT%H:%M:%S"),
        minutes / 60,
        minutes % 60
    )
}

#[cfg(test)]
mod tests {
    use lm2_core::record::read::{Call, JobNote, Kind, Record};

    use super::{ASK_USER, lean};

    /// 交给 `Replay` 的那一份没有大段的字（问人的那件调用的参数除外），读完 `rec` 和原来一字不差（带中文和表情）。
    #[test]
    fn the_copy_has_no_long_text_and_the_record_comes_back_whole() {
        let mut rec = Record {
            kind: Kind::Assistant,
            text: "回答😀".repeat(1000),
            reasoning: "想一想🤔".repeat(1000),
            output: "输出".into(),
            summary: "摘要".into(),
            notes: "留言".into(),
            context: "环境".into(),
            pasted: vec![(0, 3, "粘贴的块🙂".into())],
            calls: vec![
                Call {
                    id: "c1".into(),
                    name: "write".into(),
                    args: "{\"content\":\"很长的文件📄\"}".into(),
                },
                Call {
                    id: "c2".into(),
                    name: ASK_USER.into(),
                    args: "{\"questions\":[]}".into(),
                },
            ],
            job: Some(JobNote {
                out: "后台的输出🧾".into(),
                ..JobNote::default()
            }),
            model: "fake/模型".into(),
            ..Record::default()
        };
        let before = rec.clone();
        let copy = lean(&mut rec);
        assert_eq!(rec, before, "原样还回来");
        assert!(copy.text.is_empty() && copy.reasoning.is_empty() && copy.output.is_empty());
        assert!(copy.summary.is_empty() && copy.notes.is_empty() && copy.context.is_empty());
        assert!(copy.pasted.is_empty());
        assert_eq!(copy.calls[0].args, "", "别的调用的参数不抄");
        assert_eq!(copy.calls[1].args, before.calls[1].args, "问人的参数留着");
        assert_eq!(copy.job.as_ref().map(|j| j.out.as_str()), Some(""));
        assert_eq!(copy.model, before.model);
        assert_eq!(copy.calls[0].id, "c1");
    }
}
