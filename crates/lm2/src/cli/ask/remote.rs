//! 对正开在别的窗口里的会话说一句（阶段 3 P4，LM-59，照 litemiyu `02f0b081` 的 `cli/ask/remote.rs`）：不打开它，往它的收件目录放一封
//! 「人说的一句」（`lm2_core::peers::Letter::Say`），敲拿着它的那个窗口的门铃；那个窗口照人在输入框里打的一句办。拿回来：只读地
//! 跟着那个会话的日志，认出这一句（日志里记着它的编号 `say`）以后的回答、每一步交给和平常一样的输出；它所在的那一轮结束、
//! 没有接着的一轮，就了结。
//!
//! 和平常的 `ask` 不一样的地方（同旧程序）：回答照日志一段一段来；`Ctrl+C`、`--timeout` 只是不再等，不打断那个窗口里的会话；
//! `--yes`、`--model`、`--max-steps` 不起作用（只警告）。窗口 45 秒内没收下的收回这一句、以 1 退出。

use std::time::{Duration, Instant};

use super::Plan;
use super::out::{Done, Ending, Out, Output, Status, Turn};
use super::steps::{Human, Step};
use crate::cli::words::Words;
use lm2_core::peers::{Letter, letter};
use lm2_core::record::read::{Kind, Record};
use lm2_core::store;
use lm2_core::turn::Cancel;

/// 多久看一次日志、收件目录。
const POLL: Duration = Duration::from_millis(100);
/// 那个窗口最晚多久收下这一句（同旧程序 `PICKUP`）。
const PICKUP: Duration = Duration::from_secs(45);
/// 收下以后最晚多久在日志里看到这一句（同旧程序 `APPEAR`，A-3）：那个窗口收下就落盘，几十毫秒的事。
const APPEAR: Duration = Duration::from_secs(30);
/// 一轮结束以后再看几次日志都没有新的一轮，才算了结（同旧程序 `QUIET_ROUNDS`）。
const QUIET_ROUNDS: u32 = 3;

/// 照 `plan` 对开在别的窗口里的会话 `id` 说一句，交回退出码。
pub fn drive(
    plan: &Plan,
    id: &str,
    (words, ignored): (&Words, &[&str]),
    output: &mut dyn Output,
) -> u8 {
    let cancel = Cancel::new();
    super::run::signals(&cancel);
    super::run::closing(&cancel);
    if !ignored.is_empty() {
        words.warn(
            &words.say("remote.ignored", &[("options", &ignored.join("、"))]),
            None,
        );
    }
    output.session(id, false);
    let deadline = plan.timeout.map(|t| Instant::now() + t);
    let dir = store::root(&plan.paths.data).join(id);
    let said = store::session_id();
    let one = Letter::Say {
        from: id.to_owned(),
        id: said.clone(),
        text: plan.message.clone(),
    };
    let stopped = |end: &'static str, output: &mut dyn Output, turns: &[Turn]| {
        let mut text = words.get(&format!("end.{end}")).to_owned();
        text.push_str(words.get("remote.left_running"));
        let ending = Ending {
            exit: 3,
            reason: Some(end),
            said: Some(text),
        };
        output.finish(&ending, turns, Some(id));
        ending.exit
    };
    let name = match letter::post(&dir, &one) {
        Ok(name) => name,
        Err(e) => {
            words.error(&e.to_string(), None);
            let ending = Ending::early(1, "failed");
            output.finish(&ending, &[], Some(id));
            return 1;
        }
    };
    // 等那个窗口收下：收件目录里这一封没了就是收下了。到时没收下的收回。
    let posted = dir.join(letter::INBOX).join(&name);
    let picked = Instant::now() + PICKUP;
    while posted.exists() {
        let end = stop_of(&cancel, deadline);
        if end.is_some() || Instant::now() >= picked {
            let _ = std::fs::remove_file(&posted);
            if let Some(end) = end {
                return stopped(end, output, &[]);
            }
            let seconds = PICKUP.as_secs().to_string();
            words.error(
                &words.say("remote.not_taken", &[("id", id), ("seconds", &seconds)]),
                None,
            );
            let ending = Ending::early(1, "not_taken");
            output.finish(&ending, &[], Some(id));
            return 1;
        }
        std::thread::sleep(POLL);
    }
    let mut follow = Followed::new(Human::load(words.code()), &said);
    // 只读新增的那一截（LM-17）：原来每一圈整份重扫一遍日志（`store::peek`）。
    let mut log = store::Follow::new(&plan.paths.data, id);
    let taken = Instant::now();
    loop {
        if let Ok(log) = log.log() {
            follow.more(log, output);
        }
        // 那边在等人确认、答题（同旧程序 `remote.asking`，A-3）：说一句，只说一次。
        if std::mem::take(&mut follow.asking) {
            words.warn(words.get("remote.asking"), None);
        }
        if follow.done() {
            break;
        }
        // 收下了却一直没进日志：那个会话没有接受它（同旧程序 `refused`，A-3）。
        if !follow.found && taken.elapsed() >= APPEAR {
            words.error(&words.say("remote.refused", &[("id", id)]), None);
            let ending = Ending::early(1, "refused");
            output.finish(&ending, &follow.turns, Some(id));
            return 1;
        }
        if let Some(end) = stop_of(&cancel, deadline) {
            return stopped(end, output, &follow.turns);
        }
        std::thread::sleep(POLL);
    }
    let failed = follow.turns.last().is_some_and(|t| t.reason == "error");
    let ending = match failed {
        true => Ending {
            exit: 1,
            reason: Some("error"),
            said: None,
        },
        false => Ending {
            exit: 0,
            reason: None,
            said: None,
        },
    };
    output.finish(&ending, &follow.turns, Some(id));
    ending.exit
}

/// 停下不等了：打断、到了时限。
fn stop_of(cancel: &Cancel, deadline: Option<Instant>) -> Option<&'static str> {
    if cancel.is_cancelled() {
        return Some("interrupted");
    }
    deadline
        .filter(|d| Instant::now() >= *d)
        .map(|_| "timed_out")
}

/// 跟着日志：读到第几行、认没认出这一句、这一轮的字和每一步、跑完的几轮。
struct Followed {
    human: Human,
    said: String,
    at: usize,
    found: bool,
    open: Option<Turn>,
    steps: Vec<Step>,
    turns: Vec<Turn>,
    quiet: u32,
    /// 读到那边在等人（`ask`）了、还没说（[`drive`] 说完清掉）；说过了的不再说。
    asking: bool,
    asked: bool,
}

impl Followed {
    fn new(human: Human, said: &str) -> Followed {
        Followed {
            human,
            said: format!("\"say\":\"{said}\""),
            at: 0,
            found: false,
            open: None,
            steps: Vec::new(),
            turns: Vec::new(),
            quiet: 0,
            asking: false,
            asked: false,
        }
    }

    /// 它所在的那一轮（连同接着开的几轮）结束了、再看几次都没有新的一轮。
    fn done(&mut self) -> bool {
        if !self.found || self.open.is_some() || self.turns.is_empty() {
            return false;
        }
        self.quiet += 1;
        self.quiet > QUIET_ROUNDS
    }

    /// 读日志多出来的那一截。
    fn more(&mut self, log: &store::Log, output: &mut dyn Output) {
        let mut buf = Vec::new();
        while self.at < log.len() {
            let i = self.at;
            self.at += 1;
            if log.read(i, &mut buf).is_err() {
                return;
            }
            if !self.found {
                self.found = buf
                    .windows(self.said.len())
                    .any(|w| w == self.said.as_bytes());
                if self.found {
                    self.start(i as u64, output);
                }
                continue;
            }
            let Ok(rec) = Record::parse(&buf, false) else {
                continue;
            };
            self.record(i as u64, &rec, output);
        }
    }

    fn start(&mut self, turn: u64, output: &mut dyn Output) {
        self.quiet = 0;
        output.put(Out::TurnStarted(turn));
        self.open = Some(Turn {
            turn,
            reason: "completed",
            text: String::new(),
            usage: Default::default(),
            reported: false,
            error: None,
        });
    }

    fn record(&mut self, line: u64, rec: &Record, output: &mut dyn Output) {
        match rec.kind {
            Kind::User if self.open.is_none() && rec.job.is_none() => self.start(line, output),
            Kind::User if self.open.is_none() => {
                // 叫醒她的回报开的一轮。
                self.start(line, output);
            }
            Kind::Assistant => {
                let Some(turn) = self.open.as_mut() else {
                    return;
                };
                if !rec.text.is_empty() {
                    output.put(Out::Text(&rec.text));
                    turn.text.push_str(&rec.text);
                }
                turn.usage.add(&rec.usage);
                turn.reported |= rec.usage != Default::default();
                for call in &rec.calls {
                    let step = Step::new(&self.human, &call.id, &call.name, &call.args);
                    output.put(Out::Step(&step));
                    self.steps.push(step);
                }
            }
            Kind::Tool => {
                let Some(at) = self.steps.iter().position(|s| s.id == rec.id) else {
                    return;
                };
                let step = self.steps.remove(at);
                let summary = rec.said.as_ref().and_then(|said| {
                    let fields: Vec<(&str, &str)> = said
                        .fields
                        .iter()
                        .map(|(k, v)| (k.as_str(), v.as_str()))
                        .collect();
                    self.human.summary_of(&said.key, said.one, &fields)
                });
                let done = Done {
                    status: if rec.ok { Status::Ok } else { Status::Error },
                    summary,
                    text: rec.output.clone(),
                };
                output.put(Out::StepDone(&step, &done));
            }
            Kind::Ask if self.open.is_some() && !self.asked => {
                self.asked = true;
                self.asking = true;
            }
            Kind::End => {
                if let Some(mut turn) = self.open.take() {
                    turn.reason = match rec.reason.as_str() {
                        "completed" => "completed",
                        "error" => "error",
                        _ => "interrupted",
                    };
                    output.put(Out::TurnEnded(&turn));
                    self.turns.push(turn);
                    self.steps.clear();
                    self.quiet = 0;
                }
            }
            _ => {}
        }
    }
}
