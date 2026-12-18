//! 日志读回成推送（阶段 2 块二，T7、T8）：打开旧会话时从头补发、读回界面放掉的段、列你说的话，都照这里把日志的一条条记录
//! 读成和看着流出来时一样的推送（次序照 `relay.rs`、会话线程交的），界面照它办出来的正文和当时一样。旧程序这一处是
//! `core/push/replay.rs`（读旧内核的事件）；新日志没有「一轮开始」的记录，这里照记录的先后认：
//!
//! - 你说的话照你说的画（[`Push::Said`]，看着发的那句先画上了，补发的没有），记成排着、还没被听到的。
//! - 一轮从它的第一次回答（或者没回就结束了的那一条 `end`）认出来开始，开它的是最早那句还没被听到的话（同会话线程）；钟拨到
//!   前一条的时刻。人用 `!` 打的命令当场开一轮（会话线程也是跑完就开）。
//! - 一次回答：先「发出去了，带上了第几条为止」，每一块「听到了第几条为止」、开一块、整块的字、收全了，再是模型、调用、用量、
//!   速度、「成了」；每块照记下的起止垫钟（[`Push::Clock`]），补发来的「已思考」、调工具的用时和看着流出来时一样。
//! - 工具的结果、撤掉一轮、退回排着的话、一轮结束（出错的先交错）照会话线程交的读。
//! - 问人确认、模型问人（阶段 3）：答了的推「问了」「定了」「答了」（`replay/asking.rs`）。
//!
//! 一条一条读、读完就放，不攒整份推送：调的一方照块交给界面（`open.rs`、`reading.rs`）。

mod asking;
mod jobs;

use std::collections::BTreeMap;

use lm2_core::record::read::{Kind, Record};

use super::relay::call_error;
use crate::compat::event::Said;
use crate::core::{Block, CallError, Compaction, EndReason, Push, ShellRan, Usage};

/// 读到哪了。
#[derive(Default)]
pub(crate) struct Replay {
    /// 在进行的这一轮的编号（开它的那句话的序号）。
    running: Option<u64>,
    /// 说了、还没被哪一次请求带上的话的序号。
    unheard: Vec<u64>,
    /// 上一条垫的钟（毫秒）：一样的不再垫。
    clock: Option<u64>,
    /// 上一条记录的时刻：一轮认出来开始时钟拨到它。
    before: Option<u64>,
    /// 只列你说的话：回答、工具的结果不读成块（`light` 读的记录本来也没有那些字）。
    light: bool,
    /// 打开旧会话时一路算的账（`meter.rs`）：读回、列你说的话时没有。
    pub tally: Option<super::meter::Tally>,
    /// 账照每一条记的模型取价（SU-1，[`super::meter::Tally::add_record`]）：没有的照在用的价。
    pub prices: Option<lm2_core::price::bill::Prices>,
    /// 问了、还没答的（阶段 3）。
    asks: asking::Asks,
    /// 调 `shell` 的几步参数里的 `description`（派出去的后台任务的标题，阶段 3 P2）：读到它的结果就放掉。
    described: Vec<(String, String)>,
    /// 读到的最近一次的预设（日志头一行带的、会话当中换的，2026-11-30）：换成的和它一样的不写旁白。
    preset: Option<lm2_core::presets::Chosen>,
    /// 最近一条人用 `!` 打的命令的序号：那一块后面接着写的内层调用（没有外层编号的，CT-1d）挂到它下面。
    shell: Option<u64>,
}

impl Replay {
    /// 一份从头读的；`light` 的只为列你说的话（[`Replay::light`]）。
    pub fn new(light: bool) -> Replay {
        Replay {
            light,
            ..Replay::default()
        }
    }

    /// 读第 `line` 行（从 0 数，序号是它加一）的记录，推送接在 `out` 后面。记录交给这里：大段的字（你说的话、粘贴的块、回答、
    /// 工具的结果）挪进推送，不再复制一份（帮手一百四十一，P1：打开有大段粘贴的会话时同一段字同时有好几份）。
    pub fn read(&mut self, line: usize, mut rec: Record, out: &mut Vec<Push>) {
        let rec = &mut rec;
        let seq = line as u64 + 1;
        if rec.kind != Kind::Preset && rec.preset.is_some() {
            self.preset.clone_from(&rec.preset);
        }
        match rec.kind {
            Kind::User => self.user(seq, rec, out),
            Kind::Assistant => {
                self.answer(seq, rec, out);
                if !self.light {
                    self.asks.calls(rec);
                }
            }
            Kind::Tool => {
                if !self.light {
                    self.asks.settle(&rec.id);
                    self.tick(rec.at, out);
                    out.push(tool_result(rec));
                    jobs::started(rec, (&mut self.described, self.before), out);
                }
            }
            Kind::Ask if !self.light => self.asks.ask(rec),
            Kind::Answer if !self.light => {
                if let Some((asked_at, asked, reply)) = self.asks.answer(rec) {
                    self.tick(asked_at, out);
                    out.push(asked);
                    self.tick(rec.at, out);
                    out.push(reply);
                }
            }
            Kind::Revert => {
                self.tick(rec.at, out);
                out.push(Push::Reverted {
                    turns: turns_of(rec),
                    seq,
                    cause: rec.cause.clone(),
                });
            }
            Kind::Unrevert => out.push(Push::Unreverted(turns_of(rec))),
            Kind::Compact => self.compacted(seq, rec, out),
            Kind::Spent => self.charge(rec),
            Kind::Withdraw => {
                let seqs: Vec<u64> = rec.skip.iter().map(|&(from, _)| from as u64 + 1).collect();
                self.unheard.retain(|s| !seqs.contains(s));
                out.push(Push::Withdrawn(seqs));
            }
            Kind::End => {
                self.start(seq, out);
                self.tick(rec.at, out);
                self.end(rec, out);
            }
            // 换模型、换思考强度（阶段 2 块四）：同看着换的时候交的。
            Kind::Model => out.push(Push::ModelSet {
                reference: rec.model.clone(),
                replaced: None,
            }),
            Kind::Effort => out.push(Push::EffortSet(rec.effort.clone())),
            // 循环（阶段 3 P6）：上一次关窗口时还开着、这次重开停了的那一条写一行。
            Kind::Loop if rec.closed => out.push(Push::LoopStopped),
            // 会话当中换了预设（2026-11-30）：同看着换的时候交的。
            Kind::Preset if !self.light && rec.preset.is_some() && rec.preset != self.preset => {
                self.preset.clone_from(&rec.preset);
                let name = rec.preset.as_ref().map(|p| p.name().to_owned());
                out.push(Push::PresetSet(name.unwrap_or_default()));
            }
            // 经通道办的内层调用（CT-1d）：同看着办的时候，外层那一步（`!` 命令的那一块）下面写一行。
            Kind::Inner if !self.light => {
                let shell = self.shell.filter(|_| rec.parent.is_empty());
                out.push(super::relay::inner_push(
                    &rec.parent,
                    shell,
                    (&rec.id, &rec.name, &rec.args),
                    &rec.cwd,
                ));
                // 跑完的那一份（CT-5）：同原生的工具结果。
                if let Push::ToolResult {
                    status, text, said, ..
                } = tool_result(rec)
                {
                    out.push(Push::InnerDone {
                        call: rec.parent.clone(),
                        shell,
                        id: rec.id.clone(),
                        status,
                        text,
                        said,
                    });
                }
                // `litemiyu tool agent` 派出去的子代理（CT-3）：同原生派的，跟在这一条后面「派出去了」（子代理状态行、切回来的
                // 读秒照它）。
                jobs::started(rec, (&mut self.described, self.before), out);
            }
            Kind::Ask | Kind::Answer | Kind::Loop | Kind::Preset | Kind::Inner | Kind::Other => {}
        }
        if rec.at.is_some() {
            self.before = rec.at;
        }
    }

    /// 读完了：`close` 的（打开旧会话）还在进行的那一轮照打断收尾；钟回到现在。
    pub fn finish(&mut self, close: bool, out: &mut Vec<Push>) {
        if close && self.running.take().is_some() {
            out.push(Push::TurnEnded(EndReason::Interrupted));
        }
        out.push(Push::Clock(None));
    }

    /// 压缩、清空（阶段 2 块三）：一轮里压的（自动压缩）接着那一轮；不在一轮里的（清空、手动压缩单开的那一轮）从这一条开一轮，
    /// 编号是它的序号。清空的写「上下文已清空」，压缩的写压之前、压完的用量。
    ///
    /// 自动压缩在一轮的第一次请求以前（你说了一句、上下文已经过线）：这一轮是那句话开的，照它开（同会话线程，`undo.rs` 的
    /// `earlier` 也不把自动压缩认成一轮的开头）。原来照压缩那一条单开一轮、不带开它的话，那句话在正文里一直没归到哪一轮，后来
    /// 一轮开它的话配不上的（后台命令的回报叫醒的）把它认了去，撤回那一轮时连它一起藏起来、放回输入框（2026-11-30 帮手九十六）。
    fn compacted(&mut self, seq: u64, rec: &Record, out: &mut Vec<Push>) {
        self.tick(rec.at, out);
        // 一轮当中自动压缩的（`auto`、上下文超了先压再答的 `overflow`）算进这一轮，不当成手动的 `/compact`（2026-12-05 帮手七十二：
        // `overflow` 落在这一轮头一次回答以前时原来当成手动的，重开会话这一轮没有收尾行）。
        if self.running.is_none() && matches!(rec.trigger.as_str(), "auto" | "overflow") {
            self.start(seq, out);
        } else if self.running.is_none() {
            out.push(Push::TurnStarted(seq, None));
            self.running = Some(seq);
        }
        let clear = rec.trigger == "clear";
        if !clear && !self.light {
            out.push(Push::Compaction(Compaction::Done {
                before: rec.before,
                after: rec.after,
                prepared: false,
            }));
        }
        out.push(Push::Compacted { clear });
    }

    fn user(&mut self, seq: u64, rec: &mut Record, out: &mut Vec<Push>) {
        self.tick(rec.at, out);
        // 后台任务表写下的回报、一批行（阶段 3 P2）：照看着到的时候推，会叫醒她的由它开下一轮。
        if let Some(note) = &rec.job {
            if jobs::report(note, rec.at, out) {
                self.unheard.push(seq);
            }
            return;
        }
        // 「空了告诉我」的通知（阶段 3 P3）：空了的会叫醒她。
        if let Some(peer) = &rec.peer {
            out.push(Push::PeerIdle {
                session: peer.clone(),
                reason: rec.reason.clone(),
                status: rec.status.clone(),
            });
            if rec.reason == "idle" {
                self.unheard.push(seq);
            }
            return;
        }
        // 重做重发的那句：先交写下它的命令，正文照它去掉撤销说明。
        if let Some(cause) = &rec.cause {
            out.push(Push::Resent(cause.clone()));
        }
        // 循环、定时触发到点交进来的（阶段 3 P6）：人亲手敲 `/loop` 开的那一刻交的照人敲的那一行画，别的画成一行旁白。
        if let Some((_, pace)) = &rec.woke {
            out.push(match &rec.typed {
                Some(typed) => Push::Said {
                    seq,
                    text: typed.clone(),
                },
                None => Push::Woke {
                    seq,
                    text: tight(&mut rec.text),
                    looping: pace != "once",
                },
            });
            self.unheard.push(seq);
            return;
        }
        let Some(shell) = &rec.shell else {
            // 别的会话发来的（阶段 3 P1：父会话写的交代；P3 别的窗口发来的话）：照来处画。
            match &rec.from {
                Some(from) => out.push(Push::Foreign {
                    seq,
                    from: from.clone(),
                    text: tight(&mut rec.text),
                }),
                None => out.push(Push::Said {
                    seq,
                    text: tight(&mut rec.text),
                }),
            }
            // 附的图（阶段 2 块四）：紧跟在那一句后面，同看着发的时候。
            if !rec.images.is_empty() {
                out.push(Push::Images {
                    seq,
                    files: rec.images.iter().map(|i| i.path.clone()).collect(),
                });
            }
            // 收成块的粘贴（帮手六十五）：照看着发时那样画成块；旧日志没记的照原样整段画。
            if rec.from.is_none() && !rec.pasted.is_empty() {
                out.push(Push::Pasted {
                    seq,
                    blocks: std::mem::take(&mut rec.pasted),
                });
            }
            self.unheard.push(seq);
            return;
        };
        // 会话线程照先后跑 `!` 命令：前面那一轮早收了尾；没收尾的（窗口关在半道上）照打断收。
        if self.running.take().is_some() {
            out.push(Push::TurnEnded(EndReason::Interrupted));
        }
        out.push(Push::Said {
            seq,
            text: shell.command.clone(),
        });
        out.push(Push::ShellAsked(seq));
        out.push(Push::TurnStarted(seq, Some(seq)));
        self.running = Some(seq);
        self.shell = Some(seq);
        out.push(Push::ShellRan(ShellRan {
            message: seq,
            exit: shell.exit,
            signal: shell.signal,
            duration_ms: shell.ms,
            text: tight(&mut rec.output),
            reason: shell.reason.clone(),
        }));
    }

    /// 还没在进行的：这一轮从这里认出来开始，开它的是最早那句还没被听到的话（没有的照这一条的序号）。钟拨到前一条的时刻。
    fn start(&mut self, seq: u64, out: &mut Vec<Push>) {
        if self.running.is_some() {
            return;
        }
        self.tick(self.before, out);
        let turn = self.unheard.first().copied().unwrap_or(seq);
        out.push(Push::TurnStarted(turn, Some(turn)));
        self.running = Some(turn);
    }

    /// 花了钱的一条（回答、`spent`）算进账。
    fn charge(&mut self, rec: &Record) {
        if let Some(tally) = &mut self.tally {
            tally.add_record(rec, self.prices.as_mut());
        }
    }

    fn answer(&mut self, seq: u64, rec: &mut Record, out: &mut Vec<Push>) {
        self.start(seq, out);
        self.charge(rec);
        let timing = rec.timing.clone().unwrap_or_default();
        let seen = rec.timing.as_ref().map_or(seq - 1, |t| t.seen);
        self.unheard.retain(|&s| s > seen);
        out.push(Push::Sent {
            seen,
            changed: false,
            summary: false,
        });
        if self.light {
            out.push(Push::Heard(seen));
        } else {
            jobs::describe(rec, &mut self.described);
            // 这一次请求发出去的那一刻：回答落盘的时刻往回倒整次用的毫秒。
            let sent = rec.at.map(|at| at.saturating_sub(timing.ms));
            let written = rec.at;
            let span = |block: u64| {
                let found = timing.spans.iter().find(|s| s.0 == block);
                let at = |ms: u64| sent.map(|sent| sent + ms).or(written);
                found.map_or((written, written), |s| (at(s.1), at(s.2)))
            };
            let mut index = 0u64;
            // 思考那一块同现场在下一块开始时收（下一块的 `BlockStart` 收起开着的块，`transcript/blocks.rs` 的
            // `close_open_blocks`）；后面没有块的照最后一段思考到的时刻收。原来都照最后一段收，重开以后思考短了那一截（2026-12-16
            // 帮手一百五十八，实测终端现场「已思考 · 0.7s」、重开 0.4s）。
            let more = !rec.text.is_empty() || !rec.calls.is_empty();
            let mut block = |key: u64, kind: Block, text: String, out: &mut Vec<Push>| {
                let (from, to) = span(key);
                self.tick(from, out);
                out.push(Push::Heard(seen));
                out.push(Push::BlockStart { index, block: kind });
                out.push(Push::Delta { index, text });
                if key != 0 || !more {
                    self.tick(to, out);
                    out.push(Push::BlockEnd(index));
                }
                index += 1;
            };
            if !rec.reasoning.is_empty() {
                block(0, Block::Reasoning, tight(&mut rec.reasoning), out);
            }
            if !rec.text.is_empty() {
                block(1, Block::Text, tight(&mut rec.text), out);
            }
            for (i, call) in rec.calls.iter().enumerate() {
                block(
                    2 + i as u64,
                    Block::ToolCall(call.name.clone()),
                    call.args.clone(),
                    out,
                );
            }
        }
        self.tick(rec.at, out);
        let (endpoint, model) = rec.model.split_once('/').unwrap_or(("", &rec.model));
        out.push(Push::Model {
            endpoint: endpoint.to_owned(),
            model: model.to_owned(),
        });
        out.push(Push::Calls(
            rec.calls.iter().map(|c| c.id.clone()).collect(),
        ));
        let u = &rec.usage;
        out.push(Push::Usage(Usage {
            uncached: u.input.saturating_sub(u.cache_read + u.cache_write),
            cache_read: u.cache_read,
            cache_write: u.cache_write,
            output: u.output,
            aux: 0,
        }));
        if u.output > 0 {
            out.push(Push::Speed {
                output: u.output,
                ms: timing.ms.saturating_sub(timing.first.unwrap_or(0)),
            });
        }
        out.push(Push::CallOk);
    }

    fn end(&mut self, rec: &Record, out: &mut Vec<Push>) {
        let reason = EndReason::parse(&rec.reason);
        if reason == EndReason::Error {
            let failure = lm2_core::turn::Failure {
                class: "other",
                detail: rec.error.clone(),
                wait_ms: None,
            };
            out.push(Push::CallFailed(CallError {
                class: rec.class.clone(),
                ..call_error(&failure)
            }));
        }
        out.push(Push::TurnEnded(reason));
        if let Some(turn) = self.running.take() {
            self.unheard.retain(|&s| s > turn);
        }
    }

    /// 垫一条钟：和上一条一样的不垫，没有时刻的（块二以前写的记录）不垫。
    fn tick(&mut self, at: Option<u64>, out: &mut Vec<Push>) {
        let Some(at) = at else {
            return;
        };
        if self.clock == Some(at) {
            return;
        }
        let stamp = i64::try_from(at)
            .ok()
            .and_then(|ms| crate::time::Timestamp::from_millisecond(ms).ok());
        if let Some(stamp) = stamp {
            self.clock = Some(at);
            out.push(Push::Clock(Some(stamp)));
        }
    }
}

/// 把记录里的一段字挪出来交给推送：解 JSON 时字串是一点点长大的，容量常比字多出一截（600 kB 的粘贴留着近 1 MB），有多出的
/// 就收紧，交给界面的和原来复制出来的一样紧（界面一直留着它们）。大块是单独映射的，收紧只是把尾巴还给系统、不搬字；小块收紧
/// 要搬一次，和原来复制一份一样（帮手一百四十一，P1）。
fn tight(text: &mut String) -> String {
    let mut text = std::mem::take(text);
    text.shrink_to_fit();
    text
}

/// 撤回、恢复的那几轮：一次撤一轮的写 `turn`，一次撤几轮的（旧程序从选中的那一轮起往后全撤）写 `turns`。
fn turns_of(rec: &Record) -> Vec<u64> {
    if rec.turns.is_empty() {
        rec.turn.into_iter().collect()
    } else {
        rec.turns.clone()
    }
}

/// 工具结果给人看的那一句，写成界面的说法（同 `relay.rs`）。
pub(super) fn said_of(rec: &Record) -> Option<Said> {
    rec.said.as_ref().map(|said| {
        let mut key = super::relay::said_key(&said.key);
        if said.one {
            key.push_str("/one");
        }
        Said {
            key,
            fields: said.fields.iter().cloned().collect::<BTreeMap<_, _>>(),
        }
    })
}

/// 工具的结果：状态照记下的（打断的照「打断了」），给人看的那一句照 `relay.rs` 的说法。
fn tool_result(rec: &mut Record) -> Push {
    let key = rec.said.as_ref().map(|s| s.key.as_str());
    let status = super::relay::status(rec.ok, rec.cancelled, key);
    let said = said_of(rec);
    Push::ToolResult {
        call_id: rec.id.clone(),
        status,
        text: tight(&mut rec.output),
        said,
        display: BTreeMap::new(),
        detail: None,
    }
}

#[cfg(test)]
mod tests;
