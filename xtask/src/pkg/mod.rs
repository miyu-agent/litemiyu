//! 系统包（LM-35）：从发版打好、查过的 Linux 压缩包出 deb、rpm、pacman 的包。不重编、不再去符号，包里的程序就是压缩包里的
//! 那一份（一字不差）；没有运行时依赖（程序是 musl 全静态的单文件，`cargo xtask dist-check` 查着）。
//!
//! `cargo xtask pkg <压缩包> --format deb|rpm|pacman [--out <目录>]`：
//! 1. 压缩包的名字是 `litemiyu-<版本>-linux-<架构>.tar.gz`（架构 `x86_64`、`aarch64`、`loongarch64`），里面只有同名的一层目录、三个文件和
//!    工具 `tools/web`（同 `dist-check`）；版本只认 `年.月.序号` 和 `年.月.序号-rc.N`。不跑程序，所以哪个架构的包都能在这台机器上打。
//!    包里写的架构各家不同（[`Arch`]）：龙芯 deb 写 `loong64`、rpm 写 `loongarch64`、pacman 写 `loong64`。
//! 2. 照各家的规矩摆文件（[`layout`]）：都有 `/usr/bin/litemiyu`，和随程序装的工具 `/usr/share/litemiyu/tools/web`
//!    （CT-10：程序照 `/usr/bin` 旁边的 `../share/litemiyu/tools` 认它，原样放、0755）；许可证 rpm、pacman 放 `/usr/share/licenses/litemiyu/`
//!    （同 AUR 的 PKGBUILD），deb 照 Debian 的习惯放 `/usr/share/doc/litemiyu/copyright`（说明加 `LICENSE` 原文）、
//!    `THIRD-PARTY-LICENSES.txt` 和 `changelog.Debian.gz`（这一版一条）；rpm 的 spec 里同样写一条 `%changelog`。目录 0755、
//!    程序 0755、别的 0644，属主都是 root。
//! 3. 出包：deb 用 `dpkg-deb`，rpm 用 `rpmbuild`（自己写的 spec，关掉去符号、调试包、build-id 链接、自动依赖），pacman 照格式
//!    自己打（`.PKGINFO`、`bsdtar` 生成的 `.MTREE`，`zstd` 压；不带 `.BUILDINFO`）。
//! 4. 可重现：时刻照 `SOURCE_DATE_EPOCH`，没设的照压缩包里程序的时刻（发版的压缩包里是 0）；文件的时刻、包里记的打包时刻都
//!    是它，文件照名字排。同一个压缩包、同一套工具打两次，包逐字节相同（`release.yml` 每趟都打两次比一遍）。
//!
//! 版本和文件名（[`package_version`]、[`file_name`]）：预发布要排在同号的正式版前面。deb、rpm 写 `2026.11.0~rc.1`（`~` 比
//! 什么都小），pacman 写 `2026.11.0rc1`（同 AUR，`vercmp` 认它小于 `2026.11.0`）；包的修订号都是 1。GitHub 的 Release 会把文件名
//! 里的 `~` 换成 `.`，所以 deb、rpm 的**文件名**里版本照发版标签写（`-rc.1`），包里记的版本照上面写。
//!
//! `<out>` 默认是压缩包所在的目录。
//!
//! `cargo xtask pkg-check <包> --archive <压缩包>`：查一个包。文件名照这个压缩包该出的那样；元数据里的名字、版本、架构对，没有
//! 依赖；包里的文件清单、权限、属主和 [`layout`] 一样，一个不多一个不少；程序和压缩包里的一字不差（印 SHA-256），许可证文件和
//! 压缩包里的一样；pacman 的 `.MTREE` 里记的程序哈希也对。deb 要 `dpkg-deb`，rpm 要 `rpm` 和 `bsdtar`，pacman 要 `bsdtar`、`gzip`。

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::dist;

pub mod check;
mod layout;
mod make;

use crate::{packaging, root};
use layout::*;
use make::*;

/// 包名。
const NAME: &str = "litemiyu";
/// 包的修订号（deb 的 Debian revision、rpm 的 Release、pacman 的 pkgrel）：同一个版本只改打包的时候往上加。
const RELEASE: &str = "1";
/// 维护者照 AUR 的 PKGBUILD 模板第一行的 `# Maintainer: …` 写（[`maintainer`]），两边一样，名字只写在那一处。
const PKGBUILD: &str = "packaging/aur/litemiyu/PKGBUILD.in";
const HOMEPAGE: &str = "https://github.com/miyu-agent/litemiyu";

/// 包里写的许可证（SPDX）：照 `Cargo.toml` 的 `[workspace.package] license`（[`crate::Workspace`]），这里不写死。
fn spdx() -> String {
    crate::Workspace::get().map_or_else(|_| "AGPL-3.0-or-later".to_owned(), |w| w.license.clone())
}
/// 一行的说明（deb 的 synopsis、rpm 的 Summary）：不到 80 个字符，不带包名（namcap、lintian 都不喜欢）。
const SUMMARY: &str = "Extremely lightweight yet user-friendly TUI agent harness for everyday work";
/// pacman 的 pkgdesc：和 AUR 的 PKGBUILD 一字不差。
const PKGDESC: &str = "Extremely Lightweight TUI Agent Harness, yet user-friendly and capable enough for everyday work.";
/// 长说明（deb、rpm）：每行一句。
const DESCRIPTION: [&str; 3] = [
    "LiteMiyu is a coding agent for the terminal in a single, fully static program.",
    "It needs no shared libraries and no other files, and it doubles as a fallback",
    "when Miyu cannot start (litemiyu --rescue).",
];

/// 三种包。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Deb,
    Rpm,
    Pacman,
}

impl Format {
    fn parse(name: &str) -> Result<Self, String> {
        match name {
            "deb" => Ok(Self::Deb),
            "rpm" => Ok(Self::Rpm),
            "pacman" => Ok(Self::Pacman),
            _ => Err(format!("--format 只认 deb、rpm、pacman，不认 {name}")),
        }
    }

    /// 照文件名的后缀认是哪一种。
    fn of_file(file: &str) -> Option<Self> {
        if file.ends_with(".deb") {
            Some(Self::Deb)
        } else if file.ends_with(".rpm") {
            Some(Self::Rpm)
        } else if file.ends_with(".pkg.tar.zst") {
            Some(Self::Pacman)
        } else {
            None
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Deb => "deb",
            Self::Rpm => "rpm",
            Self::Pacman => "pacman",
        }
    }
}

/// 三个 Linux 架构。龙芯只管新世界（上游内核和新版发行版的那一套接口）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    X86_64,
    Aarch64,
    Loongarch64,
}

impl Arch {
    /// rpm 和压缩包名里的写法（同 `uname -m`）。
    fn linux(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "aarch64",
            Self::Loongarch64 => "loongarch64",
        }
    }

    /// Debian 的写法。
    fn deb(self) -> &'static str {
        match self {
            Self::X86_64 => "amd64",
            Self::Aarch64 => "arm64",
            Self::Loongarch64 => "loong64",
        }
    }

    /// pacman 的写法（`CARCH`）：龙芯的 Arch 发行版写 `loong64`，别的同 [`Self::linux`]。
    fn pacman(self) -> &'static str {
        match self {
            Self::Loongarch64 => "loong64",
            _ => self.linux(),
        }
    }

    /// 包的元数据里写的架构。
    fn of(self, format: Format) -> &'static str {
        match format {
            Format::Deb => self.deb(),
            Format::Rpm => self.linux(),
            Format::Pacman => self.pacman(),
        }
    }
}

/// 版本只认 `年.月.序号` 和 `年.月.序号-rc.N`（都是数）：别的写法各家怎么排说不准，不出包。
fn release_version(version: &str) -> Result<(), String> {
    let (base, rc) = match version.split_once("-rc.") {
        Some((base, rc)) => (base, Some(rc)),
        None => (version, None),
    };
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let parts: Vec<&str> = base.split('.').collect();
    if parts.len() == 3 && parts.iter().all(|part| digits(part)) && rc.is_none_or(digits) {
        Ok(())
    } else {
        Err(format!(
            "版本 {version} 不是 年.月.序号 或者 年.月.序号-rc.N，不出系统包"
        ))
    }
}

/// 包里记的版本（带修订号）：deb `2026.11.0~rc.1-1`，rpm `2026.11.0~rc.1-1`（Version、Release 两个字段），
/// pacman `2026.11.0rc1-1`。
fn package_version(format: Format, version: &str) -> String {
    match format {
        Format::Deb | Format::Rpm => format!("{}-{RELEASE}", tilde(version)),
        Format::Pacman => format!("{}-{RELEASE}", packaging::pkgver(version)),
    }
}

/// deb、rpm 的上游版本：预发布的 `-rc.` 换成 `~rc.`，排在同号的正式版前面。
fn tilde(version: &str) -> String {
    version.replacen("-rc.", "~rc.", 1)
}

/// 包的文件名。deb、rpm 里的版本照发版标签写（GitHub 的 Release 把 `~` 换成 `.`）；pacman 的照 pkgver 写（本来就没有 `~`）。
fn file_name(format: Format, version: &str, arch: Arch) -> String {
    match format {
        Format::Deb => format!("{NAME}_{version}-{RELEASE}_{}.deb", arch.deb()),
        Format::Rpm => format!("{NAME}-{version}-{RELEASE}.{}.rpm", arch.linux()),
        Format::Pacman => format!(
            "{NAME}-{}-{RELEASE}-{}.pkg.tar.zst",
            packaging::pkgver(version),
            arch.pacman()
        ),
    }
}

/// 从压缩包名 `litemiyu-<版本>-linux-<架构>.tar.gz` 取版本和架构。
fn archive_name(file: &str) -> Result<(String, Arch), String> {
    let wrong = || format!("{file} 不是 litemiyu-<版本>-linux-<x86_64|aarch64|loongarch64>.tar.gz");
    let (version, arch) = file
        .strip_prefix("litemiyu-")
        .and_then(|rest| rest.strip_suffix(".tar.gz"))
        .and_then(|rest| rest.rsplit_once("-linux-"))
        .ok_or_else(wrong)?;
    let arch = match arch {
        "x86_64" => Arch::X86_64,
        "aarch64" => Arch::Aarch64,
        "loongarch64" => Arch::Loongarch64,
        _ => return Err(wrong()),
    };
    release_version(version)?;
    Ok((version.to_owned(), arch))
}

/// `cargo xtask pkg <压缩包> --format deb|rpm|pacman [--out <目录>]`。
pub fn run(args: &[String]) -> Result<(), String> {
    let usage = "用法：cargo xtask pkg <压缩包> --format deb|rpm|pacman [--out <目录>]";
    let (archive, format, out) = match args {
        [archive, flag, format] if flag == "--format" => (archive, format, None),
        [archive, flag, format, out_flag, out] if flag == "--format" && out_flag == "--out" => {
            (archive, format, Some(PathBuf::from(out)))
        }
        _ => return Err(usage.to_owned()),
    };
    let format = Format::parse(format)?;
    let archive = PathBuf::from(archive);
    let out = match out {
        Some(out) => out,
        None => archive
            .parent()
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf),
    };
    let work = root().join("target/pkg-work").join(format.name());
    let unpacked = unpack(&archive, &work.join("archive"))?;
    fs::create_dir_all(&out).map_err(|e| format!("{}：{e}", out.display()))?;
    let package = out.join(file_name(format, &unpacked.version, unpacked.arch));
    if package.exists() {
        fs::remove_file(&package).map_err(|e| format!("{}：{e}", package.display()))?;
    }
    match format {
        Format::Deb => deb(&unpacked, &work, &package)?,
        Format::Rpm => rpm(&unpacked, &work, &package)?,
        Format::Pacman => pacman(&unpacked, &work, &package)?,
    }
    fs::remove_dir_all(&work).map_err(|e| format!("{}：{e}", work.display()))?;
    let size = fs::metadata(&package)
        .map_err(|e| format!("{}：{e}", package.display()))?
        .len();
    println!("{}", package.display());
    println!(
        "版本 {}，SHA-256 {}，{} kB",
        package_version(format, &unpacked.version),
        dist::sha256(&package)?,
        size / 1024
    );
    Ok(())
}

/// 跑一条命令，交回它印在标准输出上的；不成就报出来是哪一条、它在标准错误上说了什么。
fn output(command: &mut Command, what: &str) -> Result<Vec<u8>, String> {
    let done = command
        .output()
        .map_err(|e| format!("{what} 起不来：{e}"))?;
    if done.status.success() {
        Ok(done.stdout)
    } else {
        Err(format!(
            "{what} 没成（{}）：{}{}",
            done.status,
            String::from_utf8_lossy(&done.stderr).trim(),
            String::from_utf8_lossy(&done.stdout).trim()
        ))
    }
}

/// 跑一个外面的工具（`LC_ALL=C`：列出来的日期、提示不随这台机器的语言变），交回它印的。
fn tool(program: &str, args: &[&str]) -> Result<String, String> {
    output(
        Command::new(program).args(args).env("LC_ALL", "C"),
        &format!("{program} {}", args.join(" ")),
    )
    .map(|printed| String::from_utf8_lossy(&printed).into_owned())
}

/// 清空（没有就建）一个目录。
fn fresh(dir: &Path) -> Result<(), String> {
    if dir.exists() {
        fs::remove_dir_all(dir).map_err(|e| format!("{}：{e}", dir.display()))?;
    }
    make_dir(dir)
}

/// 建目录（连上层），权限 0755（不随 umask）。
fn make_dir(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("{}：{e}", dir.display()))?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("{}：{e}", dir.display()))
}

/// 写一个文件、设好权限。
fn write(path: &Path, bytes: &[u8], mode: u32) -> Result<(), String> {
    fs::write(path, bytes).map_err(|e| format!("{}：{e}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .map_err(|e| format!("{}：{e}", path.display()))
}

fn read_bytes(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|e| format!("{}：{e}", path.display()))
}

fn read_text(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("{}：{e}", path.display()))
}

#[cfg(test)]
mod tests;
