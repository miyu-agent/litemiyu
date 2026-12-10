//! 第 3、4 层在取目录的那一遍里怎么留候选（2026-12-01 帮手一百一十八）：不把同名的整串留着，只留几样能边读边更新的，
//! 读完照它们挑，结果和旧的「整串留着、最后 `pick`」一字不差。
//!
//! 旧的挑法（litemiyu `models/matching.rs`）：候选去重（同一家同一个名字留后写的），排成（供应商，模型）的字节序，然后
//! ① 认出的那一家有的取它（这一条由调的一方照认出那一家的资料做，见 `take.rs`）；② 照排好的先后，每条照它的家族查原厂表，
//! 第一个「候选里有这一家」的原厂取它在候选里排最前的那一条；③ 都没有的取排第一的，价格不借。
//!
//! ② 只看得到每一行原厂表最前的那一条：同一行的候选查到的编号一样，所以照「每一行最小的键」排行、从前往后找第一个「行里有
//! 编号在候选里出现过」的行就是旧的遍历先后；取到的编号在候选里排最前的那一条就是那一家模型名最小的那一条。所以只要留：
//! 原厂的编号里哪几家出现过（[`List::present`]）、每一行最小的键（[`List::row_min`]）、每个原厂编号名字最小的那一条
//! （[`List::vendor_best`]）、整串最小的那一条（[`List::first`]）。去重靠调的一方：同一家的候选在一家读完时才交进来，先在家里
//! 去过重；同一个编号的第二段整段跳过。

use std::rc::Rc;

use super::Info;
use super::matching::{Hit, Vendors};

/// 一个候选：目录里的一条，连同它那一家的包名、地址。
#[derive(Debug)]
pub(super) struct Cand {
    pub provider: String,
    pub model: String,
    pub info: Info,
    pub npm: String,
    pub api: String,
}

impl Cand {
    pub(super) fn hit(&self, layer: u8, price: bool) -> Hit {
        Hit {
            provider: self.provider.clone(),
            model: self.model.clone(),
            layer,
            price,
            info: self.info.clone(),
            npm: self.npm.clone(),
            api: self.api.clone(),
        }
    }

    fn key(&self) -> (&str, &str) {
        (&self.provider, &self.model)
    }
}

/// 原厂表摊平：每个原厂编号一个位置（[`List::present`] 的位、[`List::vendor_best`] 的下标），每一行列着它的几个编号的位置。
pub(super) struct Table {
    pub vendors: Vendors,
    ids: Vec<String>,
    rows: Vec<Vec<usize>>,
}

impl Table {
    pub(super) fn new(vendors: Vendors) -> Table {
        let mut ids: Vec<String> = Vec::new();
        let mut rows = Vec::new();
        for (_, row) in &vendors.0 {
            let mut at = Vec::new();
            for id in row {
                let index = ids.iter().position(|known| known == id).unwrap_or_else(|| {
                    ids.push(id.clone());
                    ids.len() - 1
                });
                at.push(index);
            }
            rows.push(at);
        }
        Table { vendors, ids, rows }
    }

    fn vendor(&self, provider: &str) -> Option<usize> {
        self.ids.iter().position(|id| id == provider)
    }
}

/// 同名的、或者同一层前缀的候选，挑一条要的几样。
#[derive(Default)]
pub(super) struct List {
    /// 原厂编号里哪几家有候选（第几位是 [`Table`] 里第几个编号）。
    present: Vec<bool>,
    /// 原厂表每一行：家族落在这一行的候选里最小的键。
    row_min: Vec<Option<(String, String)>>,
    /// 每个原厂编号：它的候选里模型名最小的那一条。
    vendor_best: Vec<Option<Rc<Cand>>>,
    /// 整串最小的那一条。
    first: Option<Rc<Cand>>,
}

impl List {
    pub(super) fn is_empty(&self) -> bool {
        self.first.is_none()
    }

    /// 来一条候选（同一家同一个名字只来一次）。
    pub(super) fn add(&mut self, table: &Table, cand: &Rc<Cand>) {
        if self.present.is_empty() {
            self.present = vec![false; table.ids.len()];
            self.vendor_best = vec![None; table.ids.len()];
            self.row_min = vec![None; table.rows.len()];
        }
        if let Some(v) = table.vendor(&cand.provider) {
            self.present[v] = true;
            if self.vendor_best[v]
                .as_ref()
                .is_none_or(|best| cand.model < best.model)
            {
                self.vendor_best[v] = Some(Rc::clone(cand));
            }
        }
        if let Some(row) = table.vendors.row(cand.info.family.as_deref(), &cand.model)
            && self.row_min[row]
                .as_ref()
                .is_none_or(|(p, m)| cand.key() < (p.as_str(), m.as_str()))
        {
            self.row_min[row] = Some((cand.provider.clone(), cand.model.clone()));
        }
        if self
            .first
            .as_ref()
            .is_none_or(|first| cand.key() < first.key())
        {
            self.first = Some(Rc::clone(cand));
        }
    }

    /// 照 ② ③ 挑（① 由调的一方先看）。没有候选的没有。
    pub(super) fn pick(&self, table: &Table, layer: u8) -> Option<Hit> {
        let first = self.first.as_ref()?;
        let mut rows: Vec<(&(String, String), usize)> = self
            .row_min
            .iter()
            .enumerate()
            .filter_map(|(row, min)| min.as_ref().map(|min| (min, row)))
            .collect();
        rows.sort();
        for (_, row) in rows {
            for &v in &table.rows[row] {
                if self.present[v]
                    && let Some(best) = &self.vendor_best[v]
                {
                    return Some(best.hit(layer, true));
                }
            }
        }
        Some(first.hit(layer, false))
    }
}

/// 一个要答的模型名：同名的一份、最长前缀那一层的一份。
pub(super) struct Named {
    pub prefixes: Vec<String>,
    pub named: List,
    pub prefixed: List,
    /// 前缀那一份留的是第几段（`prefixes` 的下标）；还没有候选的是 `usize::MAX`。
    pub level: usize,
}

impl Named {
    pub(super) fn new(model: &str) -> Named {
        let normalized = super::matching::normalize(model);
        Named {
            prefixes: super::matching::prefixes(&normalized)
                .into_iter()
                .map(str::to_owned)
                .collect(),
            named: List::default(),
            prefixed: List::default(),
            level: usize::MAX,
        }
    }

    /// 一条规整以后正好是第 `at` 段前缀的候选：更长的来了，短的那一份整个扔掉重来。
    pub(super) fn add_prefixed(&mut self, table: &Table, at: usize, cand: &Rc<Cand>) {
        if at < self.level {
            self.level = at;
            self.prefixed = List::default();
        }
        if at == self.level {
            self.prefixed.add(table, cand);
        }
    }
}
