//! 开头接模型那一步：试一家、试完了、选模型、存（从 `settings/opening/model.rs` 拆出来，500 行的门禁）。

use super::*;

impl Settings {
    /// 试（Miyu `test` 发 `provider.test`）：把这一家算进配置（不写盘），新填的 key 只交给试的那条线程；填了模型名的列完也拿它
    /// 发一句（项目主人 2026-11-14 定）。
    #[optimize(size)]
    pub(in crate::settings) fn test(&mut self, opening: &mut Opening, form: Form) {
        let plan = match self.plan(&form, None) {
            Ok(plan) => plan,
            Err(why) => {
                opening.model.error = Some(why);
                opening.model.phase = Phase::Form(form);
                return;
            }
        };
        let names: Vec<String> = plan.secret.iter().map(|(_, n, _)| n.clone()).collect();
        let preview = match self.service.preview(&self.snapshot, &plan.edits, &names) {
            Ok(preview) => preview,
            Err(error) => {
                // 原话换成句子（清单己 3：原来是没翻译的 `config.toml cannot be edited at …`）。
                opening.model.error = Some(self.why(&error.to_string()));
                opening.model.phase = Phase::Form(form);
                return;
            }
        };
        let model = Some(form.model.trimmed()).filter(|m| !m.is_empty());
        let target = {
            let Some(catalog) = self.models.as_ref().and_then(|m| m.catalog.as_ref()) else {
                opening.model.phase = Phase::Form(form);
                return;
            };
            let env = |name: &str| std::env::var(name).ok();
            let typed = plan
                .secret
                .as_ref()
                .map(|(_, name, value)| (name.as_str(), value));
            crate::compat::providers::probe::target_typed(
                &self.service,
                &preview,
                catalog,
                (&plan.id, model.as_deref()),
                &env,
                typed,
            )
        };
        match target {
            Ok(target) => {
                opening.model.sendable = matches!(target.trial, Some(Ok(_)));
                let name = self.form_title(&form);
                self.probe_target(&plan.id, name, model, target, false);
                // 状态行不写「正在测试」：表单下面写「正在连接…」（同 Miyu）。
                if matches!(self.status, Some((_, Tone::Busy))) {
                    self.status = None;
                }
                opening.model.phase = Phase::Testing(form);
            }
            Err(why) => {
                let words = &self.texts.opening.model;
                let line = words
                    .failed
                    .replace("{stage}", &words.stages[2])
                    .replace("{message}", &why);
                self.model_failed(opening, form, line);
            }
        }
    }

    /// 这一家写给人看：列出来的照名字，自定义的写「自定义」（Miyu `ui/oobe/model.rs` 的 `title`）。
    #[optimize(size)]
    pub fn form_title(&self, form: &Form) -> String {
        form.provider.as_ref().map_or_else(
            || self.texts.opening.model.custom_title.clone(),
            |p| p.name.clone(),
        )
    }

    /// 试完了（`probe.rs` 的 `poll_probe` 交过来）：开头在试的交回真（Miyu `replies.rs` 的 `tested`）。
    #[optimize(size)]
    pub(in crate::settings) fn opening_tested(
        &mut self,
        outcome: &crate::compat::providers::probe::Outcome,
        listed: &[String],
    ) -> bool {
        use crate::compat::providers::probe::Outcome;
        let Some(mut opening) = self.opening.take() else {
            return false;
        };
        let Phase::Testing(mut form) = std::mem::replace(&mut opening.model.phase, Phase::List)
        else {
            self.opening = Some(opening);
            return false;
        };
        let words = self.texts.opening.model.clone();
        let ok = |tested: Option<&str>| {
            let mut names: Vec<String> = tested.map(str::to_string).into_iter().collect();
            names.extend(
                listed
                    .iter()
                    .filter(|n| Some(n.as_str()) != tested)
                    .cloned(),
            );
            names.retain(|n| !n.is_empty());
            names
        };
        let got = match outcome {
            Outcome::Listed(_) if !listed.is_empty() => Some((ok(None), listed.len())),
            Outcome::Works {
                model, listed: n, ..
            } => Some((ok(Some(model)), n.unwrap_or(0))),
            Outcome::Spoke(model) => Some((ok(Some(model)), 0)),
            _ => None,
        };
        if let Some((names, count)) = got {
            opening.model.warn = None;
            opening.model.phase = Phase::Models(Models {
                form,
                names,
                listed: count,
                ..Models::default()
            });
            self.opening = Some(opening);
            return true;
        }
        // 要人给模型名（Miyu 核心 `miyu-session/src/route/probe.rs` 的 `need_model`：`listing(…, true)` 的三处）：列到了但一个都
        // 没有、又没点名模型（`pick` 挑不出）；列不到、不是认证错、又没有能拿来发一句的模型（配置、目录里都挑不出）。认证错
        // （`listing(…, false)`）、推不出这一家（`config`）、发了那一句没成的照没通办。引擎列不到、不是认证错、有模型可试的会拿它
        // 发一句（交回 `Spoke`、`Request`），所以到这里的 404、别的状态码、回的不是列表、回一半断了、别的错都是没有模型可试的；
        // 连不上、等到时限的引擎不再发（发了也是同一个错），照这一回有没有能发的模型分（Miyu 有的发一句也是连不上，没的要模型名）。
        // 已经填了模型名还不通的照没通办。
        let no_list = match outcome {
            Outcome::Listed(_)
            | Outcome::NotFound
            | Outcome::Garbled
            | Outcome::Status(_)
            | Outcome::Cut
            | Outcome::Other(_) => true,
            Outcome::Connect(_) | Outcome::Timeout(_) => !opening.model.sendable,
            _ => false,
        };
        if no_list && form.model.trimmed().is_empty() {
            form.needs_model = true;
            form.focus = form
                .slots()
                .iter()
                .position(|s| *s == Slot::Model)
                .unwrap_or(0);
            opening.model.warn = Some(words.no_list.clone());
            opening.model.phase = Phase::Form(form);
            self.opening = Some(opening);
            return true;
        }
        let (stage, message) = match outcome {
            Outcome::Request { why, .. } => (&words.stages[1], why.clone()),
            Outcome::Config(why) => (&words.stages[2], why.clone()),
            failed => (&words.stages[0], self.probe_why(failed)),
        };
        let line = words
            .failed
            .replace("{stage}", stage)
            .replace("{message}", &message);
        self.model_failed(&mut opening, form, line);
        self.opening = Some(opening);
        true
    }

    /// 在试的停了（`Esc`，LiteMiyu 多的）：回到填的那一屏。
    #[optimize(size)]
    pub(in crate::settings) fn opening_probe_stopped(&mut self) {
        if let Some(opening) = &mut self.opening
            && let Phase::Testing(form) = std::mem::replace(&mut opening.model.phase, Phase::List)
        {
            opening.model.phase = Phase::Form(form);
        }
    }

    /// 没试通：红字，多一行「仍然保存」；回到填的那一屏，光标回到密钥，没有要填的停在「测试连接」（Miyu `failed`）。
    #[optimize(size)]
    pub(in crate::settings) fn model_failed(
        &mut self,
        opening: &mut Opening,
        mut form: Form,
        line: String,
    ) {
        opening.model.error = Some(line);
        form.failed = true;
        let slots = form.slots();
        form.focus = slots
            .iter()
            .position(|s| *s == Slot::Key)
            .or_else(|| slots.iter().position(|s| *s == Slot::Test))
            .unwrap_or(0);
        opening.model.phase = Phase::Form(form);
    }

    #[optimize(size)]
    pub(in crate::settings) fn model_list_key(
        &mut self,
        opening: &mut Opening,
        mut models: Models,
        key: crate::term::event::KeyEvent,
    ) -> Move {
        use crate::term::event::KeyCode;
        let last = models.matches().len().saturating_sub(1);
        // 搜的时候打字是筛，挪光标另认 Ctrl+J/K/N/P；`Enter` 写好、`Esc` 不搜了（Miyu 第 7 条）。
        if models.filter.editing() {
            match nav::search(key) {
                Some(Nav::Up) => models.cursor = models.cursor.saturating_sub(1),
                Some(Nav::Down) => models.cursor = (models.cursor + 1).min(last),
                _ => {
                    if models.filter.edit(key) == Edit::Stay {
                        models.cursor = 0;
                    }
                }
            }
            opening.model.phase = Phase::Models(models);
            return Move::Stay;
        }
        match key.code {
            KeyCode::Esc => {
                opening.model.phase = Phase::List;
                return Move::Stay;
            }
            // 清空了重打（Miyu 2026-10-21 项目主人：「下次再 / 就清空搜索结果后再次进入搜索模式」）。
            KeyCode::Char('/') => {
                models.filter = Field::line().live();
                models.cursor = 0;
            }
            _ if nav::plain(key) == Some(Nav::Up) => {
                models.cursor = models.cursor.saturating_sub(1);
            }
            _ if nav::plain(key) == Some(Nav::Down) => {
                models.cursor = (models.cursor + 1).min(last);
            }
            KeyCode::Enter => {
                if let Some(name) = models.matches().get(models.cursor).map(|n| (*n).clone()) {
                    self.save_model(opening, models, &name);
                    return Move::Stay;
                }
            }
            _ => {}
        }
        opening.model.phase = Phase::Models(models);
        Move::Stay
    }

    /// 存（Miyu `save`、`write`）：这一家和 `models.chat` 排给写线程，界面不等盘；写完才进下一步（`opening_after`）。试的时候列到
    /// 的模型名跟着存下，没列到的写完在后台列一遍。
    #[optimize(size)]
    pub(in crate::settings) fn save_model(
        &mut self,
        opening: &mut Opening,
        models: Models,
        name: &str,
    ) {
        opening.model.error = None;
        let plan = match self.plan(&models.form, Some(name)) {
            Ok(plan) => plan,
            Err(why) => {
                opening.model.error = Some(why);
                opening.model.phase = Phase::Models(models);
                return;
            }
        };
        opening.model.chosen = Some(format!("{}/{name}", plan.id));
        let listed: Vec<String> = match models.listed {
            0 => Vec::new(),
            _ => models.names.clone(),
        };
        let after = match (listed.is_empty(), self.auto_lists) {
            (true, true) => writer::After::Lists(String::new(), vec![plan.id.clone()]),
            _ => writer::After::Quiet,
        };
        if let Err(why) = self.save_edits(plan.edits, plan.secret, after) {
            opening.model.error = Some(self.texts.failed.replace("{why}", &why));
            opening.model.phase = Phase::Models(models);
            return;
        }
        if !listed.is_empty() {
            let paths = self.service.paths().clone();
            let id = plan.id.clone();
            let names = listed.clone();
            // 存下列到的名字（同「供应商和模型」按 `r` 列到了存下）：在写线程里写，界面不等盘；存不进的下次再列。
            self.save_job(
                Box::new(move |_| {
                    let _stored =
                        crate::compat::providers::lists::store(&paths, &id, &names).is_ok();
                    Ok(Vec::new())
                }),
                writer::After::Quiet,
            );
            self.lists.insert(plan.id, listed);
        }
        opening.model.phase = Phase::Saving(models);
    }

    /// 写完了（`opening_after` 照写线程看）：在存的那一屏，写成了的进下一步，没写成的回到选模型那一屏、红字。交回要不要往下走。
    #[optimize(size)]
    pub(in crate::settings) fn model_saved(&mut self, opening: &mut Opening) -> bool {
        if self.writer.busy() {
            return false;
        }
        let Phase::Saving(models) = std::mem::replace(&mut opening.model.phase, Phase::List) else {
            return false;
        };
        if let Some((said, Tone::Bad)) = &self.status {
            opening.model.error = Some(said.clone());
            self.status = None;
            opening.model.phase = Phase::Models(models);
            return false;
        }
        if matches!(self.status, Some((_, Tone::Busy | Tone::Good))) && !self.fetching_lists() {
            self.status = None;
        }
        opening.model.chat.clone_from(&opening.model.chosen);
        opening.model.phase = Phase::Models(models);
        true
    }

    /// 粘贴进光标那一格、搜模型那一格（Miyu `ModelStep::paste`）。
    #[optimize(size)]
    pub(in crate::settings) fn model_paste(opening: &mut Opening, text: &str) {
        if let Some(more) = opening.model.more.as_mut() {
            more.paste(text);
            return;
        }
        match &mut opening.model.phase {
            Phase::Form(form) => {
                if let Some(slot) = form.slot()
                    && let Some(field) = form.field_mut(slot)
                {
                    if !field.editing() {
                        field.begin();
                    }
                    field.paste(text);
                }
            }
            Phase::Models(models) => {
                if !models.filter.editing() {
                    models.filter.begin();
                }
                models.filter.paste(text);
            }
            _ => {}
        }
    }
}
