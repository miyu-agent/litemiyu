//! 取目录的那一遍（2026-12-01 帮手一百一十八）：解压以后的正文交给流式读法，一家一家地读（一次只拿着一家），同时抽出：
//!
//! - 每一家一行的清单（坏了的一家、编号带控制字符的跳过，同旧的名字索引；同一个编号写了第二遍的整段跳过，第一段算）；
//! - 配好的每一家（[`Want::providers`]）的四种认法各留编号最小的那一家，整家拿着；读完照先后定认出的那一家，它的资料落盘；
//! - 手写指定的（`cp/cm`）：`cp` 那一家里名字是 `cm` 的（后写的算）；
//! - 第 3、4 层：每个要答的模型名一份 [`Named`]（`pick.rs`），候选一来就更新；
//! - 只在内存里要的几家（[`Want::extra`]）。
//!
//! 读完以后每个要答的模型：手写指定的照第 1 层答；不然在认出的那一家里照第 2 层找，找到了不用记（查的时候照落盘的资料再找一遍）；
//! 找不到的照第 3、4 层挑，记成答案。

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use lm2_json::{Error, Reader, Token};

use super::Info;
use super::entry::{clean, controlled, model, text, texts};
use super::local::Row;
use super::matching::{self, Hit, Vendors};
use super::pick::{Cand, Named, Table};
use super::store::Answer;
use super::want::Want;

/// 读来的一家：编号、包名、地址（没写的是空的）、模型（名字、资料，照目录的先后，同一个名字写了几遍的都在）。可能整家留着的
/// （[`Ctx::may_hold`]）是全部模型；别的只有候选。
pub(super) struct Block {
    pub id: String,
    pub npm: String,
    pub api: String,
    pub models: Vec<(String, Info)>,
}

/// 那一遍抽出来的。
pub(super) struct Taken {
    pub rows: Vec<Row>,
    /// 要落盘的几家：配好的几家认出的那几家。
    pub blocks: Vec<Rc<Block>>,
    pub answers: Vec<Answer>,
    /// 只在内存里要的几家：编号、模型（`models_of` 的排法）。
    pub extra: Vec<(String, Vec<(String, Info)>)>,
}

/// 读一整份目录。最外层不是对象、不是合法的 JSON 的交回错；一家都没有的交回空的清单（调的一方当不是目录）。
pub(super) fn pass(r: &mut Reader<'_>, want: &Want) -> Result<Taken, Error> {
    if r.peek()? != Some(Token::BeginObject) {
        return Err(Error::Type {
            at: r.offset(),
            wanted: "一张「编号 → 供应商」的表",
        });
    }
    let table = Table::new(Vendors::shipped());
    let asked: Vec<matching::Asked<'_>> = want
        .providers
        .iter()
        .map(|p| matching::Asked::new(&p.provider, p.base_url.as_deref(), p.catalog.as_deref()))
        .collect();
    let mut slots: Vec<[Option<Rc<Block>>; 4]> = vec![Default::default(); asked.len()];
    // 手写指定：写的那一串 → 对上的。
    let mut chosen: HashMap<&str, Option<Rc<Cand>>> = HashMap::new();
    let mut named: Vec<Named> = Vec::new();
    let mut exact: HashMap<&str, usize> = HashMap::new();
    let mut by_prefix: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
    for m in &want.models {
        if let Some(w) = &m.model_catalog {
            chosen.insert(w, None);
        } else if !exact.contains_key(m.model.as_str()) {
            exact.insert(&m.model, named.len());
            let state = Named::new(&m.model);
            for (at, prefix) in state.prefixes.iter().enumerate() {
                by_prefix
                    .entry(prefix.clone())
                    .or_default()
                    .push((named.len(), at));
            }
            named.push(state);
        }
    }
    let mut rows: Vec<Row> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut extra: Vec<(String, Option<Rc<Block>>)> =
        want.extra.iter().map(|id| (id.clone(), None)).collect();
    r.object(&mut |id, r| {
        if controlled(id) || seen.contains(id) || r.peek()? != Some(Token::BeginObject) {
            return r.skip();
        }
        let ctx = Ctx {
            asked: &asked,
            exact: &exact,
            by_prefix: &by_prefix,
            chosen: &chosen,
            extra: &want.extra,
        };
        let Some(block) = read_block(id, r, &mut rows, &ctx)? else {
            return Ok(());
        };
        seen.insert(id.to_owned());
        let block = Rc::new(block);
        let address = rows.last().map(Row::address).unwrap_or_default();
        for (asked, slot) in asked.iter().zip(&mut slots) {
            for (kept, hit) in slot.iter_mut().zip(asked.slots(id, &address)) {
                if hit && kept.as_ref().is_none_or(|k| block.id < k.id) {
                    *kept = Some(Rc::clone(&block));
                }
            }
        }
        if let Some((_, kept)) = extra.iter_mut().find(|(want, _)| want == id) {
            *kept = Some(Rc::clone(&block));
        }
        feed(&block, &table, &mut chosen, &exact, &by_prefix, &mut named);
        Ok(())
    })?;
    r.finish()?;
    let recognized: Vec<Option<Rc<Block>>> = slots
        .into_iter()
        .map(|s| s.into_iter().flatten().next())
        .collect();
    let mut answers = Vec::new();
    let mut done: HashSet<(&'static str, String, String)> = HashSet::new();
    for m in &want.models {
        if let Some(w) = &m.model_catalog {
            if done.insert(("1", String::new(), w.clone())) {
                let hit = chosen
                    .get(w.as_str())
                    .cloned()
                    .flatten()
                    .map(|c| c.hit(1, true));
                answers.push(Answer {
                    kind: "1",
                    recognized: String::new(),
                    model: w.clone(),
                    hit,
                });
            }
            continue;
        }
        let asking = m.asking();
        let block = want
            .providers
            .iter()
            .position(|p| *p == asking)
            .and_then(|at| recognized[at].clone());
        if let Some(block) = &block
            && matching::second(
                norms(block).iter().map(|(n, m)| (n.as_str(), m.as_str())),
                &m.model,
            )
            .is_some()
        {
            continue;
        }
        let r = block.as_ref().map(|b| b.id.clone()).unwrap_or_default();
        if !done.insert(("3", r.clone(), m.model.clone())) {
            continue;
        }
        let state = &named[exact[m.model.as_str()]];
        let hit = if !state.named.is_empty() {
            state.named.pick(&table, 3)
        } else if !state.prefixed.is_empty() {
            block
                .as_ref()
                .and_then(|b| own(b, &state.prefixes[state.level]))
                .or_else(|| state.prefixed.pick(&table, 4))
        } else {
            None
        };
        answers.push(Answer {
            kind: "3",
            recognized: r,
            model: m.model.clone(),
            hit,
        });
    }
    let mut blocks: Vec<Rc<Block>> = recognized.into_iter().flatten().collect();
    blocks.sort_by(|a, b| a.id.cmp(&b.id));
    blocks.dedup_by(|a, b| a.id == b.id);
    let extra = extra
        .into_iter()
        .map(|(id, block)| (id, block.map(|b| sorted(&b.models)).unwrap_or_default()))
        .collect();
    Ok(Taken {
        rows,
        blocks,
        answers,
        extra,
    })
}

/// 读一家时要知道的：哪几家可能要整家留着（认法的槽）、哪些名字是候选。
struct Ctx<'a, 'w> {
    asked: &'a [matching::Asked<'w>],
    exact: &'a HashMap<&'w str, usize>,
    by_prefix: &'a HashMap<String, Vec<(usize, usize)>>,
    chosen: &'a HashMap<&'w str, Option<Rc<Cand>>>,
    extra: &'a [String],
}

impl Ctx<'_, '_> {
    /// 编号 `id`、到这儿为止读到的地址 `api` 的这一家可能整家留着：哪一种认法对得上，或者只在内存里要它。还没读到地址、又有
    /// 照地址认的，保守地当可能（真目录里地址都写在模型前面）。
    fn may_hold(&self, id: &str, api: Option<&str>) -> bool {
        if self.extra.iter().any(|e| e == id) {
            return true;
        }
        let address = api.map(matching::address).unwrap_or_default();
        self.asked.iter().any(|a| {
            let [config, same, similar, url] = a.slots(id, &address);
            config
                || same
                || similar
                || url
                || (api.is_none() && a.written.is_none() && a.at.is_some())
        })
    }

    /// 这一家的这个模型是哪个要答的模型的候选（一模一样、规整以后是它的前缀、手写指定的就是它）。
    fn candidate(&self, id: &str, name: &str) -> bool {
        self.exact.contains_key(name)
            || self.by_prefix.contains_key(&matching::normalize(name))
            || (!self.chosen.is_empty()
                && self.chosen.contains_key(format!("{id}/{name}").as_str()))
    }
}

/// 读一家（照旧的名字索引的读法：只读用得上的格，一家的格坏了整家跳过）。清单那一行在这里记。可能整家留着的每个模型都读成
/// 资料；别的只把候选读成资料，其余的只核对坏没坏（同旧的建索引，`entry::model` 的 `skim`），数个数。
fn read_block(
    id: &str,
    r: &mut Reader<'_>,
    rows: &mut Vec<Row>,
    ctx: &Ctx<'_, '_>,
) -> Result<Option<Block>, Error> {
    let bad = Cell::new(false);
    let (mut name, mut npm, mut api, mut env) = (None, None, None, None);
    let mut models: Vec<(String, Info)> = Vec::new();
    let mut count = 0;
    r.object(&mut |k, r| {
        match k {
            "name" => name = text(r, &bad)?.and_then(clean),
            "npm" => npm = text(r, &bad)?.and_then(clean),
            "api" => api = text(r, &bad)?.and_then(clean),
            "doc" => drop(text(r, &bad)?),
            "env" | "models" if r.peek()? == Some(Token::Null) => {
                bad.set(true);
                r.skip()?;
            }
            "env" => env = texts(r, &bad)?,
            "models" if r.peek()? != Some(Token::BeginObject) => {
                bad.set(true);
                r.skip()?;
            }
            "models" => {
                let all = ctx.may_hold(id, api.as_deref());
                r.object(&mut |name, r| {
                    if controlled(name) {
                        return r.skip();
                    }
                    let whole = all || ctx.candidate(id, name);
                    if let Some(info) = model(r, !whole)? {
                        count += 1;
                        if whole {
                            models.push((name.to_owned(), info));
                        }
                    }
                    Ok(())
                })?;
            }
            _ => r.skip()?,
        }
        Ok(())
    })?;
    if bad.get() {
        return Ok(None);
    }
    let env: Vec<String> = env
        .unwrap_or_default()
        .into_iter()
        .filter(|name| !name.is_empty() && !controlled(name) && !name.contains(','))
        .collect();
    let (npm, api) = (npm.unwrap_or_default(), api.unwrap_or_default());
    rows.push(Row {
        id: id.to_owned(),
        npm: npm.clone(),
        api: api.clone(),
        name: name.unwrap_or_default(),
        env,
        count,
    });
    Ok(Some(Block {
        id: id.to_owned(),
        npm,
        api,
        models,
    }))
}

/// 一家读完：它的模型交给手写指定的、第 3、4 层的。第 3、4 层先在家里去重（同一个名字留后写的）。
fn feed(
    block: &Block,
    table: &Table,
    chosen: &mut HashMap<&str, Option<Rc<Cand>>>,
    exact: &HashMap<&str, usize>,
    by_prefix: &HashMap<String, Vec<(usize, usize)>>,
    named: &mut [Named],
) {
    let cand = |name: &str, info: &Info| {
        Rc::new(Cand {
            provider: block.id.clone(),
            model: name.to_owned(),
            info: info.clone(),
            npm: block.npm.clone(),
            api: block.api.clone(),
        })
    };
    if !chosen.is_empty() {
        for (name, info) in &block.models {
            let written = format!("{}/{name}", block.id);
            // `cp/cm` 在第一个 `/` 处切开：编号里有 `/` 的对不上（同旧程序）。
            if !block.id.contains('/')
                && let Some(slot) = chosen.get_mut(written.as_str())
            {
                *slot = Some(cand(name, info));
            }
        }
    }
    let mut taken: HashSet<&str> = HashSet::new();
    for (name, info) in block.models.iter().rev() {
        if !taken.insert(name) {
            continue;
        }
        let hit_exact = exact.get(name.as_str()).copied();
        let normal = matching::normalize(name);
        let hit_prefix = by_prefix.get(&normal);
        if hit_exact.is_none() && hit_prefix.is_none() {
            continue;
        }
        let c = cand(name, info);
        if let Some(at) = hit_exact {
            named[at].named.add(table, &c);
        }
        for &(at, level) in hit_prefix.into_iter().flatten() {
            named[at].add_prefixed(table, level, &c);
        }
    }
}

/// 一家的模型名和规整过的名字。
fn norms(block: &Block) -> Vec<(String, String)> {
    block
        .models
        .iter()
        .map(|(n, _)| (n.clone(), matching::normalize(n)))
        .collect()
}

/// 第 4 层的 ①：认出的那一家里规整以后正好是 `prefix` 的，名字最小的（一样的取后写的）。
fn own(block: &Block, prefix: &str) -> Option<Hit> {
    let mut best: Option<&(String, Info)> = None;
    for entry in &block.models {
        if matching::normalize(&entry.0) == prefix && best.is_none_or(|b| entry.0 <= b.0) {
            best = Some(entry);
        }
    }
    best.map(|(name, info)| Hit {
        provider: block.id.clone(),
        model: name.clone(),
        layer: 4,
        price: true,
        info: info.clone(),
        npm: block.npm.clone(),
        api: block.api.clone(),
    })
}

/// 一家的模型照 `models_of` 排：新发布的在前，一样新的照名字，同名的只留一个。
pub(super) fn sorted(models: &[(String, Info)]) -> Vec<(String, Info)> {
    let mut out = models.to_vec();
    out.sort_by(|a, b| {
        b.1.release_date
            .cmp(&a.1.release_date)
            .then_with(|| a.0.cmp(&b.0))
    });
    out.dedup_by(|a, b| a.0 == b.0);
    out
}
