//! 预设的名字：存一个、问了再删、新建、改名（从 `settings/presets.rs` 拆出来，500 行的门禁）。

use super::*;

impl Settings {
    /// 存预设的几项：存成了状态行说 `said`，没存成的说原因。交回收没收下。
    #[optimize(size)]
    pub(in crate::settings) fn save_preset(&mut self, edits: Vec<Edit>, said: String) -> bool {
        match self.save_edits(edits, None, writer::After::Say(said)) {
            Ok(()) => true,
            Err(why) => {
                self.status = Some((fill(&self.texts.failed, &[("why", &why)]), Tone::Bad));
                false
            }
        }
    }

    /// `d`：自带的不能删；自己定义的先问一句（停在「取消」）。
    #[optimize(size)]
    pub(in crate::settings) fn ask_delete(&mut self, name: &str) {
        if let Err(why @ Why::BuiltInFixed) = rules::deleted(&self.presets_listed(), name) {
            self.status = why.said(&self.texts).map(|said| (said, Tone::Note));
            return;
        }
        if self.warn_broken() {
            return;
        }
        let [ask, said, yes, no] = &self.texts.presets.delete_ask;
        let confirm = Confirm {
            title: fill(ask, &[("name", &self.preset_shown(name))]),
            lines: vec![said.clone()],
            buttons: vec![(yes.clone(), true), (no.clone(), false)],
            at: 1,
        };
        self.popup = Some(Popup::new(
            Window::Confirm(confirm),
            Target::PresetDelete(name.to_string()),
        ));
    }

    /// 问过了：选了「删除」的从配置里去掉这个预设；它正好是默认预设的，默认预设回到全部功能。它的窗开着的关窗（从
    /// `/preset` 的框直接进来的回对话）。
    #[optimize(size)]
    pub(in crate::settings) fn preset_delete(&mut self, name: &str, chosen: Option<usize>) {
        self.popup = None;
        if chosen != Some(0) {
            return;
        }
        let Ok(edits) = rules::deleted(&self.presets_listed(), name) else {
            return;
        };
        let said = fill(
            &self.texts.presets.deleted,
            &[("name", &self.preset_shown(name))],
        );
        if !self.save_preset(edits, said) {
            return;
        }
        if self
            .presets
            .as_ref()
            .and_then(|open| open.form.as_ref())
            .is_some_and(|form| form.name == name)
        {
            self.close_form();
        }
        if let View::Page { page, at } = self.view {
            // 光标不越过最后一行。
            let last = self.presets_listed().names().count().saturating_sub(1);
            self.view = View::Page {
                page,
                at: at.min(last),
            };
        }
    }

    /// `a`、在自带的上面按 `Enter`：开填名字的窗。`base` 是以自带的哪一个为底。
    #[optimize(size)]
    pub(in crate::settings) fn ask_new(&mut self, base: Option<String>) {
        if self.warn_broken() {
            if self.presets.as_ref().is_some_and(|open| open.direct) {
                self.leave_presets();
            }
            return;
        }
        let title = match base.as_deref() {
            Some(base) => fill(
                &self.texts.presets.new_from,
                &[("name", &self.preset_shown(base))],
            ),
            None => self.texts.presets.new.clone(),
        };
        let edit = popup::Edit::new(title, String::new(), false);
        self.popup = Some(Popup::new(Window::Edit(edit), Target::PresetNew(base)));
    }

    /// 填名字的窗里填的字；窗没开的是 `None`。
    #[optimize(size)]
    fn typed(&self) -> Option<String> {
        match &self.popup {
            Some(Popup {
                window: Window::Edit(edit),
                ..
            }) => Some(edit.text.clone()),
            _ => None,
        }
    }

    /// 名字用不了：把原因写在填名字的窗里，窗留着。
    #[optimize(size)]
    fn name_refused(&mut self, why: Why) {
        let said = why.said(&self.texts);
        if let Some(Popup {
            window: Window::Edit(edit),
            ..
        }) = &mut self.popup
        {
            edit.error = said;
        }
    }

    /// 填好了新预设的名字：照 `base` 写一份（没有底的、以全部功能为底的全开，以无功能为底的全关），开它的窗。
    #[optimize(size)]
    pub(in crate::settings) fn preset_new(&mut self, base: Option<&str>) {
        let Some(typed) = self.typed() else {
            return;
        };
        let (name, edits) = match rules::created(&self.presets_listed(), &typed, base) {
            Ok(done) => done,
            Err(why) => return self.name_refused(why),
        };
        self.popup = None;
        let said = fill(
            &self.texts.presets.created,
            &[("name", &self.preset_shown(&name))],
        );
        if !self.save_preset(edits, said) {
            return;
        }
        if let View::Page { page, .. } = self.view {
            let at = self.presets_listed().names().position(|n| n == name);
            self.view = View::Page {
                page,
                at: at.unwrap_or(0),
            };
        }
        self.open_preset_form(&name);
    }

    /// 填名字的窗取消了：从 `/preset` 的框直接来新建的回对话。
    #[optimize(size)]
    pub(in crate::settings) fn preset_cancelled(&mut self, target: &Target) {
        let direct_new = matches!(target, Target::PresetNew(_))
            && self
                .presets
                .as_ref()
                .is_some_and(|open| open.direct && open.form.is_none());
        if direct_new {
            self.leave_presets();
        }
    }

    /// 窗里改好了名字：把原来那一张的每一项挪到新名字下面；它是默认预设的，默认预设跟着改。
    #[optimize(size)]
    pub(in crate::settings) fn preset_rename(&mut self, old: &str) {
        let Some(typed) = self.typed() else {
            return;
        };
        let done = rules::renamed(&self.presets_listed(), old, &typed);
        if let Err(why) = done
            && why.is_name()
        {
            return self.name_refused(why);
        }
        self.popup = None;
        // 和原来的名字一样（交回的几项是空的）、预设已经没有了：什么都不做。
        let Some((name, edits)) = done.ok().filter(|(_, edits)| !edits.is_empty()) else {
            return;
        };
        let said = self.texts.presets.saved.clone();
        if !self.save_preset(edits, said) {
            return;
        }
        if let Some(open) = &mut self.presets {
            open.edited = Some(name.clone());
            if let Some(form) = &mut open.form {
                form.name.clone_from(&name);
            }
        }
        if let View::Page { page, .. } = self.view {
            let at = self.presets_listed().names().position(|n| n == name);
            self.view = View::Page {
                page,
                at: at.unwrap_or(0),
            };
        }
    }
}
