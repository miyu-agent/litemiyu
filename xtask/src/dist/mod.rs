//! 发行包（照旧 xtask 的 `dist.rs`，旧的又照 Miyu 仓库的做法）。
//!
//! `cargo xtask dist [--target <三元组>] [--out <目录>]`：
//! 1. 版本照 `Cargo.toml` 的 `[workspace.package] version`（[`crate::Workspace`]）；编哪一种照 [`crate::build`]，默认是这台机器对应的
//!    发行目标。要在那个系统、那个架构的机器上打（查包要跑程序，排函数的第 3b、4 步要原生地跑）。
//! 2. Linux 的照 `tools/order.py --target <三元组>` 编（排过函数、丢了展开表、去了符号），放在 `target/ordered/<三元组>/`；
//!    清单是空的（模拟器没录下轨迹）就停下，不出一份没排过的。龙芯的（`loongarch64-unknown-linux-musl`）在 Linux x86_64 的机器上
//!    交叉编，照仓库里在真内核上录好的清单排（`tools/order.py --listed`，[`crate::build::LISTED`]），清单对上的不到一半也停下。
//!    macOS 的照仓库里录好的清单排（[`macos`]）；清单没有、对不上的，
//!    发没排过的那一份并说一声，不停下（清单要在 Mac 上照新程序重录，发版手册里写着怎么录）。
//!    Android 的两份（[`android`]）在 Linux x86_64 的机器上用 NDK 交叉编，不排函数。
//! 3. 搭 `<out>/litemiyu-<版本>-<平台>/`：`litemiyu`、`LICENSE`、`THIRD-PARTY-LICENSES.txt`（先查仓库里的清单是照现在的依赖图
//!    生成的；包里放的是只算这个目标的那一份，[`notices::render_for`]），和随程序装的工具 `tools/web`（[`TOOLS`]，CT-10：
//!    仓库 `assets/tools/web` 的原样，不编进程序；程序照自己的位置在旁边的 `tools/` 找它）。平台是 `linux-x86_64`、`linux-aarch64`、
//!    `linux-loongarch64`、`macos-aarch64`、`android-aarch64`、`android-x86_64`。
//! 4. 打成 `litemiyu-<版本>-<平台>.tar.gz`，里面一层同名目录，照名字排、不带属主和时刻（GNU tar，macOS 上是 `gtar`）；印路径、
//!    SHA-256、大小。
//! 5. 工作区里有迁移工具（`crates/lm2-migrate`，[`crate::Workspace::migrate`]）的，照同样的发版参数另编它（不排函数：Linux 上
//!    `tools/order.py --unordered lm2-migrate`），打成 `litemiyu-migrate-<版本>-<平台>.tar.gz`：`litemiyu-migrate`、`LICENSE`、只从
//!    `lm2-migrate` 走的第三方许可证清单。主程序的压缩包里不放它，系统包、npm、AUR、Homebrew 都不带它。Android 不出它（旧版
//!    没有 Android 的程序，没有要迁的会话）。
//!
//! `<out>` 默认是 `target/dist/`。查包是 [`check`]。

mod android;
pub mod check;
mod macos;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::build::Build;
use crate::{MIGRATE, Workspace, cargo, notices, root};

/// 主程序的压缩包里另带的、随程序装的工具（CT-10）：包里的路径，照名字排；原文在仓库的 `assets/` 下同样的路径
/// （`assets/tools/web`），原样放进去，权限 0755（程序直接执行它）。目录 `tools/` 是 0755。
pub const TOOLS: [&str; 1] = ["tools/web"];

/// [`TOOLS`] 的目录。
pub const TOOL_DIRS: [&str; 1] = ["tools"];

/// 仓库里放随安装带上的东西的目录：[`TOOLS`] 的原文在它下面。
pub const ASSETS: &str = "assets";

/// 一种压缩包：名字的开头、里面的程序、第三方许可证清单从工作区的哪几个包走。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kind {
    /// 压缩包名的开头，也是程序名：`litemiyu`、`litemiyu-migrate`。
    pub program: &'static str,
    /// 编它的 crate。
    pub package: &'static str,
    /// 第三方许可证清单从哪几个包走（`None` 是整个工作区，同仓库里的那一份）。
    pub roots: Option<&'static [&'static str]>,
    /// 带不带 [`TOOLS`]：主程序带，迁移工具不带。
    pub tools: bool,
}

/// 主程序。
pub const MAIN: Kind = Kind {
    program: "litemiyu",
    package: "lm2",
    roots: None,
    tools: true,
};

/// 迁移工具（只随替换旧版的那一次发版发）。
pub const MIGRATOR: Kind = Kind {
    program: MIGRATE.2,
    package: MIGRATE.1,
    roots: Some(&[MIGRATE.1]),
    tools: false,
};

impl Kind {
    /// 包里的三个文件，照名字排。
    pub fn files(self) -> [&'static str; 3] {
        let mut files = ["LICENSE", notices::PATH, self.program];
        files.sort_unstable();
        files
    }

    /// 压缩包里该有的全部条目（`tar -t` 印的样子，目录带末尾的 `/`），照名字排：那一层目录、三个文件，主程序另有 [`TOOLS`]。
    pub fn entries(self, name: &str) -> Vec<String> {
        let mut entries = vec![format!("{name}/")];
        entries.extend(self.files().iter().map(|file| format!("{name}/{file}")));
        if self.tools {
            entries.extend(TOOL_DIRS.iter().map(|dir| format!("{name}/{dir}/")));
            entries.extend(TOOLS.iter().map(|file| format!("{name}/{file}")));
        }
        entries.sort_unstable();
        entries
    }

    /// 压缩包里那一层目录的名字（也是压缩包名去掉 `.tar.gz`）。
    pub fn stem(self, version: &str, platform: &str) -> String {
        format!("{}-{version}-{platform}", self.program)
    }
}

/// 这台机器能不能打、查 `build` 那一种：系统、架构都要对得上。Android 的在 Linux x86_64 的机器上交叉编（NDK 只有这种机器的）；
/// 照清单排的（龙芯）在 Linux x86_64 的机器上交叉编，也可以在它自己的机器上编。
pub fn runs_here(build: &Build) -> Result<(), String> {
    let x86_64_linux = std::env::consts::OS == "linux" && std::env::consts::ARCH == "x86_64";
    if build.listed().is_some() && x86_64_linux {
        return Ok(());
    }
    if build.is_android() {
        return if x86_64_linux {
            Ok(())
        } else {
            Err(format!(
                "{} 要在 Linux x86_64 的机器上用 NDK 交叉编（这台是 {} {}）",
                build.target,
                std::env::consts::OS,
                std::env::consts::ARCH
            ))
        };
    }
    let os = if build.is_macos() { "macos" } else { "linux" };
    if build.arch() == std::env::consts::ARCH && os == std::env::consts::OS {
        Ok(())
    } else {
        Err(format!(
            "{} 要在 {os} {} 的机器上打、查（这台是 {} {}）",
            build.target,
            build.arch(),
            std::env::consts::OS,
            std::env::consts::ARCH
        ))
    }
}

/// `cargo xtask dist [--out <目录>]`，编 `build` 那一种。
pub fn dist(build: &Build, args: &[String]) -> Result<(), String> {
    runs_here(build)?;
    let root = root();
    let out = match args {
        [] => root.join("target/dist"),
        [flag, dir] if flag == "--out" => PathBuf::from(dir),
        _ => return Err("用法：cargo xtask dist [--target <三元组>] [--out <目录>]".to_owned()),
    };
    let problems = notices::check(&root, &cargo());
    if !problems.is_empty() {
        return Err(problems.join("；"));
    }
    let workspace = Workspace::get()?;
    let program = if build.is_android() {
        android::build(build, &root, MAIN)?
    } else if build.is_linux() {
        ordered(build, &root)?
    } else {
        macos::build(build, &root, MAIN, true)?
    };
    pack(build, &root, &out, &workspace.version, MAIN, &program)?;
    if workspace.migrate && build.is_android() {
        println!("Android 不出迁移工具的压缩包");
    } else if workspace.migrate {
        let program = if build.is_linux() {
            order_py(build, &root, &["--unordered", MIGRATOR.package])?;
            build.ordered_dir(&root).join(MIGRATOR.program)
        } else {
            macos::build(build, &root, MIGRATOR, false)?
        };
        pack(build, &root, &out, &workspace.version, MIGRATOR, &program)?;
    } else {
        println!("工作区里没有 {}：不出迁移工具的压缩包", MIGRATE.0);
    }
    Ok(())
}

/// 搭目录、打成 `<kind>-<版本>-<平台>.tar.gz`，印路径、哈希、大小。
fn pack(
    build: &Build,
    root: &Path,
    out: &Path,
    version: &str,
    kind: Kind,
    program: &Path,
) -> Result<(), String> {
    let listed = notices::render_for(root, &cargo(), &[build.target.as_str()], kind.roots)?;
    let name = kind.stem(version, build.platform());
    let stage = out.join(&name);
    if stage.exists() {
        fs::remove_dir_all(&stage).map_err(|e| format!("{}：{e}", stage.display()))?;
    }
    fs::create_dir_all(&stage).map_err(|e| format!("{}：{e}", stage.display()))?;
    put(program, &stage.join(kind.program), 0o755)?;
    put(&root.join("LICENSE"), &stage.join("LICENSE"), 0o644)?;
    let notice = stage.join(notices::PATH);
    fs::write(&notice, listed).map_err(|e| format!("{}：{e}", notice.display()))?;
    fs::set_permissions(&notice, fs::Permissions::from_mode(0o644))
        .map_err(|e| format!("{}：{e}", notice.display()))?;
    if kind.tools {
        for dir in TOOL_DIRS {
            let dir = stage.join(dir);
            fs::create_dir_all(&dir).map_err(|e| format!("{}：{e}", dir.display()))?;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o755))
                .map_err(|e| format!("{}：{e}", dir.display()))?;
        }
        for file in TOOLS {
            put(&root.join(ASSETS).join(file), &stage.join(file), 0o755)?;
        }
    }
    let archive = out.join(format!("{name}.tar.gz"));
    let tarball = out.join(format!("{name}.tar"));
    for old in [&archive, &tarball] {
        if old.exists() {
            fs::remove_file(old).map_err(|e| format!("{}：{e}", old.display()))?;
        }
    }
    // GNU tar：照名字排、属主写 0、时刻写 0；gzip -n 不记原文件名和时刻。同一份程序打出来一字不差。
    tool(
        tar(),
        &[
            "--sort=name",
            "--owner=0",
            "--group=0",
            "--numeric-owner",
            "--mtime=@0",
            "--format=gnu",
            "-C",
            &text(out)?,
            "-cf",
            &text(&tarball)?,
            &name,
        ],
    )?;
    tool("gzip", &["-n", "-9", &text(&tarball)?])?;
    fs::remove_dir_all(&stage).map_err(|e| format!("{}：{e}", stage.display()))?;
    let size = fs::metadata(&archive)
        .map_err(|e| format!("{}：{e}", archive.display()))?
        .len();
    let program_size = fs::metadata(program)
        .map_err(|e| format!("{}：{e}", program.display()))?
        .len();
    println!("{}", archive.display());
    println!(
        "SHA-256 {}，压缩包 {} kB，程序 {} kB",
        sha256(&archive)?,
        size / 1024,
        program_size / 1024
    );
    Ok(())
}

/// 跑 `tools/order.py --target <三元组> --out target/ordered/<三元组>`，再加 `extra`。
fn order_py(build: &Build, root: &Path, extra: &[&str]) -> Result<(), String> {
    let out = build.ordered_dir(root);
    let status = Command::new("python3")
        .arg("-I")
        .arg(root.join("tools/order.py"))
        .args(["--target", &build.target, "--out"])
        .arg(&out)
        .args(extra)
        .current_dir(root)
        .status()
        .map_err(|e| format!("python3 起不来：{e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "tools/order.py --target {} {} 没成",
            build.target,
            extra.join(" ")
        ))
    }
}

/// Linux 的主程序：`tools/order.py` 排过函数、丢了展开表、去了符号，交回它的路径。清单是空的（模拟器没录下轨迹）就停下：
/// 链出来的是没排过的那一份，空闲占用高一截，不出。照仓库里的清单排的（[`Build::listed`]）不录轨迹，`--listed <清单>`。
fn ordered(build: &Build, root: &Path) -> Result<PathBuf, String> {
    match build.listed() {
        Some(listed) => order_py(build, root, &["--listed", listed])?,
        None => order_py(build, root, &[])?,
    }
    let work = if build.target == crate::build::RELEASES[0].0 {
        root.join("target/order")
    } else {
        root.join(format!("target/order-{}", build.target))
    };
    let order_file = work.join("order.txt");
    let order = read(&order_file)?;
    let ordered = order.lines().filter(|line| !line.is_empty()).count();
    if ordered == 0 {
        return Err(format!(
            "{} 是空的：轨迹没记下来，链出来的是没排过的程序，不打包",
            order_file.display()
        ));
    }
    println!("照轨迹排到前面的函数 {ordered} 个");
    Ok(build.ordered_dir(root).join(MAIN.program))
}

/// 打包、看包用的 GNU tar：macOS 自带的是 bsdtar（不认 `--sort`、`--mtime`，列出来的样子也不一样），用 Homebrew 的 `gtar`
/// （GitHub 的 macOS 机器上本来就有）。
pub fn tar() -> &'static str {
    if cfg!(target_os = "macos") {
        "gtar"
    } else {
        "tar"
    }
}

/// 文件的 SHA-256（小写十六进制）：Linux 用 `sha256sum`，macOS 用自带的 `shasum -a 256`，两个印的样子一样。
pub fn sha256(path: &Path) -> Result<String, String> {
    let printed = if cfg!(target_os = "macos") {
        tool("shasum", &["-a", "256", &text(path)?])?
    } else {
        tool("sha256sum", &[&text(path)?])?
    };
    Ok(printed
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_owned())
}

/// 拷一份、设好权限。
fn put(from: &Path, to: &Path, mode: u32) -> Result<(), String> {
    fs::copy(from, to).map_err(|e| format!("{} 拷不到 {}：{e}", from.display(), to.display()))?;
    fs::set_permissions(to, fs::Permissions::from_mode(mode))
        .map_err(|e| format!("{}：{e}", to.display()))
}

/// 跑一个外面的工具，交回它印的；不成就报出来是哪一条。`LC_ALL=C`：`readelf`、`tar` 印的字不随这台机器的语言变（中文环境下
/// `readelf -h` 把「Type:」印成「类型：」，认不出 ELF 类型，2026-11-27 在本机碰到）。
pub fn tool(program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .map_err(|e| format!("{program} 起不来：{e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(format!(
            "{program} {} 没成：{}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// 路径交给外面的工具：要是 UTF-8。
pub fn text(path: &Path) -> Result<String, String> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("{} 不是 UTF-8", path.display()))
}

pub fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("{}：{e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::{MAIN, MIGRATOR};

    #[test]
    fn each_kind_names_its_archive_and_its_three_files() {
        assert_eq!(
            MAIN.stem("2026.11.2", "linux-x86_64"),
            "litemiyu-2026.11.2-linux-x86_64"
        );
        assert_eq!(
            MAIN.files(),
            ["LICENSE", "THIRD-PARTY-LICENSES.txt", "litemiyu"]
        );
        assert_eq!(
            MIGRATOR.stem("2026.11.2", "macos-aarch64"),
            "litemiyu-migrate-2026.11.2-macos-aarch64"
        );
        assert_eq!(
            MIGRATOR.files(),
            ["LICENSE", "THIRD-PARTY-LICENSES.txt", "litemiyu-migrate"]
        );
        assert_eq!(MIGRATOR.roots, Some(&["lm2-migrate"][..]));
    }

    /// CT-10：主程序的压缩包里另有工具 `web` 和它的目录；迁移工具的没有。原文在仓库里，可执行。
    #[test]
    fn the_main_archive_carries_the_web_tool_and_the_migrator_does_not() {
        let main = MAIN.entries("litemiyu-1-linux-x86_64");
        assert_eq!(
            main,
            [
                "litemiyu-1-linux-x86_64/",
                "litemiyu-1-linux-x86_64/LICENSE",
                "litemiyu-1-linux-x86_64/THIRD-PARTY-LICENSES.txt",
                "litemiyu-1-linux-x86_64/litemiyu",
                "litemiyu-1-linux-x86_64/tools/",
                "litemiyu-1-linux-x86_64/tools/web",
            ]
        );
        assert_eq!(MIGRATOR.entries("m").len(), 4);
        for file in super::TOOLS {
            use std::os::unix::fs::PermissionsExt;
            let meta = std::fs::metadata(crate::root().join(super::ASSETS).join(file));
            assert!(
                meta.is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0),
                "{file}"
            );
        }
    }
}
