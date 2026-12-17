//! 跑一个回合（照 litemiyu `cli/ask/drive.rs` 的行为，底下换成新主干的 [`turn::run`]）：开会话（新开的、接着说的）、说一句、
//! 把回合交出的事交给输出、收尾。Ctrl+C、SIGTERM、`--timeout` 取消这一回合：正在跑的命令整组停掉，日志照常写完，以 3 退出。
//! 界面那一套（终端、读按键的线程）一样都不起；会话就在这条线程上跑，不另起会话线程。

use lm2_net::Cancel;

use super::Plan;
use super::out::{Done, Ending, Out, Output, Status, Turn};
use super::steps::{Human, Step};
use crate::cli::why::Why;
use crate::cli::words::Words;
use lm2_core::record::{self, Usage};
use lm2_core::turn::{self, Conn, End, Failure, Limits};
use lm2_core::{prompt, store, tools};

/// 照 `plan` 跑，交给 `output`，交回退出码。
pub fn drive(plan: Plan, words: &Words, output: &mut dyn Output) -> u8 {
    // 接着说的会话正开在别的窗口里（阶段 3 P4）：把话交给那个窗口（`remote.rs`）。
    if let Some(id) = &plan.remote {
        return super::remote::drive(&plan, id, (words, &plan.ignored), output);
    }
    let cancel = Cancel::new();
    let quit = signals(&cancel);
    closing(&cancel);
    let failed = |output: &mut dyn Output, message: &str, session: Option<&str>| {
        words.error(message, None);
        let ending = Ending::early(1, "failed");
        output.finish(&ending, &[], session);
        ending.exit
    };
    // 连供应商要的先备好（不联网、不写会话）：备不好的不留下一个空会话。
    let mut conn = match Conn::new(&plan.paths, &plan.model) {
        Ok(c) => c,
        Err(e) => return failed(output, &e, None),
    };
    // 照编号接着说子代理的会话（阶段 3 P1，`-s`）：普通的照子代理备，一轮的请求次数照旧有上限。
    let steps = plan
        .session
        .as_ref()
        .and_then(|s| lm2_core::agents::steps_of(&s.meta));
    if let Some(s) = plan.session.as_ref() {
        lm2_core::agents::as_kid(&mut conn, &s.meta);
        // 接着说的会话换过思考强度的照日志里最后一条还原（CT-9i，同全屏、ACP 重开；子代理派出时记的那一档也在这里还原）。
        if let Some(level) = kept_effort(s) {
            conn.set_effort(level);
        }
    }
    // 预设（阶段 3 P7）：接着说的照它开会话时记下的那一张，新开的照 `--preset`、`--bare`、默认预设，记进 `meta.json`。
    let chosen = match &plan.session {
        Some(s) => s.meta.preset.clone(),
        None => plan.preset.clone(),
    };
    if chosen != lm2_core::presets::Chosen::Full {
        conn.set_preset(chosen.clone());
    }
    let (mut session, new) = match plan.session {
        Some(s) => (s, false),
        None => {
            let id = lm2_core::store::session_id();
            // 应急模式（`--rescue`，阶段 3 的 P14）什么都不写盘：会话只在内存里。预设（阶段 3 P7）记进 `meta.json`。
            let created = match lm2_core::rescue::on() {
                true => Ok(store::create_memory(&id, &plan.cwd, &conn.reference)),
                false => store::create(&plan.paths.data, &id, &plan.cwd, &conn.reference),
            }
            .and_then(|mut s| {
                if chosen != lm2_core::presets::Chosen::Full {
                    s.meta.preset = chosen.clone();
                    s.save_meta()?;
                }
                Ok(s)
            });
            match created {
                Ok(s) => (s, true),
                Err(e) => {
                    // 同 litemiyu 引擎的原话（`session/open/error.rs`），由 `why` 换成句子。
                    let why =
                        Why::load(words.code()).say(&format!("session not created on disk: {e}"));
                    return failed(output, &words.say("unsent", &[("reason", &why)]), None);
                }
            }
        }
    };
    let id = session.meta.id.clone();
    output.session(&id, new);
    // 后台任务表（阶段 3 P2）：回报落了盘交到这里，叫醒的由它开下一轮（同旧程序 `drive.rs` 跟到派出去的都报了）。
    let jobs = session.attach_jobs(Some(plan.paths.config_file()));
    // 会话的通道（CT-1，`lm2_core::door`）：等回报时每一圈办掉排着的（`reports.rs`），不用另外叫醒。
    session.open_door(std::sync::Arc::new(|| {}));
    let (tell, arrived) = lm2_core::mpsc::channel();
    jobs.on_notice(std::sync::Arc::new(move |n| if tell.send(n).is_err() {}));
    // 接着说的会话换了模型（`--model`）：记一条换模型，以后接着说、在全屏里打开照它（同全屏的 `/model`；发行版沿用）。
    if !new && session.meta.model != conn.reference {
        let _ = session.append(&record::model(&conn.reference));
        session.meta.model.clone_from(&conn.reference);
    }
    // 接着说的会话在它自己的工作目录里办（同发行版：`-C` 只对新会话有效，换了目录接着说也不换）。
    let cwd = match new {
        false if !session.meta.cwd.is_empty() => std::path::PathBuf::from(&session.meta.cwd),
        _ => plan.cwd.clone(),
    };
    // 派子代理（阶段 3 P1）：子会话各一条线程跑在这个进程里。
    let parent = (!session.in_memory())
        .then(|| lm2_core::agents::Parent::of(&session, &plan.paths, &plan.model, &cwd))
        .flatten();
    if let Some(parent) = parent {
        let spawner = lm2_core::agents::runner::Spawner::new(parent);
        session.set_agents(std::sync::Arc::new(spawner));
    }
    // 发话、订「空了告诉我」（阶段 3 P3）：通知记进日志。
    let desk = lm2_core::peers::desk::Desk::logged(
        std::sync::Arc::clone(session.log()),
        plan.paths.data.clone(),
        id.clone(),
        None,
    );
    session.set_desk(std::sync::Arc::new(desk));
    // 这一句开一个回合：带变了的几块（头一句四块都带，同发行版每个回合开始查一遍）。
    let context = prompt::facts(
        session.log(),
        &prompt::Identity {
            cwd: &cwd,
            session: &id,
            provider: &conn.provider_shown,
            model: &plan.model.name,
            effort: conn.effort(),
            paths: &plan.paths,
            model_after: false,
            preset: conn.preset(),
            venue: conn.venue(),
            mcp: None,
        },
    );
    let mut follow = Follow {
        human: Human::load(words.code()),
        cwd: cwd.clone(),
        steps: Vec::new(),
        text: String::new(),
        cancel: cancel.clone(),
        notices: Vec::new(),
        held: Vec::new(),
    };
    let deadline = plan.timeout.map(|t| std::time::Instant::now() + t);
    let mut turns: Vec<Turn> = Vec::new();
    // 跑过几轮（记进 `meta.json`）：到了时限的那一轮不进 `turns`，这里照样算。
    let mut ran = 0u64;
    let mut requests = 0u32;
    let mut reports = super::reports::Reports::new(std::sync::Arc::clone(&jobs), arrived);
    let mut number = session.len() as u64;
    // 没开着时别的会话发来的话（M-21）：排在这一句前面进日志，第一封带开回合的那几块（同旧程序打开会话时先读收件目录）。
    let mut context = context;
    lm2_core::peers::receive_held(&session, &mut context);
    // 子代理的会话里人说的话包一层 `<user-message>`（阶段 3 P1，同全屏界面）。
    let mut user = Some(match session.meta.parent.is_empty() {
        true => record::user(&plan.message, context.as_deref()),
        false => record::user_told(
            &lm2_core::agents::person_said(&plan.message),
            context.as_deref(),
            &plan.message,
        ),
    });
    let stop = loop {
        output.put(Out::TurnStarted(number));
        let limits = Limits {
            max_steps: match (plan.max_steps.map(|m| m.saturating_sub(requests)), steps) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            },
            timeout: deadline.map(|d| d.saturating_duration_since(std::time::Instant::now())),
        };
        follow.text.clear();
        let outcome = turn::run(
            &mut session,
            &conn,
            &cwd,
            user.take().as_deref(),
            &limits,
            &cancel,
            &mut |e| {
                let seen = match &e {
                    turn::Event::Request { seen, .. } => Some(*seen),
                    _ => None,
                };
                reports.during(seen, output);
                follow.event(e, output);
                for notice in std::mem::take(&mut follow.notices) {
                    words.warn(&notice, None);
                }
            },
        );
        requests += outcome.requests;
        let turn = Turn {
            turn: number,
            reason: match outcome.end {
                End::Completed => "completed",
                End::Failed => "error",
                End::Interrupted | End::TimedOut | End::MaxSteps => "interrupted",
            },
            text: std::mem::take(&mut follow.text),
            reported: outcome.usage != Usage::default(),
            usage: outcome.usage,
            // 到线自动压缩没成的（`breaker.rs`）：压缩失败那一行说过了，这一轮不带错（同旧程序：只说「模型出错」）。
            error: outcome
                .failure
                .filter(|f| f.class != lm2_core::turn::breaker::CLASS),
        };
        ran += 1;
        // 到了时限的那一轮同旧程序不交（旧程序到点就打断、不等它收尾：`json` 的 `turns`、`jsonl` 的 `turn.ended` 里都没有它，
        // 功能核对 M-14）。
        if outcome.end != End::TimedOut {
            output.put(Out::TurnEnded(&turn));
            turns.push(turn);
        }
        if !matches!(outcome.end, End::Completed | End::Failed) {
            break Some(outcome.end);
        }
        // 派出去的还没报完的接着等：报回来叫醒她的开下一轮（同旧程序 `settled`）。
        let mut serve = || {
            lm2_core::turn::inner::serve(
                &mut session,
                &conn,
                &cwd,
                &|| cancel.is_cancelled(),
                &mut |_| {},
            );
        };
        match reports.wait((&cancel, deadline), output, &mut serve) {
            super::reports::Next::Turn(seq) => number = seq - 1,
            super::reports::Next::Done => break None,
            super::reports::Next::Stopped(end) => break Some(end),
        }
    };
    // 还没报的后台命令整组停掉（记 `restarted`）；更新 `meta.json`：都在期限里（`close.rs`）。
    if session.meta.preview.is_empty() {
        session.meta.preview = store::preview(&plan.message);
    }
    session.meta.turns += ran;
    let running = jobs.running();
    let (stopped, saved) = super::close::close(session, quit.as_deref());
    if let Some(Err(e)) = saved {
        words.error(
            &words.say("write_failed", &[("file", "meta.json"), ("reason", &e)]),
            None,
        );
    }
    let stopped = stopped.unwrap_or(running);
    let last = turns.last();
    let end = stop.unwrap_or(match last.map(|t| t.reason) {
        Some("error") => End::Failed,
        _ => End::Completed,
    });
    let ending = ending(words, end, last.and_then(|t| t.error.as_ref()), stopped > 0);
    output.finish(&ending, &turns, Some(&id));
    ending.exit
}

/// 照回合怎么停的算收尾（同 litemiyu `ending.rs`）。以前有几步因为没人确认没做的以 4 退出，要人确认的那一套 2026-12-05 去掉了
/// （RM-1），不再有这一种。
fn ending(words: &Words, end: End, error: Option<&Failure>, jobs: bool) -> Ending {
    let stop = match end {
        End::Completed => {
            return Ending {
                exit: 0,
                reason: None,
                said: None,
            };
        }
        // 模型用不上（配置里没有这一家、推不出地址、key 取不到）：同旧程序 `ending.rs`，以 5 退出，只说「没有可用的模型」。
        // 写着 `driver = "acp"` 的那一家（以前的「把别的 agent 当模型」，RM-1 去掉了）照那一句说明白怎么办。
        End::Failed if error.is_some_and(|f| f.class == "no_model") => {
            let said = crate::cli::why::no_model(words, error.map(|f| f.detail.as_str()));
            return Ending {
                exit: 5,
                reason: Some("no_model"),
                said: Some(said),
            };
        }
        End::Failed => {
            return Ending {
                exit: 1,
                reason: Some("error"),
                said: Some(failed(words, error)),
            };
        }
        End::Interrupted => "interrupted",
        End::TimedOut => "timed_out",
        End::MaxSteps => "max_steps",
    };
    let mut said = words.get(&format!("end.{stop}")).to_owned();
    if jobs {
        said.push_str(words.get("end.jobs_stopped"));
    }
    Ending {
        exit: 3,
        reason: Some(stop),
        said: Some(said),
    }
}

/// 「出错：<分类>：<原话>」；原话是空的只写分类，认不出的分类照 `class.other`。
fn failed(words: &Words, error: Option<&Failure>) -> String {
    let Some(f) = error else {
        return words.say("end.error", &[("message", words.get("class.other"))]);
    };
    let key = format!("class.{}", f.class);
    let class = match words.get(&key) {
        same if same == key => words.get("class.other"),
        class => class,
    };
    let message = Why::load(words.code()).say(f.detail.trim());
    let text = if message.is_empty() {
        class.to_owned()
    } else {
        format!("{class}{}{message}", words.get("colon"))
    };
    words.say("end.error", &[("message", &text)])
}

/// 跟着回合记账：这一轮的全部回答、开了还没结果的步。
struct Follow {
    human: Human,
    /// 会话的工作目录：在 shell 里 `cd` 了以后经命令改的文件照它写路径（CT-9d）。
    cwd: std::path::PathBuf,
    steps: Vec<Step>,
    text: String,
    cancel: Cancel,
    /// 回合里交来的提示（[`turn::Event::Notice`]）：攒着，轮到印的时候当警告印。
    notices: Vec<String>,
    /// 经通道办完、等外层那一步印完再印的（CT-5）：外层调用的编号、这一步、结果。
    held: Vec<(String, Step, Done)>,
}

impl Follow {
    /// 开始了一步（原生的、经通道的内层调用）：照工具名和参数印。内层调用交了调用时的目录的，补丁里的路径照它摆（CT-9d：会话的
    /// 工作目录下面的写相对的，外面的写绝对的）。
    fn started(
        &mut self,
        (id, name, args): (&str, &str, &str),
        dir: Option<&std::path::Path>,
        output: &mut dyn Output,
    ) {
        // 前一段回答没换行的，接着的回答隔着步骤补一个换行（同 litemiyu `--format json` 的 `text`）。
        if self.steps.is_empty() && !self.text.is_empty() && !self.text.ends_with('\n') {
            self.text.push('\n');
        }
        let base = &self.cwd;
        let place = |written: &str| lm2_core::tools::patch_shown(written, dir, base).into_owned();
        let step = Step::placed(&self.human, (id, name, args), &place);
        output.put(Out::Step(&step));
        self.steps.push(step);
    }

    /// 一步做完了（原生的、经通道的内层调用，CT-5）：照状态印。`parent` 是内层调用的外层调用：外层那一步还没印的，等它印完
    /// 接在它后面印（先 `$ 命令` 和输出，再是命令里改了的文件）。
    fn done(
        &mut self,
        (id, ok, text): (&str, bool, String),
        said: Option<&tools::Said>,
        (parent, output): (Option<&str>, &mut dyn Output),
    ) {
        let Some(at) = self.steps.iter().position(|s| s.id == id) else {
            return;
        };
        let step = self.steps.remove(at);
        let key = said.map(|s| s.key);
        let status = match (ok, key.and_then(tools::guard::unrun)) {
            (true, _) => Status::Ok,
            (false, Some(tools::guard::Unrun::Denied)) => Status::Denied,
            (false, Some(tools::guard::Unrun::Skipped)) => Status::Skipped,
            (false, None) if self.cancel.is_cancelled() => Status::Cancelled,
            (false, None) => Status::Error,
        };
        let done = Done {
            status,
            summary: said.and_then(|s| self.human.summary(s)),
            text,
        };
        match parent {
            Some(parent) if !parent.is_empty() && self.steps.iter().any(|s| s.id == parent) => {
                self.held.push((parent.to_owned(), step, done));
            }
            _ => output.put(Out::StepDone(&step, &done)),
        }
        // 这一步里经通道办的、等着它的几步（CT-5）。
        let mut held = std::mem::take(&mut self.held);
        held.retain(|(p, step, done)| {
            let mine = p == id;
            if mine {
                output.put(Out::StepDone(step, done));
            }
            !mine
        });
        self.held = held;
    }

    fn event(&mut self, e: turn::Event<'_>, output: &mut dyn Output) {
        match e {
            turn::Event::Reasoning(t) => output.put(Out::Thinking(t)),
            turn::Event::Text(t) => {
                self.text.push_str(t);
                output.put(Out::Text(t));
            }
            // 经通道办的内层调用（CT-5）：同原生的一步印。
            turn::Event::Step { id, name, args, .. } => {
                self.started((id, name, args), None, output)
            }
            turn::Event::Inner {
                id,
                name,
                args,
                cwd,
                ..
            } => self.started((id, name, args), cwd, output),
            turn::Event::StepDone {
                id,
                ok,
                output: text,
                said,
            } => self.done((id, ok, text), said, (None, output)),
            turn::Event::InnerDone {
                parent,
                id,
                ok,
                output: text,
                said,
            } => self.done((id, ok, text.to_owned()), said, (Some(parent), output)),
            // 每次请求、调用一段段到的参数、说完、重试：`ask` 照回答里的字和每一步印，这几样不用（全屏界面要）。
            turn::Event::Request { .. }
            | turn::Event::Call { .. }
            | turn::Event::CallArgs { .. }
            | turn::Event::Replied { .. }
            | turn::Event::Retry { .. }
            | turn::Event::Prepare(_)
            | turn::Event::CompactPaused { .. } => {}
            // 压缩（同旧程序 `follow.rs`，2026-11-28 帮手九十二，A-2）：压好了一行、终端里原地刷进度、没成的一行。
            turn::Event::Compacting { written, .. } => output.put(Out::Compacting(written)),
            turn::Event::Compacted { before, after, .. } => {
                output.put(Out::Compacted(before, after));
            }
            turn::Event::CompactFailed { failure, .. } => {
                output.put(Out::CompactFailed(&failure.detail));
            }
            // 给人看的一句提示（对方 agent 接不上上一次的会话）：印成警告，不进回答。
            turn::Event::Notice(said) => {
                if let Some(text) = self.human.summary(said) {
                    self.notices.push(text);
                }
            }
            // tools 目录里多了、少了工具（CT-4）：`ask` 不提（只有全屏界面、shell 集成在正文里提一句）。
            turn::Event::ToolsChanged { .. } => {}
        }
    }
}

/// 标准输出那头关了（`litemiyu ask … | head -1`，`lm2_ui::stdout_gone`）：取消这一回合，同 Ctrl+C（正在跑的命令整组停掉，日志照常
/// 写完）；收尾以后不再印什么，以 141 退出（`ask` 的入口）。原来写不进的错误被丢掉，这一轮照跑完、照跑工具（2026-11-28 帮手八十二）。
pub(super) fn closing(cancel: &Cancel) {
    let cancel = cancel.clone();
    lm2_ui::stdout_gone::watch(move || cancel.cancel());
}

/// SIGINT、SIGTERM、SIGHUP（`term/signals.rs`）：一条线程等着，到了取消这一回合（不轮询），接着当看门的：再来一个直接以 3 退出，
/// 过了总期限加一点余量还没退完的也以 3 退出。SIGHUP 原来没接（照系统默认，当场结束，同旧版）：现在和 SIGTERM 一样
/// （2026-11-27 帮手四十七：终端关了，`ask` 照样有计划地收尾，日志、`meta.json` 在期限里写下）。起不了线程、装不上的照系统默认
/// 的办（直接退出）。
pub(super) fn signals(cancel: &Cancel) -> Option<std::sync::Arc<lm2_ui::signals::Quit>> {
    use lm2_ui::signals::{self, SIGHUP, SIGINT, SIGTERM};
    let all = [SIGINT, SIGTERM, SIGHUP];
    let quit = std::sync::Arc::new(signals::install(&all, |_| 3, || {}).ok()?);
    let cancel = cancel.clone();
    let waiting = std::sync::Arc::clone(&quit);
    let spawned = std::thread::Builder::new()
        .name("signals".into())
        .stack_size(32 * 1024)
        .spawn(move || {
            while waiting.wait() {
                if let Some(signal) = waiting.noticed() {
                    cancel.cancel();
                    // 这条线程接着当看门的：到总期限加一点余量还没退完的直接退。
                    waiting.stand_watch(signal);
                }
            }
        });
    spawned.ok().map(|_| quit)
}

/// 会话日志里最后一条换思考强度的那一行记的那一档（`/effort`、派子代理时记的；回到跟着配置的是 `Some(None)`）；没有那一行的是
/// `None`。
fn kept_effort(session: &store::Session) -> Option<Option<String>> {
    let line = session.log().setting("effort")?;
    let mut buf = Vec::new();
    session.read(line, &mut buf).ok()?;
    record::Record::parse(&buf, true).ok().map(|rec| rec.effort)
}
