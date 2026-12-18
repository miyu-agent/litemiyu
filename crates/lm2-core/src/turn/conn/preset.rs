//! 会话的预设在连供应商那一头（阶段 3 P7，[`crate::presets`]）。从 `conn.rs` 挪出来：那一份超了 500 行（CT-3 起子代理去掉工具的那几样也在这里）。系统提示只有提示词
//! （SY-1），哪个预设都一样；预设管的注入（环境信息、技能、记忆）是回合开始带的事实（[`crate::prompt::facts`]）。

use std::borrow::Cow;

use super::Conn;
use crate::mcp;
use crate::prompt;

impl Conn {
    /// 会话的预设（阶段 3 P7）：开会话时照 `meta.json` 交（全部功能的不用交）。自带的工具只留它开着的；无功能的不读 MCP 服务
    /// （同旧程序 `bare`）。系统提示不变。
    pub fn set_preset(&mut self, preset: crate::presets::Chosen) {
        self.builtin = Cow::Owned(crate::presets::tools_of(&self.builtin, &preset));
        self.preset = preset;
        let system = self.base_system.borrow().clone();
        // 写进 Vec 不会出错。
        let _ = self.rebuild(Some((system, self.builtin.clone())));
    }

    /// 会话当中换预设（2026-11-30，`/preset`；主会话、不是应急模式）：照新的预设从头备一份，同开会话时照它备的那一份
    /// （[`Conn::set_preset`]）逐字节一样：自带的工具从全部的那一份重新筛；系统提示不变；技能列表、用户身份下一个回合开始照新预设
    /// 和有效历史比（[`crate::prompt::forget_skills`]）。MCP 服务：读过的照新预设重读一份，配置一样的服务接着用旧的那一个，新预设
    /// 关掉的当场整组停掉，新开的当场在后台起来列工具（同会话第一个回合开始时）；还没读过的到第一个回合开始照新预设读。模型、思考
    /// 强度不变。
    pub fn switch_preset(&mut self, preset: crate::presets::Chosen) {
        let all = prompt::tools();
        self.builtin = match preset {
            crate::presets::Chosen::Full => all,
            _ => Cow::Owned(crate::presets::tools_of(&all, &preset)),
        };
        let system = self.base_system.borrow().clone();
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

    /// 换模型、换配置（新的 `Conn`）时接过旧的那一份：给模型的工具照旧（预设、应急模式、普通子代理筛过的那一份）、预设、子代理的
    /// 场所说明、系统提示（起会话时读的提示词，会话中途改了的照旧）、这个会话的思考强度，连同 MCP 服务（[`Conn::take_mcp_from`]）。
    /// 同旧程序：换模型不换会话的快照，预设、工具面照开会话时定下的（帮手四十五补：原来换了模型以后一律照全部功能给）。
    pub fn succeed(&mut self, old: &mut Conn) {
        self.builtin = old.builtin.clone();
        self.preset = old.preset.clone();
        self.venue.clone_from(&old.venue);
        self.base_system = old.base_system.clone();
        self.set_effort(old.session_effort().map(str::to_owned));
        let system = self.base_system.borrow().clone();
        // 写进 Vec 不会出错。
        let _ = self.rebuild(Some((system, self.builtin.clone())));
        self.take_mcp_from(old);
    }

    /// 替看不了图的模型看图的那一次请求（`turn/sight.rs`，同旧程序 `assemble/vision.rs`）：不带 system、不带工具。
    pub(in crate::turn) fn plain(&mut self) {
        self.builtin = Cow::Borrowed("[]");
        *self.base_system.borrow_mut() = String::new();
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

    /// 这一次请求交给模型的原生工具里有没有叫 `name` 的（CT-3：只有 `shell`、`view`、`schedule_wakeup`，照预设、应急模式、普通
    /// 子代理筛过）：没有的调用不跑（`turn/dispatch.rs`，同旧内核照工具面查）。
    pub fn offered(&self, name: &str) -> bool {
        has(&self.ends().tools, name)
    }

    /// 这个会话允许用的全部工具里有没有叫 `name` 的（自带的照预设、应急模式、普通子代理筛过，加上这时的 MCP 工具）：原生工具以外的
    /// 经命令用（`turn/inner.rs`）。
    pub fn lists(&self, name: &str) -> bool {
        has(&self.ends().listed, name)
    }

    /// 预设里功能 `feature` 开不开（全局开关另看；随程序装的工具照它，CT-10，[`crate::tooldir::bundled_on`]）。
    pub fn preset_allows(&self, feature: &str) -> bool {
        self.preset.allows(feature)
    }

    /// 只做成命令的 `apply_patch`（CT-2，说明不在工具说明里）这个会话能不能用（CT-3b）：照预设里它自己的开关（旧配置里的 `edit`
    /// 读成它，[`crate::presets::renamed`]），应急模式照 [`crate::rescue::keeps`]。子代理不裁它。
    pub fn allows_patch(&self) -> bool {
        let name = crate::presets::PATCH;
        self.preset.allows(name) && (!crate::rescue::on() || crate::rescue::keeps(name))
    }

    /// 普通子代理（阶段 3 P1，[`crate::agents`]）：记下场所说明 `venue`（SY-1 起是子代理头一轮开头的事实，不进系统提示；带着它的
    /// 不带用户身份，同 Miyu），工具里去掉名字在 `dropped` 里的几件。
    pub fn as_child(&mut self, venue: &str, dropped: &[&str]) {
        self.venue = Some(venue.to_owned());
        self.drop_tools(dropped);
    }

    /// 工具里去掉名字在 `dropped` 里的几件（普通子代理 [`Conn::as_child`]、fork 的子代理 `crate::agents::as_fork`）。
    pub fn drop_tools(&mut self, dropped: &[&str]) {
        let system = self.base_system.borrow().clone();
        self.builtin = Cow::Owned(crate::agents::without(&self.builtin, dropped));
        // 写进 Vec 不会出错。
        let _ = self.rebuild(Some((system, self.builtin.clone())));
    }

    /// 这时的系统提示、工具说明（测试看）。
    #[cfg(test)]
    pub(crate) fn ends_for_tests(&self) -> (String, String) {
        let ends = self.ends();
        (ends.system.clone(), ends.tools.to_string())
    }

    /// 这时允许用的全部工具的说明（测试看，CT-3）。
    #[cfg(test)]
    pub(crate) fn listed_for_tests(&self) -> String {
        self.ends().listed.to_string()
    }
}

/// 工具说明的数组 `tools` 里有没有叫 `name` 的。
fn has(tools: &str, name: &str) -> bool {
    let mut found = false;
    let read = lm2_json::raw::elements(tools.as_bytes(), &mut |raw| {
        let text = std::str::from_utf8(raw).unwrap_or_default();
        found |= crate::presets::name_of(text) == Some(name);
        Ok(())
    });
    read.is_ok() && found
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod view_tests;

#[cfg(test)]
#[path = "native_tests.rs"]
mod native_tests;

// 手机上那一句跟着 Linux 环境换（AD-53）。工具说明里不写是哪种 shell（主线 CT-7c），原来照环境换 shell 名字的那一段不要了。
#[cfg(test)]
#[path = "linux_tests.rs"]
mod linux_tests;
#[cfg(test)]
#[path = "profile_tests.rs"]
mod profile_tests;
#[cfg(test)]
#[path = "switch_tests.rs"]
mod switch_tests;
