//! macOS 的程序（旧 xtask `dist.rs` 的 `plain` 搬来）：编在 `target/plain/` 下面，和平常的 `target/release` 分开。Linux 那样每次
//! 现录轨迹的工具 macOS 上没有，清单是在一台 Mac 上录好放进仓库的（`bench/macos-order.txt`，`bench/macos/README.md`）。
//!
//! 1. 带符号编一遍（`CARGO_PROFILE_RELEASE_STRIP=false`），标准库跟着重编（[`BUILD_STD`]，同 `tools/order.py`），依赖和标准库的
//!    源码路径去掉本机前缀；
//! 2. 主程序照清单排：`bench/macos_order.py write` 照这一份的符号表把清单换成符号，照它重链（`-order_file`），`check` 核对排上了；
//! 3. 链完再单独去符号（`strip`）。让 cargo 照 profile 的 `strip = true` 一步做完的话链接器不照清单排（2026-11-22 量到）。
//!
//! **清单没有、对不上的不停下**（2026-11-27 定）：旧清单是照旧程序录的，大半是旧 crate 的名字，`macos_order.py write` 对上的
//! 不到一半就报错。这时发没排过的那一份，印一行说明（空闲大约多 1 MB，旧程序量过：没排的 5.4 MB，排过的 4.0 MB），要在 Mac 上
//! 照新程序重录（发版手册「在 Mac 上重录排函数的清单」一节）。迁移工具不排函数。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{Kind, sha256, text};
use crate::build::Build;
use crate::cargo;

/// 标准库跟着程序一起重编：只在发版的编法里开，和 `tools/order.py` 的 `BUILD_STD` 要一样。钉的是 nightly，不要 `RUSTC_BOOTSTRAP`。
pub const BUILD_STD: [(&str, &str); 2] = [
    ("CARGO_UNSTABLE_BUILD_STD", "std,panic_abort"),
    ("CARGO_UNSTABLE_BUILD_STD_FEATURES", "optimize_for_size"),
];

/// 录好的清单在仓库里的位置。
const LISTED: &str = "bench/macos-order.txt";

/// 编 `kind` 那个程序，交回去了符号的那一份的路径。`ordered` 的照清单排（清单没有、对不上的照没排的发，说一声）。
pub fn build(build: &Build, root: &Path, kind: Kind, ordered: bool) -> Result<PathBuf, String> {
    let dir = root.join("target/plain");
    let release = dir.join(&build.target).join("release");
    let program = release.join(kind.program);
    println!("编 {}（{}）", kind.program, build.target);
    let rustflags = [remap(&cargo_home()), std_remap(root)?]
        .into_iter()
        .filter(|flags| !flags.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let cargo_in = |extra: &[&str], tail: &[&str]| -> Result<(), String> {
        let status = Command::new(cargo())
            .args(extra)
            .args(["--release", "--locked", "--offline", "--quiet"])
            .args(["--target", &build.target, "-p", kind.package])
            .args(tail)
            .current_dir(root)
            .envs(BUILD_STD)
            .env("CARGO_TARGET_DIR", &dir)
            .env("CARGO_PROFILE_RELEASE_STRIP", "false")
            .env("RUSTFLAGS", &rustflags)
            .status()
            .map_err(|e| format!("cargo 起不来：{e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!(
                "cargo {} -p {} --target {} 没成",
                extra.join(" "),
                kind.package,
                build.target
            ))
        }
    };
    forget(&release, kind.program)?;
    cargo_in(&["build"], &[])?;
    if ordered {
        let written_to = dir.join("macos-order.symbols.txt");
        let listed = root.join(LISTED);
        let script = root.join("bench/macos_order.py");
        let tool = |args: &[&std::ffi::OsStr]| -> Result<(), String> {
            let status = Command::new("python3")
                .arg(&script)
                .args(args)
                .status()
                .map_err(|e| format!("python3 起不来：{e}"))?;
            if status.success() {
                Ok(())
            } else {
                Err("bench/macos_order.py 没成".to_owned())
            }
        };
        let written = if listed.is_file() {
            tool(&[
                "write".as_ref(),
                program.as_os_str(),
                listed.as_os_str(),
                written_to.as_os_str(),
            ])
        } else {
            Err(format!("没有 {LISTED}"))
        };
        match written {
            Ok(()) => {
                // 清单不是 cargo 看着的文件，参数一样的 cargo 当没变、不重链：文件名里带上内容的哈希，清单变了参数就变。
                let order = dir.join(format!(
                    "macos-order-{}.symbols.txt",
                    &sha256(&written_to)?[..16]
                ));
                fs::rename(&written_to, &order).map_err(|e| format!("{}：{e}", order.display()))?;
                forget(&release, kind.program)?;
                let link = format!("link-arg=-Wl,-order_file,{}", order.display());
                let started = std::time::SystemTime::now();
                cargo_in(&["rustc"], &["--bin", kind.program, "--", "-C", &link])?;
                relinked(&release, kind, started, &program)?;
                tool(&["check".as_ref(), program.as_os_str(), order.as_os_str()])?;
            }
            Err(why) => println!(
                "注意：{why}，macOS 的这一份没有排函数（照没排的发；空闲时的内存比排过的多，旧程序量过约多 1.4 MB）。\
                 要在 Mac 上照新程序重录 {LISTED}，见发版手册「在 Mac 上重录排函数的清单」一节"
            ),
        }
    }
    let status = Command::new("strip")
        .arg(&program)
        .status()
        .map_err(|e| format!("strip 起不来：{e}"))?;
    if !status.success() {
        return Err("strip 没成".to_owned());
    }
    text(&program).map(PathBuf::from)
}

/// `cargo rustc` 带着 `-C link-arg` 重链的那一份交到 `program`。新版 cargo 把链好的程序放在 `release/build/<包>/<哈希>/out/` 下面再
/// 拷到 `release/` 里，可带着额外参数重链时拷过去的是不带参数的那一次的（2026-11-27 帮手四十八在 Mac 上量到：`release/litemiyu`
/// 一直是头一遍 `cargo build` 的那一份，`macos_order.py check` 说没排上；同一次重链的那一份在 `out/` 下面，排上了）。所以从
/// `out/` 下面找这一次（`started` 以后）链出来的，拷过去；找不到的（旧的目录布局）照 cargo 拷好的用。
fn relinked(
    release: &Path,
    kind: Kind,
    started: std::time::SystemTime,
    program: &Path,
) -> Result<(), String> {
    let units = release.join("build").join(kind.package);
    let newest = fs::read_dir(&units)
        .into_iter()
        .flatten()
        .flatten()
        .map(|unit| unit.path().join("out").join(kind.program))
        .filter_map(|path| Some((fs::metadata(&path).ok()?.modified().ok()?, path)))
        .filter(|(at, _)| *at >= started)
        .max();
    if let Some((_, built)) = newest {
        fs::copy(&built, program).map_err(|e| format!("{}：{e}", built.display()))?;
    }
    Ok(())
}

/// 删掉 `release` 目录里编好的程序，连同 `deps/` 里和它是同一个文件的那一份：cargo 下一次才会真的重链。
fn forget(release: &Path, program: &str) -> Result<(), String> {
    let gone = |path: &Path| match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("{}：{error}", path.display()))
        }
        _ => Ok(()),
    };
    gone(&release.join(program))?;
    let Ok(entries) = fs::read_dir(release.join("deps")) else {
        return Ok(());
    };
    let stem = format!("{}-", program.replace('-', "_"));
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(&stem) && !name.contains('.') {
            gone(&entry.path())?;
        }
    }
    Ok(())
}

/// cargo 的家：`CARGO_HOME`，没设的是 `~/.cargo`（同 `tools/order.py`）。
pub fn cargo_home() -> PathBuf {
    std::env::var_os("CARGO_HOME").map_or_else(
        || {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_default()
                .join(".cargo")
        },
        PathBuf::from,
    )
}

/// 依赖的源码路径去掉本机的前缀（同 `tools/order.py` 的 `remap`）：`<cargo 的家>/registry/src/` 下每个索引目录一条
/// `--remap-path-prefix=<目录>/=`。
pub fn remap(cargo_home: &Path) -> String {
    let sources = cargo_home.join("registry/src");
    let mut indexes: Vec<PathBuf> = fs::read_dir(&sources)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    indexes.sort();
    indexes
        .iter()
        .map(|index| format!("--remap-path-prefix={}/=", index.display()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// 标准库的源码路径去掉本机的前缀（同 `tools/order.py` 的 `remap`）。没装 `rust-src` 的报错。
pub fn std_remap(root: &Path) -> Result<String, String> {
    let output = Command::new("rustc")
        .args(["--print", "sysroot"])
        .current_dir(root)
        .output()
        .map_err(|e| format!("rustc 起不来：{e}"))?;
    if !output.status.success() {
        return Err("rustc --print sysroot 没成".to_owned());
    }
    let sysroot = String::from_utf8_lossy(&output.stdout);
    let sources = Path::new(sysroot.trim()).join("lib/rustlib/src/rust");
    if !sources.join("library").is_dir() {
        return Err(format!(
            "工具链里没有标准库的源码（{}）：要装 rust-src 组件（rust-toolchain.toml 里写着）",
            sources.display()
        ));
    }
    Ok(format!("--remap-path-prefix={}/=", sources.display()))
}

#[cfg(test)]
mod tests {
    use super::remap;

    /// 依赖源码路径去掉本机前缀：`<cargo 的家>/registry/src/` 下每个索引目录一条，照名字排；没有这个目录的是空的。
    #[test]
    fn remap_strips_every_registry_index() {
        let home = std::env::temp_dir().join(format!("xtask-remap-{}", std::process::id()));
        for index in ["index.crates.io-b", "index.crates.io-a"] {
            std::fs::create_dir_all(home.join("registry/src").join(index)).unwrap();
        }
        let flags = remap(&home);
        let src = home.join("registry/src");
        assert_eq!(
            flags,
            format!(
                "--remap-path-prefix={}/= --remap-path-prefix={}/=",
                src.join("index.crates.io-a").display(),
                src.join("index.crates.io-b").display()
            )
        );
        std::fs::remove_dir_all(&home).unwrap();
        assert_eq!(remap(&home), "");
    }
}
