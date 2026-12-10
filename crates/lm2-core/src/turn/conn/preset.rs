//! 会话的预设在连供应商那一头（阶段 3 P7，[`crate::presets`]），连同回合开始照技能列表写系统提示（[`Conn::pin`]）。从 `conn.rs`
//! 挪出来：那一份超了 500 行。

use std::borrow::Cow;

use super::{Conn, with_venue};
use crate::mcp;
use crate::prompt;

impl Conn {
    /// 会话的预设（阶段 3 P7）：开会话时照 `meta.json` 交（全部功能的不用交）。自带的工具只留它开着的；无功能的系统提示不写技能
    /// 列表、本机那一行，也不读 MCP 服务（同旧程序 `bare`）。自己定义的关了用户身份、本机系统、Harness 版本的（「注入环境信息」，
    /// 2026-11-28），还没照技能列表写过的系统提示照它重写一份（照写过的，下一个回合开始 [`Conn::pin`] 照它写）。
    pub fn set_preset(&mut self, preset: crate::presets::Chosen) {
        self.builtin = Cow::Owned(crate::presets::tools_of(&self.builtin, &preset));
        if !preset.tells(crate::presets::Fact::Profile) {
            self.profile = None;
        }
        let system = match preset.is_bare() {
            true => {
                *self.pinned.borrow_mut() = Some(None);
                prompt::system_bare(&self.paths.config)
            }
            false if !system_full(&preset) && self.pinned.borrow().is_none() => {
                prompt::system_told(&self.paths.config, self.profile.as_deref(), None, &preset)
            }
            false => self.base_system.borrow().clone(),
        };
        *self.base_system.borrow_mut() = system.clone();
        self.preset = preset;
        // 写进 Vec 不会出错。
        let _ = self.rebuild(Some((system, self.builtin.clone())));
    }

    /// 会话当中换预设（2026-11-30，`/preset`；主会话、不是应急模式）：照新的预设从头备一份，同开会话时照它备的那一份
    /// （[`Conn::set_preset`]）逐字节一样：自带的工具从全部的那一份重新筛；用户身份照新预设（关了的不带，原来关着、现在开的照这时的
    /// 配置读）；系统提示照新预设写，技能列表下一个回合开始照日志里新定下的那一份接上（[`Conn::pin`]、[`crate::prompt::repin`]）；
    /// 无功能的照无功能的那一份。MCP 服务：读过的照新预设重读一份，配置一样的服务接着用旧的那一个，新预设关掉的当场整组停掉，新开的
    /// 当场在后台起来列工具（同会话第一个回合开始时）；还没读过的到第一个回合开始照新预设读。模型、思考强度不变。
    pub fn switch_preset(&mut self, preset: crate::presets::Chosen) {
        use crate::presets::Fact;
        let all = prompt::tools();
        self.builtin = match preset {
            crate::presets::Chosen::Full => all,
            _ => Cow::Owned(crate::presets::tools_of(&all, &preset)),
        };
        match preset.tells(Fact::Profile) {
            true if self.profile.is_none() => self.profile = prompt::profile::read(&self.paths),
            true => {}
            false => self.profile = None,
        }
        let system = match preset.is_bare() {
            true => {
                *self.pinned.borrow_mut() = Some(None);
                prompt::system_bare(&self.paths.config)
            }
            false => {
                *self.pinned.borrow_mut() = None;
                prompt::system_told(&self.paths.config, self.profile.as_deref(), None, &preset)
            }
        };
        *self.base_system.borrow_mut() = system.clone();
        self.preset = preset;
        // 应急模式没有 MCP 服务（[`crate::rescue`]）。
        if !crate::rescue::on()
            && let Some(old) = self.mcp.servers.take()
        {
            let fresh = mcp::Servers::read_preset(&self.paths, &self.mcp.handed, &self.preset);
            let fresh = match &old {
                Some(old) => fresh.reusing(old),
                None => fresh,
            };
            drop(old);
            let servers = (!fresh.is_empty()).then(|| {
                fresh.warm();
                std::sync::Arc::new(fresh)
            });
            let _ = self.mcp.servers.set(servers);
        }
        // 写进 Vec 不会出错。
        let _ = self.rebuild(Some((system, self.builtin.clone())));
    }

    /// 换模型、换配置（新的 `Conn`）时接过旧的那一份：给模型的工具照旧（预设、应急模式、普通子代理筛过的那一份）、预设、子代理
    /// 接在系统提示里的那一段、无功能的系统提示、这个会话的思考强度，连同 MCP 服务（[`Conn::take_mcp_from`]）。同旧程序：换模型
    /// 不换会话的快照，预设、工具面照开会话时定下的（帮手四十五补：原来换了模型以后一律照全部功能给）。
    pub fn succeed(&mut self, old: &mut Conn) {
        self.builtin = old.builtin.clone();
        self.preset = old.preset.clone();
        self.venue.clone_from(&old.venue);
        // 用户身份照旧（会话中途改了配置的不换，同 `prompt.md` 照旧那一份）：新读到的不一样的，系统提示也照旧那一份。
        let profile_moved = self.profile != old.profile;
        self.profile.clone_from(&old.profile);
        self.set_effort(old.session_effort().map(str::to_owned));
        if self.preset.is_bare()
            || self.venue.is_some()
            || !system_full(&self.preset)
            || profile_moved
        {
            *self.base_system.borrow_mut() = old.base_system.borrow().clone();
            *self.pinned.borrow_mut() = old.pinned.borrow().clone();
        }
        let system = self.base_system.borrow().clone();
        // 写进 Vec 不会出错。
        let _ = self.rebuild(Some((system, self.builtin.clone())));
        self.take_mcp_from(old);
    }

    /// 普通子代理不带用户身份（同 Miyu）：带着的照没有它重写一份系统提示（这时还没照技能列表写过）。
    pub(super) fn drop_profile(&mut self) {
        if self.profile.take().is_some() && !self.preset.is_bare() {
            *self.base_system.borrow_mut() =
                prompt::system_told(&self.paths.config, None, None, &self.preset);
        }
    }

    /// 替看不了图的模型看图的那一次请求（`turn/sight.rs`，同旧程序 `assemble/vision.rs`）：不带 system、不带工具。
    pub(in crate::turn) fn plain(&mut self) {
        self.builtin = Cow::Borrowed("[]");
        *self.base_system.borrow_mut() = String::new();
        *self.pinned.borrow_mut() = Some(None);
        let _ = self.mcp.servers.set(None);
        // 写进 Vec 不会出错。
        let _ = self.rebuild(Some((String::new(), Cow::Borrowed("[]"))));
    }

    /// 会话的预设。
    pub fn preset(&self) -> &crate::presets::Chosen {
        &self.preset
    }

    /// 自带的工具里有没有叫 `name` 的（阶段 3 P6：会话认不认 `/loop` 照有没有 `schedule_wakeup`）。
    pub fn offers(&self, name: &str) -> bool {
        self.builtin.contains(&format!("\"name\":\"{name}\""))
    }

    /// 这个模型这时用不上（`setup/usable.rs`）：旧程序的原话；用得上的是 `None`。回合、旁路的请求照它不发（`turn.rs`、
    /// `turn/request.rs`）。
    pub fn unusable(&self) -> Option<&str> {
        self.spec.unusable.as_deref()
    }

    /// 这一次请求交给模型的工具里有没有叫 `name` 的（自带的照预设、应急模式、普通子代理筛过，加上这时的 MCP 工具）：没有的调用
    /// 不跑（`turn/dispatch.rs`，同旧内核照工具面查）。
    pub fn offered(&self, name: &str) -> bool {
        let ends = self.ends();
        let mut found = false;
        let read = lm2_json::raw::elements(ends.tools.as_bytes(), &mut |raw| {
            let text = std::str::from_utf8(raw).unwrap_or_default();
            found |= crate::presets::name_of(text) == Some(name);
            Ok(())
        });
        read.is_ok() && found
    }

    /// 回合开始（[`crate::turn::run`] 调、手动压缩以前）：系统提示照会话定下的技能列表写（`prompt/pin.rs`；日志里还没定的照这时
    /// 找得到的）。照过同一份的什么都不动（`prompt.md` 也照头一次照的时候读的那一份）。
    pub fn pin(&self, log: &crate::store::Log) {
        // 应急模式没有技能（[`crate::rescue`]）。
        if self.preset.is_bare() {
            return;
        }
        let listing = prompt::pinned(log).unwrap_or_else(|| {
            if crate::rescue::on() {
                return None;
            }
            let doc = crate::setup::config(&self.paths)
                .ok()
                .flatten()
                .unwrap_or_default();
            let (mut skills, _) = crate::skills::look(&self.paths, &doc);
            // 列技能要读文件的工具（同旧程序 `reads_files`）。
            let reads = self.preset.allows("read");
            skills
                .retain(|s| reads && self.preset.allows(&crate::skills::feature_id(&s.head.name)));
            crate::skills::listing(&skills)
        });
        if self.pinned.borrow().as_ref() == Some(&listing) {
            return;
        }
        let mut base = prompt::system_told(
            &self.paths.config,
            self.profile.as_deref(),
            listing.as_deref(),
            &self.preset,
        );
        if let Some(venue) = &self.venue {
            base = with_venue(&base, venue);
        }
        *self.pinned.borrow_mut() = Some(listing);
        if *self.base_system.borrow() == base {
            return;
        }
        let system = match self.mcp_servers() {
            Some(servers) => mcp::instructions::appended(&base, &servers.face().blocks),
            None => base.clone(),
        };
        *self.base_system.borrow_mut() = base;
        let tools = self.ends().tools.clone();
        let _ = self.rebuild(Some((system, tools)));
    }
}

/// 系统提示里「注入环境信息」管的几样（用户身份、本机系统、Harness 版本）都写：写的和全部功能的一样。
fn system_full(preset: &crate::presets::Chosen) -> bool {
    use crate::presets::Fact;
    [Fact::Profile, Fact::Machine, Fact::Harness]
        .into_iter()
        .all(|fact| preset.tells(fact))
}

#[cfg(test)]
#[path = "profile_tests.rs"]
mod profile_tests;
#[cfg(test)]
#[path = "switch_tests.rs"]
mod switch_tests;
