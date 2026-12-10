//! 给模型看的字：系统提示、会话第一句前面的环境说明。文字从 `resources/core/` 原样取，拼法同 litemiyu 2026.11.2
//! （照它发出的请求核对过：`bench/realuse.py --dump`）。
//!
//! 阶段 3 接上了技能的列表（P10，[`system`] 的 `skills`）、记忆的目录（P13，[`facts`]；项目说明 2026-11-28 去掉了）。系统名照旧程序认
//! （`prompt/os.rs`：Linux、BSD 照 `os-release` 的 `NAME` 加 `VERSION_ID`，macOS 照系统的版本文件写 `macOS 15`）。

use std::path::Path;

use crate::clock;
use std::time::{SystemTime, UNIX_EPOCH};

macro_rules! core {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/core/",
            $path
        ))
        .trim_end_matches('\n')
    };
}

/// 版本号：工作区的版本（暂时同 litemiyu 2026.11.2，给模型看的请求和发行版一样；新版本叫什么到阶段 3、4 问项目主人）。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// 请求里的工具说明：原样截自 litemiyu 2026.11.2 发出的请求（12 个工具），阶段 1 改成从 `resources/` 现拼。
pub const TOOLS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/tools-0b.json"));

/// 发给模型的工具说明：`shell` 那一件照这台机器用的 shell 写（同旧程序照 `{shell}` 填，`tools/shell/program.rs`）；有 bash 的就是
/// [`TOOLS`] 原样，没有的（BSD、只有 busybox 的设备）把那一处的 `bash` 换成 `sh`。
pub fn tools() -> std::borrow::Cow<'static, str> {
    let tools = TOOLS.trim_end();
    match crate::tools::shell::program::this().name() {
        "bash" => std::borrow::Cow::Borrowed(tools),
        name => std::borrow::Cow::Owned(tools.replacen(
            "Execute a command with bash and",
            &format!("Execute a command with {name} and"),
            1,
        )),
    }
}

/// 照模板填字段：每个字段先转义（同旧程序 `template::render`：换进去的字段照 JSON 写成一行，伪造不了标签）。
fn fill(template: &str, fields: &[(&str, &str)]) -> String {
    crate::jobs::render::fill(template, fields)
}

/// 系统提示。`config` 是配置目录：提示词（[`own::current`]，2026-11-30 起只有一份：有 `prompt.md` 的照它，没有的照内置的那一份，
/// 内置的现在是空的）的原文放在最前面，读不了的、空的什么都不加（阶段 2 块五 T28）。出厂不带人格那一句：旧程序没有 `prompt.md` 时写「You are a helpful software engineer.」，项目主人 2026-11-27 定去掉，
/// 系统的字只客观说明功能，人格由用户自己在 `prompt.md` 里写。`skills` 是会话头一句话时定下的技能列表
/// （[`crate::skills::listing`]，`prompt/pin.rs`；一个都没有的没有这一块）。几块照先后，每一块去掉末尾的空白，空的块不留空行，块和
/// 块之间空一行（同旧程序 `compose.rs` 的 `system`）。`profile` 是用户身份那一块（[`profile::block`]，2026-11-28）：接在
/// `prompt.md` 后面、技能列表前面（同 Miyu：人设、关于你、再是别的）；没有的什么都不加。
pub fn system(config: &Path, profile: Option<&str>, skills: Option<&str>) -> String {
    system_told(config, profile, skills, &crate::presets::Chosen::Full)
}

/// 同 [`system`]，照预设 `preset` 的「注入环境信息」开关（[`crate::presets::Fact`]，2026-11-28）：关了用户身份的不写那一块，
/// 关了本机系统、Harness 版本的不写那一行；都开着的和 [`system`] 逐字节一样。「相对路径怎么算」那一句是规则，一直在。
pub fn system_told(
    config: &Path,
    profile: Option<&str>,
    skills: Option<&str>,
    preset: &crate::presets::Chosen,
) -> String {
    use crate::presets::Fact;
    let own = own::current(config);
    let prompt = own.as_str();
    let mut lines = String::from(core!("local-paths-rule.txt"));
    if preset.tells(Fact::Machine) {
        lines.push('\n');
        lines.push_str(&machine_line(os::os_name()));
    }
    if preset.tells(Fact::Harness) {
        lines.push('\n');
        lines.push_str(&fill(core!("agent-version.txt"), &[("version", VERSION)]));
    }
    let profile = profile.filter(|_| preset.tells(Fact::Profile));
    [
        prompt,
        profile.unwrap_or_default(),
        skills.unwrap_or_default(),
        &lines,
    ]
    .iter()
    .map(|block| block.trim_end())
    .filter(|block| !block.is_empty())
    .collect::<Vec<_>>()
    .join("\n\n")
}

/// 说本机的那一行（`machine.txt`）：系统名照原样换进去，不转义（同旧程序 `compose.rs` 的 `with_core_lines`：
/// `lines.machine.replace("{os}", os)`；名字里的引号照原样，换行之类早在 `prompt/os.rs` 里换成了空格）。
fn machine_line(os: &str) -> String {
    core!("machine.txt").replace("{os}", os)
}

/// 无功能的预设的系统提示（阶段 3 P7，同旧程序 `bare` 的那一档）：没有技能列表、不写本机那一行。
pub fn system_bare(config: &Path) -> String {
    let own = own::current(config);
    let prompt = own.as_str();
    let lines = format!(
        "{}\n{}",
        core!("local-paths-rule.txt"),
        fill(core!("agent-version.txt"), &[("version", VERSION)])
    );
    [prompt, &lines]
        .iter()
        .map(|block| block.trim_end())
        .filter(|block| !block.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// 环境那一行（`facts/env.txt`）：时间（十分钟一档）、时区、工作目录。会话第一句前面那一段的头一行；shell 集成接着说的时候
/// 环境和日志里最近带着的那一行不一样（人 `cd` 过、过了一档时间），那一句前面单接这一行（同旧程序内核每个边界查环境那一块）。
pub fn env_fact(cwd: &Path) -> String {
    env_told(cwd, true, true).unwrap_or_default()
}

/// 环境那一行里时间、时区的那两个属性和工作目录那一个（模板 `facts/env.txt` 里的原样）：预设关了的那几个从模板里去掉再填。
const TIME_ATTRS: &str = " time=\"{time}\" timezone=\"{timezone}\"";
const CWD_ATTR: &str = " cwd=\"{cwd}\"";

/// 同 [`env_fact`]，照预设的开关：`time` 关了的连时区一起不写，`workdir` 关了的不写工作目录；两样都关了的这一行不出（`None`）。
/// 都开着的和 [`env_fact`] 逐字节一样。读不出系统的时区时（[`clock::utc_offset`] 是 `None`）同 `time` 关了：时间和时区都不写，
/// 只剩工作目录（TZ-3：时间是为了让模型知道本地时间，不知道的不如不写；写 UTC 的时刻模型会当成本地的）。
pub fn env_told(cwd: &Path, time: bool, workdir: bool) -> Option<String> {
    if !time && !workdir {
        return None;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    told(
        cwd,
        workdir,
        now,
        time.then(|| clock::utc_offset(now)).flatten(),
    )
}

/// 照 `now`、偏移 `offset` 填环境那一行：`offset` 是 `None`（`time` 关了、或者读不出系统的时区）的没有时间、时区那两格。
fn told(cwd: &Path, workdir: bool, now: i64, offset: Option<i64>) -> Option<String> {
    let mut template = std::borrow::Cow::Borrowed(core!("facts/env.txt"));
    if offset.is_none() {
        template = template.replacen(TIME_ATTRS, "", 1).into();
    }
    if !workdir {
        template = template.replacen(CWD_ATTR, "", 1).into();
    }
    let cwd = match workdir {
        true => cwd.display().to_string(),
        false => String::new(),
    };
    let Some(offset) = offset else {
        return workdir.then(|| fill(&template, &[("cwd", &cwd)]));
    };
    let local = now + offset;
    // 时间写成十分钟的一档（同 litemiyu：请求的前缀在十分钟里不变，供应商的缓存才命中）。
    let start = local - local.rem_euclid(600);
    let (date, hm) = clock::civil(start);
    let (_, hm_end) = clock::civil(start + 600);
    let time = format!("{} {date} {hm}–{hm_end}", clock::weekday(start));
    let sign = if offset < 0 { '-' } else { '+' };
    let timezone = format!(
        "UTC{sign}{:02}:{:02}",
        offset.abs() / 3600,
        offset.abs() % 3600 / 60
    );
    Some(fill(
        &template,
        &[("time", &time), ("timezone", &timezone), ("cwd", &cwd)],
    ))
}

/// 会话第一句前面的那一段：时间、工作目录、会话、模型（思考强度照 `default`）、记忆的索引。回合开始时照日志该带哪几块的是
/// [`facts`]（日志是空的时候和它一样）。
pub fn preamble(cwd: &Path, session: &str, provider: &str, model: &str, memory: &Path) -> String {
    let env = env_fact(cwd);
    let session = fill(core_text::session(), &[("id", session)]);
    let model = fill(
        core_text::model(),
        &[
            ("provider", provider),
            ("name", model),
            ("effort", "default"),
        ],
    );
    let memory = memory::block(memory);
    format!("{env}\n{session}\n{model}\n{memory}")
}

/// 模型那一行（`facts/model.txt`）：供应商、模型名、思考强度（没有的写 `default`）。
pub fn model_fact(provider: &str, model: &str, effort: Option<&str>) -> String {
    fill(
        core_text::model(),
        &[
            ("provider", provider),
            ("name", model),
            ("effort", effort.unwrap_or("default")),
        ],
    )
}

/// 会话编号、模型那一行的模板（`facts/`）。
mod core_text {
    pub(super) fn session() -> &'static str {
        core!("facts/session.txt")
    }
    pub(super) fn model() -> &'static str {
        core!("facts/model.txt")
    }
}

mod facts;
pub(crate) use facts::pieces as context_pieces;
mod memory;
mod old_docs;
mod os;
pub mod own;
mod pin;
pub mod profile;

pub use facts::{
    Identity, facts, opened_record, refreshed, refreshed_after, refreshed_from, refreshed_record,
};
pub use pin::{pinned, repin};

/// 会话定下的技能列表那一条记录（`prompt/pin.rs`；一个都没有的是 `None`）：只给迁移工具（`lm2-migrate`）用，主程序照旧在头一句话时自己记。
#[cfg(feature = "migrate")]
pub fn skills_record(listing: Option<&str>) -> Vec<u8> {
    pin::record(listing)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 列出来的技能那一块（`skills::listing` 写的样子）。
    const LISTED: &str = "Skills you can use, each with its instructions in the file:\n- skill-creator: Write a new LiteMiyu skill or change one. (/c/skills/skill-creator/SKILL.md)";

    #[test]
    fn system_prompt_shape() {
        let dir = std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/lm2-test/prompt"
        ));
        let text = system(&dir, None, Some(LISTED));
        // 出厂不带人格那一句（2026-11-27 项目主人定去掉），头一块就是技能列表。
        assert!(text.starts_with("Skills you can use, each with its instructions in the file:\n- skill-creator: Write a new LiteMiyu skill"));
        assert!(!text.contains("helpful software engineer"));
        // 版本照工作区的：换版本号时不用改这里（发版手册「换版本号」一节）。
        assert!(text.ends_with(concat!(
            "You run in LiteMiyu ",
            env!("CARGO_PKG_VERSION"),
            "."
        )));
        // 一个技能都没有的没有那一块，也不留空行。
        let bare = system(&dir, None, None);
        assert!(bare.starts_with("Relative paths"), "{bare}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// 预设关了本机、版本那两行（2026-11-28）：关了的那一行不写，别的逐字节不变；都开着的和 [`system`] 一样。
    #[test]
    fn the_machine_and_version_lines_follow_the_preset() {
        use crate::presets::{Chosen, Pin};
        let dir = std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/lm2-test/prompt-told"
        ));
        let full = system(&dir, None, Some(LISTED));
        let pin = |keys: &[&str]| {
            Chosen::Custom(Pin {
                name: "x".into(),
                unlisted: false,
                features: keys.iter().map(|k| ((*k).to_owned(), false)).collect(),
            })
        };
        assert_eq!(
            system_told(&dir, None, Some(LISTED), &pin(&[])),
            full,
            "全开一样"
        );
        let machine = machine_line(os::os_name());
        let version = fill(core!("agent-version.txt"), &[("version", VERSION)]);
        let no_machine = system_told(&dir, None, Some(LISTED), &pin(&["env-machine"]));
        assert_eq!(no_machine, full.replace(&format!("\n{machine}"), ""));
        assert!(!no_machine.contains("The local machine runs"));
        let no_version = system_told(&dir, None, Some(LISTED), &pin(&["env-harness"]));
        assert_eq!(no_version, full.replace(&format!("\n{version}"), ""));
        let neither = system_told(&dir, None, None, &pin(&["env-harness", "env-machine"]));
        assert_eq!(neither, core!("local-paths-rule.txt"), "规则那一句一直在");
        // 用户身份那一块：开着的照写，关了的不写。
        let user = "<user>\nname: 小林\n</user>";
        let with = system_told(&dir, Some(user), Some(LISTED), &pin(&[]));
        assert_eq!(with, system(&dir, Some(user), Some(LISTED)));
        assert!(
            with.starts_with("<user>\nname: 小林\n</user>\n\nSkills"),
            "{with}"
        );
        assert_eq!(
            system_told(&dir, Some(user), Some(LISTED), &pin(&["env-profile"])),
            full
        );
    }

    /// 读不出系统的时区时（TZ-2、TZ-3）环境那一行不带时间和时区，只剩工作目录；读得出的（连真的就是 UTC 的）照原样带
    /// `timezone="UTC±hh:mm"`。2026-01-15 12:00 UTC（星期四）；工作目录有中文、表情。
    #[test]
    fn the_env_line_leaves_out_the_time_when_the_zone_could_not_be_read() {
        let cwd = Path::new("/工作/项目🙂");
        let now = 1_768_478_400;
        let line = |offset| told(cwd, true, now, offset).expect("有");
        assert_eq!(line(None), "<env cwd=\"/工作/项目🙂\"/>");
        assert_eq!(
            line(Some(0)),
            "<env time=\"Thu 2026-01-15 12:00–12:10\" timezone=\"UTC+00:00\" cwd=\"/工作/项目🙂\"/>"
        );
        assert_eq!(
            line(Some(9 * 3600)),
            "<env time=\"Thu 2026-01-15 21:00–21:10\" timezone=\"UTC+09:00\" cwd=\"/工作/项目🙂\"/>"
        );
        assert_eq!(
            line(Some(-(3 * 3600 + 1800))),
            "<env time=\"Thu 2026-01-15 08:30–08:40\" timezone=\"UTC-03:30\" cwd=\"/工作/项目🙂\"/>"
        );
        // 工作目录关了的：读得出时区时只剩时间，读不出时没有这一行。
        assert_eq!(
            told(cwd, false, now, Some(0)).as_deref(),
            Some("<env time=\"Thu 2026-01-15 12:00–12:10\" timezone=\"UTC+00:00\"/>")
        );
        assert_eq!(told(cwd, false, now, None), None);
    }

    /// 读不出系统的时区时没有时间，过了十分钟一档（还有跨天）这一行也不变，请求里就不会为时间多补一行（比对见
    /// `facts::missing`）；工作目录变了的才不一样。读得出的跨一档就不一样。
    #[test]
    fn without_a_readable_zone_the_line_does_not_change_with_the_clock() {
        let cwd = Path::new("/工作/项目🙂");
        let (a, b, c) = (1_768_478_400, 1_768_478_400 + 601, 1_768_478_400 + 86_400);
        let none = |now| told(cwd, true, now, None);
        assert_eq!(none(a), none(b));
        assert_eq!(none(a), none(c));
        assert_eq!(none(a).as_deref(), Some("<env cwd=\"/工作/项目🙂\"/>"));
        assert_ne!(none(a), told(Path::new("/别处/🙂"), true, a, None));
        assert_ne!(told(cwd, true, a, Some(0)), told(cwd, true, b, Some(0)));
    }

    /// 环境那一行照开关少属性（2026-11-28）：时间关了连时区一起没有，两样都关了没有这一行；都开着的和 [`env_fact`] 一样。
    /// 工作目录里有中文、表情的照样。
    #[test]
    fn the_env_line_drops_what_the_preset_switched_off() {
        let cwd = std::path::Path::new("/工作/目录 😀/末尾的字");
        let full = env_fact(cwd);
        assert_eq!(env_told(cwd, true, true).as_deref(), Some(full.as_str()));
        let no_cwd = env_told(cwd, true, false).expect("还有时间");
        assert!(no_cwd.starts_with("<env time=\"") && no_cwd.contains(" timezone=\"UTC"));
        assert!(
            !no_cwd.contains("cwd=") && no_cwd.ends_with("\"/>"),
            "{no_cwd}"
        );
        assert_eq!(
            env_told(cwd, false, true).as_deref(),
            Some("<env cwd=\"/工作/目录 😀/末尾的字\"/>")
        );
        assert_eq!(env_told(cwd, false, false), None);
    }

    /// 系统名里的引号照原样进系统提示（2026-11-27 帮手三十九：原来照模板转义成 `\u0022`，发行版是原样的）。
    #[test]
    fn the_machine_line_keeps_the_name_as_it_is() {
        assert_eq!(
            machine_line("My \"OS\" 7"),
            "The local machine runs My \"OS\" 7."
        );
        assert_eq!(
            machine_line("Ubuntu 24.04"),
            "The local machine runs Ubuntu 24.04."
        );
    }

    /// 阶段 2 块五 T28：有 `prompt.md` 的把它放在最前面（末尾的空白去掉）；空文件、没有这个文件的都什么都不加、不留空行。
    #[test]
    fn prompt_md_goes_first_and_without_it_nothing_is_added() {
        let dir = std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/lm2-test/prompt-md"
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let shipped = system(&dir, None, Some(LISTED));
        std::fs::write(dir.join("prompt.md"), "Talk like a pirate.\n\n").unwrap();
        let own = system(&dir, None, Some(LISTED));
        assert!(
            own.starts_with("Talk like a pirate.\n\nSkills you can use"),
            "{own}"
        );
        std::fs::write(dir.join("prompt.md"), "").unwrap();
        let empty = system(&dir, None, Some(LISTED));
        assert!(empty.starts_with("Skills you can use"), "{empty}");
        assert_eq!(shipped, empty, "没有这个文件和空文件一样");
        assert_eq!(
            own.strip_prefix("Talk like a pirate.\n\n"),
            Some(empty.as_str())
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
