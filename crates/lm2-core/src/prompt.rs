//! 给模型看的字：系统提示、会话第一句前面的环境说明。文字从 `resources/core/` 原样取，拼法同 litemiyu 2026.11.2
//! （照它发出的请求核对过：`bench/realuse.py --dump`）。
//!
//! 阶段 3 接上了技能的列表（P10）、记忆的目录（P13；项目说明 2026-11-28 去掉了）。SY-1（2026-12-13）起系统提示只有提示词
//! （[`system`]），本机、版本、用户身份、技能列表、MCP 服务的说明、子代理的场所说明都是回合开始带的事实（[`facts`]）。系统名照旧程序认
//! （`prompt/os.rs`：Linux、BSD 照 `os-release` 的 `NAME` 加 `VERSION_ID`，macOS 照系统的版本文件写 `macOS 15`）。

use std::path::Path;

use crate::clock;
use crate::jobs::render::fill;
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

/// 发给模型的工具说明：[`TOOLS`] 原样（去掉末尾的空白）。`shell` 的说明不写是哪一种 shell（CT-7c，2026-12-14 项目主人定：
/// 给模型看的说明只客观描述功能；用的是 bash、POSIX sh 还是 Android 的 mksh，回合开始的事实里已经交代）。
pub fn tools() -> std::borrow::Cow<'static, str> {
    std::borrow::Cow::Borrowed(TOOLS.trim_end())
}

/// 交给模型的原生工具（CT-3，2026-12-14 项目主人定：「Shell 是手脚，View 是五感，schedule_wakeup 是生命」）。别的工具只经命令
/// `litemiyu tool <名>` 用（`turn/inner.rs`）。
pub const NATIVE: [&str; 3] = ["shell", "view", "schedule_wakeup"];

/// 看文件的那一件原生工具：模型什么都看不了的会话不给（[`native`]）。
pub const VIEW: &str = "view";

/// 工具说明（OpenAI Chat 的数组原文）里只留原生的几件（[`NATIVE`]），先后不变；一件都没有的是 `[]`。`view` 是假的（这个会话的
/// 模型什么都看不了）不给 `view`。说明都照原文（CT-9h，2026-12-14 项目主人定：`view` 的说明固定是「View a file.」，不再照会话
/// 能看的种类现场写）。读不懂的照原文。
pub fn native(all: &str, view: bool) -> std::borrow::Cow<'static, str> {
    let mut kept: Vec<std::borrow::Cow<'_, str>> = Vec::new();
    let read = lm2_json::raw::elements(all.as_bytes(), &mut |raw| {
        let text = std::str::from_utf8(raw).unwrap_or_default();
        match crate::presets::name_of(text) {
            Some(VIEW) if !view => {}
            Some(name) if NATIVE.contains(&name) => kept.push(std::borrow::Cow::Borrowed(text)),
            _ => {}
        }
        Ok(())
    });
    match (read, kept.is_empty()) {
        (Err(_), _) => std::borrow::Cow::Owned(all.to_owned()),
        (Ok(()), true) => std::borrow::Cow::Borrowed("[]"),
        (Ok(()), false) => std::borrow::Cow::Owned(format!("[{}]", kept.join(","))),
    }
}

/// 系统提示（SY-1，2026-12-13 项目主人定：system 只留提示词）：提示词（[`own::current`]，有 `prompt.md` 的照它，没有的照内置的
/// 那一份）的原文去掉末尾的空白，读不了的、空的是空的。全部功能、自己定义的、无功能的预设，主会话、子代理都是这一份；LiteMiyu
/// 自己的字（本机、版本、用户身份、子代理的场所说明、技能列表、MCP 服务的说明）都是用户一侧的事实（[`facts`]）。实测（Miyu 那边
/// 用真模型画图）：system 里只有人格那一侧的字时效果最好，同样的事实放在用户消息前面不伤。
pub fn system(config: &Path) -> String {
    own::current(config).trim_end().to_owned()
}

/// 说本机的那一行（`machine.txt`）：系统名照原样换进去，不转义（同旧程序 `compose.rs` 的 `with_core_lines`：
/// `lines.machine.replace("{os}", os)`；名字里的引号照原样，换行之类早在 `prompt/os.rs` 里换成了空格）。
fn machine_line(os: &str) -> String {
    core!("machine.txt").replace("{os}", os)
}

/// 这台机器的那一行（[`machine_line`]）。Android 的程序在它后面另起一行接上手机上的情况（[`android_lines`]，AD-18；SY-1 起跟着
/// 这一行作为回合开始的事实走，预设的「本机系统」开关管它，变了照 `prompt/facts.rs` 和最近同类逐字节比再交）。
fn machine_fact() -> String {
    let line = machine_line(os::os_name());
    #[cfg(target_os = "android")]
    let line = {
        let mut line = line;
        android_lines(&mut line);
        line
    };
    line
}

/// 本机那一行后面另起一行接上的那一段（[`machine_fact`]）：`prompt/facts.rs` 认本机那一块时把它算在这一块里，和最近同类整块比。
/// 只有 Android 的程序会接；别的系统的程序里没有（这个函数也只在 Android 和测试里编，AD-106）。Linux 环境开了、关了、换了发行版（AD-53）的，这一块跟着变，下一个回合开始照
/// 「和最近同类逐字节比，不一样才交」再交一份。
#[cfg(any(target_os = "android", test))]
pub(crate) fn machine_tail(line: &str) -> bool {
    // `machine-android.txt`、`machine-android-linux.txt`（AD-53，Linux 环境开着时）都以这一段开头。
    line.starts_with("This is Android")
}

/// Android 上本机那一行后面再说清手机上的情况（2026-12-03，`machine-android.txt`）：shell 是系统的 `sh`、命令是系统自带的那一套
/// （各版本不一样，不列清单）、没有包管理器、常见的开发工具多半没有。别的系统的程序里没有这一段，给模型的字一个字节不变。
#[cfg(any(target_os = "android", test))]
fn android_lines(lines: &mut String) {
    lines.push('\n');
    lines.push_str(&android_line(&crate::tools::shell::linux::mode()));
}

/// Android 上本机那一行后面的那一句：命令在 Android 的 sh 里跑的照 `machine-android.txt`；在 Linux 环境里跑的
/// （[`crate::tools::shell::linux`]，AD-53）照 `machine-android-linux.txt` 写发行版的名字、shell、装软件用什么（规格里的字清理过，
/// 没有花括号，换进去不会再被当成格子）。
#[cfg(any(target_os = "android", test))]
pub(crate) fn android_line(mode: &crate::tools::shell::linux::Mode) -> String {
    android_line_in(mode, std::env::var_os("TERMUX_VERSION").is_some())
}

/// [`android_line`] 的规矩，`termux` 是不是在 Termux 里自己运行的（Termux 起的进程都带 `TERMUX_VERSION`；2026-12-05 帮手八十七）：
/// 那里 shell 是 Termux 的、有 `pkg`，照 `machine-android-termux.txt` 说，不说「系统的 sh、没有包管理器」。手机应用起的核心没有这个
/// 变量，照旧。
#[cfg(any(target_os = "android", test))]
fn android_line_in(mode: &crate::tools::shell::linux::Mode, termux: bool) -> String {
    use crate::tools::shell::linux::{Mode, shell_name};
    let Mode::Linux(spec) = mode else {
        if termux {
            return core!("machine-android-termux.txt").replace("{shell}", shell_name(mode));
        }
        return core!("machine-android.txt").to_owned();
    };
    let install = match &spec.install {
        Some(install) => format!("`{install} <package>`"),
        None => "the distribution's package manager".to_owned(),
    };
    core!("machine-android-linux.txt")
        .replace("{name}", &spec.name)
        .replace("{shell}", shell_name(mode))
        .replace("{install}", &install)
}

/// 版本那一行（`agent-version.txt`）。
fn version_fact() -> String {
    fill(core!("agent-version.txt"), &[("version", VERSION)])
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

/// 会话第一句前面的那一段里不读配置、不找技能的几块：本机、版本、时间、工作目录、会话、模型（思考强度照 `default`）、工具使用教学、记忆的索引
/// （数据目录 `data` 下的全局记忆和 `cwd` 的项目记忆）。
/// 回合开始时照日志该带哪几块的是 [`facts`]（日志是空的、没有用户身份和技能时和它一样）。
pub fn preamble(cwd: &Path, session: &str, provider: &str, model: &str, data: &Path) -> String {
    let host = format!("{}\n{}", machine_fact(), version_fact());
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
    let memory = memory::blocks(data, cwd);
    let guide = core_text::GUIDE;
    format!("{host}\n{env}\n{session}\n{model}\n{guide}{memory}")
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

/// 会话编号、模型那一行的模板（`facts/`），本机、版本那两行的开头。
mod core_text {
    /// 「工具使用教学」那一块（EG-1，`facts/tool-guide.txt`）：两段，末尾带换行。
    pub(super) const GUIDE: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../resources/core/facts/tool-guide.txt"
    ));
    pub(super) fn session() -> &'static str {
        core!("facts/session.txt")
    }
    pub(super) fn model() -> &'static str {
        core!("facts/model.txt")
    }
    /// 本机那一行、版本那一行的模板里 `{` 前面的那一段（`prompt/facts.rs` 照它认出这两行）。
    pub(super) fn machine_head() -> &'static str {
        head(core!("machine.txt"))
    }
    pub(super) fn version_head() -> &'static str {
        head(core!("agent-version.txt"))
    }
    fn head(template: &'static str) -> &'static str {
        template.split('{').next().unwrap_or(template)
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
    Identity, facts, mcp_opened, opened_record, refreshed, refreshed_after, refreshed_from,
    refreshed_record,
};
pub use pin::forget as forget_skills;

/// 会话定下的技能列表那一条记录（`prompt/pin.rs`；一个都没有的是 `None`）：只给迁移工具（`lm2-migrate`）用，主程序照旧在头一句话时自己记。
#[cfg(feature = "migrate")]
pub fn skills_record(listing: Option<&str>) -> Vec<u8> {
    pin::record(listing)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 系统提示只有提示词（RP-2 起无功能的是这样，SY-1 起哪个预设都是这样）：有 `prompt.md` 的是它的原文去掉末尾的空白，没有的照
    /// 内置的那一份（现在是空的），空文件是空的。
    #[test]
    fn the_system_prompt_is_only_the_prompt() {
        let dir = std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/lm2-test/prompt-bare"
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("建得了");
        assert_eq!(system(&dir), own::BUILTIN.trim_end());
        std::fs::write(dir.join(own::FILE), "你是小林。🙂\n\n").expect("写得进");
        assert_eq!(system(&dir), "你是小林。🙂");
        std::fs::write(dir.join(own::FILE), "").expect("写得进");
        assert_eq!(system(&dir), "");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// 本机、版本那两行（SY-1 起是回合开始带的事实）：版本照工作区的，换版本号时不用改这里（发版手册「换版本号」一节）；
    /// 「相对路径怎么算」那一句 2026-12-12 删了（RP-1）。
    #[test]
    fn the_machine_and_version_lines() {
        assert!(machine_fact().starts_with("The local machine runs "));
        assert_eq!(
            version_fact(),
            concat!("You run in LiteMiyu ", env!("CARGO_PKG_VERSION"), ".")
        );
        assert_eq!(core_text::machine_head(), "The local machine runs ");
        assert_eq!(core_text::version_head(), "You run in LiteMiyu ");
        assert!(
            !machine_fact().contains("Relative paths")
                && !version_fact().contains("Relative paths")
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

    /// Android 那一段（只在 Android 的程序里接在本机那一行后面）：说清 shell、命令、包管理器、常见工具，不写死自带命令的清单
    /// （各版本不一样），末尾不带换行（同别的几行；SY-1 起跟着本机那一行作为回合开始的事实，[`machine_fact`]）。
    #[test]
    fn the_android_note_describes_the_phone_without_listing_its_commands() {
        let mut lines = String::from("The local machine runs Android 13.");
        super::android_lines(&mut lines);
        let (machine, note) = lines.split_once('\n').expect("另起一行");
        assert_eq!(machine, "The local machine runs Android 13.");
        assert!(note.starts_with("This is Android"), "{note}");
        assert!(note.contains("mksh") && note.contains("toybox"), "{note}");
        assert!(note.contains("command -v"), "{note}");
        assert!(!note.ends_with('\n') && !note.contains('\n'), "{note:?}");
        for shipped in ["curl", "awk", "sed", "grep", "find", "tar", "unzip", "ping"] {
            assert!(!note.contains(shipped), "不列自带的命令：{shipped}");
        }
    }

    /// 在 Termux 里自己运行的（`TERMUX_VERSION`）：说 Termux 的 shell 和 `pkg`，不说系统的 sh、没有包管理器；一行、末尾不带换行。
    /// Linux 环境里跑的照旧是那一句（Termux 里没有应用给的 Linux 环境，这里只核对不受影响）。
    #[test]
    fn inside_termux_the_note_names_its_shell_and_pkg() {
        use crate::tools::shell::linux::Mode;
        let note = super::android_line_in(&Mode::Android, true);
        assert!(
            note.starts_with("This is Android, inside the Termux app"),
            "{note}"
        );
        assert!(
            note.contains("pkg install <package>") && note.contains("termux-setup-storage"),
            "{note}"
        );
        assert!(
            !note.contains("mksh") && !note.contains("no package manager"),
            "{note}"
        );
        assert!(!note.contains('{') && !note.contains('\n'), "{note:?}");
        assert_eq!(
            super::android_line_in(&Mode::Android, false),
            core!("machine-android.txt")
        );
    }
}
