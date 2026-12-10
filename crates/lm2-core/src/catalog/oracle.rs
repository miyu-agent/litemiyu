//! 对拍用的旧做法（2026-12-01 帮手一百一十八）：2026-12-01 以前的整套（原文落盘、照原文建名字索引、每查一次扫一遍索引、按位置
//! 读原文那一条）原样留在测试里，和新的「一遍流式抽、答案落盘」比，结果要一字不差（`tests_oracle.rs`）。
//!
//! 只有一处是有意的不同（协调人 2026-12-01 定）：顶层同一个供应商编号写了两遍的，新的整段跳过第二段，旧的有的地方取前一段、有的
//! 地方两段都算。对拍的语料里没有这一种。

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::PathBuf;

use lm2_json::Reader;

use super::vendors::{Recognized, Vendor};
use super::{Info, Matched, Query, entry};

mod index;
mod matching;

/// 一份目录的旧做法：原文和照它建的索引放在 `target/lm2-test/catalog-oracle/<名字>/`。
pub(super) struct Old {
    source: PathBuf,
    index: PathBuf,
}

impl Old {
    /// 原文 `text` 读不懂、一家都没有的没有（同旧的「没有目录」）。
    pub(super) fn new(name: &str, text: &str) -> Option<Old> {
        let dir = PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/lm2-test/catalog-oracle"
        ))
        .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("建得了");
        let source = dir.join("models-dev.json");
        let index = dir.join("models-dev.index");
        std::fs::write(&source, text).expect("写得进");
        let mut src = BufReader::new(File::open(&source).expect("打得开"));
        let mut out = std::io::BufWriter::new(File::create(&index).expect("建得了"));
        let mut failed = None;
        let built = index::build(&mut Reader::new(&mut src), &mut out, &mut failed);
        drop(out);
        matches!(built, Ok(n) if n > 0).then_some(Old { source, index })
    }

    /// 旧的 `lookup`（不带小文件）。
    pub(super) fn lookup(&self, q: &Query<'_>) -> Option<Info> {
        let recognized =
            matching::recognize(&self.index, q.provider, q.base_url, q.provider_catalog).ok()?;
        let found = matching::find(
            &self.index,
            &matching::Vendors::shipped(),
            recognized.as_ref().map(|r| r.provider.as_str()),
            q.model,
            q.model_catalog,
        )
        .ok()?;
        let matching::Found::Matched(hit) = found else {
            return None;
        };
        let mut info = self.extract(hit.start, hit.len)?;
        info.npm = info.npm.or(Some(hit.npm).filter(|s| !s.is_empty()));
        info.api = Some(hit.api).filter(|s| !s.is_empty());
        if !hit.price {
            info.price = None;
        }
        info.matched = Matched {
            provider: hit.provider,
            model: hit.model,
            layer: hit.layer,
            price: hit.price,
        };
        Some(info)
    }

    fn extract(&self, start: u64, len: u64) -> Option<Info> {
        let mut file = File::open(&self.source).ok()?;
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut src = BufReader::with_capacity(4 * 1024, file.take(len));
        let mut r = Reader::new(&mut src);
        let info = entry::model(&mut r, false).ok()??;
        r.finish().ok()?;
        Some(info)
    }

    /// 旧的 `provider_models`。
    pub(super) fn provider_models(&self, q: &Query<'_>) -> Vec<String> {
        matching::recognize(&self.index, q.provider, q.base_url, q.provider_catalog)
            .ok()
            .flatten()
            .and_then(|found| matching::listed(&self.index, &found.provider).ok())
            .unwrap_or_default()
    }

    /// 旧的 `recognize`。
    pub(super) fn recognize(
        &self,
        id: &str,
        base_url: Option<&str>,
        written: Option<&str>,
    ) -> Option<Recognized> {
        let found = matching::recognize(&self.index, id, base_url, written).ok()??;
        let some = |s: &str| (!s.is_empty()).then(|| s.to_owned());
        Some(Recognized {
            provider: found.provider,
            npm: some(&found.npm),
            api: some(&found.api),
        })
    }

    /// 旧的 `vendors`。
    pub(super) fn vendors(&self) -> Vec<Vendor> {
        let out: std::cell::RefCell<Vec<Vendor>> = std::cell::RefCell::default();
        let some = |s: &str| (!s.is_empty()).then(|| s.to_owned());
        index::scan(
            &self.index,
            &mut |p| {
                out.borrow_mut().push(Vendor {
                    id: p.id.to_owned(),
                    name: some(p.name),
                    npm: some(p.npm),
                    api: some(p.api),
                    env: p
                        .env
                        .split(',')
                        .filter(|n| !n.is_empty())
                        .map(str::to_owned)
                        .collect(),
                    models: 0,
                });
            },
            &mut |_| {
                if let Some(last) = out.borrow_mut().last_mut() {
                    last.models += 1;
                }
            },
        )
        .expect("读得了");
        let mut out = out.into_inner();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out.dedup_by(|a, b| a.id == b.id);
        out
    }

    /// 旧的 `models_of`。
    pub(super) fn models_of(&self, provider: &str) -> Vec<(String, Info)> {
        let mut spots: Vec<(String, u64, u64)> = Vec::new();
        index::scan(&self.index, &mut |_| {}, &mut |m| {
            if m.provider == provider {
                spots.push((m.name.to_owned(), m.start, m.len));
            }
        })
        .expect("读得了");
        let mut models: Vec<(String, Info)> = spots
            .into_iter()
            .filter_map(|(name, start, len)| Some((name, self.extract(start, len)?)))
            .collect();
        models.sort_by(|a, b| {
            b.1.release_date
                .cmp(&a.1.release_date)
                .then_with(|| a.0.cmp(&b.0))
        });
        models.dedup_by(|a, b| a.0 == b.0);
        models
    }

    /// 索引里的供应商（照写的先后）、模型（供应商，名字，照写的先后）。
    pub(super) fn indexed(&self) -> (Vec<String>, Vec<(String, String)>) {
        let (mut providers, mut models) = (Vec::new(), Vec::new());
        index::scan(
            &self.index,
            &mut |p| providers.push(p.id.to_owned()),
            &mut |m| models.push((m.provider.to_owned(), m.name.to_owned())),
        )
        .expect("读得了");
        (providers, models)
    }
}
