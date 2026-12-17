//! 配置界面的字（Miyu 终端 `text/<语言>.json` 的 `settings`，蓝图「配置页」第 26 条）：编进程序，中、英两份，进配置界面时
//! 只读选中的那一种。`{name}` 这样的照名字换。

use std::collections::BTreeMap;

use crate::config::texts;

/// 编进程序的字：语言、去过空白再压成 gzip 的原文（ZT-1，`build.rs`；只有设置页读，进设置页时才解开）。
const TEXTS: [(&str, &[u8]); 2] = [
    ("zh", tui_packed!("settings/zh.json")),
    ("en", tui_packed!("settings/en.json")),
];

texts! {
    /// 一种语言的字。
    #[derive(Debug, Clone)]
    pub struct Texts {
        /// 面包屑的头一段。
        pub title: String,
        /// 值从哪来：`default`、`system`、`env`。
        pub origins: BTreeMap<String, String>,
        /// 开关的开、关。
        pub toggle: [String; 2],
        /// 没有值。
        pub empty: String,
        /// 几个名字连起来的标点（主菜单里一页的几组）。
        pub separator: String,
        /// 存成了：照这一项什么时候生效。
        pub applies: BTreeMap<String, String>,
        /// 恢复默认先问的：标题（`{name}`）、一句（`{from}`）、两个按钮。
        pub unset_ask: [String; 4],
        /// 恢复默认时配置里没写这一项。
        pub not_set: String,
        /// 没存成：`{why}`。
        pub failed: String,
        /// 配置文件读不懂：`{line}`、`{column}`。
        pub broken: String,
        /// 填的值不收：`{name}`。
        pub bad_value: String,
        /// 窗口太小、画不下时正中写的一句（清单己 3）。
        pub too_small: String,
        /// 两行一组的按键提示：主菜单、一页、选择窗、编辑窗。
        pub key_hints: KeyHints,
        /// 「提示词」页的用户提示词（2026-11-28）。
        pub profile: ProfileTexts,
        /// 「提示词」页的「AI 提示词」那一行（`prompt.md`）。
        pub prompt: PromptTexts,
        /// 试一家供应商通不通（`r`）。
        pub probe: ProbeTexts,
        /// 技能页、MCP 页。
        pub extras: ExtraTexts,
        /// 「预设」页。
        pub presets: PresetTexts,
        /// 第一次运行的开头。
        pub opening: super::opening::OpeningTexts,
        /// 「供应商和模型」那一页。
        pub models: super::models::texts::ModelTexts,
    }
}

texts! {
    /// 技能页、MCP 页的字（`extras.rs`）。
    #[derive(Debug, Clone)]
    pub struct ExtraTexts {
        /// 技能页在主菜单里的名字和底下那一行。
        pub skills: [String; 2],
        /// MCP 页在主菜单里的名字和底下那一行。
        pub mcp: [String; 2],
        /// 工具页（CT-10，随程序装的工具）在主菜单里的名字和底下那一行。
        pub tools_page: [String; 2],
        /// 工具页里联网那一行的名字和说明。
        pub web: [String; 2],
        /// 一个都没有：技能、MCP。
        pub empty: [String; 2],
        /// 自带的技能。
        pub shipped: String,
        /// 读不成的技能：`{what}` 是路径。
        pub unreadable: String,
        /// 配置里写错的服务：`{line}`、`{why}`。
        pub mcp_broken: String,
        /// 主菜单最下面列的被忽略的配置项：`{key}`、`{why}`。
        pub ignored: String,
        /// 见上，为什么：值不对、名字的写法不对、没有这一项、默认预设没有了（`{name}`）、`driver = "acp"` 不再支持（RM-1）。
        pub ignored_why: [String; 5],
        /// 怎么起：命令（`{what}`）、网址（`{what}`）。
        pub command: String,
        /// 见上。
        pub url: String,
        /// 上次列到 `{n}` 件工具。
        pub tools: String,
        /// 还没起过（没有缓存）。
        pub never: String,
        /// 按键提示。
        pub hints: Vec<[String; 2]>,
    }
}

texts! {
    /// 「预设」页的字（`presets.rs`，LM-29）。
    #[derive(Debug, Clone)]
    pub struct PresetTexts {
        /// 在主菜单里的名字和底下那一行。
        pub entry: [String; 2],
        /// 自带的两个预设的名字：全部功能、无功能。
        pub built_in: [String; 2],
        /// 列表里名字后面的记号：自带、默认预设。
        pub marks: [String; 2],
        /// 列表的按键提示。
        pub hints: Vec<[String; 2]>,
        /// 预设的窗的按键提示；`h` `l` 换列那一条排成两列时才插在第二条（`column_hint`）。
        pub window_hints: Vec<[String; 2]>,
        /// 只看不改的那种窗（`/preset` 里按空格开的，2026-11-30）的按键提示；`column_hint` 同上。
        pub view_hints: Vec<[String; 2]>,
        /// 见上：换列。
        pub column_hint: [String; 2],
        /// 预设的窗里名字那一行的名字；改名时编辑窗的标题也是它。
        pub name_row: String,
        /// 窗里的几组的名字：内置工具、MCP 服务、技能、注入环境信息、记忆（已经没有的那一组不写组名，同 Miyu）。
        pub groups: [String; 5],
        /// 「注入环境信息」那一组的几项的名字，照 `lm2_core::presets::Fact::ALL` 的先后（Miyu `base-env` 的叫法）。
        pub facts: [String; 8],
        /// 「记忆」那一组里那一项的名字（2026-11-30）。
        pub memory: String,
        /// 「可用的工具」那一组里 `view` 那一项的名字（CT-9b，项目主人 12-14 定）：时间线上那一步照旧叫「查看」。
        pub view: String,
        /// 「可用的工具」那一组里随程序装的 `web` 那一项的名字（CT-10）。
        pub web: String,
        /// 一组一项都没有时写的：MCP 服务、技能各一句（内置工具一直有，已经没有的那一组没有项目就不画）。
        pub empty: [String; 2],
        /// 一项后面写的：MCP 页里关着。
        pub mcp_off: String,
        /// 见上：技能页里关着。
        pub skill_off: String,
        /// 见上：已经没有，`Enter` 去掉。
        pub missing: String,
        /// 新建：填名字的窗的标题。
        pub new: String,
        /// 以自带的一个为底新建：窗的标题，`{name}`。
        pub new_from: String,
        /// 名字是空的。
        pub name_empty: String,
        /// 名字和自带的重了。
        pub name_built_in: String,
        /// 名字不合写法，`{max}`。
        pub name_bad: String,
        /// 已经有这个名字的预设。
        pub name_taken: String,
        /// 建好了，`{name}`。
        pub created: String,
        /// 改了一项、存成了。
        pub saved: String,
        /// 自带的不能删。
        pub built_in_fixed: String,
        /// 自带的不能编辑（2026-11-30 项目主人的原话）。
        pub built_in_edit: String,
        /// 删除先问的：标题（`{name}`）、一句、两个按钮。
        pub delete_ask: [String; 4],
        /// 删掉了，`{name}`。
        pub deleted: String,
    }
}

texts! {
    /// 试一家通不通的字（`probe.rs`）：`{name}` 是这一家的名字。
    #[derive(Debug, Clone)]
    pub struct ProbeTexts {
        /// 列不出模型、拿 `{model}` 发了一句也没成：`{n}` 是原话。
        pub request: String,
        /// 认证错：`{n}` 是状态码。
        pub auth: String,
        /// 404。
        pub not_found: String,
        /// 别的状态码：`{n}`。
        pub status: String,
        /// 超时：`{n}` 秒。
        pub timeout: String,
        /// 连不上：`{n}` 是原话。
        pub connect: String,
        /// 回的不是模型列表。
        pub garbled: String,
        /// 回到一半断了。
        pub cut: String,
        /// 地址写得不对。
        pub bad_url: String,
        /// key 写不进请求头。
        pub bad_key: String,
        /// 推不出这一家、key 取不到：`{n}` 是原话。
        pub config: String,
        /// 别的：`{n}` 是原话。
        pub other: String,
    }
}

texts! {
    /// 「提示词」页的「用户提示词」那一组（2026-11-28，Miyu 的 `profile`）：「期望回复语言」的选择窗。
    #[derive(Debug, Clone)]
    pub struct ProfileTexts {
        /// 选择窗的第一行：不设（不告诉 AI）。
        pub unset: String,
        /// 选择窗的最后一行：其他…（自己写）。
        pub other: String,
        /// 中间那几行：建议的语言（同 Miyu 的 `suggestions`）。
        pub suggestions: Vec<String>,
    }
}

texts! {
    /// 「提示词」页的「AI 提示词」那一行（2026-11-30 起提示词只有一份，`prompt.rs`）：名字、说明、空的时候右边写的、存好了和
    /// 恢复成内置的以后状态行说的。
    #[derive(Debug, Clone)]
    pub struct PromptTexts {
        /// 名字。
        pub name: String,
        /// 说明：光标停在这一行时写在列表下面（LM-38）。
        pub description: String,
        /// 现在生效的是空的：什么都不加（内置的那一份现在是空的）。
        pub blank: String,
        /// 写好了、存下以后状态行那一句。
        pub saved: String,
        /// 同 `saved`，首次引导里那一句（还没有会话，不说新会话开始使用）。
        pub saved_opening: String,
        /// `d` 时没改过：现在用的就是内置的那一份。
        pub builtin: String,
        /// `d` 先问的：标题、一句（按钮照恢复默认的两个）。
        pub reset_ask: [String; 2],
        /// 恢复成内置的以后状态行那一句。
        pub reset: String,
    }
}

texts! {
    /// 按键提示：一个键一个说明。
    #[derive(Debug, Clone)]
    pub struct KeyHints {
        /// 主菜单。
        pub menu: Vec<[String; 2]>,
        /// 照清单画的一页。
        pub page: Vec<[String; 2]>,
        /// 选择窗。
        pub choose: Vec<[String; 2]>,
        /// 编辑窗。
        pub edit: Vec<[String; 2]>,
        /// 写几行字的窗（「具体描述」、提示词）。
        pub sheet: Vec<[String; 2]>,
    }
}

impl Texts {
    /// 读 `language` 那一种（不认识的照英文）。
    ///
    /// # Errors
    ///
    /// 字表写错了（安装坏了，测试守着出厂的两份）。
    #[optimize(size)]
    pub fn load(language: &str) -> Result<Texts, String> {
        let packed = TEXTS
            .iter()
            .find(|(code, _)| *code == language)
            .or_else(|| TEXTS.iter().find(|(code, _)| *code == "en"))
            .map_or(&[][..], |(_, packed)| packed);
        let text = lm2_core::packed::unpack(packed);
        crate::config::read::parse("settings", &text)
            .map_err(|error| format!("settings texts: {error}"))
    }
}

/// 照 `fields` 换掉 `{名字}`。
#[optimize(size)]
pub fn fill(template: &str, fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .fold(template.to_string(), |text, (name, value)| {
            text.replace(&format!("{{{name}}}"), value)
        })
}

#[cfg(test)]
mod tests {
    use super::{Texts, fill};

    #[test]
    fn both_shipped_languages_read() {
        for language in ["zh", "en"] {
            let texts = Texts::load(language).expect("出厂的读得进");
            for origin in ["default", "system", "env"] {
                assert!(texts.origins.contains_key(origin), "{language} {origin}");
            }
            for applies in ["now", "next_turn", "new_session", "head_start"] {
                assert!(texts.applies.contains_key(applies), "{language} {applies}");
            }
        }
        assert_eq!(Texts::load("ja").expect("照英文").title, "Settings");
    }

    #[test]
    fn fields_are_filled_by_name() {
        assert_eq!(fill("{a} 和 {b}", &[("a", "1"), ("b", "2")]), "1 和 2");
    }
}
