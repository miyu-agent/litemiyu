//! 用量明细（手机应用的约定 `docs/01-设置扩展方法.md`「用量明细」，2026-12-03 帮手十九）：ACP 的 `usage_update` 在 Android 上
//! 另带 `_meta.litemiyu.turn`（一轮结束时，终端每一轮下面那一行）、`_meta.litemiyu.session`（每一条，终端输入框下面那一行右边）。
//!
//! 不另写一份算法、写法：一轮的数照全屏界面的正文记（`Push` 一条条进来，同 `transcript`：开轮开表、每次回答记用量和速度、等人
//! 的几段不算、结束停表），写成字调终端收尾行的那一份（`transcript::done_text`），再照终端折行那样在 ` · ` 处分段；会话的累计、
//! 花费照底栏那一格（`ui::usage_cell::total_text`、核心的 `price::money::amounts`），账照引擎的 `Tally`（SU-1 起照核心的 `Bill`：读日志时
//! 每一条照它记的模型取价，日志里的 `spent` 照辅助请求算），子代理的照重开会话时读子会话日志的那一份（`earlier`）。看着跑的回合交来的事照 `relay.rs` 变成推送，载入的旧会话照 `replay.rs` 读成推送。
//!
//! 只有 Android 的程序（和本机的单元测试）编它。

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use lm2_core::price::bill::Prices;
use lm2_core::record::read::{Kind, Record};
use lm2_core::setup::{Paths, Price};
use lm2_core::store::Log;
use lm2_core::turn::{Event, Outcome, Prepare};

use crate::compat::session::Meter;
use crate::config::{Config, Texts, UsageCellTexts};
use crate::core::{Compaction, EndReason, Limits, Push, Replay, Tally, Usage};
use crate::json::{Map, Value};
use crate::language::LanguageTable;
use crate::transcript::{Clock, Speed, Stuck, Waited};

/// 写字要的几样：终端正文、底栏那一格的字（币种的符号 SU-1 起在核心的 `price::money`）。一个进程读一次，几个会话共用。
pub struct Words {
    texts: Arc<Texts>,
    cell: UsageCellTexts,
    /// 会话标题最多几个字（终端 `/rename` 的 `layout.title_max`，`rename.rs` 照它）。
    pub(super) title_max: usize,
    /// 终端 `/loop` 的说明、参数的提示（`looping.rs` 的 [`super::looping::command`]）。
    pub(super) loop_command: (String, String),
}

impl Words {
    /// 照语言代码 `code`（`zh`、`en`）读编进程序的终端界面的字；认不得的照英文。
    ///
    /// # Errors
    ///
    /// 编进程序的那几份读不懂（安装坏了才会有）。
    pub fn load(code: &str) -> Result<Words, String> {
        let table = LanguageTable::builtin()?;
        let language = table
            .find(code)
            .or_else(|| table.find("en"))
            .ok_or("languages.json 里没有英文")?;
        let config = Config::load(&language, false)?;
        Ok(Words {
            texts: config.text_shared(),
            cell: config.front.usage_cell.clone(),
            title_max: config.layout.title_max,
            loop_command: (config.commands.find("loop"))
                .map(|c| (c.summary.clone(), c.argument.clone().unwrap_or_default()))
                .unwrap_or_default(),
        })
    }

    /// 终端正文的那一份字（`live.rs` 照它写「准备……」、重试、叫醒的那一行）。
    pub(super) fn texts(&self) -> &Texts {
        &self.texts
    }
}

/// 在进行的那一轮（同 `Transcript` 的 `running`、`waited`、`turn_usage`、`turn_speed`、`manual`、`cleared`）。
#[derive(Default)]
struct Turn {
    /// 开轮的那一刻：钟上的、墙上的。
    started: Option<(Instant, crate::time::Zoned)>,
    waited: Waited,
    usage: Usage,
    speed: Speed,
    /// 手动压缩那一轮（没有开它的话）：终端不另起收尾行。
    manual: bool,
    /// 清空那一轮：终端不另起收尾行。
    cleared: bool,
}

/// 一个会话的账（ACP 的会话线程拿着）。
pub struct Book {
    words: Arc<Words>,
    clock: Clock,
    turn: Turn,
    /// 收尾行写的（模型、端点）：同 `Transcript::model`。
    model: Option<(String, String)>,
    /// 同 `Transcript::total`：主请求的四项，辅助请求的输入加输出记在 `aux`。
    total: Usage,
    /// 同 `Transcript::context`：最近一次主请求的输入加输出。
    context: u64,
    /// 金额照引擎的账（价格、币种、倍率）。
    tally: Tally,
    /// 配置在哪（[`Book::priced_by`]）：读日志、算子代理时照每一条记的模型取价（SU-1，同终端重开会话）；没给的照在用的价。
    paths: Option<Paths>,
    /// 照 `paths` 取价的那一份，读到第一条花了钱的时候起（换了模型的重起）。
    prices: Option<Prices>,
    limits: Limits,
    /// 同 `Transcript::compaction_trouble`。
    trouble: bool,
    /// 正在压缩。
    compacting: bool,
    /// 子代理（连孙代理）用掉的：照子会话的日志算（[`Book::children`]）。
    children: Option<Meter>,
    /// 派过子代理（看着跑的回合里见到的）。
    kids: bool,
    /// 读旧日志的那一份（载入旧会话时）。
    replay: Option<Replay>,
    /// 压缩了几次、意外断了几次缓存（同终端侧边栏、`/status`，2026-12-04 帮手四十四）。
    cache: crate::transcript::CacheWatch,
}

impl Book {
    /// 一份空账：照 `price` 算金额，窗口 `window`、压缩线 `line`（token）。
    pub fn new(
        words: Arc<Words>,
        price: Option<Price>,
        limits: (Option<u64>, Option<u64>),
    ) -> Book {
        Book {
            words,
            clock: Clock::default(),
            turn: Turn::default(),
            model: None,
            total: Usage::default(),
            context: 0,
            // 在用的模型由 `reprice` 给（ACP 起账时紧接着调，`pages/resumed.rs` 的 `fresh_book`）。
            tally: Tally::new("", price, limits.0),
            paths: None,
            prices: None,
            limits: Limits {
                window: limits.0,
                compaction_line: limits.1,
            },
            trouble: false,
            compacting: false,
            children: None,
            kids: false,
            replay: None,
            cache: crate::transcript::CacheWatch::default(),
        }
    }

    /// 换了模型：以后的请求照新的价格算，窗口、压缩线换成新的，收尾行先照新的引用写（同终端底栏）。
    pub fn reprice(
        &mut self,
        price: Option<Price>,
        limits: (Option<u64>, Option<u64>),
        reference: &str,
    ) {
        self.tally.reprice(reference, price, limits.0);
        self.prices = None;
        self.limits = Limits {
            window: limits.0,
            compaction_line: limits.1,
        };
        self.model = Some(crate::transcript::shown_reference(reference));
    }

    /// 收一条推送（同 `Transcript::apply` 里和这两行有关的几种）。一轮结束的交回这一轮的明细（终端不画收尾行的清空、手动
    /// 压缩那一轮、没在进行的不交）。
    pub fn push(&mut self, push: Push) -> Option<Value> {
        match push {
            Push::TurnStarted(_, trigger) => {
                self.turn = Turn {
                    started: Some((self.clock.now(), self.clock.wall())),
                    manual: trigger.is_none(),
                    ..Turn::default()
                };
            }
            Push::Model { endpoint, model } => self.model = Some((model, endpoint)),
            Push::ModelSet { reference, .. } => {
                self.model = Some(crate::transcript::shown_reference(&reference));
            }
            Push::Usage(usage) => {
                for sum in [&mut self.total, &mut self.turn.usage] {
                    sum.uncached += usage.uncached;
                    sum.cache_read += usage.cache_read;
                    sum.cache_write += usage.cache_write;
                    sum.output += usage.output;
                }
                self.context = usage.input() + usage.output;
            }
            Push::AuxUsage(usage) => self.total.aux += usage.input() + usage.output,
            Push::Speed { output, ms } => self.turn.speed.record(output, ms),
            Push::Clock(at) => self.clock.set(at),
            Push::Asking(asking) => self.turn.waited.asking(&asking, self.clock.now()),
            Push::Limits(limits) => self.limits = limits,
            Push::Compaction(c) => self.compaction(&c),
            Push::Compacted { clear: true } => self.cleared(),
            Push::Compacted { clear: false } => self.cache.compacted(),
            Push::Sent {
                seen,
                changed,
                summary,
            } => self.cache.sent(seen, changed, summary),
            Push::Reverted { .. } => self.cache.reverted(),
            Push::TurnEnded(reason) => return self.end(&reason),
            _ => {}
        }
        None
    }

    fn compaction(&mut self, c: &Compaction) {
        match c {
            Compaction::Progress { .. } => self.compacting = true,
            Compaction::Done { .. } => {
                self.compacting = false;
                self.trouble = false;
            }
            Compaction::Failed(_) => {
                self.compacting = false;
                self.trouble = true;
            }
            Compaction::Paused { .. } => self.trouble = true,
            Compaction::Started => {}
        }
    }

    /// 清空了上下文（`/clear`）：同 `Transcript::cleared`。
    pub fn cleared(&mut self) {
        self.cache.compacted();
        self.turn.cleared = true;
        self.trouble = false;
        self.context = 0;
    }

    /// 看着跑的一轮开始了。
    pub fn start(&mut self) {
        self.push(Push::TurnStarted(0, Some(0)));
    }

    /// 回合交来的一件事（同 `relay.rs` 交的推送；`reference` 是这时用的 `供应商/模型`）。交回真的是刚开始压缩（要报一条
    /// `state` 是 `compacting` 的）。
    pub fn event(&mut self, e: &Event<'_>, reference: &str) -> bool {
        use crate::core::{aux_usage, speed_of, usage_of};
        match e {
            Event::Replied {
                reply,
                first_ms,
                ms,
                ..
            } => {
                let (model, endpoint) = crate::transcript::shown_reference(reference);
                self.push(Push::Model { endpoint, model });
                self.charge(&reply.usage, usage_of);
                if let Some(speed) = speed_of(&reply.usage, *first_ms, *ms) {
                    self.push(speed);
                }
            }
            Event::Retry { spent, .. } if **spent != lm2_core::record::Usage::default() => {
                self.charge(spent, usage_of);
            }
            Event::Compacting { .. } if !self.compacting => {
                self.compacting = true;
                return true;
            }
            Event::Request { seen, changed } => self.cache.sent(*seen, *changed, false),
            Event::Compacted { usage, .. } => {
                self.cache.compacted();
                self.aside(usage, aux_usage);
                self.compacting = false;
                self.trouble = false;
            }
            Event::Prepare(Prepare::Spent(usage)) => self.aside(usage, aux_usage),
            Event::CompactFailed { .. } => self.compacting_failed(),
            Event::CompactPaused { .. } => self.trouble = true,
            _ => {}
        }
        false
    }

    fn compacting_failed(&mut self) {
        self.compacting = false;
        self.trouble = true;
    }

    /// 一次主请求的用量：记进账，交一条 `Usage`（同 `relay.rs` 的 `charge`）。
    fn charge(&mut self, u: &lm2_core::record::Usage, of: fn(&lm2_core::record::Usage) -> Usage) {
        self.tally.add(u);
        self.push(Push::Usage(of(u)));
    }

    /// 一次辅助请求（压缩的摘要）的用量（同 `relay.rs` 的 `Compacted`、`Prepare::Spent`）。
    fn aside(&mut self, u: &lm2_core::record::Usage, aux: fn(&lm2_core::record::Usage) -> Push) {
        self.tally.add_aside(u);
        if *u != lm2_core::record::Usage::default() {
            self.push(aux(u));
        }
    }

    /// 看着跑的一轮停了（`outcome` 同 `relay.rs` 的 `end`）：交回这一轮的明细。
    pub fn finish(&mut self, outcome: Option<&Outcome>) -> Option<Value> {
        let (_, reason) = crate::core::ended(outcome);
        self.push(Push::TurnEnded(reason))
    }

    /// 读旧日志的第 `line` 行（从 0 数）：同全屏界面打开旧会话时的读法（`replay.rs`）。`light` 的是只为记账（不报给编辑器）。
    /// 读到一轮结束的交回这一轮的明细。`rec` 读完照原样还给调的一方（它接着拿这一行报给编辑器），见 `lean.rs`。
    pub fn read(&mut self, line: usize, rec: &mut Record, light: bool) -> Option<Value> {
        let mut out = Vec::new();
        self.replay
            .get_or_insert_with(|| Replay::new(light))
            .read(line, lean::lean(rec), &mut out);
        if matches!(rec.kind, Kind::Assistant | Kind::Spent) {
            if self.prices.is_none() {
                self.prices = self.paths.clone().map(|p| self.tally.prices(p));
            }
            self.tally.add_record(rec, self.prices.as_mut());
        }
        let mut done = None;
        for push in out {
            if let Some(turn) = self.push(push) {
                done = Some(turn);
            }
        }
        done
    }

    /// 旧日志读完了：钟回到照现在；读完还在进行的那一轮照打断收尾（同全屏界面打开旧会话），交回它的明细。
    pub fn replayed(&mut self) -> Option<Value> {
        let mut out = Vec::new();
        if let Some(mut replay) = self.replay.take() {
            replay.finish(true, &mut out);
        }
        let mut done = None;
        for push in out {
            if let Some(turn) = self.push(push) {
                done = Some(turn);
            }
        }
        self.clock.set(None);
        done
    }

    /// 照主会话的日志 `log` 重算它派过的子代理（连孙代理）用掉的（同全屏界面重开会话时的 `earlier`）。
    pub fn children(&mut self, data: &Path, log: &Log) {
        let prices = self.paths.clone().map(|p| self.tally.prices(p));
        self.children = crate::core::earlier(data, log, self.tally.emptied(), prices);
    }

    /// 读日志、算子代理时照配置在 `paths` 下的价格给每一条记的模型取价（同终端重开会话，SU-1）。
    pub fn priced_by(&mut self, paths: Paths) {
        self.paths = Some(paths);
        self.prices = None;
    }

    /// 回合里派了一个子代理（`agent/started`）：以后报的时候要重算子代理用掉的。
    pub fn spawned(&mut self) {
        self.kids = true;
    }

    /// 派过子代理没有（算过的、看着派的）。
    pub fn has_children(&self) -> bool {
        self.kids || self.children.is_some()
    }

    /// 上下文窗口；不知道的是 `None`。
    pub fn window(&self) -> Option<u64> {
        self.limits.window
    }

    /// 一轮结束（同 `Transcript::end`）。
    fn end(&mut self, reason: &EndReason) -> Option<Value> {
        let (start, wall) = self.turn.started.take()?;
        let now = self.clock.now();
        let took = now
            .saturating_duration_since(start)
            .saturating_sub(self.turn.waited.total(now));
        self.compacting = false;
        let texts = &self.words.texts;
        let parts = match reason {
            EndReason::Completed if self.turn.cleared || self.turn.manual => return None,
            EndReason::Completed => {
                let usage = crate::transcript::turn_usage(&self.turn.usage, texts);
                let (model, endpoint) = self
                    .model
                    .as_ref()
                    .map_or(("", ""), |(m, e)| (m.as_str(), e.as_str()));
                let time = self.clock.wall().strftime("%H:%M").to_string();
                let text = crate::transcript::done_text(
                    texts,
                    (&time, endpoint, model, took),
                    &usage,
                    &self.turn.speed,
                );
                text.split(crate::sheet::sep().as_str())
                    .map(str::to_owned)
                    .collect()
            }
            EndReason::Interrupted => vec![texts.interrupted.clone()],
            EndReason::Other(other) if other == "restarted" => vec![texts.paused.clone()],
            EndReason::Error | EndReason::Other(_) => Vec::new(),
        };
        Some(self.turn_value(parts, &wall, took))
    }

    /// 这一轮的明细：`parts`，再是原始的数（拿不到的不给）。
    fn turn_value(
        &self,
        parts: Vec<String>,
        wall: &crate::time::Zoned,
        took: std::time::Duration,
    ) -> Value {
        let u = &self.turn.usage;
        let mut map = Map::new();
        map.insert("parts".into(), strings(parts));
        map.insert("startedAt".into(), Value::String(lean::rfc3339(wall)));
        if let Some((model, endpoint)) = &self.model {
            let reference = match endpoint.is_empty() {
                true => model.clone(),
                false => format!("{endpoint}/{model}"),
            };
            map.insert("model".into(), Value::String(reference));
        }
        let millis = u64::try_from(took.as_millis()).unwrap_or(u64::MAX);
        map.insert("seconds".into(), (millis as f64 / 1000.0).into());
        map.insert("input".into(), u.input().into());
        map.insert("output".into(), u.output.into());
        map.insert("cacheRead".into(), u.cache_read.into());
        map.insert("cacheWrite".into(), u.cache_write.into());
        if let Some(rate) = self.turn.speed.rounded() {
            map.insert("tokensPerSecond".into(), rate.into());
        }
        Value::Object(map)
    }

    /// 会话的累计（同底栏右边那一格）：`parts` 是上下文以后的累计、花费两段（还是 0 的、没有金额的不给）；`context` 给应用画环。
    pub fn session(&self) -> Value {
        let mut total = self.total;
        let mut bill = self.tally.meter();
        if let Some(kids) = &self.children {
            crate::app::add_usage(&mut total, kids);
            bill.merge(kids);
        }
        let words = &self.words;
        let spent = lm2_core::price::money::amounts(&bill.spent());
        let parts: Vec<String> = [
            crate::ui::usage_cell::total_text(&total, &words.cell),
            spent.clone(),
        ]
        .into_iter()
        .flatten()
        .collect();
        let state = match crate::transcript::stuck(self.context, &self.limits, self.trouble) {
            _ if self.compacting => Value::String("compacting".into()),
            Some(Stuck::Failed) => Value::String("failed".into()),
            Some(Stuck::Over) => Value::String("over".into()),
            None => Value::Null,
        };
        let line = match (self.limits.compaction_line, self.limits.window) {
            (Some(line), Some(window)) => crate::meter::ratio(line, window, 100).into(),
            _ => Value::Null,
        };
        let mut context = Map::new();
        context.insert("used".into(), self.context.into());
        context.insert(
            "window".into(),
            self.limits.window.map_or(Value::Null, Value::from),
        );
        context.insert("compactionLine".into(), line);
        context.insert("state".into(), state);
        let mut map = Map::new();
        map.insert("parts".into(), strings(parts));
        map.insert("context".into(), Value::Object(context));
        map.insert(
            "total".into(),
            (total.input() + total.output + total.aux).into(),
        );
        map.insert("input".into(), total.input().into());
        map.insert("output".into(), total.output.into());
        map.insert("cacheRead".into(), total.cache_read.into());
        map.insert("cacheWrite".into(), total.cache_write.into());
        map.insert("compactions".into(), self.cache.compactions.into());
        map.insert("cacheBreaks".into(), self.cache.breaks.into());
        if let Some(cost) = spent {
            map.insert("cost".into(), Value::String(cost));
        }
        Value::Object(map)
    }

    /// 这时上下文里装了多少（同终端底栏，最近一次主请求的输入加输出）。
    pub fn context(&self) -> u64 {
        self.context
    }
}

fn strings(parts: Vec<String>) -> Value {
    Value::Array(parts.into_iter().map(Value::String).collect())
}

#[cfg(test)]
mod counts;
mod lean;
#[cfg(test)]
mod tests;
mod undone;
mod update;
