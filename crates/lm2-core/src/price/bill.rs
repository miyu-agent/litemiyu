//! 一个会话花了多少（SU-1）：底栏、侧边栏、`/status`（界面的 `Tally`、`Meter`）和 `session_usage` 共用这一份，算出来是同一个数。
//!
//! - 每一笔照那一次请求当时的模型的价（日志里 `assistant`、`spent` 记着的 `model`，[`Prices`] 照配置、模型目录取；本机的服务
//!   算 0），[`Price::charge`] 算、照价格的币种加，乘配置里的倍率；没报用量的不算；算不出的记几次（[`Bill::unpriced`]），不进金额。
//! - 算进去的请求：每一次回答，和不进对话的那几种（压缩的摘要请求、提前压好又扔掉的、断了重来的那一次，日志里记成 `spent`）。
//! - 子代理（连孙代理）用的也算进派它的会话（2026-09-30 项目主人）：照日志里派子代理的那几步（工具结果给人看的那一句
//!   `agent/started` 记着子会话的编号）找到子会话读它的日志，fork 的子会话开头接着父会话的那一截（`Log::base`）跳过不算。
//! - ACP 的 `usage_update` 也照它（[`session`]，SU-3），那一格只写得下一种币，怎么挑写在 ACP 那一头。
//! - 写出来照 [`super::money`]：几种币用 ` + ` 连，`USD` 最前；写出来是零的不写，全是零、一笔都没有的不写。

use std::collections::BTreeMap;
use std::path::Path;

use super::{Price, USD};
use crate::record::Usage;
use crate::record::read::{Kind, Record};
use crate::setup::Paths;
use crate::store::{self, Log};

/// 子会话最多找多少个（防日志里写坏的编号绕圈；真的会话远到不了）。
const MOST: usize = 10_000;

/// 花了多少：币种到金额，和算不出的几次。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bill {
    /// 一笔都算不出的是空的。
    pub amounts: BTreeMap<String, f64>,
    /// 报了用量、算不出金额的几次。
    pub unpriced: u64,
}

impl Bill {
    /// 加一次请求：照 `price` 算（没报用量的不算）。
    pub fn add(&mut self, price: Option<&Price>, u: &Usage) {
        if *u == Usage::default() {
            return;
        }
        match charge(price, u) {
            Some((currency, cost)) => *self.amounts.entry(currency).or_default() += cost,
            None => self.unpriced += 1,
        }
    }

    /// 加上另一份（子代理的）。
    pub fn merge(&mut self, other: &Bill) {
        for (currency, amount) in &other.amounts {
            *self.amounts.entry(currency.clone()).or_default() += amount;
        }
        self.unpriced += other.unpriced;
    }

    /// 写出来的（`$0.42 + 1.30 HKD`）：没有数的是 `None`。
    pub fn written(&self) -> Option<String> {
        super::money::amounts(&ordered(&self.amounts))
    }
}

/// 一次请求花了多少、什么币种：没有价格、算不出的是 `None`。
pub fn charge(price: Option<&Price>, u: &Usage) -> Option<(String, f64)> {
    let price = price?;
    Some((price.currency.clone(), price.charge(u)?))
}

/// 一种币一项，美元在前，别的照币种排（旧 `models/price.rs` 的 `ordered`）。
pub fn ordered(amounts: &BTreeMap<String, f64>) -> Vec<(String, f64)> {
    let mut out: Vec<(String, f64)> = amounts.iter().map(|(c, a)| (c.clone(), *a)).collect();
    out.sort_by(|(a, _), (b, _)| (a != USD, a).cmp(&(b != USD, b)));
    out
}

/// 照 `供应商/模型` 取价格（同开连接时的 `models::facts`），取过的记着。
#[derive(Debug)]
pub struct Prices {
    paths: Paths,
    /// 配置：头一次要时读（读不到的是 `None`）。
    doc: Option<Option<crate::toml::Doc>>,
    known: Vec<(String, Option<Price>)>,
}

impl Prices {
    pub fn new(paths: Paths) -> Prices {
        Prices {
            paths,
            doc: None,
            known: Vec::new(),
        }
    }

    /// 已经知道的一个（在用的连接的）：不再照配置取。
    pub fn known(mut self, label: &str, price: Option<Price>) -> Prices {
        self.known.push((label.to_owned(), price));
        self
    }

    /// `label`（`供应商/模型`）这时的价格：配置里没有这一家了的没有。
    pub fn of(&mut self, label: &str) -> Option<&Price> {
        let at = match self.known.iter().position(|(l, _)| l == label) {
            Some(at) => at,
            None => {
                let paths = &self.paths;
                let doc = self
                    .doc
                    .get_or_insert_with(|| crate::setup::config(paths).ok().flatten());
                let price = doc.as_ref().and_then(|doc| {
                    let model = crate::setup::resolve(paths, doc, label).ok()?;
                    crate::models::facts(&paths.cache, &model).price
                });
                self.known.push((label.to_owned(), price));
                self.known.len() - 1
            }
        };
        self.known[at].1.as_ref()
    }
}

/// 读日志 `log` 从第 `from` 行起：花了钱的每一条（`assistant`、`spent`）交给 `on`（`count` 的才交），交回派出去的子代理的会话编号。
pub fn scan(log: &Log, from: usize, count: bool, on: &mut dyn FnMut(&Record)) -> Vec<String> {
    let mut found = Vec::new();
    let mut buf = Vec::new();
    for i in from..log.len() {
        if log.read(i, &mut buf).is_err() {
            continue;
        }
        let paid = buf.starts_with(br#"{"k":"assistant""#) || buf.starts_with(br#"{"k":"spent""#);
        // 派出去的子代理：原生派的记在工具结果上，`litemiyu tool agent` 派的记在内层调用那一条上（CT-3）。
        let tool = buf.starts_with(br#"{"k":"tool""#) || buf.starts_with(br#"{"k":"inner""#);
        if !(tool || (count && paid)) {
            continue;
        }
        let Ok(rec) = Record::parse(&buf, true) else {
            continue;
        };
        match rec.kind {
            Kind::Assistant | Kind::Spent => on(&rec),
            Kind::Tool | Kind::Inner => {
                let started = rec.said.iter().filter(|s| s.key == "agent/started");
                found.extend(started.flat_map(|s| {
                    s.fields
                        .iter()
                        .filter(|(k, _)| k == "session")
                        .map(|(_, v)| v.clone())
                }));
            }
            _ => {}
        }
        if buf.capacity() > 256 * 1024 {
            buf = Vec::new();
        }
    }
    found
}

/// 日志 `log` 派过的子代理（连孙代理）：每一个的日志照 [`scan`] 读，花了钱的每一条交给 `on`。一个都没找到的交回假。
pub fn agents(data: &Path, log: &Log, on: &mut dyn FnMut(&Record)) -> bool {
    let queue = scan(log, 0, false, &mut |_| {});
    descend(data, queue, on)
}

/// 从 `queue` 里的子会话起一层层往下找（[`agents`]）。
fn descend(data: &Path, mut queue: Vec<String>, on: &mut dyn FnMut(&Record)) -> bool {
    let mut seen: Vec<String> = Vec::new();
    while let Some(id) = queue.pop() {
        if seen.len() >= MOST || seen.contains(&id) {
            continue;
        }
        let Ok(child) = store::peek(data, &id) else {
            continue;
        };
        seen.push(id);
        queue.extend(scan(&child, child.base(), true, on));
    }
    !seen.is_empty()
}

/// 会话（日志 `log`，从头读）连同它派的子代理一共花了多少（`session_usage` 照它写）。
pub fn tree(data: &Path, log: &Log, prices: &mut Prices) -> Bill {
    let mut bill = Bill::default();
    let mut on = |rec: &Record| bill.add(prices.of(&rec.model), &rec.usage);
    let kids = scan(log, 0, true, &mut on);
    descend(data, kids, &mut on);
    bill
}

/// 会话 `s`（连接 `conn`）连同它派的子代理一共花了多少（[`tree`]，在用的模型照连接的价）：`session_usage`、ACP 的
/// `usage_update`（SU-3）照它，和底栏同一个数。
pub fn session(s: &store::Session, conn: &crate::turn::Conn) -> Bill {
    let paths = conn.paths();
    let mut prices = Prices::new(paths.clone()).known(&conn.label, conn.price.clone());
    tree(&paths.data, s.log(), &mut prices)
}

/// 记下不进对话的一次请求花掉的（[`crate::record::spent`]）：没报用量的不记，写不进去的不管（只少算这一笔）。
pub(crate) fn note(s: &store::Session, u: &Usage, model: &str) {
    if *u != Usage::default() {
        let _ = s.append(&crate::record::spent(u, model));
    }
}

#[cfg(test)]
#[path = "bill_tests.rs"]
mod tests;
