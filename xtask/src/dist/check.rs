//! `cargo xtask dist-check <压缩包> [--target <三元组>]`：发布前查包（旧 xtask `dist.rs` 的查包那一半）。
//!
//! 照名字认是哪一种（[`super::MAIN`]、[`super::MIGRATOR`]）：文件名是 `<程序>-<版本>-<平台>.tar.gz`，里面只有同名的那一层目录和
//! 三个文件（主程序另有随程序装的工具 `tools/web`，和仓库 `assets/` 下的一字不差、可执行），属主 0/0；程序能跑 `--help`、`--version` 印的版本和压缩包名里的一样（家目录不存在也印得出）、不比 [`LIMIT_KB`] 大、
//! 不带编的这台机器的路径；`LICENSE` 和仓库里的一字不差，第三方许可证清单和照这个目标现算的一字不差。再照平台查：
//! - Linux：去了符号、没有调试段、展开表和基本块的地址表（`readelf -S`）；全静态：没有要的共享库（`readelf -d` 没有 `NEEDED`）、没有动态链接器
//!   （`readelf -l` 没有 `INTERP`）。
//! - macOS：`otool -L` 列的库只许是 [`MACOS_LIBRARIES`] 里那几个系统自带的。
//! - Android：只看文件（`dist/android.rs` 的 `problems`）。编的机器上没有 Android 的动态链接器，`--help`、`--version` 不跑，留给 Termux。
//! - Linux、Android：ELF 头里的机器号（`readelf -h` 的 `Machine:`）和目标的架构对得上（[`machine_of`]）：交叉编的包多了放错架构的可能。
//!   交叉编的 Linux 程序（龙芯）在 qemu 的用户态模拟器里跑 `--help`、`--version`（`qemu-<架构>`，[`command`]）。

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{Kind, MAIN, MIGRATOR, runs_here, tar, text, tool};
use crate::build::Build;
use crate::{cargo, notices, root};

/// 查包时程序文件的上限，kB：旧版发版查的就是这一条（10 MB）。新主干自己定的 4 MB 照实量、照实记，不卡发布，不在这里判。
pub const LIMIT_KB: u64 = 10 * 1024;

/// macOS 上程序只许链的库（`otool -L`）：路径，谁带进来的。都是系统自带的，不随包发。2026-11-27 帮手四十八在一台 M1 的 Mac 上照
/// `otool -L` 核对过。读钥匙串的 Security、CoreFoundation 两个框架原来也在单子上，MC-4（2026-12-08）起改成用到时才 `dlopen`
/// （`lm2-macmem` 的 `trusted_roots`），程序不再链它们，单子上去掉：哪天又链上了，查包时报出来。
pub const MACOS_LIBRARIES: [(&str, &str); 2] = [
    (
        "/usr/lib/libiconv.2.dylib",
        "crates.io 的 libc 在 Apple 上给 iconv 的几个函数写了 `#[link(name = \"iconv\")]`，苹果的链接器不去掉没用到的库",
    ),
    (
        "/usr/lib/libSystem.B.dylib",
        "C 库和系统调用：Rust 标准库、libc",
    ),
];

/// `cargo xtask dist-check <压缩包>`：照 `build` 那一种查。
pub fn check(build: &Build, archive: &str) -> Result<(), String> {
    runs_here(build)?;
    let archive = PathBuf::from(archive);
    let root = root();
    let platform = build.platform();
    let file = archive
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("压缩包的名字不是 UTF-8")?;
    let (kind, version) = name_of(file, platform)?;
    let name = kind.stem(&version, platform);
    let mut problems = Vec::new();

    // 1. 里面有什么：一层同名目录、三个文件（主程序另有工具 `tools/web`，[`super::TOOLS`]），别的都不许有。
    let listed = tool(tar(), &["-tzf", &text(&archive)?])?;
    let mut entries: Vec<&str> = listed.lines().collect();
    entries.sort_unstable();
    let wanted = kind.entries(&name);
    if entries != wanted {
        problems.push(format!("包里该是 {wanted:?}，是 {entries:?}"));
    }
    let owners = tool(tar(), &["--numeric-owner", "-tvzf", &text(&archive)?])?;
    if owners.lines().any(|line| !line.contains(" 0/0 ")) {
        problems.push("包里有属主不是 0/0 的".to_owned());
    }

    // 2. 解开看。
    let scratch = root.join("target/dist-check");
    if scratch.exists() {
        fs::remove_dir_all(&scratch).map_err(|e| format!("{}：{e}", scratch.display()))?;
    }
    fs::create_dir_all(&scratch).map_err(|e| format!("{}：{e}", scratch.display()))?;
    tool(tar(), &["-xzf", &text(&archive)?, "-C", &text(&scratch)?])?;
    let unpacked = scratch.join(&name);
    problems.extend(program_problems(
        &unpacked.join(kind.program),
        &scratch,
        &version,
        build,
        kind,
    ));
    match (
        fs::read(unpacked.join("LICENSE")),
        fs::read(root.join("LICENSE")),
    ) {
        (Ok(packed), Ok(ours)) if packed == ours => {}
        (Ok(_), Ok(_)) => problems.push("包里的 LICENSE 和仓库里的不一样".to_owned()),
        _ => problems.push("读不了包里或仓库里的 LICENSE".to_owned()),
    }
    // 随程序装的工具：和仓库 `assets/` 下的一字不差，可执行。
    for file in kind.tools.then_some(super::TOOLS).into_iter().flatten() {
        let packed = unpacked.join(file);
        match (
            fs::read(&packed),
            fs::read(root.join(super::ASSETS).join(file)),
        ) {
            (Ok(packed), Ok(ours)) if packed == ours => {}
            (Ok(_), Ok(_)) => problems.push(format!("包里的 {file} 和仓库里的不一样")),
            _ => problems.push(format!("读不了包里或仓库里的 {file}")),
        }
        if fs::metadata(&packed).is_ok_and(|m| m.permissions().mode() & 0o777 != 0o755) {
            problems.push(format!("包里的 {file} 权限不是 0755"));
        }
    }
    // 第三方许可证清单：包里的是只算这个目标（迁移工具只从它自己走）的那一份，照同样的算法现算一遍对。
    match (
        fs::read_to_string(unpacked.join(notices::PATH)),
        notices::render_for(&root, &cargo(), &[build.target.as_str()], kind.roots),
    ) {
        (Ok(packed), Ok(ours)) if packed == ours => {}
        (Ok(_), Ok(_)) => problems.push(format!(
            "包里的 {} 和照 {} 现算的不一样",
            notices::PATH,
            build.target
        )),
        (Err(e), _) => problems.push(format!("读不了包里的 {}：{e}", notices::PATH)),
        (_, Err(e)) => problems.push(e),
    }
    fs::remove_dir_all(&scratch).map_err(|e| format!("{}：{e}", scratch.display()))?;

    if problems.is_empty() {
        println!("{file}：查过了");
        Ok(())
    } else {
        Err(format!("{file}：{}", problems.join("；")))
    }
}

/// 照压缩包名认是哪一种、版本是多少：`litemiyu-migrate-<版本>-<平台>.tar.gz` 是迁移工具，`litemiyu-<版本>-<平台>.tar.gz` 是主程序。
fn name_of(file: &str, platform: &str) -> Result<(Kind, String), String> {
    let stem = file
        .strip_suffix(".tar.gz")
        .and_then(|stem| stem.strip_suffix(&format!("-{platform}")))
        .ok_or_else(|| format!("{file} 不是 litemiyu-<版本>-{platform}.tar.gz 或 litemiyu-migrate-<版本>-{platform}.tar.gz"))?;
    let (kind, version) = match stem.strip_prefix("litemiyu-migrate-") {
        Some(version) => (MIGRATOR, version),
        None => (MAIN, stem.strip_prefix("litemiyu-").unwrap_or_default()),
    };
    if version.is_empty() || !version.starts_with(|c: char| c.is_ascii_digit()) {
        return Err(format!("{file} 的名字里没有版本"));
    }
    Ok((kind, version.to_owned()))
}

/// 查程序：可执行、能跑 `--help`、`--version` 印的是 `version`、不比 [`LIMIT_KB`] 大、不带编的这台机器的路径；再照平台查。
fn program_problems(
    program: &Path,
    scratch: &Path,
    version: &str,
    build: &Build,
    kind: Kind,
) -> Vec<String> {
    let name = kind.program;
    let mut problems = Vec::new();
    let Ok(meta) = fs::metadata(program) else {
        return vec![format!("包里没有 {name}")];
    };
    if meta.permissions().mode() & 0o111 == 0 {
        problems.push(format!("{name} 不可执行"));
    }
    let kb = meta.len() / 1024;
    if kb > LIMIT_KB {
        problems.push(format!("{name} {kb} kB，比上限 {LIMIT_KB} kB 大"));
    }
    if build.is_android() {
        problems.extend(super::android::problems(program, name, version));
    } else if build.is_macos() {
        match tool("otool", &["-L", &program.display().to_string()]) {
            Ok(listed) => {
                let found = macos_problems(&listed);
                if found.is_empty() {
                    println!("{name} 只链系统自带的库：{}", linked(&listed).join("、"));
                }
                problems.extend(found);
            }
            Err(e) => problems.push(e),
        }
    } else {
        problems.extend(elf_problems(program, name));
    }
    if !build.is_macos() {
        problems.extend(machine_problem(program, build, name));
    }
    if !build.is_android() {
        problems.extend(run_problems(build, program, scratch, version, name));
    }
    if let Ok(bytes) = fs::read(program) {
        let mut local = vec![root().display().to_string()];
        for key in ["HOME", "CARGO_HOME"] {
            if let Ok(path) = std::env::var(key) {
                local.push(path);
            }
        }
        for path in local.iter().filter(|path| path.len() > 1) {
            if contains(&bytes, path.as_bytes()) {
                problems.push(format!("{name} 里写着编的这台机器的路径 {path}"));
            }
        }
    }
    problems
}

/// `readelf -h` 的 `Machine:` 该印的（GNU binutils 的写法），照三元组的第一段；不认识的架构是 `None`。
pub fn machine_of(arch: &str) -> Option<&'static str> {
    match arch {
        "x86_64" => Some("Advanced Micro Devices X86-64"),
        "aarch64" => Some("AArch64"),
        "loongarch64" => Some("LoongArch"),
        _ => None,
    }
}

/// ELF 头里的机器号和目标的架构对不上的，交回一句。
fn machine_problem(program: &Path, build: &Build, name: &str) -> Option<String> {
    let Some(wanted) = machine_of(build.arch()) else {
        return Some(format!("{name}：不认识 {} 的机器号", build.arch()));
    };
    match tool("readelf", &["-hW", &program.display().to_string()]) {
        Ok(header) => {
            let machine = header
                .lines()
                .find_map(|line| line.trim_start().strip_prefix("Machine:"))
                .map_or("", str::trim);
            if machine == wanted {
                println!("{name} 的机器号：{machine}");
                None
            } else {
                Some(format!(
                    "{name} 的机器号是「{machine}」，{} 该是「{wanted}」",
                    build.target
                ))
            }
        }
        Err(e) => Some(e),
    }
}

/// 起程序的命令：这台机器的架构就直接起，别的架构（交叉编的龙芯）经 qemu 的用户态模拟器 `qemu-<架构>` 起。
fn command(build: &Build, program: &Path) -> Command {
    if build.arch() == std::env::consts::ARCH {
        Command::new(program)
    } else {
        let mut command = Command::new(format!("qemu-{}", build.arch()));
        command.arg(program);
        command
    }
}

/// 跑程序查：`--help` 印得出来，`--version` 印的是 `version`。
fn run_problems(
    build: &Build,
    program: &Path,
    scratch: &Path,
    version: &str,
    name: &str,
) -> Vec<String> {
    let mut problems = Vec::new();
    // 照 `--help` 跑一遍：家目录、XDG 的几处都指到解开的那个目录里，不碰编的人的数据。
    let home = scratch.join("home");
    let ran = fs::create_dir_all(&home)
        .map_err(|e| e.to_string())
        .and_then(|()| {
            command(build, program)
                .arg("--help")
                .env_clear()
                .env("HOME", &home)
                .env("XDG_CONFIG_HOME", home.join(".config"))
                .env("XDG_DATA_HOME", home.join(".local/share"))
                .env("XDG_STATE_HOME", home.join(".local/state"))
                .env("XDG_CACHE_HOME", home.join(".cache"))
                .env("PATH", "/usr/bin:/bin")
                .output()
                .map_err(|e| e.to_string())
        });
    match ran {
        Ok(output) if output.status.success() && !output.stdout.is_empty() => {
            println!(
                "{name} --help 印了 {} 行",
                output.stdout.split(|b| *b == b'\n').count()
            );
        }
        Ok(output) => problems.push(format!("{name} --help 没成：{}", output.status)),
        Err(e) => problems.push(format!("{name} --help 起不来：{e}")),
    }
    // `--version`：可能在家目录都不存在的环境里跑（打包的实测），这里也照那样跑。
    let ran = command(build, program)
        .arg("--version")
        .env_clear()
        .env("HOME", scratch.join("nohome"))
        .env("PATH", "/usr/bin:/bin")
        .output();
    match ran {
        Ok(output) if output.status.success() => {
            if let Err(e) = version_matches(&String::from_utf8_lossy(&output.stdout), name, version)
            {
                problems.push(e);
            }
        }
        Ok(output) => problems.push(format!("{name} --version 没成：{}", output.status)),
        Err(e) => problems.push(format!("{name} --version 起不来：{e}")),
    }
    problems
}

/// Linux 的程序（ELF）：去了符号、没有调试段和展开表；全静态。是不是位置无关的只印不判（发的不是，`tools/order.py`）。
fn elf_problems(program: &Path, name: &str) -> Vec<String> {
    let path = program.display().to_string();
    let mut problems = Vec::new();
    match tool("readelf", &["-SW", &path]) {
        Ok(sections) => {
            // `.llvm_bb_addr_map`：排函数拆冷块时编进去的基本块的地址表（`tools/bbsplit.py`），去符号时一起去掉。
            for unwanted in [
                " .symtab ",
                " .debug_",
                " .eh_frame ",
                " .eh_frame_hdr ",
                " .llvm_bb_addr_map ",
            ] {
                if sections.contains(unwanted) {
                    problems.push(format!("{name} 里还有 {}", unwanted.trim()));
                }
            }
        }
        Err(e) => problems.push(e),
    }
    match (
        tool("readelf", &["-d", &path]),
        tool("readelf", &["-lW", &path]),
    ) {
        (Ok(dynamic), Ok(segments)) => {
            let found = static_problems(&dynamic, &segments, name);
            if found.is_empty() {
                println!("{name} 是全静态的：不要共享库、没有动态链接器");
            }
            problems.extend(found);
        }
        (Err(e), _) | (_, Err(e)) => problems.push(e),
    }
    match tool("readelf", &["-hW", &path]) {
        Ok(header) => println!(
            "{name} 的 ELF 类型：{}",
            elf_kind(&header).unwrap_or("（没认出来）")
        ),
        Err(e) => problems.push(e),
    }
    problems
}

/// `readelf -h` 印的 ELF 类型：`DYN`（位置无关的）、`EXEC`（装在固定地址）。
fn elf_kind(header: &str) -> Option<&str> {
    header
        .lines()
        .find_map(|line| line.trim_start().strip_prefix("Type:"))
        .map(str::trim)
}

/// `otool -L` 印的程序链的库：第一行是程序自己的路径（带冒号），后面每行一个库，路径后面是括号里的版本。
fn linked(listed: &str) -> Vec<&str> {
    listed
        .lines()
        .skip(1)
        .filter_map(|line| line.trim().split(" (").next())
        .filter(|path| !path.is_empty())
        .collect()
}

/// macOS 的程序链了 [`MACOS_LIBRARIES`] 以外的库的，一个一个报出来。
fn macos_problems(listed: &str) -> Vec<String> {
    linked(listed)
        .into_iter()
        .filter(|path| !MACOS_LIBRARIES.iter().any(|(allowed, _)| allowed == path))
        .map(|path| format!("程序链了单子以外的库 {path}"))
        .collect()
}

/// `readelf -d` 印的里面要的共享库（`NEEDED` 那几行方括号里的名字）。
fn needed(dynamic: &str) -> Vec<&str> {
    dynamic
        .lines()
        .filter(|line| line.contains("(NEEDED)"))
        .filter_map(|line| line.rsplit('[').next()?.strip_suffix(']'))
        .collect()
}

/// 全静态的程序不该有的：要的共享库、动态链接器（`INTERP` 段）。
fn static_problems(dynamic: &str, segments: &str, name: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let libraries = needed(dynamic);
    if !libraries.is_empty() {
        problems.push(format!(
            "{name} 不是全静态的：要共享库 {}",
            libraries.join("、")
        ));
    }
    if segments
        .lines()
        .any(|line| line.trim_start().starts_with("INTERP"))
    {
        problems.push(format!("{name} 不是全静态的：要动态链接器（有 INTERP 段）"));
    }
    problems
}

/// `<程序> --version` 印的 `printed` 是不是正好一行 `<程序> <version>`。
fn version_matches(printed: &str, name: &str, version: &str) -> Result<(), String> {
    let wanted = format!("{name} {version}\n");
    if printed == wanted {
        println!("{name} --version 印的是 {}", wanted.trim_end());
        Ok(())
    } else {
        Err(format!(
            "{name} --version 该印 {:?}，印的是 {printed:?}",
            wanted.trim_end()
        ))
    }
}

/// `haystack` 里有没有 `needle`。
pub(super) fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[cfg(test)]
mod tests;
