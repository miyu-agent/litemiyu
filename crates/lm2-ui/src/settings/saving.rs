//! 存配置（从 `settings/mod.rs` 拆出来，500 行的门禁）：存几项、先在内存里算好样子、排给写线程、收写完了的。

use crate::compat::config::Value;
use crate::compat::settings::{Edit, Settings as Service};

use super::texts::fill;
use super::{Settings, Tone, extras, writer};

impl Settings {
    /// 存几项：状态行先说「正在保存…」，写完照第 `item` 项什么时候生效说（没存成的说原因、值退回）。交回收没收下（不收的
    /// ——键不认得、值不对、文件读不懂——当场说原因）。
    #[optimize(size)]
    pub(crate) fn save(&mut self, edits: &[Edit], item: usize) -> bool {
        let applies = self.schema.items[item].item.applies.as_str();
        let said = self.texts.applies.get(applies).cloned().unwrap_or_default();
        match self.save_edits(edits.to_vec(), None, writer::After::Say(said)) {
            Ok(()) => true,
            Err(why) => {
                self.status = Some((fill(&self.texts.failed, &[("why", &why)]), Tone::Bad));
                false
            }
        }
    }

    /// 引擎、系统的原话（存不成、读不了的为什么）换成句子（LM-39，`human/why.rs`）；认不出的照原话。
    #[optimize(size)]
    pub(crate) fn why(&self, raw: &str) -> String {
        crate::human::why::table(&self.language).say(raw)
    }

    /// 改几项（毛病二，配置 四）：先在内存里算出改完的样子换上（界面当场照它画，下一项照它接着改），写盘排给写线程（先排的先写），
    /// 写完照读回的换上（[`Settings::poll_writes`]）。`secret` 是这一下要新存的 key：编号（密钥的名字照它起）、预计存成的名字、
    /// 明文；写线程先存它，存成的名字和预计的不一样（这一瞬间别人改了密钥文件）时配置里照存成的写。不收的交回原因（原话）。
    #[optimize(size)]
    pub(crate) fn save_edits(
        &mut self,
        edits: Vec<Edit>,
        secret: Option<(String, String, crate::compat::config::secret::Secret)>,
        after: writer::After,
    ) -> Result<(), String> {
        let names: Vec<String> = secret.iter().map(|(_, name, _)| name.clone()).collect();
        let preview = self
            .service
            .preview(&self.snapshot, &edits, &names)
            .map_err(|error| self.why(&error.to_string()))?;
        if !self.writer.busy() {
            self.confirmed = self.snapshot.clone();
        }
        if preview.written == self.snapshot.written && secret.is_none() {
            // 和现在的一样：不用写。
            if let writer::After::Say(said) | writer::After::Lists(said, _) = &after {
                self.status = Some((said.clone(), Tone::Good));
            }
            return Ok(());
        }
        self.snapshot = preview;
        self.mcp = extras::any_server(&self.snapshot.text);
        self.saved = true;
        self.changed = true;
        self.status = Some((self.texts.models.status("saving"), Tone::Busy));
        self.writer.push(
            Box::new(move |service: &Service| write(service, edits, secret)),
            after,
        );
        Ok(())
    }

    /// 排一件不先算样子的写（开头里存下列到的模型名）：状态行说「正在保存…」，写完照读回的换上、照 `after` 说。
    #[optimize(size)]
    pub(crate) fn save_job(&mut self, job: writer::Job, after: writer::After) {
        self.status = Some((self.texts.models.status("saving"), Tone::Busy));
        self.writer.push(job, after);
    }

    /// 主循环醒来时收一下写完了的：写成的照 `after` 说；排的都写完了照读回的配置换上（没存成的那几项就退回去了）。交回收到了没有。
    #[optimize(size)]
    pub fn poll_writes(&mut self) -> bool {
        let mut any = false;
        while let Some(done) = self.writer.try_done() {
            any = true;
            let idle = !self.writer.busy();
            if let Err(why) = &done.result {
                let said = fill(&self.texts.failed, &[("why", &self.why(why))]);
                self.status = Some((said.clone(), Tone::Bad));
                self.write_failed = Some(said);
            }
            let read = done.snapshot.clone();
            if idle {
                // 排的都写完了：照读回的换上；读不回的，有没写成的退回最后一份读到的，都写成了的留着算好的那一份。
                let back = match (done.snapshot, self.write_failed.is_some()) {
                    (Some(snapshot), _) => Some(snapshot),
                    (None, true) => Some(self.confirmed.clone()),
                    (None, false) => None,
                };
                if let Some(snapshot) = back {
                    self.confirmed = snapshot.clone();
                    self.snapshot = snapshot;
                    self.mcp = extras::any_server(&self.snapshot.text);
                    self.saved = true;
                    self.refresh_models();
                }
            }
            if let Ok(changed) = done.result {
                self.changed |= !changed.is_empty();
                match done.after {
                    writer::After::Say(said) => self.status = Some((said, Tone::Good)),
                    writer::After::Quiet => {
                        if matches!(self.status, Some((_, Tone::Busy))) {
                            self.status = None;
                        }
                    }
                    writer::After::Lists(said, ids) => {
                        // 写完读回的那一份里才有导进来的几家（导入不先算样子）。
                        let snapshot = read.unwrap_or_else(|| self.snapshot.clone());
                        self.fetch_lists_with(&snapshot, &ids);
                        // 开头里存了一家（`opening/model.rs`）没话要说：只留「正在获取…」那一句。
                        let said = match &self.status {
                            Some((listing, Tone::Busy))
                                if self.fetching_lists() && said.is_empty() =>
                            {
                                Some((listing.clone(), Tone::Busy))
                            }
                            Some((listing, Tone::Busy)) if self.fetching_lists() => {
                                Some((format!("{said} · {listing}"), Tone::Good))
                            }
                            _ if said.is_empty() => None,
                            _ => Some((said, Tone::Good)),
                        };
                        if let Some(said) = said {
                            self.status = Some(said);
                        }
                    }
                }
            }
            if idle && let Some(failed) = self.write_failed.take() {
                self.status = Some((failed, Tone::Bad));
            }
        }
        if any {
            self.opening_after();
        }
        any
    }

    /// 测试里等排着的都写完（最多二十秒），收完。
    #[cfg(test)]
    #[optimize(size)]
    pub fn flush_writes(&mut self) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while self.writer.busy() {
            assert!(std::time::Instant::now() < until, "二十秒没写完");
            self.writer.wait(until);
            self.poll_writes();
        }
    }

    /// 关掉配置界面，交出写线程（还没写完的接着写）。
    #[optimize(size)]
    pub fn into_writer(self) -> writer::Writer {
        let Settings { writer, .. } = *Box::new(self);
        writer
    }
}

/// 写线程写一件（从 [`Settings::save_edits`] 的闭包里抽出来，ACP 的设置扩展照同一个写，`crate::remote`）：`secret` 有的先存进密钥
/// 文件（编号、预计存成的名字、明文），存成的名字和预计的不一样（这一瞬间别人改了密钥文件）时配置里照存成的写；再改配置。
#[optimize(size)]
pub(crate) fn write(
    service: &Service,
    mut edits: Vec<Edit>,
    secret: Option<(String, String, crate::compat::config::secret::Secret)>,
) -> Result<Vec<String>, crate::compat::settings::SetError> {
    if let Some((wanted, predicted, secret)) = secret {
        let name = service.store_secret(&wanted, &secret)?;
        if name != predicted {
            for edit in &mut edits {
                if let Edit::Set(
                    _,
                    Value::Secret(crate::compat::config::secret::Reference::Secret(n)),
                ) = edit
                    && *n == predicted
                {
                    n.clone_from(&name);
                }
            }
        }
    }
    service.set(&edits)
}
