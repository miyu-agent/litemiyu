//! 开头接模型那一步的按键：选一家、填表、仍然保存、算要写的几项（从 `settings/opening/model.rs` 拆出来，500 行的门禁）。

use super::*;

impl Settings {
    /// 接模型那一步按了一个键（Miyu `ModelStep::key`）。
    #[optimize(size)]
    pub(in crate::settings) fn model_key(
        &mut self,
        opening: &mut Opening,
        key: crate::term::event::KeyEvent,
    ) -> Move {
        use super::super::more::MoreKey;
        use crate::term::event::KeyCode;
        // 「更多供应商…」浮窗开着：键归它（Miyu `ModelStep::key`）。
        if let Some(mut more) = opening.model.more.take() {
            match more.key(key) {
                MoreKey::Stay => opening.model.more = Some(more),
                MoreKey::Close => {}
                MoreKey::Pick(provider) => {
                    opening.model.error = None;
                    opening.model.warn = None;
                    let form = Form {
                        provider: Some(provider),
                        ..Form::default()
                    };
                    self.fill_in(opening, form);
                }
            }
            return Move::Stay;
        }
        let step = &mut opening.model;
        match std::mem::replace(&mut step.phase, Phase::List) {
            Phase::Ready(keep) => match key.code {
                _ if matches!(nav::plain(key), Some(Nav::Up | Nav::Down)) => {
                    step.phase = Phase::Ready(!keep);
                }
                KeyCode::Enter if keep => {
                    step.chosen.clone_from(&step.chat);
                    step.phase = Phase::Ready(keep);
                    return Move::Next;
                }
                KeyCode::Enter => step.phase = Phase::List,
                KeyCode::Esc => {
                    step.phase = Phase::Ready(keep);
                    return Move::Back;
                }
                _ => step.phase = Phase::Ready(keep),
            },
            Phase::List => return self.list_key(opening, key),
            Phase::Form(form) => return self.form_key(opening, form, key),
            Phase::Testing(form) => step.phase = Phase::Testing(form),
            Phase::Models(models) => return self.model_list_key(opening, models, key),
            Phase::Saving(models) => step.phase = Phase::Saving(models),
        }
        Move::Stay
    }

    #[optimize(size)]
    pub(in crate::settings) fn list_key(
        &mut self,
        opening: &mut Opening,
        key: crate::term::event::KeyEvent,
    ) -> Move {
        use crate::term::event::KeyCode;
        let step = &mut opening.model;
        step.phase = Phase::List;
        let walk = |from: usize, down: bool, rows: &[Row]| {
            let mut at = from;
            loop {
                at = if down { at + 1 } else { at.checked_sub(1)? };
                if rows.get(at)?.selectable() {
                    return Some(at);
                }
            }
        };
        match key.code {
            _ if nav::plain(key) == Some(Nav::Up) => {
                step.cursor = walk(step.cursor, false, &step.rows).unwrap_or(step.cursor);
            }
            _ if nav::plain(key) == Some(Nav::Down) => {
                step.cursor = walk(step.cursor, true, &step.rows).unwrap_or(step.cursor);
            }
            KeyCode::Esc if step.chat.is_some() => step.phase = Phase::Ready(true),
            KeyCode::Esc => return Move::Back,
            KeyCode::Enter => {
                step.error = None;
                step.warn = None;
                let form = match step.rows.get(step.cursor).cloned() {
                    Some(Row::Provider(p)) if p.supported => Form {
                        provider: Some(p),
                        ..Form::default()
                    },
                    Some(Row::Custom) => Form::default(),
                    // 「更多供应商…」：引导自己的浮窗（Miyu `oobe/model/more.rs`），选了一家回到这里填。
                    Some(Row::More) => {
                        let vim = self.text_value("tui.keys") != "arrows";
                        opening.model.more =
                            Some(super::super::more::More::open(vim, self.vendors()));
                        return Move::Stay;
                    }
                    _ => return Move::Stay,
                };
                self.fill_in(opening, form);
            }
            _ => {}
        }
        Move::Stay
    }

    /// 「更多供应商…」里的每一家（Miyu 问核心要的全目录）：「已找到密钥」照目录写的环境变量这时有没有值，「已配置」照配置里
    /// 有没有这一家（同 [`ModelStep::arrange`]）。
    #[optimize(size)]
    pub(in crate::settings) fn vendors(&self) -> Vec<Provider> {
        let configured = self.providers();
        let env = |name: &str| std::env::var(name).is_ok_and(|v| !v.trim().is_empty());
        self.models
            .as_ref()
            .and_then(|m| m.catalog.as_ref())
            .map(|c| c.providers())
            .unwrap_or_default()
            .into_iter()
            .map(|listed| {
                let id = path_name(&listed.id);
                Provider {
                    env: listed.env.iter().find(|name| env(name)).cloned(),
                    configured: configured.contains(&id).then_some(id),
                    supported: listed.supported,
                    name: listed.name,
                    catalog: listed.id,
                }
            })
            .collect()
    }

    #[optimize(size)]
    pub(in crate::settings) fn form_key(
        &mut self,
        opening: &mut Opening,
        mut form: Form,
        key: crate::term::event::KeyEvent,
    ) -> Move {
        use crate::term::event::KeyCode;
        let texts = self.texts.opening.model.clone();
        let step = &mut opening.model;
        let last = form.slots().len().saturating_sub(1);
        let slot = form.slot();
        // 正在编辑一格：`Enter` 写好、`Esc` 不改，上下挪到别的格，别的照常打字（Miyu 第 7 条）。
        if let Some(field) = slot.and_then(|s| form.field_mut(s)).filter(|f| f.editing()) {
            if field.edit(key) == Edit::Done {
                step.error = None;
                if slot == Some(Slot::Url) && url(form.url.text()).is_none() {
                    step.error = Some(texts.url_bad.clone());
                }
            }
            step.phase = Phase::Form(form);
            return Move::Stay;
        }
        let kinds = DRIVERS.len();
        match key.code {
            KeyCode::Esc => {
                step.error = None;
                step.warn = None;
                step.phase = Phase::List;
                return Move::Stay;
            }
            _ if nav::plain(key) == Some(Nav::Up) => form.focus = form.focus.saturating_sub(1),
            _ if nav::plain(key) == Some(Nav::Down) => form.focus = (form.focus + 1).min(last),
            _ if slot == Some(Slot::Driver) && nav::plain(key) == Some(Nav::Left) => {
                form.driver = (form.driver + kinds - 1) % kinds;
            }
            _ if slot == Some(Slot::Driver) && nav::plain(key) == Some(Nav::Right) => {
                form.driver = (form.driver + 1) % kinds;
            }
            KeyCode::Enter => match slot {
                Some(Slot::Driver) => form.driver = (form.driver + 1) % kinds,
                Some(Slot::Test) => {
                    step.error = None;
                    if let Some((said, at)) = self.missing(&form) {
                        let step = &mut opening.model;
                        step.error = Some(said);
                        form.focus = at;
                    } else {
                        self.test(opening, form);
                        return Move::Stay;
                    }
                }
                Some(Slot::Anyway) => return self.save_anyway(opening, form),
                Some(s) => {
                    if let Some(field) = form.field_mut(s) {
                        field.begin();
                    }
                }
                None => {}
            },
            _ => {}
        }
        opening.model.phase = Phase::Form(form);
        Move::Stay
    }

    /// 选好一家：不用填的直接试，要填的进填写那一屏（Miyu `fill_in`）。
    #[optimize(size)]
    pub(in crate::settings) fn fill_in(&mut self, opening: &mut Opening, form: Form) {
        if form.slots().is_empty() {
            self.test(opening, form);
        } else {
            opening.model.phase = Phase::Form(form);
        }
    }

    /// 还没填好的：说什么、光标跳到第几格（Miyu `missing`）。
    #[optimize(size)]
    pub(in crate::settings) fn missing(&self, form: &Form) -> Option<(String, usize)> {
        let texts = &self.texts.opening.model;
        let slots = form.slots();
        let at = |slot| slots.iter().position(|s| *s == slot).unwrap_or(0);
        if form.provider.is_none() && url(form.url.text()).is_none() {
            return Some((texts.url_bad.clone(), at(Slot::Url)));
        }
        let id = form.id.trimmed();
        if form.provider.is_none() && !id.is_empty() {
            if !name_ok(&id) {
                return Some((texts.id_bad.replace("{name}", &id), at(Slot::Id)));
            }
            if self.providers().contains(&id) {
                return Some((texts.id_taken.replace("{name}", &id), at(Slot::Id)));
            }
        }
        if form.provider.is_some() && slots.contains(&Slot::Key) && form.key.trimmed().is_empty() {
            return Some((texts.key_needed.clone(), at(Slot::Key)));
        }
        None
    }

    /// 「仍然保存」（Miyu `save_anyway`）：照填的写进配置、往下走；还没有模型名的先要一个。
    #[optimize(size)]
    pub(in crate::settings) fn save_anyway(
        &mut self,
        opening: &mut Opening,
        mut form: Form,
    ) -> Move {
        if let Some((said, at)) = self.missing(&form) {
            opening.model.error = Some(said);
            form.focus = at;
            opening.model.phase = Phase::Form(form);
            return Move::Stay;
        }
        let model = form.model.trimmed();
        if model.is_empty() {
            form.needs_model = true;
            form.focus = form
                .slots()
                .iter()
                .position(|s| *s == Slot::Model)
                .unwrap_or(0);
            opening.model.error = None;
            opening.model.warn = Some(self.texts.opening.model.model_for_save.clone());
            opening.model.phase = Phase::Form(form);
            return Move::Stay;
        }
        opening.model.warn = None;
        let models = Models {
            form,
            names: vec![model.clone()],
            ..Models::default()
        };
        self.save_model(opening, models, &model);
        Move::Stay
    }

    /// 照填的算出这一家的编号、要写的几项、新存的 key（`chat` 是选好的模型，没选的不写 `models.chat`）。不收的（key 里有
    /// 控制字符）交回原因。
    #[optimize(size)]
    pub(super) fn plan(&self, form: &Form, chat: Option<&str>) -> Result<Plan, String> {
        use crate::compat::settings::Edit;
        let target = form
            .target()
            .ok_or_else(|| self.texts.opening.model.url_bad.clone())?;
        let (id, catalog) = config_id(&target, &self.providers());
        let mut edits = Vec::new();
        let mut secret = None;
        let key = |name: &str| format!("providers.{id}.{name}");
        let configured = matches!(&target, Target::Listed(p) if p.configured.is_some());
        if !configured {
            let pasted = form.key.trimmed();
            match &target {
                Target::Listed(p) if p.env.is_some() => edits.push(Edit::Set(
                    key("key"),
                    Value::Secret(Reference::Env(p.env.clone().unwrap_or_default())),
                )),
                _ if !pasted.is_empty() => {
                    let value =
                        Secret::new(&pasted).map_err(|_| self.texts.models.error("bad_key"))?;
                    let taken = &self.snapshot.secrets;
                    let name = crate::compat::settings::free_name(&id, |n| taken.contains(n))
                        .ok_or_else(|| self.texts.models.error("bad_key"))?;
                    edits.push(Edit::Set(
                        key("key"),
                        Value::Secret(Reference::Secret(name.clone())),
                    ));
                    secret = Some((id.clone(), name, value));
                }
                _ => {}
            }
            if let Target::Custom {
                driver,
                base_url,
                name,
                ..
            } = &target
            {
                edits.push(Edit::Set(
                    key("driver"),
                    Value::Text(DRIVERS[*driver].into()),
                ));
                edits.push(Edit::Set(
                    key("base_url"),
                    Value::Text(base_url.clone().into()),
                ));
                if let Some(name) = name {
                    edits.push(Edit::Set(key("name"), Value::Text(name.clone().into())));
                }
            }
            if let Some(catalog) = catalog {
                edits.push(Edit::Set(key("catalog"), Value::Text(catalog.into())));
            }
            // 照目录的一家什么都没写（不会有：要么 key，要么环境变量）也要在配置里留下它。
            if edits.is_empty() {
                let vendor = match &target {
                    Target::Listed(p) => p.catalog.clone(),
                    Target::Custom { .. } => id.clone(),
                };
                edits.push(Edit::Set(key("catalog"), Value::Text(vendor.into())));
            }
        }
        if let Some(chat) = chat {
            edits.push(Edit::Set(
                "models.chat".to_string(),
                Value::Text(format!("{id}/{chat}").into()),
            ));
        }
        Ok(Plan { id, edits, secret })
    }
}
