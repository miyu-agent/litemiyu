//! 读盘上那几样（2026-12-01 帮手一百一十八）：`meta` 的代、每一家的清单、认出的那几家的模型资料、第 1、3、4 层的答案。每个文件
//! 的头一行对不上这一代的当没有（断电留下的空文件、半截的文件，下次用到再取）。一家的资料一行一个模型，查的时候只比名字，
//! 对上的那一行才解析 JSON。
//!
//! `/model` 列几百行时每一行都要查一次：[`reading`] 包着的那一段里同一处缓存只读一遍（读来的放在这条线程上，出了那一段就放掉）。

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::format::{self, header_ok, info_from, quoted};
use super::matching::{self, Asked as Asking, Hit, How};
use super::{Info, Query, meta};

/// 清单文件的种类名（头一行的头一个词）。
pub(super) const LIST: &str = "lm2-catalog-providers";
/// 一家的资料。
pub(super) const BLOCK: &str = "lm2-catalog-provider";
/// 答案。
pub(super) const ANSWERS: &str = "lm2-catalog-answers";

/// 目录里的一家（清单里的一行）：编号、包名、地址、显示名、放 key 的环境变量、几个模型。没写的是空的。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Row {
    pub id: String,
    pub npm: String,
    pub api: String,
    pub name: String,
    pub env: Vec<String>,
    pub count: usize,
}

impl Row {
    pub(super) fn line(&self) -> String {
        format!(
            "{}\t{}\t{}\t{}\t{}\t{}\n",
            self.id,
            self.npm,
            self.api,
            self.name,
            self.env.join(","),
            self.count
        )
    }

    fn parse(line: &str) -> Option<Row> {
        let mut f = line.split('\t');
        let mut next = || f.next();
        let (id, npm, api, name, env, count) =
            (next()?, next()?, next()?, next()?, next()?, next()?);
        Some(Row {
            id: id.to_owned(),
            npm: npm.to_owned(),
            api: api.to_owned(),
            name: name.to_owned(),
            env: env
                .split(',')
                .filter(|e| !e.is_empty())
                .map(str::to_owned)
                .collect(),
            count: count.parse().ok()?,
        })
    }

    /// 规整过的地址（没写的是空的）。
    pub(super) fn address(&self) -> String {
        if self.api.is_empty() {
            String::new()
        } else {
            matching::address(&self.api)
        }
    }
}

/// 一家的资料文件的名字：编号里不是字母、数字、`-`、`.` 的换成 `_`（太长的截短），后面接上编号的散列（换过字的不撞）。
pub fn block_file(provider: &str) -> String {
    let mut safe: String = provider
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    safe.truncate(100);
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in provider.bytes() {
        hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("catalog-p-{safe}-{:08x}.tsv", hash & 0xffff_ffff)
}

/// 读来的一家的资料：包名、地址，每个模型一行（名字、规整过的名字、资料的 JSON）。
pub(super) struct Block {
    pub npm: String,
    pub api: String,
    lines: Vec<(String, String, String)>,
}

impl Block {
    fn parse(text: &str, generation: u64, provider: &str) -> Option<Block> {
        let mut lines = text.split_terminator('\n');
        if !header_ok(lines.next()?, BLOCK, generation, Some(provider)) {
            return None;
        }
        let head = lines.next()?.strip_prefix("B\t")?;
        let (npm, api) = head.split_once('\t')?;
        let mut models = Vec::new();
        for line in lines {
            let rest = line.strip_prefix("M\t")?;
            let mut f = rest.splitn(3, '\t');
            let (name, normal, json) = (f.next()?, f.next()?, f.next()?);
            models.push((name.to_owned(), normal.to_owned(), json.to_owned()));
        }
        // 最后一行写到一半断了的（没有换行）当整个没有。
        text.ends_with('\n').then_some(Block {
            npm: npm.to_owned(),
            api: api.to_owned(),
            lines: models,
        })
    }

    /// 模型名、规整过的名字，照写的先后。
    pub(super) fn names(&self) -> impl Iterator<Item = (&str, &str)> {
        self.lines.iter().map(|(n, m, _)| (n.as_str(), m.as_str()))
    }

    /// 第 `at` 个模型的资料（写的原样，不补包名、地址）。
    pub(super) fn info(&self, at: usize) -> Option<Info> {
        info_from(&self.lines.get(at)?.2)
    }
}

/// 读来的盘上那几样（一代）。
pub(super) struct Local {
    dir: PathBuf,
    pub generation: u64,
    pub rows: Vec<Row>,
    /// 每一家规整过的地址（认一家时比）。
    addresses: Vec<String>,
    blocks: RefCell<HashMap<String, Option<Rc<Block>>>>,
    /// 查过的（[`reading`] 包着的那一段里同一个查询再来照它）。
    looked: RefCell<HashMap<String, Status>>,
    answers: RefCell<Option<Rc<HashMap<String, String>>>>,
}

/// 查一个模型的结果。
#[derive(Debug, Clone, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "查完就交出去、马上拆开用的一个值，同 `lookup` 交的 `Option<Info>` 一样大，装箱多一次分配"
)]
pub enum Status {
    /// 本地的资料答得了：查到的（`None` 是目录里没有）。
    Known(Option<Info>),
    /// 本地没有答这个的资料：要去取。
    Missing,
}

impl Local {
    /// 读 `dir`（`<缓存>/models`）：没有 `meta`、清单对不上这一代的没有。
    pub(super) fn open(dir: &Path) -> Option<Local> {
        let meta = meta::Meta::read(dir)?;
        let text = std::fs::read_to_string(dir.join(super::PROVIDERS)).ok()?;
        let mut lines = text.split_terminator('\n');
        if !header_ok(lines.next()?, LIST, meta.generation, None) || !text.ends_with('\n') {
            return None;
        }
        let rows = lines.map(Row::parse).collect::<Option<Vec<Row>>>()?;
        (!rows.is_empty()).then(|| Local {
            dir: dir.to_path_buf(),
            generation: meta.generation,
            addresses: rows.iter().map(Row::address).collect(),
            rows,
            blocks: RefCell::default(),
            looked: RefCell::default(),
            answers: RefCell::default(),
        })
    }

    /// 认一家（同 [`matching::recognize`]）：交回清单里的那一行和怎么认出来的。
    pub(super) fn recognize(
        &self,
        id: &str,
        base_url: Option<&str>,
        written: Option<&str>,
    ) -> Option<(&Row, How)> {
        let asked = Asking::new(id, base_url, written);
        let (at, how) = matching::recognize(
            self.rows
                .iter()
                .zip(&self.addresses)
                .map(|(r, a)| (r.id.as_str(), a.as_str())),
            &asked,
        )?;
        Some((&self.rows[at], how))
    }

    /// 目录里 `provider` 那一家的资料：没落盘的（不是配置里认出的那几家）、对不上这一代的没有。
    pub(super) fn block(&self, provider: &str) -> Option<Rc<Block>> {
        if let Some(known) = self.blocks.borrow().get(provider) {
            return known.clone();
        }
        let block = std::fs::read_to_string(self.dir.join(block_file(provider)))
            .ok()
            .and_then(|text| Block::parse(&text, self.generation, provider))
            .map(Rc::new);
        self.blocks
            .borrow_mut()
            .insert(provider.to_owned(), block.clone());
        block
    }

    /// 答案文件里键是 `key` 的那一条（见 [`answer_key`]）的值，原样的 JSON；没有这一条的没有。
    fn answer(&self, key: &str) -> Option<String> {
        if self.answers.borrow().is_none() {
            let mut map = HashMap::new();
            if let Ok(text) = std::fs::read_to_string(self.dir.join(super::ANSWERS_FILE)) {
                let mut lines = text.split_terminator('\n');
                let fresh = lines
                    .next()
                    .is_some_and(|l| header_ok(l, ANSWERS, self.generation, None))
                    && text.ends_with('\n');
                if fresh {
                    for line in lines {
                        if let Some((k, v)) = line.rsplit_once('\t') {
                            map.insert(k.to_owned(), v.to_owned());
                        }
                    }
                }
            }
            *self.answers.borrow_mut() = Some(Rc::new(map));
        }
        self.answers.borrow().as_ref()?.get(key).cloned()
    }

    /// 查一个模型（四层）：查过的照查过的。
    pub(super) fn lookup(&self, q: &Query<'_>) -> Status {
        let key = format!(
            "{}\0{}\0{:?}\0{:?}\0{:?}",
            q.provider, q.model, q.provider_catalog, q.model_catalog, q.base_url
        );
        if let Some(known) = self.looked.borrow().get(&key) {
            return known.clone();
        }
        let found = self.look(q);
        self.looked.borrow_mut().insert(key, found.clone());
        found
    }

    fn look(&self, q: &Query<'_>) -> Status {
        if let Some(written) = q.model_catalog {
            return match self.answer(&answer_key("1", "", written)) {
                Some(value) => known(&value),
                None => Status::Missing,
            };
        }
        let recognized = self.recognize(q.provider, q.base_url, q.provider_catalog);
        if let Some((row, _)) = recognized {
            let Some(block) = self.block(&row.id) else {
                return Status::Missing;
            };
            if let Some(at) = matching::second(block.names(), q.model) {
                let Some(info) = block.info(at) else {
                    return Status::Missing;
                };
                let hit = Hit {
                    provider: row.id.clone(),
                    model: block.lines[at].0.clone(),
                    layer: 2,
                    price: true,
                    info,
                    npm: block.npm.clone(),
                    api: block.api.clone(),
                };
                return Status::Known(Some(hit.into_info()));
            }
        }
        let r = recognized.map_or("", |(row, _)| row.id.as_str());
        match self.answer(&answer_key("3", r, q.model)) {
            Some(value) => known(&value),
            None => Status::Missing,
        }
    }
}

/// 答案的键：种类（`1` 手写指定、`3` 第三四层）、认出的那一家（第三四层；认不出的是空的）、模型名（手写指定的是写的那一串），
/// 后两样写成 JSON 的字符串，中间是制表符。
pub(super) fn answer_key(kind: &str, recognized: &str, model: &str) -> String {
    format!("{kind}\t{}\t{}", quoted(recognized), quoted(model))
}

/// 答案的值：`null` 是目录里没有；别的是对上的那一条。
fn known(value: &str) -> Status {
    if value == "null" {
        return Status::Known(None);
    }
    match super::store::read_hit(value) {
        Some(hit) => Status::Known(Some(hit.into_info())),
        None => Status::Missing,
    }
}

thread_local! {
    /// [`reading`] 包着的那一段里读来的：缓存那一处、读来的。
    static HELD: RefCell<Option<(PathBuf, Option<Rc<Local>>)>> = const { RefCell::new(None) };
}

/// 包着 `f` 的这一段里，同一处缓存（`cache`，`<缓存>`）只读一遍（`/model` 列几百行时用）。
pub fn reading<T>(cache: &Path, f: impl FnOnce() -> T) -> T {
    let dir = super::dir(cache);
    let outer = HELD.with(|held| held.borrow_mut().replace((dir.clone(), None)));
    let out = f();
    HELD.with(|held| *held.borrow_mut() = outer);
    out
}

/// 读 `cache` 那一处：[`reading`] 包着的照它手上的，不然现读。
pub(super) fn with<T>(cache: &Path, f: impl FnOnce(Option<&Local>) -> T) -> T {
    // 没人看着的应急模式（`ask --rescue`）不读模型目录，照没有目录办。
    if crate::rescue::on() && !crate::rescue::attended() {
        return f(None);
    }
    let dir = super::dir(cache);
    let held = HELD.with(|held| {
        let mut held = held.borrow_mut();
        match held.as_mut() {
            Some((at, local)) if *at == dir => {
                if local.is_none() {
                    *local = Local::open(&dir).map(Rc::new);
                }
                Some(local.clone())
            }
            _ => None,
        }
    });
    match held {
        Some(local) => f(local.as_deref()),
        None => f(Local::open(&dir).as_ref()),
    }
}

/// 照格式写一行清单（[`format::header`] 的头另写）。
pub(super) fn list_header(generation: u64) -> String {
    format::header(LIST, generation, None)
}
