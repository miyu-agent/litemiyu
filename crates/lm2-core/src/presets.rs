//! 预设（阶段 3 P7，照 litemiyu `02f0b081` 的 `lm-engine/src/presets.rs`、内核 `policy/preset.rs`；用户文档 `presets.md`）：一张
//! 带名字的开关名单，管内置工具、MCP 服务（`mcp-<名字>`）、技能（`skill-<名字>`）三样，再加记忆（[`MEMORY`]，2026-11-30）和注入的
//! 环境信息（[`Fact`]，键名照 Miyu 的 `env-<名字>`）。自带「全部功能」（[`FULL`]）、「无功能」
//! （[`BARE`]）两个；自己定义的写在 `config.toml` 的 `[presets.<名字>]`（`unlisted = "on"|"off"` 加 `[presets.<名字>.features]`）。
//!
//! 开会话时定下一个，记进 `meta.json`（[`Chosen::write`]）；预设后来改了、删了，会话照造它时记下的那一张走。说过话的会话里人可以
//! 当场换一张（2026-11-30，`/preset`；[`crate::turn::Conn::switch_preset`]，日志里另记一条，`store/preset.rs`）。全局开关
//! （`features.<编号>`）和预设是「都开着才开」。无功能的一件工具都不给，回合开始什么都不注入（系统提示哪个预设都只有提示词）。

use std::collections::BTreeMap;

use lm2_json::{Reader, Writer};

use crate::toml;

/// 全部功能的名字（`--preset full`、`/new full`、`sessions.default = "full"`）。
pub const FULL: &str = "full";
/// 无功能的名字。
pub const BARE: &str = "bare";
/// 默认预设那一项的键。
pub const DEFAULT: &str = "sessions.default";
/// 预设名最多几个字。
pub const NAME_CHARS: usize = 32;
/// 「记忆」那一项的键（2026-11-30 项目主人：「预设里加上记忆功能的开关」；照 Miyu 记忆那个包的功能编号）。关掉的这个预设下
/// AI 用不了记忆：回合开始不交记忆的目录那一块（[`Chosen::remembers`]；记忆的文件夹照旧是普通文件，文件工具读写得到，OP-1）。同注入的环境信息：
/// 只存关掉的（`false`），没写的开着，不跟 `unlisted`。
pub const MEMORY: &str = "memory";
/// 这一步以前「注入环境信息」里「记忆的索引」那一项的键（2026-11-28 起）：读进来当成 [`MEMORY`]（[`renamed`]），以后存照新的键。
pub const OLD_MEMORY: &str = "env-memory";

/// `apply_patch` 的开关（CT-3b：它只做成命令，说明不在工具说明里，开关另认这个键，[`crate::turn::Conn::allows_patch`]）。
pub const PATCH: &str = "apply_patch";

/// CT-3b 以前管改文件的那一件（`edit`）的键：读进来当成 [`PATCH`]（[`renamed`]），以后存照新的键。`read`、`write`、`ask_user`
/// 的键照旧留在名单里，没有工具再问它们（设置页照「已经没有的」列，可以去掉）。
pub const OLD_PATCH: &str = "edit";

/// 随程序装的联网工具的键（CT-10，[`crate::tooldir::bundled_on`]）：同全局开关 `features.web`。
pub const WEB: &str = "web";

/// CT-10 以前联网是技能，键是 `skill-web`：读进来当成 [`WEB`]（[`renamed`]），以后存照新的键。
pub const OLD_WEB: &str = "skill-web";

/// 改过名的键：旧的、新的。
pub const RENAMED: [(&str, &str); 3] = [(OLD_MEMORY, MEMORY), (OLD_PATCH, PATCH), (OLD_WEB, WEB)];

/// 一个自己定义的预设（旧内核 `PresetPin`）：名字、名单里没写的开不开、名单。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pin {
    pub name: String,
    pub unlisted: bool,
    pub features: BTreeMap<String, bool>,
}

impl Pin {
    /// 功能 `feature` 开不开：名单里写了的照写的，没写的照 `unlisted`。`shell` 也一样（CT-3，2026-12-14 项目主人定：旧配置里
    /// `unlisted = "off"`、没写 `shell` 的照旧没有 shell，不多给权限；设置页不再给 shell 的开关，新建预设、全开全关时把
    /// `shell = true` 明着写进去）。
    pub fn on(&self, feature: &str) -> bool {
        self.features.get(feature).copied().unwrap_or(self.unlisted)
    }

    /// 环境信息 `fact` 注入不注入：名单里写了的照写的，没写的一律注入（不跟 `unlisted`：这一步以前的预设都注入）。
    pub fn tells(&self, fact: Fact) -> bool {
        self.features.get(fact.key()).copied().unwrap_or(true)
    }

    /// 记忆开不开（[`MEMORY`]）：名单里写了的照写的，没写的开着（不跟 `unlisted`，同 [`Pin::tells`]）。
    pub fn remembers(&self) -> bool {
        self.features.get(MEMORY).copied().unwrap_or(true)
    }
}

/// 名单里改过名的旧键（[`RENAMED`]：[`OLD_MEMORY`]、[`OLD_PATCH`]、[`OLD_WEB`]）换成新的（读配置、读 `meta.json` 时）：两个都写了的照新的。
pub fn renamed(features: &mut BTreeMap<String, bool>) {
    for (old, new) in RENAMED {
        if let Some(on) = features.remove(old) {
            features.entry(new.to_owned()).or_insert(on);
        }
    }
}

/// 注入的环境信息里能单独关掉的一项（2026-11-28，照 Miyu 的「注入环境信息」那一组：`base-env` 包）。存在预设的名单里，键是
/// [`Fact::key`]；只存关掉的（`false`），没写的注入。LiteMiyu 没有权限级别，不列；项目说明（Miyu 的「自动注入 AGENTS 文档」）
/// 2026-11-28 整个去掉了；技能列表归技能那一组，「相对路径怎么算」那一句 2026-12-12 删了（RP-1），记忆的目录 2026-11-30 并进了「记忆」那一项
/// （[`MEMORY`]），都不在这里。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fact {
    /// 环境那一行里的时间、时区。
    Time,
    /// 环境那一行里的工作目录。
    Workdir,
    /// 会话编号那一行。
    Session,
    /// 模型那一行（供应商、模型名、思考强度）。
    Model,
    /// 「你跑在 LiteMiyu 哪一版里」那一行（SY-1 起是回合开始带的事实，原来在系统提示里）。
    Harness,
    /// 说本机系统的那一行（同上）。
    Machine,
    /// 用户身份那一块（`<user>`，[`crate::prompt::profile`]；同上）。
    Profile,
    /// 「工具使用教学」那一块（EG-1，2026-12-17：原来在起始提示词里的两段，`facts/tool-guide.txt`；EG-2 起换成量过的短写法，
    /// 预设里没有 `shell` 的不给）。
    Guide,
}

impl Fact {
    /// 全部，照界面里排的先后（Miyu 那一栏的先后）。
    pub const ALL: [Fact; 8] = [
        Fact::Time,
        Fact::Workdir,
        Fact::Session,
        Fact::Model,
        Fact::Harness,
        Fact::Machine,
        Fact::Profile,
        Fact::Guide,
    ];

    /// 名单里的键（照 Miyu 的功能编号）。和工具名、`mcp-`、`skill-` 开头的、[`MEMORY`] 都不撞。
    pub const fn key(self) -> &'static str {
        match self {
            Fact::Time => "env-time",
            Fact::Workdir => "env-workdir",
            Fact::Session => "env-session",
            Fact::Model => "env-model",
            Fact::Harness => "env-harness",
            Fact::Machine => "env-machine",
            Fact::Profile => "env-profile",
            Fact::Guide => "env-tool-guide",
        }
    }

    /// 键是 `key` 的那一项（测试用）。
    #[cfg(test)]
    pub fn of_key(key: &str) -> Option<Fact> {
        Fact::ALL.into_iter().find(|fact| fact.key() == key)
    }
}

/// 会话用哪个预设。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Chosen {
    #[default]
    Full,
    Bare,
    Custom(Pin),
}

impl Chosen {
    /// 它的名字：自带的是 [`FULL`]、[`BARE`]。
    pub fn name(&self) -> &str {
        match self {
            Chosen::Full => FULL,
            Chosen::Bare => BARE,
            Chosen::Custom(pin) => &pin.name,
        }
    }

    /// 功能 `feature`（工具名、`mcp-<名字>`、`skill-<名字>`）在这个预设里开不开（全局开关另看）。
    pub fn allows(&self, feature: &str) -> bool {
        match self {
            Chosen::Full => true,
            Chosen::Bare => false,
            Chosen::Custom(pin) => pin.on(feature),
        }
    }

    pub fn is_bare(&self) -> bool {
        matches!(self, Chosen::Bare)
    }

    /// 环境信息 `fact` 注入不注入：全部功能的都注入；无功能的都不注入（系统提示哪个预设都只有提示词，[`crate::prompt::system`]，
    /// 2026-12-12 起 LiteMiyu 一个字都不加；不支持在无功能里单开几项）；自己定义的照 [`Pin::tells`]。
    pub fn tells(&self, fact: Fact) -> bool {
        match self {
            Chosen::Full => true,
            Chosen::Bare => false,
            Chosen::Custom(pin) => pin.tells(fact),
        }
    }

    /// 这个预设下 AI 用不用得了记忆（[`MEMORY`]）：全部功能的用得了，无功能的用不了，自己定义的照 [`Pin::remembers`]。用不了的
    /// 回合开始不交记忆的目录那一块（`prompt/facts.rs`）。
    pub fn remembers(&self) -> bool {
        match self {
            Chosen::Full => true,
            Chosen::Bare => false,
            Chosen::Custom(pin) => pin.remembers(),
        }
    }

    /// 写进 `meta.json` 的那一格：全部功能的不写（这一步以前的会话也是全部功能）。
    pub(crate) fn write(&self, w: &mut Writer<'_>) -> std::io::Result<()> {
        match self {
            Chosen::Full => Ok(()),
            Chosen::Bare => {
                w.key("preset")?;
                w.begin_object()?;
                w.key("name")?;
                w.string(BARE)?;
                w.end_object()
            }
            Chosen::Custom(pin) => {
                w.key("preset")?;
                w.begin_object()?;
                w.key("name")?;
                w.string(&pin.name)?;
                w.key("unlisted")?;
                w.bool(pin.unlisted)?;
                w.key("features")?;
                w.begin_object()?;
                for (feature, on) in &pin.features {
                    w.key(feature)?;
                    w.bool(*on)?;
                }
                w.end_object()?;
                w.end_object()
            }
        }
    }

    /// 照 `meta.json` 的那一格读回来。
    pub(crate) fn read(r: &mut Reader<'_>) -> Result<Chosen, lm2_json::Error> {
        let mut pin = Pin::default();
        r.object(&mut |k, r| match k {
            "name" => r.string_into(&mut pin.name),
            "unlisted" => r.bool().map(|b| pin.unlisted = b),
            "features" => r.object(&mut |f, r| {
                let on = r.bool()?;
                pin.features.insert(f.to_owned(), on);
                Ok(())
            }),
            _ => r.skip(),
        })?;
        // 这一步以前的会话记着旧的键：照新的认（下一次写 `meta.json` 照新的键写）。
        renamed(&mut pin.features);
        Ok(match pin.name.as_str() {
            BARE => Chosen::Bare,
            FULL => Chosen::Full,
            _ => Chosen::Custom(pin),
        })
    }
}

/// 预设名合不合写法：1 到 [`NAME_CHARS`] 个字，没有空白、控制字符和 `.`，不以 `-` 开头，不是自带的两个名字。
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= NAME_CHARS
        && !name.starts_with('-')
        && !name
            .chars()
            .any(|c| c == '.' || c.is_whitespace() || c.is_control())
        && name != FULL
        && name != BARE
}

/// 配置里的默认预设写的名字（没写的是 [`FULL`]）和自己定义的预设（照名字排；写了 `unlisted` 的才算，名字不合写法的不算）。
pub fn listed(doc: &toml::Doc) -> (String, Vec<Pin>) {
    let default = doc.str(&["sessions", "default"]).unwrap_or(FULL).to_owned();
    let mut found: BTreeMap<String, (Option<bool>, BTreeMap<String, bool>)> = BTreeMap::new();
    for (path, value) in &doc.entries {
        match (path.as_slice(), value) {
            ([presets, name, unlisted], toml::Value::Str(text))
                if presets == "presets" && unlisted == "unlisted" =>
            {
                // 同旧程序（`ON_OFF`）：只认 `on`、`off`；别的值这一项当没写，整份预设不算。
                let on = match text.as_str() {
                    "on" => Some(true),
                    "off" => Some(false),
                    _ => None,
                };
                found.entry(name.clone()).or_default().0 = on;
            }
            ([presets, name, features, feature], toml::Value::Bool(on))
                if presets == "presets" && features == "features" =>
            {
                found
                    .entry(name.clone())
                    .or_default()
                    .1
                    .insert(feature.clone(), *on);
            }
            _ => {}
        }
    }
    let custom = found
        .into_iter()
        .filter(|(name, _)| valid_name(name))
        .filter_map(|(name, (unlisted, mut features))| {
            renamed(&mut features);
            Some(Pin {
                name,
                unlisted: unlisted?,
                features,
            })
        })
        .collect();
    (default, custom)
}

/// 配置里叫 `name` 的预设：自带的两个，或者自己定义的；没有的是 `None`。
pub fn choose(doc: &toml::Doc, name: &str) -> Option<Chosen> {
    match name {
        FULL => Some(Chosen::Full),
        BARE => Some(Chosen::Bare),
        _ => listed(doc)
            .1
            .into_iter()
            .find(|pin| pin.name == name)
            .map(Chosen::Custom),
    }
}

/// 新会话没另指定时用的：默认预设在的照它；写的名字现在没有的照全部功能，另交回那个名字（主程序提示一次）。
pub fn default_of(doc: &toml::Doc) -> (Chosen, Option<String>) {
    let (name, _) = listed(doc);
    match choose(doc, &name) {
        Some(chosen) => (chosen, None),
        None => (Chosen::Full, Some(name)),
    }
}

/// 照这一刻配置里同名的那一张比：一样、改过了、没有了（侧边栏、`/status` 写「已修改」「已删除」）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compared {
    Same,
    Changed,
    Gone,
}

/// 会话钉着的 `pinned` 和配置 `doc` 里现在的比。
pub fn compare(pinned: &Chosen, doc: &toml::Doc) -> Compared {
    match pinned {
        Chosen::Full | Chosen::Bare => Compared::Same,
        Chosen::Custom(pin) => match choose(doc, &pin.name) {
            Some(Chosen::Custom(now)) if now == *pin => Compared::Same,
            Some(_) => Compared::Changed,
            None => Compared::Gone,
        },
    }
}

/// 工具说明（OpenAI Chat 的数组原文）里只留这个预设开着的几件；无功能的一件都不留。
pub fn tools_of(tools: &str, chosen: &Chosen) -> String {
    match chosen {
        Chosen::Full => tools.to_owned(),
        Chosen::Bare => "[]".to_owned(),
        Chosen::Custom(pin) => {
            let mut kept: Vec<&str> = Vec::new();
            let read = lm2_json::raw::elements(tools.as_bytes(), &mut |raw| {
                let text = std::str::from_utf8(raw).unwrap_or_default();
                if name_of(text).is_none_or(|name| pin.on(name)) {
                    kept.push(text);
                }
                Ok(())
            });
            match read {
                Ok(()) => format!("[{}]", kept.join(",")),
                Err(_) => tools.to_owned(),
            }
        }
    }
}

/// 一件工具说明里的工具名（`"function":{"name":"…"`）。
pub(crate) fn name_of(tool: &str) -> Option<&str> {
    let at = tool.find(r#""name":""#)? + r#""name":""#.len();
    let rest = &tool[at..];
    Some(&rest[..rest.find('"')?])
}

#[cfg(test)]
mod tests {
    use super::{Chosen, Compared, Fact, Pin, compare, default_of, listed, tools_of};

    fn doc(text: &str) -> crate::toml::Doc {
        crate::toml::parse(text).expect("写法对")
    }

    #[test]
    fn presets_in_the_config_are_listed_and_the_default_falls_back() {
        let d = doc(
            "[sessions]\ndefault = \"x\"\n\n[presets.x]\nunlisted = \"off\"\nfeatures.shell = true\n\n[presets.y]\nfeatures.read = true\n",
        );
        let (default, custom) = listed(&d);
        assert_eq!(default, "x");
        assert_eq!(custom.len(), 1, "没写 unlisted 的不算");
        assert!(custom[0].on("shell") && !custom[0].on("read"));
        assert_eq!(default_of(&d).1, None);
        let gone = doc("[sessions]\ndefault = \"gone\"\n");
        assert_eq!(default_of(&gone), (Chosen::Full, Some("gone".to_owned())));
    }

    #[test]
    fn an_unlisted_value_other_than_on_or_off_drops_the_whole_preset() {
        let d = doc(
            "[sessions]\ndefault = \"只读😀\"\n\n[presets.\"只读😀\"]\nunlisted = \"maybe\"\nfeatures.read = true\n\n[presets.ok]\nunlisted = \"on\"\n",
        );
        let (_, custom) = listed(&d);
        assert_eq!(custom.len(), 1, "写错 unlisted 的整份不算：{custom:?}");
        assert!(custom[0].name == "ok" && custom[0].unlisted);
        assert_eq!(
            default_of(&d),
            (Chosen::Full, Some("只读😀".to_owned())),
            "默认预设写错了照全部功能，不悄悄只留 read"
        );
    }

    #[test]
    fn a_pinned_preset_is_compared_with_the_config() {
        let d = doc("[presets.x]\nunlisted = \"off\"\nfeatures.shell = true\n");
        let mut pin = Pin {
            name: "x".into(),
            ..Pin::default()
        };
        pin.features.insert("shell".into(), true);
        assert_eq!(compare(&Chosen::Custom(pin.clone()), &d), Compared::Same);
        pin.features.insert("read".into(), true);
        assert_eq!(compare(&Chosen::Custom(pin.clone()), &d), Compared::Changed);
        pin.name = "y".into();
        assert_eq!(compare(&Chosen::Custom(pin), &d), Compared::Gone);
    }

    #[test]
    fn tools_are_kept_by_name() {
        let tools = r#"[{"type":"function","function":{"name":"read","x":1}},{"type":"function","function":{"name":"shell"}}]"#;
        let pin = Pin {
            name: "x".into(),
            unlisted: false,
            features: [("shell".to_owned(), true)].into_iter().collect(),
        };
        assert_eq!(
            tools_of(tools, &Chosen::Custom(pin)),
            r#"[{"type":"function","function":{"name":"shell"}}]"#
        );
        assert_eq!(tools_of(tools, &Chosen::Bare), "[]");
        assert_eq!(tools_of(tools, &Chosen::Full), tools);
    }

    /// 环境信息（2026-11-28）：没写的一律注入，`unlisted = "off"` 的也是；写了 `false` 的那一项不注入；读回来、存回去不多出东西。
    #[test]
    fn facts_are_told_unless_switched_off() {
        let d = doc(
            "[presets.x]\nunlisted = \"off\"\nfeatures.shell = true\nfeatures.env-time = false\nfeatures.env-profile = false\n",
        );
        let (_, custom) = listed(&d);
        let pin = &custom[0];
        assert!(!pin.tells(Fact::Time) && !pin.tells(Fact::Profile));
        for fact in [
            Fact::Workdir,
            Fact::Session,
            Fact::Model,
            Fact::Harness,
            Fact::Machine,
        ] {
            assert!(pin.tells(fact), "{fact:?} 没写，照注入");
        }
        assert!(
            !pin.on("env-session"),
            "工具那一头照 unlisted，环境信息不照它"
        );
        let old = doc("[presets.y]\nunlisted = \"off\"\nfeatures.read = true\n");
        let old = Chosen::Custom(listed(&old).1.remove(0));
        assert!(Fact::ALL.into_iter().all(|f| old.tells(f)), "旧的预设全开");
        assert!(Fact::ALL.into_iter().all(|f| Chosen::Full.tells(f)));
        assert!(Fact::ALL.into_iter().all(|f| !Chosen::Bare.tells(f)));
        // 存进 `meta.json` 再读回来：一样，名单里还是那两项。
        let chosen = Chosen::Custom(pin.clone());
        let mut out = Vec::new();
        {
            let mut w = lm2_json::Writer::new(&mut out);
            w.begin_object().unwrap();
            chosen.write(&mut w).unwrap();
            w.end_object().unwrap();
        }
        let text = String::from_utf8(out.clone()).unwrap();
        assert_eq!(text.matches("env-").count(), 2, "{text}");
        let mut back = None;
        let mut src = &out[..];
        lm2_json::Reader::new(&mut src)
            .object(&mut |k, r| match k {
                "preset" => Chosen::read(r).map(|c| back = Some(c)),
                _ => r.skip(),
            })
            .unwrap();
        assert_eq!(back, Some(chosen));
        for fact in Fact::ALL {
            assert_eq!(Fact::of_key(fact.key()), Some(fact));
            assert!(!fact.key().starts_with("mcp-") && !fact.key().starts_with("skill-"));
        }
    }
}

#[cfg(test)]
#[path = "presets/memory_tests.rs"]
mod memory_tests;
