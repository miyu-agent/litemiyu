//! 预设的窗：开窗、列功能、窗里的按键、全开全关、存；「默认预设」那一项的选择窗（从 `settings/presets.rs` 拆出来，500 行的门禁）。

use super::*;

impl Settings {
    /// 开预设 `name` 的窗：读一次现在有的内置工具、MCP 服务、技能，光标停在名字那一行。
    #[optimize(size)]
    pub(in crate::settings) fn open_preset_form(&mut self, name: &str) {
        let known = self.known();
        if let Some(open) = &mut self.presets {
            open.edited = Some(name.to_string());
            open.form = Some(Form {
                name: name.to_string(),
                at: None,
                two: Cell::new(true),
                top: Cell::new(0),
                view: false,
                known,
            });
        }
    }

    /// 现在有的内置工具（连给人看的名字）、配置里的 MCP 服务、找得到的技能（[`rules::known`]）。
    #[optimize(size)]
    pub(crate) fn known(&self) -> Known {
        rules::known(
            &self.snapshot,
            &self.texts,
            &self.language,
            self.service.paths(),
            &self.bundled,
        )
    }

    /// 开着的窗在编辑的那一张（照这一刻的配置）；窗没开、预设没有了的是 `None`。
    #[optimize(size)]
    pub fn preset_form(&self) -> Option<(&Form, Pin)> {
        let form = self.presets.as_ref()?.form.as_ref()?;
        let pin = rules::pin(&self.presets_listed(), &form.name, form.view)?;
        Some((form, pin))
    }

    /// 窗里功能那一块：内置工具、MCP 服务、技能、注入环境信息、记忆各一组，最后是名单里写了、现在已经没有的（有才画）。
    #[optimize(size)]
    pub fn preset_tree(&self) -> Tree {
        let Some((form, pin)) = self.preset_form() else {
            return Tree::default();
        };
        rules::tree(&form.known, &pin, &self.snapshot.resolved.values())
    }

    /// 预设的窗的按键（同 Miyu `preset_key`）：`j` `k` 在一列里上下走（到顶回名字那一行），`h` `l` 换列；空格、`Tab`、
    /// `Enter` 开关这一项（已经没有的从名单里去掉）；名字那一行 `Enter` 改名；`d` 先问再删；`Esc` `q` 关窗回列表（从
    /// `/preset` 的框直接进来的回对话）。`Ctrl+A` 在 [`Settings::key`] 里接（[`Settings::preset_toggle_all`]）。
    #[optimize(size)]
    pub(in crate::settings) fn preset_form_key(&mut self, key: KeyEvent) {
        let tree = self.preset_tree();
        let Some((name, at, two)) = self
            .preset_form()
            .map(|(form, _)| (form.name.clone(), form.at.clone(), form.two.get()))
        else {
            // 在编辑的那一张没有了（别的窗口删了）：关窗。
            return self.close_form();
        };
        let grid = Grid::new(&tree, two);
        let here = at.as_deref().and_then(|id| tree.find(id));
        let go = |settings: &mut Settings, to: Option<usize>| {
            let id = to.map(|i| tree.features[i].id.clone());
            if let Some(form) = settings
                .presets
                .as_mut()
                .and_then(|open| open.form.as_mut())
            {
                form.at = id;
            }
        };
        // 只看的窗（`/preset` 里按空格开的）：空格也关窗，别的只认挪光标。
        let view = self
            .presets
            .as_ref()
            .and_then(|o| o.form.as_ref())
            .is_some_and(|f| f.view);
        let moves = matches!(
            key.code,
            KeyCode::Up
                | KeyCode::Down
                | KeyCode::Left
                | KeyCode::Right
                | KeyCode::Char('j' | 'k' | 'h' | 'l')
        );
        if view && key.code == KeyCode::Char(' ') {
            return self.close_form();
        }
        if view && !moves && !matches!(key.code, KeyCode::Esc | KeyCode::Char('q')) {
            return;
        }
        match (key.code, here) {
            (KeyCode::Esc | KeyCode::Char('q'), _) => self.close_form(),
            (KeyCode::Down | KeyCode::Char('j'), Some(i)) => {
                go(self, Some(grid.down(i).unwrap_or(i)))
            }
            (KeyCode::Down | KeyCode::Char('j'), None) => {
                if let Some(first) = grid.stops().first() {
                    go(self, Some(*first));
                }
            }
            (KeyCode::Up | KeyCode::Char('k'), Some(i)) => go(self, grid.up(i)),
            (KeyCode::Left | KeyCode::Right | KeyCode::Char('h' | 'l'), Some(i)) => {
                let right = matches!(key.code, KeyCode::Right | KeyCode::Char('l'));
                go(self, Some(grid.side(i, right).unwrap_or(i)));
            }
            (KeyCode::Char('d'), _) => self.ask_delete(&name),
            (KeyCode::Enter, None) => {
                if self.warn_broken() {
                    return;
                }
                let title = self.texts.presets.name_row.clone();
                let edit = popup::Edit::new(title, name.clone(), false);
                self.popup = Some(Popup::new(Window::Edit(edit), Target::PresetRename(name)));
            }
            (KeyCode::Char(' ') | KeyCode::Tab | KeyCode::Enter, Some(i)) => {
                let feature = &tree.features[i];
                let edits = rules::toggled(&name, feature);
                if feature.missing {
                    // 现在已经没有的：从名单里去掉；光标停到同一个位置上的那一项。
                    let stops = grid.stops();
                    let place = stops.iter().position(|&s| s == i).unwrap_or(0);
                    self.form_save(edits);
                    let tree = self.preset_tree();
                    let stops = Grid::new(&tree, two).stops();
                    let next = stops.get(place.min(stops.len().saturating_sub(1)));
                    let id = next.map(|&s| tree.features[s].id.clone());
                    if let Some(form) = self.presets.as_mut().and_then(|open| open.form.as_mut()) {
                        form.at = id;
                    }
                } else {
                    // 环境信息、记忆只存关掉的（[`rules::toggled`]）。
                    self.form_save(edits);
                }
            }
            _ => {}
        }
    }

    /// 窗里 `Ctrl+A`（同 Miyu `toggle_all`，对整个窗）：现在有的各项里有没开的就全开，都开着才全关，光标停在哪一组都一样，
    /// 一次存。工具、MCP 服务、技能照 `unlisted`（全开写 `"on"`、全关写 `"off"`），同时去掉它们单独写的键；「注入环境信息」那一组、
    /// 「记忆」不跟 `unlisted`：全开去掉它们写的键，全关每一项写 `false`。已经没有的那几项不管。窗没开的交回 `false`。
    ///
    /// 2026-11-30 帮手一百零五（已知没修的第七条）：原来光标停在「注入环境信息」那一组里的只管这一组、停在「记忆」的只开关这一项，
    /// 别处的不管这两组；Miyu 终端的预设窗里环境那几块、记忆都是普通的功能，`Ctrl+A` 一起开关，照它改。
    #[optimize(size)]
    pub(in crate::settings) fn preset_toggle_all(&mut self) -> bool {
        let Some((name, pin, view)) = self
            .preset_form()
            .map(|(form, pin)| (form.name.clone(), pin, form.view))
        else {
            return false;
        };
        // 只看的窗不改。
        if view {
            return true;
        }
        let tree = self.preset_tree();
        let edits = rules::toggled_all(&name, &pin, &tree);
        self.form_save(edits);
        true
    }

    /// 窗里改了一项：存。
    #[optimize(size)]
    pub(in crate::settings) fn form_save(&mut self, edits: Vec<Edit>) {
        if self.warn_broken() {
            return;
        }
        let said = self.texts.presets.saved.clone();
        self.save_preset(edits, said);
    }

    /// 关窗：回列表；从 `/preset` 的框直接进来的回对话。
    #[optimize(size)]
    pub(in crate::settings) fn close_form(&mut self) {
        let Some(open) = &mut self.presets else {
            return;
        };
        open.form = None;
        if open.direct {
            open.leave = true;
        }
    }

    /// 通用页「默认预设」那一项（`sessions.default`）：照现在有的预设开选择窗。
    #[optimize(size)]
    pub(in crate::settings) fn choose_default_preset(&mut self, title: String) {
        let listed = self.presets_listed();
        let names: Vec<String> = listed.names().map(|name| self.preset_shown(name)).collect();
        let current = listed.names().position(|name| name == listed.default);
        let choose = popup::Choose::new(title, names, current);
        self.popup = Some(Popup::new(
            Window::Choose(choose),
            Target::Item(DEFAULT.to_string()),
        ));
    }

    /// 「默认预设」的选择窗里选的第 `at` 个是哪个预设。
    #[optimize(size)]
    pub(in crate::settings) fn default_preset_at(&self, at: usize) -> Option<String> {
        self.presets_listed().names().nth(at).map(str::to_string)
    }
}
