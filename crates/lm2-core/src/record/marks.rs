//! 标记一类的记录（拼请求时不写进请求，只改拼法）：
//!
//! - `revert`（撤掉一轮）、`withdraw`（退回排着队的话）：拼请求时跳过 `skip` 那几段行（`[[从, 到), …]`，行从 0 数）。`revert`
//!   另记那一轮的编号 `turn`；重做（`/redo`、`/edit`）撤的另记 `cause`，重发的那句话带着同一个（[`super::user_by`]）。
//! - `unrevert`（恢复刚撤掉的一轮，阶段 2 块三）：`turn`、`skip` 同它恢复的那一条 `revert`，拼请求时那几段不再跳过。
//! - `model`、`effort`（换模型、换思考强度，阶段 2 块四，[`model`]、[`effort`]）：拼请求时不读，重开会话照最后一条还原。
//! - `acp`（旧日志里才有：以前交给对方 agent 时记的对方的会话编号；2026-12-05 去掉了这个功能，RM-1）：拼请求时不读。
//! - `compact`（压缩、清空，阶段 2 块三）：日志的前 `upto` 行换成一份摘要 `summary`（清空的摘要是空的，什么都不出）；`trigger`
//!   是 `manual`、`auto`、`overflow`、`clear`，手动的另记人附的要求 `instructions`，压之前、压完估的用量 `before`、`after`。拼请求
//!   时照最近一条还算数（没被撤掉）的 `compact`：摘要那一块，再接第 `upto` 行起的（[`crate::turn`] 的 `body.rs`）。

use super::write::record;

/// 撤掉第 `turn` 轮：拼请求时跳过 `skips` 这几段行。
pub fn revert(turn: u64, skips: &[(usize, usize)]) -> Vec<u8> {
    marker("revert", Some(turn), skips, None)
}

/// 同 [`revert`]，另记撤它的命令（重做：重发的那句话带着同一个，界面照它不留撤销说明）。
pub fn revert_by(turn: u64, skips: &[(usize, usize)], cause: Option<&str>) -> Vec<u8> {
    marker("revert", Some(turn), skips, cause)
}

/// 恢复第 `turn` 轮：`skips` 同撤掉它的那一条，拼请求时不再跳过。
pub fn unrevert(turn: u64, skips: &[(usize, usize)]) -> Vec<u8> {
    marker("unrevert", Some(turn), skips, None)
}

/// 退回排着队、还没被听到的话：拼请求时跳过 `skips` 这几段行。
pub fn withdraw(skips: &[(usize, usize)]) -> Vec<u8> {
    marker("withdraw", None, skips, None)
}

fn marker(kind: &str, turn: Option<u64>, skips: &[(usize, usize)], cause: Option<&str>) -> Vec<u8> {
    record(&mut |w| {
        w.begin_object()?;
        w.key("k")?;
        w.string(kind)?;
        if let Some(turn) = turn {
            w.key("turn")?;
            w.u64(turn)?;
        }
        w.key("skip")?;
        w.begin_array()?;
        for &(from, to) in skips {
            w.begin_array()?;
            w.u64(from as u64)?;
            w.u64(to as u64)?;
            w.end_array()?;
        }
        w.end_array()?;
        if let Some(cause) = cause {
            w.key("cause")?;
            w.string(cause)?;
        }
        w.end_object()
    })
}

/// 换了这个会话的模型（阶段 2 块四，T16：`/model`）：`{"k":"model","model":"<供应商>/<模型>"}`。重开会话照最后一条还原
/// （`meta.json` 的 `model` 也跟着改）。
pub fn model(reference: &str) -> Vec<u8> {
    record(&mut |w| {
        w.begin_object()?;
        w.key("k")?;
        w.string("model")?;
        w.key("model")?;
        w.string(reference)?;
        super::write::at(w)?;
        w.end_object()
    })
}

/// 换了这个会话的思考强度（`/effort`）：`{"k":"effort","effort":"high"}`；回到跟着配置的不写 `effort`。重开会话照最后一条还原。
pub fn effort(level: Option<&str>) -> Vec<u8> {
    record(&mut |w| {
        w.begin_object()?;
        w.key("k")?;
        w.string("effort")?;
        if let Some(level) = level {
            w.key("effort")?;
            w.string(level)?;
        }
        super::write::at(w)?;
        w.end_object()
    })
}

/// 一次压缩、清空（[`compact`]）记的。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Compaction {
    /// 换掉日志的前几行。
    pub upto: usize,
    /// `manual`、`auto`、`overflow`、`clear`。
    pub trigger: String,
    /// 摘要；清空的是空的。
    pub summary: String,
    /// 手动压缩时人附的要求。
    pub instructions: Option<String>,
    /// 代码写的几段（压掉的那一截读过、改过的文件，`history` 能取回第几条以前的），接在摘要后面。
    pub notes: String,
    /// 压之前、压完估的用量（token）。
    pub before: u64,
    pub after: u64,
}

/// 压缩、清空的那一条。
pub fn compact(c: &Compaction) -> Vec<u8> {
    record(&mut |w| {
        w.begin_object()?;
        w.key("k")?;
        w.string("compact")?;
        w.key("upto")?;
        w.u64(c.upto as u64)?;
        w.key("trigger")?;
        w.string(&c.trigger)?;
        w.key("summary")?;
        w.string(&c.summary)?;
        if let Some(asked) = &c.instructions {
            w.key("instructions")?;
            w.string(asked)?;
        }
        if !c.notes.is_empty() {
            w.key("notes")?;
            w.string(&c.notes)?;
        }
        w.key("before")?;
        w.u64(c.before)?;
        w.key("after")?;
        w.u64(c.after)?;
        super::write::at(w)?;
        w.end_object()
    })
}

/// 标记一类的记录怎么改拼法（[`mark_of`]）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mark {
    /// `revert`、`withdraw`：跳过这几段。
    Skip(Vec<(usize, usize)>),
    /// `unrevert`：这几段不再跳过。
    Unskip(Vec<(usize, usize)>),
    /// `compact`：前几行换成摘要；是不是清空。
    Compact { upto: usize, clear: bool },
}

/// 这一行是标记一类的、改拼法的哪一种；别的记录、读不懂的是 `None`。
pub fn mark_of(line: &[u8]) -> Option<Mark> {
    let kind = ["revert", "withdraw", "unrevert", "compact"]
        .into_iter()
        .find(|k| line.starts_with(format!(r#"{{"k":"{k}""#).as_bytes()))?;
    let mut skips = Vec::new();
    let (mut upto, mut clear) = (None, false);
    let mut src = line;
    let mut r = lm2_json::Reader::new(&mut src);
    let read = r.object(&mut |k, r| match k {
        "skip" => r.array(&mut |r| {
            let mut pair = Vec::with_capacity(2);
            r.array(&mut |r| r.u64().map(|n| pair.push(n as usize)))?;
            if let [from, to] = pair[..] {
                skips.push((from, to));
            }
            Ok(())
        }),
        "upto" => r.u64().map(|n| upto = Some(n as usize)),
        "trigger" => r.string().map(|t| clear = t == "clear"),
        _ => r.skip(),
    });
    read.ok()?;
    match kind {
        "compact" => Some(Mark::Compact { upto: upto?, clear }),
        "unrevert" => Some(Mark::Unskip(skips)),
        _ => Some(Mark::Skip(skips)),
    }
}

/// `revert`、`withdraw` 记的要跳过的几段；别的记录、读不懂的是空的。
pub fn skip_of(line: &[u8]) -> Vec<(usize, usize)> {
    match mark_of(line) {
        Some(Mark::Skip(skips)) => skips,
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{is_message, user};
    use super::*;

    #[test]
    fn markers_carry_the_lines_to_skip_and_are_not_messages() {
        let r = revert(7, &[(6, 9), (11, 12)]);
        assert_eq!(
            String::from_utf8_lossy(&r),
            r#"{"k":"revert","turn":7,"skip":[[6,9],[11,12]]}"#
        );
        assert_eq!(skip_of(&r), [(6, 9), (11, 12)]);
        assert_eq!(skip_of(&withdraw(&[(4, 5)])), [(4, 5)]);
        assert!(!is_message(&r) && skip_of(&user("x", None)).is_empty());
        assert_eq!(
            mark_of(&unrevert(7, &[(6, 9)])),
            Some(Mark::Unskip(vec![(6, 9)]))
        );
        let c = compact(&Compaction {
            upto: 12,
            trigger: "clear".into(),
            ..Compaction::default()
        });
        assert_eq!(
            mark_of(&c),
            Some(Mark::Compact {
                upto: 12,
                clear: true
            })
        );
        assert!(!is_message(&c));
        let by = revert_by(3, &[(2, 5)], Some("redo-1"));
        assert!(String::from_utf8_lossy(&by).contains(r#""cause":"redo-1""#));
    }
}
