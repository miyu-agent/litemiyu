//! 设置页在子进程里（CF-1，`crate::embed`）：对话这一头记下要开哪一页、子进程退出以后照盘上的配置换上；子进程那一头（`litemiyu
//! config` 嵌在对话里起的）关上设置页时不叫引擎，记下要交回的，退出前写回报。

use std::io;

use super::App;
use crate::core::Command;
use crate::embed::{Child, Ended, Page, Report};

/// 子进程这一头：交接来的、要交回的（[`App::embedded`]）。
#[derive(Debug)]
pub struct Inside {
    /// 对话进程交来的。
    pub child: Child,
    /// 要交回的。
    pub report: Report,
}

impl App {
    /// 对话里要开设置页（`/config`、`/preset` 的框里 `e`、`a`、空格，第一次运行的开头）：记下，主循环办完这一批、画下一帧以前去起
    /// 子进程（`run.rs`）。
    pub fn open_config(&mut self, page: Page) {
        self.embed = Some(page);
    }

    /// 起子进程这一下本身失败了（`run/inside.rs`）：退回在这个进程里开设置页，同 CF-1 以前（只有这一次才把设置页的代码装进来）。
    /// 关上时照同进程的那一路（`settings.rs` 的 `close_settings`）。
    #[optimize(size)]
    pub fn config_in_process(&mut self, page: Page) {
        use crate::settings::{Outcome, PresetTarget, Settings};
        let mut opened = Settings::open(self.config.language.code(), Outcome::Back);
        match page {
            Page::Opening => {
                // 开头碰上读不懂的配置：同改前进全屏以前那样说清第几行、退出（离开全屏以后打出来）。
                let language = self.config.language.code().to_string();
                if let Some(said) = super::settings_blocked(&opened, &language, (false, true)) {
                    self.blocked = Some(said);
                    self.quit = true;
                    return;
                }
                if let Ok(settings) = &mut opened {
                    settings.shell_step = self.opening_shell.take();
                }
                self.opening_opened(opened);
            }
            Page::Menu => self.settings_opened(opened),
            Page::PresetNew | Page::PresetEdit(_) | Page::PresetView(_) => {
                self.settings_opened(opened);
                if let Some(settings) = &mut self.settings {
                    settings.open_preset(match page {
                        Page::PresetEdit(name) => PresetTarget::Edit(name),
                        Page::PresetView(name) => PresetTarget::View(name),
                        _ => PresetTarget::New(None),
                    });
                    self.boxes.presets_return = true;
                }
            }
        }
    }

    /// 子进程起不来（写不了回报的文件、起不了等它的线程）：提示一句，留在对话；从 `/preset` 的框进去的回那个框。
    #[optimize(size)]
    pub fn config_unstarted(&mut self, page: &Page, error: &io::Error) {
        let texts = self.config.text();
        let said = texts
            .settings_unstarted
            .replace("{why}", &texts.why(&error.to_string()));
        self.hint(said, false);
        if page.is_preset_page() {
            self.boxes.presets_return = true;
            self.presets_back(None);
        }
    }

    /// 子进程退出了（`run.rs` 已经接回终端、要整帧重画）：照盘上的配置把终端自己的几项、界面语言、默认模型、默认预设换上；存过的
    /// 叫引擎换上新配置；没存上的说一句；还没拉完列表的几家照 `/model` 那一路在后台接着拉；开头里要退出的退出；从 `/preset` 的框
    /// 进去的回那个框，停在刚编辑的那一个上。没照约定交回的（崩了、被杀、换成了别的版本的程序）说一句，照盘上的重读（它可能存过）。
    #[optimize(size)]
    pub fn config_back(&mut self, ended: Ended) {
        let is_preset_page = ended.page.is_preset_page();
        self.reload_config();
        let Some(report) = ended.report else {
            let why = match &ended.status {
                Err(error) => error.to_string(),
                Ok(status) => status.to_string(),
            };
            let texts = self.config.text();
            let said = texts.settings_ended.replace("{why}", &texts.why(&why));
            self.hint(said, false);
            // 存没存过不知道：叫引擎照盘上的重读一遍（没变的不碍事）。
            self.link.core.send(Command::Reconfigure);
            if is_preset_page {
                self.boxes.presets_return = true;
                self.presets_back(None);
            }
            return;
        };
        if let Some(said) = report.blocked {
            // 开头开不了（配置读不懂）：退出，离开全屏以后照原话打出来（同改前进全屏以前就退出）。
            if ended.page == Page::Opening {
                self.blocked = Some(said);
                self.quit = true;
                return;
            }
            self.hint(said, false);
        }
        if let Some(why) = report.unsaved {
            let texts = self.config.text();
            let said = texts.settings_not_saved.replace("{why}", &texts.why(&why));
            self.hint(said, false);
        }
        if report.changed {
            self.link.core.send(Command::Reconfigure);
        }
        if !report.lists.is_empty() {
            self.lists.after_settings();
        }
        if report.quit {
            self.quit = true;
        }
        if is_preset_page {
            self.boxes.presets_return = true;
            self.presets_back(report.preset);
        }
    }

    /// 照盘上的配置换上界面这一头的几样（同起来时 `run.rs` 那两步：`settings::startup::read`、`settings::prefs::apply`）。
    #[optimize(size)]
    fn reload_config(&mut self) {
        let Ok(table) = crate::language::LanguageTable::builtin() else {
            return;
        };
        let startup = crate::settings::startup::read(&table, |name| std::env::var(name).ok());
        // 手动选了和系统一样的语言（或者改回自动）也换：收起那一行的说法照是不是自动挑（CT-9g）。
        if (startup.language != self.config.language || startup.auto != self.config.auto)
            && let Ok(config) = crate::config::Config::load(&startup.language, startup.auto)
        {
            self.config = config;
            self.link.core.language(self.config.language.code());
        }
        crate::settings::prefs::apply(&mut self.config, |key| startup.tui(key));
        // 有配置文件、里面没有默认的聊天模型了（删一家供应商、一个模型时连带清掉了，DP-1）：底栏不再写它。
        if startup.chat.is_some() || startup.configured {
            self.link.default_effort.clone_from(&startup.effort);
            self.chat_configured(startup.chat.clone());
        }
        self.link.default_preset = startup.preset.clone();
    }

    /// 子进程这一头：关上设置页时（`settings.rs` 的 `close_settings`）记下要交回的，不叫引擎。
    pub(super) fn inside_closed(
        &mut self,
        changed: bool,
        edited: Option<String>,
        lists: Vec<String>,
    ) {
        if let Some(inside) = &mut self.embedded {
            inside.report.changed |= changed;
            inside.report.preset = edited.or(inside.report.preset.take());
            inside.report.lists.extend(lists);
        }
    }

    /// 子进程这一头：写线程写完一件（关上以后、退出前等写完时）：没写成的原因、写成以后要列模型的几家记下。
    pub(super) fn inside_written(&mut self, done: crate::settings::writer::Done) {
        let Some(inside) = &mut self.embedded else {
            return;
        };
        use crate::settings::writer::After;
        match (done.result, done.after) {
            (Err(why), _) => inside.report.unsaved = Some(why),
            (Ok(_), After::Lists(_, ids)) => inside.report.lists.extend(ids),
            (Ok(_), _) => {}
        }
    }

    /// 子进程这一头：退出以前写回报，交回退出码（`run.rs` 的 `leave`）。
    #[optimize(size)]
    pub fn inside_leave(&mut self) -> Option<u8> {
        let inside = self.embedded.as_mut()?;
        inside.report.quit |= self.quit_all;
        inside.report.lists.sort();
        inside.report.lists.dedup();
        crate::embed::write_report(&inside.child, &inside.report);
        let code = crate::embed::CODE_BASE
            | u8::from(inside.report.changed)
            | (u8::from(inside.report.quit) << 1);
        Some(code)
    }
}
