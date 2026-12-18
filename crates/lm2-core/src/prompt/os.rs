//! 本机是什么系统：回合开始带的 `The local machine runs {os}.` 那一行的 `{os}`。照 litemiyu `lm-engine/src/store/os.rs` 逐分支搬
//! （2026-11-27 帮手三十九），头一次要时认一次，之后照它：
//!
//! - Linux、FreeBSD（13 起有）：`/etc/os-release`，没有的读 `/usr/lib/os-release`，写 `NAME` 加 `VERSION_ID`（`Ubuntu 24.04`；
//!   滚动更新的没有 `VERSION_ID`，只写 `Arch Linux`）；
//! - macOS：`/System/Library/CoreServices/SystemVersion.plist` 的 `ProductVersion`，写成 `macOS 15` 这样（只要大版本），认不出的
//!   写 `macOS`；
//! - Android：照起核心的应用给的 `LITEMIYU_OS`（[`told`]），没给的写 `Android`；
//! - 都认不出的：照编译时的系统写名字（`Linux`、`FreeBSD`、`OpenBSD`、`NetBSD`……）。
//!
//! 只写系统叫什么、大版本：小版本每个月都变，变了新开的会话系统提示就和昨天的不一样，供应商的缓存接不上。
//!
//! 怎么认是纯函数 [`name`]：交给它编译时的系统名和一个读文件的函数，不碰真的文件，测试里拿几种发行版的原文测。

use std::sync::OnceLock;

#[cfg(test)]
mod tests;

/// 系统的名字最长几个字：`/etc/os-release` 是发行版写的，太长的截掉，进系统提示的只有一小截。
const MAX_CHARS: usize = 64;

/// macOS 写版本的文件。
const PLIST: &str = "/System/Library/CoreServices/SystemVersion.plist";

/// Linux、BSD 写发行版的文件，照先后找第一份读得到的。
const OS_RELEASE: [&str; 2] = ["/etc/os-release", "/usr/lib/os-release"];

/// 本机系统的名字（认一次，之后照它）。
pub(super) fn os_name() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| {
        // Android 的程序先照应用给的（[`told`]）；别的系统不读 `LITEMIYU_OS`，程序里没有这一段（2026-12-03 帮手十一）。
        #[cfg(target_os = "android")]
        if let Some(told) = told(
            std::env::consts::OS,
            std::env::var("LITEMIYU_OS").ok().as_deref(),
        ) {
            return told;
        }
        name(std::env::consts::OS, |path| {
            std::fs::read_to_string(path).ok()
        })
    })
}

/// Android 上照应用给的系统名（环境变量 `LITEMIYU_OS`，如 `Android 13`；2026-12-03 ACP 设置扩展的约定第 1 版）：Android 没有
/// `os-release`，`/system/build.prop` 应用读不了，程序里也不起子进程问 `getprop`，由起核心的应用交过来。给了的只留一行、截短；
/// 没给的、空的写 `Android`。别的系统不认它（交回 `None`，照旧自己认）。只在 Android 的程序和本机的测试里编。
#[cfg(any(target_os = "android", test))]
pub(super) fn told(os: &str, given: Option<&str>) -> Option<String> {
    if os != "android" {
        return None;
    }
    let given = given.map(clean).filter(|name| !name.is_empty());
    Some(given.unwrap_or_else(|| "Android".to_owned()))
}

/// 照编译时的系统 `os`（`std::env::consts::OS`）认系统名；文件照 `read` 读（读不了的交回 `None`）。
pub(super) fn name(os: &str, read: impl Fn(&str) -> Option<String>) -> String {
    if os == "macos" {
        return read(PLIST)
            .and_then(|text| macos(&text))
            .unwrap_or_else(|| "macOS".to_owned());
    }
    OS_RELEASE
        .into_iter()
        .find_map(&read)
        .and_then(|text| linux(&text))
        .unwrap_or_else(|| fallback(os))
}

/// 认不出的：照编译时的系统写个名字。
fn fallback(os: &str) -> String {
    match os {
        "linux" => "Linux",
        "macos" => "macOS",
        "freebsd" => "FreeBSD",
        "openbsd" => "OpenBSD",
        "netbsd" => "NetBSD",
        "dragonfly" => "DragonFly BSD",
        other => other,
    }
    .to_owned()
}

/// macOS 的 `SystemVersion.plist`：`<key>ProductVersion</key>` 后面那个 `<string>` 的大版本（`15.1` 写成 `macOS 15`）。
fn macos(plist: &str) -> Option<String> {
    let after = plist.split_once("<key>ProductVersion</key>")?.1;
    let value = after.split_once("<string>")?.1.split_once("</string>")?.0;
    let major = value.trim().split('.').next()?;
    (!major.is_empty() && major.chars().all(|c| c.is_ascii_digit()))
        .then(|| format!("macOS {major}"))
}

/// `os-release` 的 `NAME` 加 `VERSION_ID`：没有 `NAME`（或者是空的）的认不出。`PRETTY_NAME` 不当成 `NAME`。
fn linux(os_release: &str) -> Option<String> {
    let field = |key: &str| {
        os_release.lines().find_map(|line| {
            let value = line.trim().strip_prefix(key)?.strip_prefix('=')?;
            let value = unquote(value.trim());
            (!value.is_empty()).then_some(value)
        })
    };
    let name = field("NAME")?;
    Some(clean(&match field("VERSION_ID") {
        Some(version) => format!("{name} {version}"),
        None => name,
    }))
}

/// 去掉 `os-release` 值两头的引号，引号里的 `\"` 这类转义照字面还原。
fn unquote(value: &str) -> String {
    let quoted = ['"', '\''].into_iter().find_map(|quote| {
        value
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
    });
    match quoted {
        Some(inner) => inner.replace("\\\"", "\"").replace("\\\\", "\\"),
        None => value.to_owned(),
    }
}

/// 进系统提示的只留一行：控制字符换成空格，连着的空白并成一个，太长的截掉。
fn clean(name: &str) -> String {
    let spaced: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    spaced
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_CHARS)
        .collect()
}
