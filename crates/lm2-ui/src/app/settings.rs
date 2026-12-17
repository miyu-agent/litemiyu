//! 配置界面和对话界面接在这里（Miyu 终端 `app/settings.rs`）：开着时终端的事件都交给它，关了回对话；存过的叫引擎换上新的
//! 配置。画的那一头在 `ui/mod.rs` 的 `draw` 开头。

use crate::term::event::{Event, KeyEventKind};

use super::App;
use crate::core::Command;
use crate::settings::{Outcome, Settings};

impl App {
    /// 打开了配置界面（`litemiyu config` 的进程里：单独起来的、对话里起的子进程，`run.rs`；测试照别处的数据目录开）。对话进程不开
    /// 它，对话里的设置页在子进程里（CF-1，`app/embed.rs`）。上一次关掉时还没写完的（[`App::close_settings`]）交给
    /// 这一份接着收：新改的排在它后面、同一条写线程写（两条写线程不同时改同一份 `config.toml`），那一次的「改过了」也接上，
    /// 关掉时一起叫引擎换上（2026-11-28 帮手八十三，清单丁 4：原来新开一条写线程，关掉时把还没写完的那一条盖掉）。
    pub(crate) fn settings_opened(&mut self, opened: Result<Settings, String>) {
        match opened {
            Ok(mut settings) => {
                // 后台拉模型列表记的「拉过」和 `/model` 共用一份（每家最多一分钟拉一次）。
                settings.claims = self.lists.claims.clone();
                if let Some((writer, changed)) = self.writes.take() {
                    settings.writer = writer;
                    settings.changed |= changed;
                }
                self.settings = Some(Box::new(settings));
            }
            Err(why) => self.hint(why, false),
        }
    }

    /// 第一次运行的开头（`settings/opening.rs`）：配置界面停在开头那几屏，走完了直接回对话。开不了的照原因提示一句。配置界面
    /// 是 `run.rs` 进全屏以前先开好的（开不了、配置读不懂的不进全屏，[`settings_blocked`]）。
    pub(crate) fn opening_opened(&mut self, opened: Result<Settings, String>) {
        self.settings_opened(opened);
        if let Some(open) = &mut self.settings {
            open.start_opening();
        }
    }

    /// 存过（改了就算，写盘在写线程里）：终端自己的几项（按键模式、时间线、明暗、铺底色……）照现在的值当场换上；写完读回的
    /// 不一样（没存成，退回了）的再换一次。「明暗」的挑选窗开着、挪了光标的，照光标那一档换（预览，`settings/preview.rs`，
    /// 不写盘）；窗关了照配置的值换回来。
    pub(super) fn apply_saved(&mut self) {
        let Some(settings) = &mut self.settings else {
            return;
        };
        let restyle = settings.restyle();
        if std::mem::take(&mut settings.saved) | restyle {
            crate::settings::prefs::apply(&mut self.config, |key| settings.looks(key));
        }
    }

    /// 回对话：存过的叫引擎换上新配置；还有没写完的，写线程留着接着写，写完再叫（引擎照盘上的读，`poll_closed_writes`）。
    #[optimize(size)]
    pub(super) fn close_settings(&mut self) {
        let Some(settings) = self.settings.take() else {
            return;
        };
        // 预览着关的（挑选窗还开着就退了）：照配置的值换回来，预览的那一档不留。
        if !settings.looked.is_empty() {
            let resolved = &settings.snapshot.resolved;
            crate::settings::prefs::apply(&mut self.config, |key| {
                resolved.get(key).map(|(value, _)| value.clone())
            });
        }
        // 默认的聊天模型照配置界面里的值换（开头里接好的那一家、模型页改的）：还没开会话的底栏当场写（Miyu 引导走完、
        // 配置变了以后的 `refresh_effort`）。删一家供应商、一个模型时连带清掉了的（DP-1）不再写；配置读不懂的照旧。
        if settings.snapshot.broken.is_none() {
            let chat = match settings.snapshot.resolved.get("models.chat") {
                Some((crate::compat::config::Value::Text(chat), _)) => Some(chat.to_string()),
                _ => None,
            };
            self.link.default_effort = chat.as_deref().and_then(|chat| {
                let (provider, model) = chat.split_once('/')?;
                let key = crate::compat::config::key::fill(
                    "providers.<id>.models.<model>.effort",
                    &[provider, model],
                );
                match settings.snapshot.resolved.get(&key) {
                    Some((crate::compat::config::Value::Text(level), _)) if !level.is_empty() => {
                        Some(level.to_string())
                    }
                    _ => None,
                }
            });
            self.chat_configured(chat);
        }
        // 默认预设照配置界面里的值换：首页当场照它写（`presets.rs`）。
        let default = settings.presets_listed().effective_default().to_string();
        self.link.default_preset =
            Some(default).filter(|name| name != crate::compat::presets::FULL);
        let changed = settings.changed;
        let edited = settings.preset_edited();
        if self.embedded.is_some() {
            // 对话里起的子进程（CF-1）：不叫引擎（不起它），改没改过、编辑的预设、还没拉完列表的几家交回对话进程；写线程留着，退出前
            // 写完（`run.rs` 的 `leave`）。
            let lists = settings.lists_pending();
            let writer = settings.into_writer();
            if writer.busy() {
                self.writes = Some((writer, changed));
            }
            return self.inside_closed(changed, edited, lists);
        }
        let writer = settings.into_writer();
        if writer.busy() {
            self.writes = Some((writer, changed));
            // 之后发给引擎的先排着，写完、换上新配置以后照先后发（`core::Core::hold`）。
            self.link.core.hold();
        } else if changed {
            self.link.core.send(Command::Reconfigure);
        }
        self.send_after_writes();
        // 从 `/preset` 的框里进来的：回到那个框（`presets.rs`）。
        self.presets_back(edited);
    }

    /// 关了配置界面以后接着收写完了的：没存成的提示一句；都写完了叫引擎换上新配置。
    pub(super) fn poll_closed_writes(&mut self) {
        let Some((writer, _)) = &mut self.writes else {
            return;
        };
        let mut failed = None;
        let mut dones = Vec::new();
        while let Some(done) = writer.try_done() {
            if let Err(why) = &done.result {
                failed = Some(why.clone());
            }
            dones.push(done);
        }
        let idle = !writer.busy();
        if self.embedded.is_some() {
            // 子进程（CF-1）：说不了话（马上退出），记进回报；不叫引擎。
            for done in dones {
                self.inside_written(done);
            }
            if idle {
                self.writes = None;
            }
            return;
        }
        if let Some(why) = failed {
            let texts = self.config.text();
            let said = texts.settings_not_saved.replace("{why}", &texts.why(&why));
            self.hint(said, false);
        }
        if idle
            && let Some((_, changed)) = self.writes.take()
            && changed
        {
            self.link.core.send(Command::Reconfigure);
        }
        self.send_after_writes();
    }

    /// 配置写完了（写成、没写成都算：没写成的照盘上那一份，[`App::poll_closed_writes`] 已经说了没存上）、该叫引擎换的叫过了：
    /// 关配置界面以后排着的命令照先后发（`core::Core::hold`；帮手一百二十，2026-12-01：原来说的话当场发，排在「换配置」前面，
    /// 改了地址以后紧接着的一句发到了旧地址）。又开了配置界面（接着用那条写线程，`settings_opened`）的等它关了再发。
    fn send_after_writes(&mut self) {
        if self.writes.is_some() || self.settings.is_some() {
            return;
        }
        self.link.core.release();
    }

    /// 等还没写完的配置写完，最多等到 `until`；交回到点时还剩没写完的。
    pub fn finish_writes(&mut self, until: std::time::Instant) -> bool {
        loop {
            let Some((writer, _)) = &mut self.writes else {
                return false;
            };
            if !writer.busy() {
                break;
            }
            if !writer.wait(until) {
                return true;
            }
            if self.embedded.is_some() {
                // 子进程（CF-1）：写完的记进回报（没写成的原因、写成以后要列模型的几家）。
                self.poll_closed_writes();
            } else {
                while writer.try_done().is_some() {}
            }
        }
        if self.embedded.is_some() {
            self.poll_closed_writes();
        }
        false
    }

    /// 配置界面开着时收一个终端事件：回对话的关掉它（存过的叫引擎换上新配置），要退出的退出。
    pub(super) fn settings_event(&mut self, event: &Event) {
        // `Ctrl+V`、`Alt+V`：同对话的输入框，程序自己读系统剪贴板（不挡界面，`clip_wait.rs`），读到的字照终端送来的粘贴交给
        // 配置界面（首次引导的密钥、编辑的小窗、模型的表单、筛选：正在写的那一处收下）。原来配置界面不认这两个键，按了什么都
        // 不发生（2026-11-28 用户：首次引导里密钥粘贴不进去）。
        if let Event::Key(key) = event
            && key.kind != KeyEventKind::Release
            && super::keys::is_paste(key)
        {
            return self.paste_clipboard();
        }
        let Some(settings) = &mut self.settings else {
            return;
        };
        // 窗口太小、这一帧只写了「窗口太小」（`ui/settings`，清单己 3）：看不见在哪、按了什么，会改状态的键、鼠标、粘贴都不收；
        // 退出的键（`Ctrl+C`、`Ctrl+D`）照收，窗口变大照常。
        if settings.cramped.get() && !quits(event) && !matches!(event, Event::Resize(..)) {
            return;
        }
        let outcome = settings.handle(event);
        let editing = settings.editing.take();
        self.apply_saved();
        match outcome {
            Outcome::Stay => {}
            Outcome::Back => {
                self.close_settings();
                // 只走配置引导的：引导走完了，退出（没写完的收尾时接着写完，`main.rs`）。
                self.quit |= self.setup_only;
            }
            Outcome::Quit => {
                self.quit = true;
                self.quit_all = true;
            }
        }
        // 写几行字的窗里按了 `Ctrl+G`：写进临时文件，让出终端开编辑器（`compose.rs`），退出以后读回来放回窗里。
        if let Some(text) = editing {
            self.edit_sheet(&text);
        }
    }
}

/// 进全屏以前（`run.rs`）：要开的配置界面开不了、开头碰上读不懂的 `config.toml` 的，交回给人看的一句（照 `language` 写），
/// 程序带着它以非零退出，不进全屏（清单己 3，2026-11-28 帮手八十三）。`needed` 是只为配置来的（`litemiyu config`、shell 集成
/// 请来的配置引导）：开不了就没有别的可做，原来落进对话界面、只提示一句。`opening` 是要走开头：配置读不懂时开头一步都存不了，
/// 原来红字是没翻译的原话，下次启动还进开头；对话那边也读不了这份配置，进去了一样用不了，所以说清第几行、退出，改好再开。
pub fn settings_blocked(
    opened: &Result<Settings, String>,
    language: &str,
    (needed, opening): (bool, bool),
) -> Option<String> {
    match opened {
        Err(why) if needed => Some(crate::human::why::table(language).say(why)),
        Ok(settings) if opening => {
            let (line, column) = settings.snapshot.broken?;
            Some(crate::settings::texts::fill(
                &settings.texts.broken,
                &[("line", &line.to_string()), ("column", &column.to_string())],
            ))
        }
        _ => None,
    }
}

/// 配置界面里退出的键：`Ctrl+C`、`Ctrl+D`（`settings/events.rs` 的 `key`）。
fn quits(event: &Event) -> bool {
    use crate::term::event::{KeyCode, KeyEventKind, KeyModifiers};
    matches!(event, Event::Key(key)
        if key.kind != KeyEventKind::Release
            && key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c' | 'd')))
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "config_order_tests.rs"]
mod order_tests;
