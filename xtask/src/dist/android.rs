//! Android 的程序（2026-12-07 TX-1：在手机的 Termux 里当终端版用，照 bionic 编；Linux 的 musl 全静态那一份在 Android 的系统
//! 调用过滤里一写文件就被结束）。在 Linux x86_64 的机器上用 NDK 交叉编（环境变量 `ANDROID_NDK_HOME`，用 r30 验过），编在
//! `target/android/` 下面，和平常的 `target/release` 分开：
//!
//! 1. `cargo build --release -p lm2 --target <三元组>`：链接器是 NDK 的 clang（最低 API 级别 [`API`]，和手机应用的 minSdk 一致），
//!    LOAD 段按 16 kB 对齐（`-z max-page-size=16384`，Android 15 起有 16 kB 页的手机），依赖和标准库的源码路径去掉本机前缀（同 macOS 那一份
//!    的 `macos::remap`、`macos::std_remap`）。不排函数、不重编标准库：排函数的工具要在目标机器上原生地跑，Termux 的机器上没有。
//!    再用 NDK 的 `llvm-strip --strip-all` 去符号（profile 的 `strip = true` 交叉编到 Android 时留着 `.symtab`）。
//! 2. 清掉动态段里 `DT_FLAGS_1` 的 `DF_1_PIE`（[`clear_pie`]）：Android 7.x 的动态链接器不认这一位，每次运行都往标准错误写一句
//!    `unsupported flags DT_FLAGS_1=0x8000001`；ld.lld 在 `-pie` 时总是设它。程序照旧是位置无关的（ELF 类型还是 `DYN`）。同手机
//!    应用的 `tools/clear-df1-pie.py`。
//!
//! 查包（[`problems`]）只看文件本身：编的机器上没有 Android 的动态链接器，程序跑不起来，`--help`、`--version` 留给 Termux 里验。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{Kind, macos, tool};
use crate::build::Build;
use crate::cargo;

/// 最低的 API 级别（Android 7.0），和手机应用的 minSdk 一致。
pub const API: &str = "24";

/// 程序只许要的共享库：都是 Android 系统自带的（bionic 的 C 库、数学库、动态加载、日志）。
pub const LIBRARIES: [&str; 4] = ["libc.so", "libm.so", "libdl.so", "liblog.so"];

/// `DT_FLAGS_1` 这一项的编号、`DF_1_PIE` 这一位。
const DT_FLAGS_1: u64 = 0x6fff_fffb;
const DF_1_PIE: u64 = 0x0800_0000;

/// 编 `kind` 那个程序，交回清过 `DF_1_PIE` 的那一份的路径（`target/android/<三元组>/<程序>`）。
pub fn build(build: &Build, root: &Path, kind: Kind) -> Result<PathBuf, String> {
    let ndk = std::env::var_os("ANDROID_NDK_HOME")
        .map(PathBuf::from)
        .ok_or("编 Android 的程序要设 ANDROID_NDK_HOME（NDK 的位置）")?;
    let bin = ndk.join("toolchains/llvm/prebuilt/linux-x86_64/bin");
    // 这两个目标的三元组就是 NDK 里 clang 的前缀（32 位 ARM 的不是，不发）。
    let cc = bin.join(format!("{}{API}-clang", build.target));
    if !cc.is_file() {
        return Err(format!(
            "找不到 {}（ANDROID_NDK_HOME={}）",
            cc.display(),
            ndk.display()
        ));
    }
    let up = build.target.to_uppercase().replace('-', "_");
    let low = build.target.replace('-', "_");
    let dir = root.join("target/android");
    // 依赖和标准库的源码路径都去掉本机的前缀：不去的话崩溃时打的位置里带着编的人的家目录（`~/.cargo/registry/…`、
    // `~/.rustup/toolchains/…/library/…`，手机应用编的核心里就有，2026-12-07 查到），`dist-check` 也不放行。
    let rustflags = format!(
        "-C link-arg=-Wl,-z,max-page-size=16384 {} {}",
        macos::remap(&macos::cargo_home()),
        macos::std_remap(root)?
    );
    println!(
        "编 {}（{}，NDK 的 clang，API {API}）",
        kind.program, build.target
    );
    let status = Command::new(cargo())
        .args(["build", "--release", "--locked", "--offline", "--quiet"])
        .args(["--target", &build.target, "-p", kind.package])
        .current_dir(root)
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env("CARGO_TARGET_DIR", &dir)
        .env(format!("CARGO_TARGET_{up}_LINKER"), &cc)
        .env(format!("CARGO_TARGET_{up}_RUSTFLAGS"), rustflags.trim_end())
        .env(format!("CC_{low}"), &cc)
        .env(format!("AR_{low}"), bin.join("llvm-ar"))
        .status()
        .map_err(|e| format!("cargo 起不来：{e}"))?;
    if !status.success() {
        return Err(format!(
            "cargo build -p {} --target {} 没成",
            kind.package, build.target
        ));
    }
    let built = dir.join(&build.target).join("release").join(kind.program);
    let out = dir.join(format!("{}-{}", build.target, kind.program));
    // profile 的 `strip = true` 交叉编到 Android 时留着 `.symtab`（2026-12-07 实测 aarch64：8.1 MB），照手机应用的
    // `tools/build-core.sh` 用 NDK 的 llvm-strip 再去一遍。
    tool(
        &bin.join("llvm-strip").display().to_string(),
        &[
            "--strip-all",
            "-o",
            &super::text(&out)?,
            &super::text(&built)?,
        ],
    )?;
    let mut bytes = fs::read(&out).map_err(|e| format!("{}：{e}", out.display()))?;
    match clear_pie(&mut bytes)? {
        Some(at) => println!("清掉了 DT_FLAGS_1 的 DF_1_PIE（文件偏移 0x{at:x}）"),
        None => println!("DT_FLAGS_1 里本来就没有 DF_1_PIE"),
    }
    fs::write(&out, &bytes).map_err(|e| format!("{}：{e}", out.display()))?;
    Ok(out)
}

/// 清掉 64 位小端 ELF 的动态段里 `DT_FLAGS_1` 的 `DF_1_PIE` 这一位，别的字节一个不动；交回改了的那 8 个字节的文件偏移，本来就没有
/// 这一位的（或者没有 `DT_FLAGS_1`）是 `None`。不是 64 位小端的 ELF、没有或者有不止一个 `PT_DYNAMIC`、`DT_FLAGS_1` 的是错误。
pub fn clear_pie(bytes: &mut [u8]) -> Result<Option<usize>, String> {
    let u16_at = |b: &[u8], at: usize| -> Result<usize, String> {
        b.get(at..at + 2)
            .map(|s| usize::from(u16::from_le_bytes([s[0], s[1]])))
            .ok_or_else(|| format!("ELF 在 0x{at:x} 处断了"))
    };
    let u64_at = |b: &[u8], at: usize| -> Result<u64, String> {
        b.get(at..at + 8)
            .and_then(|s| <[u8; 8]>::try_from(s).ok())
            .map(u64::from_le_bytes)
            .ok_or_else(|| format!("ELF 在 0x{at:x} 处断了"))
    };
    let index = |value: u64| usize::try_from(value).map_err(|e| e.to_string());
    if bytes.get(..6) != Some(b"\x7fELF\x02\x01".as_slice()) {
        return Err("不是 64 位小端的 ELF".to_owned());
    }
    let phoff = index(u64_at(bytes, 0x20)?)?;
    let phentsize = u16_at(bytes, 0x36)?;
    let phnum = u16_at(bytes, 0x38)?;
    let mut dynamic = None;
    for i in 0..phnum {
        let at = phoff + i * phentsize;
        let kind = bytes
            .get(at..at + 4)
            .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
            .ok_or("程序头断了")?;
        if kind != 2 {
            continue;
        }
        if dynamic.is_some() {
            return Err("有不止一个 PT_DYNAMIC".to_owned());
        }
        dynamic = Some((
            index(u64_at(bytes, at + 8)?)?,
            index(u64_at(bytes, at + 32)?)?,
        ));
    }
    let (offset, size) = dynamic.ok_or("没有 PT_DYNAMIC（不是动态链接的程序）")?;
    let mut found = None;
    let mut at = offset;
    while at + 16 <= offset + size {
        let tag = u64_at(bytes, at)?;
        if tag == 0 {
            break;
        }
        if tag == DT_FLAGS_1 {
            if found.is_some() {
                return Err("有不止一个 DT_FLAGS_1".to_owned());
            }
            found = Some(at + 8);
        }
        at += 16;
    }
    let Some(value_at) = found else {
        return Ok(None);
    };
    let value = u64_at(bytes, value_at)?;
    if value & DF_1_PIE == 0 {
        return Ok(None);
    }
    bytes[value_at..value_at + 8].copy_from_slice(&(value & !DF_1_PIE).to_le_bytes());
    Ok(Some(value_at))
}

/// 查 Android 的程序（只看文件，[`super::check`] 里不跑它）：去了符号、没有调试段；`DYN`、动态链接器是 `/system/bin/linker64`、
/// 只要 [`LIBRARIES`] 里的库、LOAD 段按 16 kB 对齐、`DT_FLAGS_1` 里没有 `PIE`；程序里写着这个版本号。
pub fn problems(program: &Path, name: &str, version: &str) -> Vec<String> {
    let path = program.display().to_string();
    let mut problems = Vec::new();
    match tool("readelf", &["-SW", &path]) {
        Ok(sections) => {
            for unwanted in [" .symtab ", " .debug_"] {
                if sections.contains(unwanted) {
                    problems.push(format!("{name} 里还有 {}", unwanted.trim()));
                }
            }
        }
        Err(e) => problems.push(e),
    }
    match (
        tool("readelf", &["-hW", &path]),
        tool("readelf", &["-lW", &path]),
        tool("readelf", &["-dW", &path]),
    ) {
        (Ok(header), Ok(segments), Ok(dynamic)) => {
            problems.extend(elf_problems(&header, &segments, &dynamic, name));
        }
        (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => problems.push(e),
    }
    match fs::read(program) {
        Ok(bytes) if super::check::contains(&bytes, version.as_bytes()) => {}
        Ok(_) => problems.push(format!("{name} 里没有写着版本号 {version}")),
        Err(e) => problems.push(format!("{name}：{e}")),
    }
    if problems.is_empty() {
        println!(
            "{name} 是 Android 的程序：只要 {}，--help、--version 要在 Termux 里跑",
            LIBRARIES.join("、")
        );
    }
    problems
}

/// [`problems`] 里照 `readelf -h`、`-l`、`-d` 印的字判的那几条。
pub fn elf_problems(header: &str, segments: &str, dynamic: &str, name: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let kind = header
        .lines()
        .find_map(|line| line.trim_start().strip_prefix("Type:"))
        .map(str::trim);
    if !kind.is_some_and(|kind| kind.starts_with("DYN")) {
        problems.push(format!("{name} 的 ELF 类型不是 DYN：{kind:?}"));
    }
    if !segments.contains("[Requesting program interpreter: /system/bin/linker64]") {
        problems.push(format!("{name} 的动态链接器不是 /system/bin/linker64"));
    }
    let aligns: Vec<&str> = segments
        .lines()
        .filter(|line| line.trim_start().starts_with("LOAD "))
        .filter_map(|line| line.split_whitespace().last())
        .collect();
    if aligns.is_empty() || aligns.iter().any(|align| *align != "0x4000") {
        problems.push(format!("{name} 的 LOAD 段不都是按 16 kB 对齐：{aligns:?}"));
    }
    for line in dynamic.lines() {
        if line.contains("(NEEDED)") {
            let library = line
                .rsplit('[')
                .next()
                .and_then(|rest| rest.strip_suffix(']'))
                .unwrap_or(line);
            if !LIBRARIES.contains(&library) {
                problems.push(format!("{name} 要了系统自带以外的库 {library}"));
            }
        }
        if line.contains("(FLAGS_1)") && line.split_whitespace().any(|word| word == "PIE") {
            problems.push(format!("{name} 的 DT_FLAGS_1 里还有 PIE"));
        }
    }
    problems
}

#[cfg(test)]
mod tests;
