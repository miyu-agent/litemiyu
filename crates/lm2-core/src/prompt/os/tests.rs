//! 系统名：前四条照 litemiyu `lm-engine/src/store/os/tests.rs` 原样搬（断言一个字没改），后面几条拿几种发行版真实的
//! `os-release` 原文、残缺的写法和各系统的分支测 [`name`]。

use super::{clean, fallback, linux, macos, name, os_name, told};

#[test]
fn linux_names_the_distribution_and_its_version() {
    let arch = "NAME=\"Arch Linux\"\nPRETTY_NAME=\"Arch Linux\"\nID=arch\nBUILD_ID=rolling\n";
    assert_eq!(
        linux(arch).as_deref(),
        Some("Arch Linux"),
        "滚动更新的没有版本号"
    );
    let ubuntu = "PRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\nNAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nVERSION=\"24.04.1 LTS (Noble Numbat)\"\n";
    assert_eq!(linux(ubuntu).as_deref(), Some("Ubuntu 24.04"), "点版本不写");
    let fedora = "NAME='Fedora Linux'\nVERSION_ID=43\n";
    assert_eq!(linux(fedora).as_deref(), Some("Fedora Linux 43"));
    assert_eq!(linux("ID=arch\n"), None, "没有 NAME 的认不出");
    assert_eq!(linux("NAME=\"\"\n"), None);
    let pretty_only =
        "PRETTY_NAME=\"Debian GNU/Linux 13\"\nNAME=\"Debian GNU/Linux\"\nVERSION_ID=\"13\"\n";
    assert_eq!(
        linux(pretty_only).as_deref(),
        Some("Debian GNU/Linux 13"),
        "PRETTY_NAME 不当成 NAME"
    );
}

#[test]
fn a_hostile_os_release_stays_one_short_line() {
    let long = format!("NAME=\"{}\"\n", "x".repeat(200));
    assert_eq!(linux(&long).unwrap().chars().count(), 64);
    assert_eq!(clean("Arch\tLinux\u{7}  rolling"), "Arch Linux rolling");
    assert_eq!(
        linux("NAME=\"say \\\"hi\\\"\"\n").as_deref(),
        Some("say \"hi\"")
    );
}

#[test]
fn this_machine_always_has_a_name() {
    let name = os_name();
    assert!(!name.is_empty() && !name.contains('\n'), "{name:?}");
    assert_eq!(os_name(), name, "认一次，之后照它");
}

/// macOS（旧程序 LM-5）：照 `SystemVersion.plist` 写大版本；认不出的照编译时的系统写名字。
#[test]
fn macos_names_its_major_version_and_others_fall_back_to_the_system() {
    let plist = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n\
                 \t<key>ProductName</key>\n\t<string>macOS</string>\n\
                 \t<key>ProductVersion</key>\n\t<string>15.1.1</string>\n</dict>\n</plist>\n";
    assert_eq!(macos(plist).as_deref(), Some("macOS 15"));
    assert_eq!(macos("<plist></plist>"), None, "没有版本的认不出");
    assert_eq!(
        macos("<key>ProductVersion</key><string>x</string>"),
        None,
        "不是数的不写"
    );
    assert_eq!(fallback("linux"), "Linux");
    assert_eq!(fallback("freebsd"), "FreeBSD");
    assert_eq!(fallback("openbsd"), "OpenBSD");
}

/// 几种发行版装好以后 `/etc/os-release` 的原文（照各家的写法抄的，行的先后、引号照原样）。
const UBUNTU: &str = "PRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\nNAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\n\
VERSION=\"24.04.1 LTS (Noble Numbat)\"\nVERSION_CODENAME=noble\nID=ubuntu\nID_LIKE=debian\n\
HOME_URL=\"https://www.ubuntu.com/\"\nUBUNTU_CODENAME=noble\nLOGO=ubuntu-logo\n";
const DEBIAN: &str = "PRETTY_NAME=\"Debian GNU/Linux 12 (bookworm)\"\nNAME=\"Debian GNU/Linux\"\n\
VERSION_ID=\"12\"\nVERSION=\"12 (bookworm)\"\nVERSION_CODENAME=bookworm\nID=debian\n";
const DEBIAN_SID: &str = "PRETTY_NAME=\"Debian GNU/Linux trixie/sid\"\nNAME=\"Debian GNU/Linux\"\nVERSION_CODENAME=trixie\nID=debian\n";
const FEDORA: &str = "NAME=\"Fedora Linux\"\nVERSION=\"41 (Workstation Edition)\"\nRELEASE_TYPE=stable\n\
ID=fedora\nVERSION_ID=41\nVERSION_CODENAME=\"\"\nPLATFORM_ID=\"platform:f41\"\n\
PRETTY_NAME=\"Fedora Linux 41 (Workstation Edition)\"\nVARIANT_ID=workstation\n";
const ALPINE: &str = "NAME=\"Alpine Linux\"\nID=alpine\nVERSION_ID=3.20.3\nPRETTY_NAME=\"Alpine Linux v3.20\"\n\
HOME_URL=\"https://alpinelinux.org/\"\n";
const OPENWRT: &str = "NAME=\"OpenWrt\"\nVERSION=\"23.05.5\"\nID=\"openwrt\"\nID_LIKE=\"lede openwrt\"\n\
PRETTY_NAME=\"OpenWrt 23.05.5\"\nVERSION_ID=\"23.05.5\"\nBUILD_ID=\"r24106-10cc5fcd00\"\n";
const NIXOS: &str = "ANSI_COLOR=\"1;34\"\nBUILD_ID=\"24.11.20241123.5e4fbfb\"\nID=nixos\nNAME=NixOS\n\
PRETTY_NAME=\"NixOS 24.11 (Vicuna)\"\nVERSION=\"24.11 (Vicuna)\"\nVERSION_CODENAME=vicuna\nVERSION_ID=\"24.11\"\n";
const FREEBSD: &str = "NAME=FreeBSD\nVERSION=\"14.1-RELEASE\"\nVERSION_ID=\"14.1\"\nID=freebsd\n\
PRETTY_NAME=\"FreeBSD 14.1-RELEASE\"\n";

#[test]
fn real_distributions_read_like_the_old_program() {
    for (text, want) in [
        (UBUNTU, "Ubuntu 24.04"),
        (DEBIAN, "Debian GNU/Linux 12"),
        (DEBIAN_SID, "Debian GNU/Linux"),
        (FEDORA, "Fedora Linux 41"),
        (ALPINE, "Alpine Linux 3.20.3"),
        (OPENWRT, "OpenWrt 23.05.5"),
        (NIXOS, "NixOS 24.11"),
        (FREEBSD, "FreeBSD 14.1"),
    ] {
        assert_eq!(linux(text).as_deref(), Some(want), "{text}");
    }
}

#[test]
fn broken_and_oddly_written_os_release() {
    // 行尾是 `\r\n` 的、前后有空白的、等号两边没有空白的照认；`NAME =` 这种写法不合规矩，旧程序不认，这里也不认。
    assert_eq!(
        linux("NAME=\"Ubuntu\"\r\nVERSION_ID=\"24.04\"\r\n").as_deref(),
        Some("Ubuntu 24.04")
    );
    assert_eq!(linux("  NAME=Gentoo  \n").as_deref(), Some("Gentoo"));
    assert_eq!(linux("NAME = Gentoo\n"), None);
    // 只有一边引号的照原样（连那个引号），单引号的去掉，引号里的 `\\` 还原成一个。
    assert_eq!(linux("NAME=\"Half\n").as_deref(), Some("\"Half"));
    assert_eq!(
        linux("NAME='My OS'\nVERSION_ID='1'\n").as_deref(),
        Some("My OS 1")
    );
    assert_eq!(linux("NAME=\"a\\\\b\"\n").as_deref(), Some("a\\b"));
    // 空的 `VERSION_ID` 当没有；写了两次的照第一个。
    assert_eq!(linux("NAME=X\nVERSION_ID=\"\"\n").as_deref(), Some("X"));
    assert_eq!(linux("NAME=First\nNAME=Second\n").as_deref(), Some("First"));
    // 名字里的换行这类控制字符不会让系统提示多出一行。
    assert_eq!(linux("NAME=\"A\u{1b}[31mB\"\n").as_deref(), Some("A [31mB"));
    assert_eq!(linux(""), None);
}

#[test]
fn each_system_takes_its_own_branch() {
    fn files(pairs: &[(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        let pairs = pairs.to_vec();
        move |path: &str| {
            pairs
                .iter()
                .find(|(p, _)| *p == path)
                .map(|(_, text)| (*text).to_owned())
        }
    }
    assert_eq!(
        name("linux", files(&[("/etc/os-release", UBUNTU)])),
        "Ubuntu 24.04"
    );
    assert_eq!(
        name("linux", files(&[("/usr/lib/os-release", DEBIAN)])),
        "Debian GNU/Linux 12",
        "/etc 下没有的读 /usr/lib 下的"
    );
    assert_eq!(
        name(
            "linux",
            files(&[
                ("/etc/os-release", "ID=x\n"),
                ("/usr/lib/os-release", DEBIAN)
            ])
        ),
        "Linux",
        "读到的头一份认不出就照编译时的系统写，不再找下一份（同旧程序）"
    );
    assert_eq!(name("linux", files(&[])), "Linux");
    assert_eq!(
        name("freebsd", files(&[("/etc/os-release", FREEBSD)])),
        "FreeBSD 14.1"
    );
    assert_eq!(name("openbsd", files(&[])), "OpenBSD");
    assert_eq!(name("netbsd", files(&[])), "NetBSD");
    assert_eq!(name("dragonfly", files(&[])), "DragonFly BSD");
    assert_eq!(name("illumos", files(&[])), "illumos");
    let plist = "<key>ProductVersion</key>\n\t<string>15.1</string>";
    assert_eq!(
        name(
            "macos",
            files(&[
                ("/System/Library/CoreServices/SystemVersion.plist", plist),
                ("/etc/os-release", UBUNTU)
            ])
        ),
        "macOS 15",
        "macOS 不看 os-release"
    );
    assert_eq!(
        name("macos", files(&[("/etc/os-release", UBUNTU)])),
        "macOS"
    );
}

/// 应用起核心时给的系统名（`LITEMIYU_OS`，2026-12-03 约定第 1 版）：只在 Android 上认；给了的照它（同样只留一行、截短），
/// 没给的、空的写 `Android`（原来照编译时的系统写成小写的 `android`）。别的系统不认它，照旧自己认。
#[test]
fn android_takes_the_name_the_app_gives() {
    assert_eq!(
        told("android", Some("Android 13")).as_deref(),
        Some("Android 13")
    );
    assert_eq!(told("android", None).as_deref(), Some("Android"));
    assert_eq!(
        told("android", Some(" \n ")).as_deref(),
        Some("Android"),
        "空的当没给"
    );
    assert_eq!(
        told("android", Some("Android 14\n（某厂定制版）😀")).as_deref(),
        Some("Android 14 （某厂定制版）😀"),
        "只留一行，中文、表情照留"
    );
    let long = "安".repeat(100);
    assert_eq!(
        told("android", Some(long.as_str())).map(|n| n.chars().count()),
        Some(64),
        "太长的截掉"
    );
    assert_eq!(
        told("linux", Some("Android 13")),
        None,
        "Linux 上不认这个变量"
    );
    assert_eq!(told("macos", Some("Android 13")), None);
}
