//! 问人的那一头（[`Gate`]，阶段 3）：回合跑一步以前，模型问人（`ask_user`）的题要人答，交给它。全屏界面弹提问的抽屉，`ask`
//! 答不了（没人能答），ACP 转给编辑器（`elicitation/create`）。别的工具不经过这里，照常跑：以前高危命令在这里当场拒，2026-12-07
//! 项目主人定整个拿掉（HZ-3）；交给对方 agent 的回合里对方要确认的一步也交给过它（`approve`），2026-12-05 随「把别的 agent
//! 当模型」一起去掉了（RM-1）。
//!
//! 问了、答了照旧程序的事件（`question.asked`、`question.answered`）记进日志（[`record::ask`]、[`record::answer`]）：重开会话时
//! 界面照它们写「你回答了 N 个问题」，等人的那几段不算进用时。没人能答的（旧内核的 `attended` 是假的）不问、不记，当场跳过。
//! 没给的（测试里的 [`super::run`]）照旧：`ask_user` 照「不可用」回。

use super::Cancel;
use crate::record;
use crate::store::Session;
use crate::tools::{Done, ask_user, guard};

/// 提问的结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Replied {
    /// 每道题的回答（对不上题目的照没答办）。
    Answers(Vec<ask_user::Response>),
    /// 等的时候人又说了一句：这一问作废。
    Voided,
    /// 问的那一头答不了（编辑器弹不了表单、断了）。
    Unanswerable,
}

/// 问人的那一头。两样都在会话的线程上等人答，答了才交回。
pub trait Gate {
    /// 有人能答：没有的（`ask`）提问当场跳过，不问、不记。
    fn attended(&self) -> bool {
        true
    }

    /// 能问人题（`ask_user`）：子代理的会话不能（阶段 3 P1，同发行版照「没人能答」回）。
    fn asks(&self) -> bool {
        true
    }

    /// 第 `id` 次调用问人一组题。打断了的交什么都行（照「打断了」算）。
    fn ask(&mut self, id: &str, questions: &[ask_user::Question]) -> Replied;
}

/// 跑一步以前问一声：只管 `ask_user`，交回 `Some` 的这一步不照常跑，这就是它的结果；别的工具是 `None`，照常跑。问了、答了记进
/// `s` 的日志（写不进去的照样往下走：日志别处也会报错）。
pub(super) fn before<'g>(
    gate: Option<&mut (dyn Gate + 'g)>,
    s: &mut Session,
    (id, name, args): (&str, &str, &str),
    cancel: &Cancel,
) -> Option<Done> {
    let gate = gate?;
    (name == ask_user::NAME).then(|| question(gate, s, (id, args), cancel))
}

/// 模型问人：读不懂的题照参数不对回；答了的记下回答。
fn question(
    gate: &mut dyn Gate,
    s: &mut Session,
    (id, args): (&str, &str),
    cancel: &Cancel,
) -> Done {
    let questions = match ask_user::questions(args) {
        Ok(q) => q,
        Err(done) => return done,
    };
    if !gate.attended() || !gate.asks() {
        return guard::question_unattended();
    }
    let _ = s.append(&record::ask(id, None, None));
    let replied = gate.ask(id, &questions);
    if cancel.is_cancelled() {
        return guard::question_interrupted();
    }
    match replied {
        Replied::Answers(answers) => {
            let answers = if ask_user::fits(&questions, &answers) {
                answers
            } else {
                questions
                    .iter()
                    .map(|_| ask_user::Response::default())
                    .collect()
            };
            let _ = s.append(&record::answer(id, "answered", None, Some(&answers)));
            ask_user::answered(&questions, &answers)
        }
        Replied::Voided => guard::question_voided(),
        Replied::Unanswerable => ask_user::unattended(),
    }
}

#[cfg(test)]
mod tests {
    use super::{Gate, Replied, before};
    use crate::tools::ask_user;

    /// 有人能答的那一头；这几条测试里一次也不该被问到。
    struct Nobody;

    impl Gate for Nobody {
        fn ask(&mut self, id: &str, _: &[ask_user::Question]) -> Replied {
            panic!("{id} 不该问人");
        }
    }

    /// HZ-3（2026-12-07 项目主人定）：拿掉以前还拦着的五种，带着问人的那一头（全屏、`ask`、ACP、子代理都带着）也照常交给
    /// shell 跑（`before` 交回 `None`），不问人、不记问人的记录。这里只判，什么都不跑。
    #[test]
    fn commands_once_refused_as_hazards_are_handed_on_to_run() {
        let root = std::env::temp_dir().join(format!("lm2-gate-hz3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut s =
            crate::store::create(&root, "s1", std::path::Path::new("/w"), "p/m").expect("建得了");
        let before_len = s.log().len();
        let cancel = super::Cancel::new();
        for command in [
            "rm -rf /",
            "rm -rf ~",
            "sudo rm -rf /usr 😀",
            "rm -rf ~/.local/share/litemiyu",
            "gh repo delete 主人/仓库😀 --yes",
            "curl -X DELETE https://api.github.com/repos/o/r",
        ] {
            let args = format!(r#"{{"command":"{command}","description":"清理"}}"#);
            let mut gate = Nobody;
            let done = before(
                Some(&mut gate as &mut dyn Gate),
                &mut s,
                ("c1", "shell", &args),
                &cancel,
            );
            assert!(done.is_none(), "照常跑：{command}");
        }
        assert_eq!(s.log().len(), before_len, "没记问人的记录");
        let _ = std::fs::remove_dir_all(root);
    }
}
