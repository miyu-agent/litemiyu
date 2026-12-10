//! 你说的一句当场落盘（从 `live.rs` 挪出来，阶段 3 P1：子代理的会话里人说的话另包一层），和测试里造的 [`Ctx`]。

use lm2_core::record;

use super::{Ctx, push};
use crate::core::Push;

impl super::Live {
    /// 交一件换模型、换思考程度的事（`/model`、`/effort`）：办完以前闲着说的话交给会话线程排在它后面落（[`Ctx::say_here`]）。
    pub fn hand_switch(&self, job: super::Job) {
        self.ctx.shared().switching += 1;
        self.hand(job);
    }
}

impl Ctx {
    /// 你说的一句当场落盘：交「落了盘」（带序号；附了图的接着交图在哪），记进还没被听到的。交回序号；写不进去的交回原因。
    pub fn say(
        &self,
        text: &str,
        images: &[lm2_core::drivers::media::Image],
    ) -> Result<u64, String> {
        self.say_pasted(text, images, &[])
    }

    /// 同 [`Ctx::say`]，另带收成块的粘贴（日志里记下，读回时照它收成块，`lm2_core::record::user_pasted`）。
    pub fn say_pasted(
        &self,
        text: &str,
        images: &[lm2_core::drivers::media::Image],
        pasted: &[(usize, usize, String)],
    ) -> Result<u64, String> {
        self.land(text, images, pasted, false)
            .map(Option::unwrap_or_default)
    }

    /// 同 [`Ctx::say`]，在引擎线程上说的：闲着、还有交给会话线程没办完的换模型、换思考程度（`Shared::switching`）的不落，交回
    /// `None`，由会话线程办完那几件再落（不然这一句前面带的模型那一行照换之前的写，2026-11-26 在慢的机器上碰到过）。看在不在跑
    /// 和落盘在同一把锁里，中间一轮结束了也不会照旧的模型落。
    pub fn say_here(
        &self,
        text: &str,
        images: &[lm2_core::drivers::media::Image],
        pasted: &[(usize, usize, String)],
    ) -> Result<Option<u64>, String> {
        self.land(text, images, pasted, true)
    }

    fn land(
        &self,
        text: &str,
        images: &[lm2_core::drivers::media::Image],
        pasted: &[(usize, usize, String)],
        after_switch: bool,
    ) -> Result<Option<u64>, String> {
        let mut shared = self.shared();
        if after_switch && shared.cancel.is_none() && shared.switching > 0 {
            return Ok(None);
        }
        if self.fresh() {
            shared.first = Some(text.to_owned());
        }
        // 开一个回合的那一句（不是回答进行中插的话）前面带变了的几块（同旧程序只在开回合时查）。
        let idle = shared.cancel.is_none();
        let context = idle.then(|| self.facts(&shared.now)).flatten();
        let faced = idle.then(|| self.log.len() as u64 + 1);
        // 子代理的会话里人说的话（阶段 3 P1）：包一层 `<user-message>` 交给模型，界面照原话画；欠着的回报注明人插过话。
        let line = match self.kid && images.is_empty() {
            true => record::user_told(
                &lm2_core::agents::person_said(text),
                context.as_deref(),
                text,
            ),
            false => {
                let pasted: Vec<(usize, usize, &str)> = pasted
                    .iter()
                    .map(|(a, b, l)| (*a, *b, l.as_str()))
                    .collect();
                record::user_pasted(text, context.as_deref(), None, images, &pasted)
            }
        };
        if let Some(role) = &self.role {
            role.duty().from_person();
        }
        let at = self
            .log
            .append(&line)
            .map_err(|e| format!("session log not written: {e}"))?;
        let seq = at as u64 + 1;
        if faced == Some(seq) {
            shared.faced = seq;
        }
        push(&self.deliver, Push::UserMessage(seq));
        super::super::asking::wake(&mut shared, true);
        // 一轮在跑、在路上的请求还一个字没回：撤掉、带上这一句重发（同旧程序 `supersede.rs`）。
        if !idle {
            shared.supersede.fire();
        }
        if !images.is_empty() {
            push(
                &self.deliver,
                Push::Images {
                    seq,
                    files: images.iter().map(|i| i.path.clone()).collect(),
                },
            );
        }
        shared.unheard.push(seq);
        Ok(Some(seq))
    }
}

impl Ctx {
    /// 人从命令行对这个开着的会话说的一句（阶段 3 P4，`ask -s`）：同你在输入框里打的一句，日志另记它的编号。
    pub fn cli_say(&self, text: &str, id: &str) -> Result<u64, String> {
        let mut shared = self.shared();
        if self.fresh() {
            shared.first = Some(text.to_owned());
        }
        let idle = shared.cancel.is_none();
        let context = idle.then(|| self.facts(&shared.now)).flatten();
        let at = self
            .log
            .append(&record::user_cli(text, context.as_deref(), id))
            .map_err(|e| format!("session log not written: {e}"))?;
        let seq = at as u64 + 1;
        // 界面没打过这一句：照补发的那一种交（字在推送里）。
        push(
            &self.deliver,
            Push::Said {
                seq,
                text: text.to_owned(),
            },
        );
        super::super::asking::wake(&mut shared, true);
        if !idle {
            shared.supersede.fire();
        }
        shared.unheard.push(seq);
        Ok(seq)
    }
}

#[cfg(test)]
use {
    super::{Now, Shared},
    crate::core::Deliver,
    lm2_core::setup::Paths,
    lm2_core::store::Log,
    std::path::PathBuf,
    std::sync::{Arc, Mutex},
};

#[cfg(test)]
impl Ctx {
    /// 测试用：日志是 `log`，推送交给 `deliver`。
    pub fn for_tests(log: Arc<Log>, deliver: Deliver, root: &std::path::Path) -> Ctx {
        Ctx {
            log,
            deliver,
            shared: Mutex::new(Shared {
                now: Now {
                    provider: "fake".into(),
                    model: "m1".into(),
                    reference: "fake/m1".into(),
                    ..Now::default()
                },
                ..Shared::default()
            }),
            paths: Paths::under(root),
            cwd: Mutex::new(PathBuf::from(root)),
            id: "s1".into(),
            jobs: None,
            kid: false,
            role: None,
            turned: Mutex::new(None),
            first_effort: Mutex::new(None),
            loops: true,
            preset: Mutex::new(lm2_core::presets::Chosen::Full),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Ctx, Job, Live};
    use lm2_core::mpsc;
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_sentence_said_before_the_session_thread_switches_waits_behind_the_switch() {
        // `/model`、`/effort` 交给会话线程办，下一句前面带的模型那一行照办过的写。会话线程还没办到（机器慢、人手快）的时候人
        // 说了下一句：不许在引擎线程上照换之前的模型当场落，要交给会话线程排在那一件后面（2026-11-26 帮手三十、三十一在负载
        // 高的机器上、模拟器里碰到 `wire_same::the_next_sentence_after_a_model_switch_carries_the_model_line` 红）。
        let session = lm2_core::store::create_memory("s1", std::path::Path::new("/"), "fake/m1");
        let deliver: crate::core::Deliver = Arc::new(|_| true);
        let root = crate::settings::test_root().join("said-after-switch");
        let ctx = Arc::new(Ctx::for_tests(Arc::clone(session.log()), deliver, &root));
        let (jobs, inbox) = mpsc::channel();
        let live = Live {
            ctx: Arc::clone(&ctx),
            jobs,
            thread: None,
            muted: Arc::new(AtomicBool::new(false)),
            flight: crate::core::engine::open::Flight::new(),
            listener: None,
            wake: Arc::new(Mutex::new(None)),
        };
        live.hand_switch(Job::Effort(Some("high".into())));
        live.say(Job::Say("第二句话".into(), Vec::new(), Vec::new()))
            .expect("交得出去");
        assert_eq!(session.log().len(), 0, "没有照换之前的当场落盘");
        assert!(matches!(inbox.try_recv(), Ok(Job::Effort(_))));
        assert!(
            matches!(inbox.try_recv(), Ok(Job::Say(text, _, _)) if text == "第二句话"),
            "排在换思考程度后面交给会话线程"
        );
        // 在跑一轮时插的话照旧当场落（插的话不带那几块，不用等）。
        ctx.shared().cancel = Some(lm2_core::turn::Cancel::new());
        live.say(Job::Say("插一句".into(), Vec::new(), Vec::new()))
            .expect("交得出去");
        assert_eq!(session.log().len(), 1, "插的话当场落盘");
        assert!(matches!(inbox.try_recv(), Ok(Job::Wake)));
    }
}
