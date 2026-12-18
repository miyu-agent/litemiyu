//! 技能页、MCP 页（`docs/00-设计.md` 第五节第 10、11、13 条）和工具页（CT-10）：主菜单里排在照清单画的几页后面，不照清单画。
//! 一个技能、一个服务、一件随程序装的工具一行：名字、开关（`features.skill-<名字>`、`features.mcp-<服务名>`、`features.<名字>`，
//! 没写的算开）、状态；`Enter` 或空格开关，存进配置，下一轮生效。
//!
//! 照 Miyu 终端的 MCP 页（`settings/pages/mcp.rs`：一个服务一行，名字、状态、几件工具）；Miyu 的登录、登出（OAuth）不带。
//! LiteMiyu 的服务调到才起、起在会话里，配置界面看不到在不在跑：状态写的是怎么起（命令、网址）和上次列到几件工具（缓存）。
//! Miyu 终端没有技能页（技能在软件包里管），照 MCP 页的样子画。读技能目录、配置只在进这两页时做。

use crate::compat::config::Value;
use crate::compat::settings::Edit;
use crate::compat::skills;
use lm2_core::mcp::{McpServer, Reach, configured};

use super::texts::{ExtraTexts, fill};
use super::{Settings, Tone};

/// 不照清单画的几页。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extra {
    /// 预设（`presets.rs`，LM-29）：不是一行一个开关的那种，按键、画法另有一套。
    Presets,
    /// 随程序装的工具（CT-10）：没装的不列（同 MCP 页）。
    Tools,
    /// 技能。
    Skills,
    /// MCP。
    Mcp,
}

/// 这几页，照主菜单里的先后（预设在最前：它管的就是后面几页的东西和内置工具；工具页挨着预设；MCP 在技能前，同 Miyu；技能页是
/// LiteMiyu 多的，挨着它）。
pub const EXTRAS: [Extra; 4] = [Extra::Presets, Extra::Tools, Extra::Mcp, Extra::Skills];

/// 一页里的一行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// 名字（功能编号里的那一段）。
    pub name: String,
    /// 给人看的名字（技能写了的照语言挑；没写的同 `name`）。
    pub shown: String,
    /// 开着没有。
    pub on: bool,
    /// 状态：说明、怎么起、上次列到几件工具。
    pub state: String,
}

/// 进页时读的一份。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listed {
    /// 能开关的几行。
    pub entries: Vec<Entry>,
    /// 读不成的：一行一句（已经照语言写好）。
    pub broken: Vec<String>,
}

/// 配置的字 `text` 里有没有 MCP 服务：写对了的、写错了的（MCP 页照行号列出来）都算。
#[optimize(size)]
pub(super) fn any_server(text: &str) -> bool {
    let (servers, problems) = configured(text);
    !servers.is_empty() || !problems.is_empty()
}

impl Settings {
    /// 主菜单第 `entry` 页是不是多出来的那两页之一。
    #[optimize(size)]
    pub fn extra(&self, entry: usize) -> Option<Extra> {
        match self.layout().get(entry) {
            Some(super::Entry::Extra(extra)) => Some(*extra),
            _ => None,
        }
    }

    /// 主菜单一共几页。
    #[optimize(size)]
    pub fn entries(&self) -> usize {
        self.layout().len()
    }

    /// 进那一页：读一次要列的（画的时候照它，不每帧读盘）。
    #[optimize(size)]
    pub(super) fn enter_extra(&mut self, extra: Extra) {
        self.extra_list = self.listed(extra);
    }

    /// 读那一页要列的。
    #[optimize(size)]
    fn listed(&self, extra: Extra) -> Listed {
        match extra {
            Extra::Skills => self.skills_listed(),
            Extra::Mcp => self.mcp_listed(),
            Extra::Tools => self.tools_listed(),
            // 预设页不走这里（`presets.rs`）。
            Extra::Presets => Listed::default(),
        }
    }

    /// 功能 `feature` 的开关：没写的算开。
    #[optimize(size)]
    fn switched(&self, feature: &str) -> bool {
        !matches!(
            self.snapshot.written.get(&format!("features.{feature}")),
            Some(Value::Bool(false))
        )
    }

    /// 随程序装的工具（CT-10）：照名字排；开关是 `features.<名字>`，没写的照改名以前的 `features.skill-<名字>`（联网原来是技能）。
    #[optimize(size)]
    fn tools_listed(&self) -> Listed {
        let texts = &self.texts.extras;
        let entries = self
            .bundled
            .iter()
            .map(|name| {
                let new = self
                    .snapshot
                    .written
                    .contains_key(&format!("features.{name}"));
                let on = match new {
                    true => self.switched(name),
                    false => self.switched(&format!("skill-{name}")),
                };
                let (shown, state) = match name.as_str() {
                    lm2_core::presets::WEB => (texts.web[0].clone(), texts.web[1].clone()),
                    _ => (name.clone(), String::new()),
                };
                Entry {
                    name: name.clone(),
                    shown,
                    on,
                    state,
                }
            })
            .collect();
        Listed {
            entries,
            broken: Vec::new(),
        }
    }

    /// 技能：人自己放的、自带的，照名字排；读不成的照路径列。
    #[optimize(size)]
    fn skills_listed(&self) -> Listed {
        let texts = &self.texts.extras;
        let (found, skipped) = skills::find(self.service.paths());
        let entries = found
            .into_iter()
            .map(|skill| {
                let head = skill.head;
                let pick = |table: &std::collections::BTreeMap<String, String>| {
                    table
                        .get(&self.language)
                        .or_else(|| table.get("en"))
                        .cloned()
                };
                let mut state = pick(&head.summary).unwrap_or(head.description);
                if skill.shipped {
                    state = format!("{} · {state}", texts.shipped);
                }
                Entry {
                    on: self.switched(&format!("skill-{}", head.name)),
                    shown: pick(&head.display_name).unwrap_or_else(|| head.name.clone()),
                    name: head.name,
                    state,
                }
            })
            .collect();
        let broken: Vec<String> = skipped
            .into_iter()
            .map(|one| {
                fill(
                    &texts.unreadable,
                    &[("what", &one.path.display().to_string())],
                )
            })
            .collect();
        Listed { entries, broken }
    }

    /// MCP 服务：照配置里的 `[mcp.<名字>]`，写错的照行号列。
    #[optimize(size)]
    fn mcp_listed(&self) -> Listed {
        let texts = &self.texts.extras;
        let text = std::fs::read_to_string(self.service.paths().config_file()).unwrap_or_default();
        let (servers, problems) = configured(&text);
        let entries = servers
            .iter()
            .map(|server| Entry {
                name: server.name.clone(),
                shown: server.name.clone(),
                on: self.switched(&server.feature_id()),
                state: Self::mcp_state(texts, &self.service.paths().cache, server),
            })
            .collect();
        let broken = problems
            .iter()
            .map(|problem| {
                let line = problem
                    .line
                    .map_or_else(String::new, |line| line.to_string());
                fill(
                    &texts.mcp_broken,
                    &[("line", &line), ("why", &self.why(problem.code.as_str()))],
                )
            })
            .collect();
        Listed { entries, broken }
    }

    /// 配置里被忽略的配置项（主菜单最下面红字列出来，2026-11-30 帮手一百零五）：哪一项、为什么，一行一句，照在文件里的先后；
    /// 默认预设写的名字现在没有的接在最后。认法同第一句话以后的那条提示（`core/engine/checkup.rs`），照这一刻的配置算，
    /// 不读盘。整份读不懂的（[`super::Snapshot::broken`]）不列：那时状态行另有一句。
    #[optimize(size)]
    pub fn ignored_lines(&self) -> Vec<String> {
        Self::ignored_of(&self.texts.extras, &self.snapshot)
    }

    /// [`Settings::ignored_lines`] 的规矩，照 `snapshot` 算：手机上的设置首页（ACP 的 `_litemiyu/settings/list` 的 `ignored`，
    /// `remote/settings.rs`）也照它列（2026-12-07 帮手一百一十四从方法里拆出来，字、先后没变）。
    #[optimize(size)]
    pub(crate) fn ignored_of(
        texts: &ExtraTexts,
        snapshot: &crate::compat::settings::Snapshot,
    ) -> Vec<String> {
        use crate::compat::config::problems::{Code, problems};
        let text = &snapshot.text;
        let Ok(doc) = lm2_core::toml::parse(text.trim_start_matches('\u{feff}')) else {
            return Vec::new();
        };
        if snapshot.broken.is_some() {
            return Vec::new();
        }
        let line = |key: &str, why: &str| {
            fill(
                &texts.ignored,
                &[("key", &crate::cli::clean(key)), ("why", why)],
            )
        };
        let mut lines: Vec<String> = problems(
            crate::compat::config::ITEMS,
            &doc.entries,
            &snapshot.written,
        )
        .into_iter()
        .map(|problem| {
            let why = match problem.code {
                Code::Bad => &texts.ignored_why[0],
                Code::BadSegment => &texts.ignored_why[1],
                Code::Unknown => &texts.ignored_why[2],
                Code::Retired => &texts.ignored_why[4],
            };
            line(&problem.key, why)
        })
        .collect();
        if let (_, Some(name)) = lm2_core::presets::default_of(&doc) {
            let why = fill(
                &texts.ignored_why[3],
                &[("name", &crate::cli::clean(&name))],
            );
            lines.push(line(lm2_core::presets::DEFAULT, &why));
        }
        lines
    }

    /// 一个服务的状态：怎么起，上次列到几件工具。ACP 的 `_litemiyu/mcp/list`（`acp_ext/mcp.rs`）也照它写，所以不借 `self`
    /// （2026-12-07 帮手一百一十四：原来是方法，取 `self.texts.extras` 和缓存目录；字、先后没变）。
    #[optimize(size)]
    pub(crate) fn mcp_state(
        texts: &ExtraTexts,
        cache: &std::path::Path,
        server: &McpServer,
    ) -> String {
        let reach = match &server.reach {
            Reach::Command { command, .. } => fill(&texts.command, &[("what", &command.join(" "))]),
            Reach::Url { url, .. } => fill(&texts.url, &[("what", url)]),
        };
        let tools = match lm2_core::mcp::remembered_tools(cache, server) {
            Some(n) => fill(&texts.tools, &[("n", &n.to_string())]),
            None => texts.never.clone(),
        };
        format!("{reach} · {tools}")
    }

    /// 多出来的那一页的按键：上下挪、`Enter` 或空格开关、`Esc` `q` `←` 回主菜单。
    #[optimize(size)]
    pub(super) fn extra_key(
        &mut self,
        page: usize,
        at: usize,
        extra: Extra,
        key: crate::term::event::KeyEvent,
    ) {
        use crate::term::event::KeyCode;
        // 按一个键先清掉上一句，正在办的留着（同 Miyu `pages/keys.rs` 的 `section_key`）。
        self.status = self.status.take().filter(|(_, tone)| *tone == Tone::Busy);
        let count = self.extra_list.entries.len();
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Left | KeyCode::Char('h') => {
                self.view = super::View::Menu(page);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let at = (at + 1).min(count.saturating_sub(1));
                self.view = super::View::Page { page, at };
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.view = super::View::Page {
                    page,
                    at: at.saturating_sub(1),
                };
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                if let Some(entry) = self.extra_list.entries.get(at).cloned() {
                    self.switch(extra, &entry);
                }
            }
            _ => {}
        }
    }

    /// 开关一个：存进配置。
    #[optimize(size)]
    fn switch(&mut self, extra: Extra, entry: &Entry) {
        if self.warn_broken() {
            return;
        }
        let key = match extra {
            Extra::Skills => format!("features.skill-{}", entry.name),
            Extra::Mcp => format!("features.mcp-{}", entry.name),
            Extra::Tools => format!("features.{}", entry.name),
            // 预设页不走这里（`presets.rs`）。
            Extra::Presets => return,
        };
        let mut edits = vec![Edit::Set(key, Value::Bool(!entry.on))];
        // 随程序装的工具改名以前的键（`skill-<名字>`）一起去掉：存的照新的键。
        let old = format!("features.skill-{}", entry.name);
        if extra == Extra::Tools && self.snapshot.written.contains_key(&old) {
            edits.push(Edit::Unset(old));
        }
        let said = self
            .texts
            .applies
            .get("next_turn")
            .cloned()
            .unwrap_or_default();
        match self.save_edits(edits, None, super::writer::After::Say(said)) {
            Ok(()) => self.extra_list = self.listed(extra),
            Err(why) => {
                let said = fill(&self.texts.failed, &[("why", &why)]);
                self.status = Some((said, Tone::Bad));
            }
        }
    }
}

#[cfg(test)]
mod tests;
