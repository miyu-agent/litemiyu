//! 日志里一轮从哪一行开始、轮号是几（PG-1，2026-12-09）：从头往后一行行读认出来，ACP 分段重放的每轮起点的小表照它建。
//!
//! 数法和撤回认的一样（全屏界面重开会话以后的 `/undo`、手机经 ACP 撤回都照往回认的那一份）：一轮照 `end` 分，上一轮的 `end`
//! 以后头一条没跳过的 `user` 记录开下一轮（人说的、人用 `!` 打的命令、后台任务和子代理的回报、别的会话发来的、到点交进来的都算），
//! 轮号是那一行的序号（行号加一）；一轮里又来的几句、几条回报都算这一轮。不在一轮里的手动压缩、清空那一条自己开一轮（撤回能
//! 点名它）。叫醒的一轮开头没有新的 `user` 行的（回报落在上一轮进行中、上一轮后来的请求都没带上它，上一轮收尾以后紧接着开了
//! 一轮：回答、一次都没答成的收尾、一轮里的自动压缩），照开它的那几条回报里最早那一条认（同手机那一头重放叫醒的一轮）。
//!
//! 调的一方只交没跳过的行（撤掉的一轮、退回的话不算）。一行一行读、不回头，不留整段日志。照它建的每轮起点的小表在
//! [`Table`]（ACP 的分段重放用）。

use super::read::{Kind, Record};

mod table;

pub use table::Table;

/// 读到哪了。
#[derive(Debug, Default)]
pub struct Turns {
    /// 在一轮里（开了、还没读到它的 `end`）。
    open: bool,
    /// 这一轮里落了盘、这一轮后来的请求还没带上的回报，最早那一条在第几行；带上了的、中间隔了别的记录的清掉。
    unheard: Option<usize>,
    /// 最晚那一条回报的序号（回答照它看带没带上）。
    last: u64,
    /// 上一轮收尾时还没带上的回报（最早那一条在第几行）：紧接着那一条开了叫醒的一轮的，这一轮照它认。只管紧接着的那一条。
    pending: Option<usize>,
}

impl Turns {
    #[must_use]
    pub fn new() -> Turns {
        Turns::default()
    }

    /// 读到第 `line` 行（从 0 数，没跳过的）`rec`：它开了一轮的交回这一轮的头一行（轮号是它加一；叫醒的一轮是开它的那条回报，
    /// 在这一行前面）。
    pub fn read(&mut self, line: usize, rec: &Record) -> Option<usize> {
        // 不进对话的一次请求记的账（SU-1，`spent`：断了重来的那一次、压缩的摘要请求、扔掉的提前压缩）：不开轮、不收尾，也说明
        // 不了哪次请求带上了哪几条回报。当它不在，不然夹在上一轮收尾和叫醒的那一轮中间时那一轮认不出来（SU-2）。
        if rec.kind == Kind::Spent {
            return None;
        }
        let pending = self.pending.take();
        if !self.open {
            let opened = match rec.kind {
                Kind::User => Some(line),
                Kind::Assistant | Kind::End => pending,
                Kind::Compact if rec.trigger == "auto" => pending,
                Kind::Compact => pending.filter(|_| rec.trigger == "overflow").or(Some(line)),
                _ => None,
            };
            if opened.is_some() && rec.kind != Kind::End {
                self.open = true;
            }
            if rec.kind == Kind::User {
                self.heard(line, rec);
            }
            return opened;
        }
        match rec.kind {
            Kind::User => self.heard(line, rec),
            Kind::Assistant => {
                let seen = rec.timing.as_ref().map_or(u64::MAX, |t| t.seen);
                if seen >= self.last {
                    self.unheard = None;
                }
            }
            Kind::Tool => {}
            Kind::End => {
                self.open = false;
                self.pending = self.unheard.take();
            }
            _ => self.unheard = None,
        }
        None
    }

    /// 一轮里读到一条 `user`：是回报的记下（连着的几条算一组），人说的话让攒着的那一组作罢。
    fn heard(&mut self, line: usize, rec: &Record) {
        let report = rec.job.is_some()
            || rec.peer.is_some()
            || rec.from.is_some()
            || (rec.woke.is_some() && rec.typed.is_none());
        if report {
            self.unheard.get_or_insert(line);
            self.last = line as u64 + 1;
        } else {
            self.unheard = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Turns;
    use crate::record::Record;

    /// 照先后读这几行（`None` 的是跳过的：撤掉了），交回认出来的轮号。
    fn ids(lines: &[Option<&str>]) -> Vec<u64> {
        let mut turns = Turns::new();
        let mut out = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            let Some(line) = line else { continue };
            let rec = Record::parse(line.as_bytes(), true).expect("读得懂");
            out.extend(turns.read(i, &rec).map(|at| at as u64 + 1));
        }
        out
    }

    const SAID: &str = r#"{"k":"user","text":"说一句🙂"}"#;
    const ANSWER: &str = r#"{"k":"assistant","text":"好的。"}"#;
    const END: &str = r#"{"k":"end","reason":"completed"}"#;
    const REPORT: &str = r#"{"k":"user","text":"<subagent-ended/>","job":"j1","report":"done","agent":true,"session":"子"}"#;

    fn timed(seen: u64) -> String {
        format!(r#"{{"k":"assistant","text":"好。","seen":{seen},"ms":5}}"#)
    }

    #[test]
    fn each_turn_is_the_line_that_opened_it_and_queued_words_join_it() {
        // 两轮；第二轮里排着的又一句话不另开。
        let lines = [
            Some(SAID),
            Some(ANSWER),
            Some(END),
            Some(SAID),
            Some(SAID),
            Some(ANSWER),
            Some(END),
        ];
        assert_eq!(ids(&lines), [1, 4]);
    }

    #[test]
    fn a_report_between_turns_opens_the_next_one_and_the_words_after_it_join() {
        // 「上次退出时已停止」那种不叫醒的回报落在两轮之间：它开下一轮，后面人说的那句算进来（同撤回的 `opened_at`）。
        let lines = [
            Some(SAID),
            Some(ANSWER),
            Some(END),
            Some(REPORT),
            Some(SAID),
            Some(ANSWER),
            Some(END),
        ];
        assert_eq!(ids(&lines), [1, 4]);
    }

    #[test]
    fn a_woken_turn_is_the_first_report_the_last_turn_never_heard() {
        // 第一轮里派了子代理，回报在第 4、5 行落了盘，这一轮最后一次请求只带上了前 3 行：收尾以后叫醒的一轮开头是回答，
        // 轮号照最早那一条回报（同手机那一头 `woke_opened_at`、重放的 `Marks::opened`）。
        let last = timed(3);
        let woke = timed(7);
        let lines = [
            Some(SAID),
            Some(ANSWER),
            Some(r#"{"k":"tool","id":"c1","name":"subagent","ok":true,"output":"派出去了"}"#),
            Some(REPORT),
            Some(REPORT),
            Some(last.as_str()),
            Some(END),
            Some(woke.as_str()),
            Some(END),
        ];
        assert_eq!(ids(&lines), [1, 4]);
        // 后来的请求带上了的：叫醒的一轮不认（同撤回认不出它），它归上一轮。
        let heard = timed(5);
        let lines = [
            Some(SAID),
            Some(REPORT),
            Some(heard.as_str()),
            Some(END),
            Some(ANSWER),
            Some(END),
        ];
        assert_eq!(ids(&lines), [1]);
    }

    #[test]
    fn a_manual_compaction_or_clear_is_a_turn_of_its_own_and_an_automatic_one_is_not() {
        let clear = r#"{"k":"compact","upto":3,"trigger":"clear"}"#;
        let manual = r#"{"k":"compact","upto":6,"trigger":"manual"}"#;
        let auto = r#"{"k":"compact","upto":8,"trigger":"auto"}"#;
        let lines = [
            Some(SAID),
            Some(ANSWER),
            Some(END),
            Some(clear),
            Some(END),
            Some(SAID),
            Some(manual),
            Some(END),
            Some(SAID),
            Some(auto),
            Some(ANSWER),
            Some(END),
        ];
        assert_eq!(ids(&lines), [1, 4, 6, 9]);
        // 一轮之外的手动压缩（`/compact`）自己一轮。
        let lines = [Some(SAID), Some(ANSWER), Some(END), Some(manual), Some(END)];
        assert_eq!(ids(&lines), [1, 4]);
    }

    #[test]
    fn reverted_turns_are_skipped_and_the_rest_keep_their_numbers() {
        // 第 4 行开的那一轮撤掉了（4～6 行跳过），撤回那一条在第 7 行；之后的一轮照它自己那一行，前面的不变。
        let revert = r#"{"k":"revert","turn":4,"skip":[[3,6]]}"#;
        let lines = [
            Some(SAID),
            Some(ANSWER),
            Some(END),
            None,
            None,
            None,
            Some(revert),
            Some("{\"k\":\"user\",\"text\":\"重说一遍，结尾是中文和表情。🙂\"}"),
            Some(ANSWER),
            Some(END),
        ];
        assert_eq!(ids(&lines), [1, 8]);
    }

    #[test]
    fn shell_commands_and_messages_from_other_sessions_open_turns() {
        let bang = r#"{"k":"user","text":"$ ls","shell":"ls","exit":0}"#;
        let from = r#"{"k":"user","text":"父会话的交代","from":"父"}"#;
        let lines = [
            Some(from),
            Some(ANSWER),
            Some(END),
            Some(bang),
            Some(END),
            Some(SAID),
            Some(ANSWER),
            Some(END),
        ];
        assert_eq!(ids(&lines), [1, 4, 6]);
    }

    /// 不进对话的一次请求记的账（SU-1 的 `spent`）。
    const SPENT: &str = r#"{"k":"spent","usage":{"input":7,"output":2,"cache_read":0,"cache_write":0},"model":"本机/模型","at":1}"#;

    #[test]
    fn spent_lines_change_no_turn_wherever_they_fall() {
        // 叫醒的一轮（同上面那一条）：`spent` 落在上一轮收尾和叫醒的那次回答中间（断了重来的那一次）、自动压缩前面（压缩的
        // 摘要请求，写在压缩那一条前面）、上一轮里回报以后（这一轮里断了重来）：都照没有它认，叫醒的一轮还是第 4 行开的。
        let (last, woke) = (timed(3), timed(8));
        let auto = r#"{"k":"compact","upto":5,"trigger":"auto"}"#;
        let head = [
            SAID,
            ANSWER,
            r#"{"k":"tool","id":"c1","name":"subagent","ok":true,"output":"派出去了"}"#,
            REPORT,
        ];
        let cases: [(&str, Vec<&str>); 4] = [
            (
                "收尾以后",
                vec![last.as_str(), END, SPENT, woke.as_str(), END],
            ),
            (
                "压缩前",
                vec![last.as_str(), END, SPENT, auto, woke.as_str(), END],
            ),
            (
                "压缩后",
                vec![last.as_str(), END, auto, SPENT, woke.as_str(), END],
            ),
            (
                "回报以后",
                vec![SPENT, last.as_str(), END, woke.as_str(), END],
            ),
        ];
        for (what, tail) in cases {
            let lines: Vec<Option<&str>> = head.iter().chain(&tail).map(|l| Some(*l)).collect();
            assert_eq!(ids(&lines), [1, 4], "{what}");
        }
        // 两轮之间、一轮开头的：不开轮，下一轮照那句话。
        let lines = [
            Some(SAID),
            Some(ANSWER),
            Some(END),
            Some(SPENT),
            Some(SAID),
            Some(SPENT),
            Some(ANSWER),
            Some(END),
        ];
        assert_eq!(ids(&lines), [1, 5]);
        // 子代理的会话：头一句是父会话的交代，它自己断了重来记的账夹在中间，照样一轮。
        let from = r#"{"k":"user","text":"父会话的交代，结尾是中文和表情。🙂","from":"父"}"#;
        let lines = [
            Some(from),
            Some(SPENT),
            Some(ANSWER),
            Some(SPENT),
            Some(END),
            Some(SPENT),
        ];
        assert_eq!(ids(&lines), [1]);
    }
}
