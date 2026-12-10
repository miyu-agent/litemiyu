//! 发版那一套（从 litemiyu 的 `xtask` 搬来）。门禁和量尺不在这里：
//! 门禁是 `tools/gate.py`，红线的量尺是 `bench/redlines.py`。
//!
//! - `cargo xtask dist [--target <三元组>] [--out <目录>]`、`cargo xtask dist-check <压缩包> [--target <三元组>]`：打发行包、
//!   查包（`dist/`）。工作区里有 `crates/lm2-migrate` 时另出迁移工具的压缩包 `litemiyu-migrate-<版本>-<平台>.tar.gz`
//!   （[`Workspace::migrate`]），`dist-check` 照名字认是哪一种。
//! - `cargo xtask pkg <压缩包> --format deb|rpm|pacman [--out <目录>]`、`cargo xtask pkg-check <包> --archive <压缩包>`：从查过的
//!   Linux 压缩包出系统包、查系统包（`pkg/`），不重编。迁移工具不出系统包。
//! - `cargo xtask packaging <标签> --sums <SHA256SUMS> [--archives <目录>] [--out <目录>]`：照一次发布填 AUR 的 PKGBUILD、
//!   Homebrew 的配方，给了压缩包的另出 npm 的五个包（`packaging.rs`）。homebrew-tap、packaging 两个仓库的工作流检出公开仓库跑它。
//! - `cargo xtask notices [--check]`：写（`--check` 只查）第三方许可证清单 `THIRD-PARTY-LICENSES.txt`（`notices.rs`）；
//!   `cargo xtask licenses`：查依赖的许可证都能和本项目的一起发（`licenses.rs`）。门禁（`tools/gate.py`）跑这两样。
//!
//! 版本、许可证（SPDX）照 `Cargo.toml` 的 `[workspace.package]` 读（[`Workspace`]），这里不写死。
//! 这个 crate 不是程序（`lm2`）的依赖：只在工作区里，`cargo tree -p lm2` 里没有它。

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::OnceLock;

mod build;
mod dist;
mod json;
mod licenses;
mod notices;
mod packaging;
mod pkg;

const USAGE: &str = "usage: cargo xtask <dist [--target <三元组>] [--out <目录>]|dist-check <压缩包> [--target <三元组>]|pkg <压缩包> --format deb|rpm|pacman [--out <目录>]|pkg-check <包> --archive <压缩包>|packaging <标签> --sums <SHA256SUMS> [--archives <目录>] [--out <目录>]|notices [--check]|licenses>";

fn main() -> ExitCode {
    let task = std::env::args().nth(1);
    let args: Vec<String> = std::env::args().skip(2).collect();
    let outcome = match task.as_deref() {
        Some("dist") => {
            build::Build::take(&args).and_then(|(build, rest)| dist::dist(&build, &rest))
        }
        Some("dist-check") => {
            build::Build::take(&args).and_then(|(build, rest)| match rest.as_slice() {
                [archive] => dist::check::check(&build, archive),
                _ => Err("用法：cargo xtask dist-check <压缩包> [--target <三元组>]".to_owned()),
            })
        }
        Some("pkg") => pkg::run(&args),
        Some("pkg-check") => pkg::check::check(&args),
        Some("packaging") => packaging::run(&args),
        Some("notices") => match args.as_slice() {
            [] => notices::write(&root(), &cargo()).map(|()| println!("写好了 {}", notices::PATH)),
            [flag] if flag == "--check" => {
                let problems = notices::check(&root(), &cargo());
                if problems.is_empty() {
                    println!("{} 是照现在的依赖图生成的", notices::PATH);
                    Ok(())
                } else {
                    Err(problems.join("；"))
                }
            }
            _ => Err("用法：cargo xtask notices [--check]".to_owned()),
        },
        Some("licenses") if args.is_empty() => {
            let problems = licenses::check(&root(), &cargo());
            if problems.is_empty() {
                println!(
                    "依赖的许可证都能和 {} 一起发",
                    Workspace::get().map_or("", |w| &w.license)
                );
                Ok(())
            } else {
                Err(problems.join("；"))
            }
        }
        _ => Err(USAGE.to_owned()),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("xtask: {problem}");
            ExitCode::FAILURE
        }
    }
}

/// 仓库的根：这个 crate 的上一层。
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

/// 跑 cargo 用哪一个：cargo 给 xtask 的 `CARGO`，没有的用 PATH 里的。
fn cargo() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned())
}

/// `Cargo.toml` 的 `[workspace.package]` 里发版要用的两样，加上工作区里有没有迁移工具。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    /// `version`：压缩包名、系统包、软件源的版本都照它。
    pub version: String,
    /// `license`（SPDX）：系统包、软件源的模板、许可证的检查都照它（2026-12-09 项目主人定 `AGPL-3.0-or-later`；这里照样不写死）。
    pub license: String,
    /// 工作区里有没有迁移工具（`crates/lm2-migrate`）：有的时候 `dist` 另出它的压缩包。这个 crate 删掉以后发版的文件自动回到
    /// 原来的十个。
    pub migrate: bool,
}

/// 迁移工具：crate 的目录、包名、程序名。
pub const MIGRATE: (&str, &str, &str) = ("crates/lm2-migrate", "lm2-migrate", "litemiyu-migrate");

impl Workspace {
    /// 读一次、留着。
    ///
    /// # Errors
    ///
    /// 读不了 `Cargo.toml`，或者 `[workspace.package]` 里没有 `version`、`license`。
    pub fn get() -> Result<&'static Workspace, String> {
        static ONCE: OnceLock<Result<Workspace, String>> = OnceLock::new();
        ONCE.get_or_init(|| {
            let root = root();
            let manifest = std::fs::read_to_string(root.join("Cargo.toml"))
                .map_err(|e| format!("Cargo.toml：{e}"))?;
            Ok(Workspace {
                version: package_field(&manifest, "version")?,
                license: package_field(&manifest, "license")?,
                migrate: root.join(MIGRATE.0).join("Cargo.toml").is_file(),
            })
        })
        .as_ref()
        .map_err(Clone::clone)
    }
}

/// `[workspace.package]` 那一节的 `<key> = "…"`。
fn package_field(manifest: &str, key: &str) -> Result<String, String> {
    let mut inside = false;
    let prefix = format!("{key} = ");
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == "[workspace.package]";
        } else if inside && let Some(value) = line.strip_prefix(&prefix) {
            return Ok(value.trim().trim_matches('"').to_owned());
        }
    }
    Err(format!("Cargo.toml 的 [workspace.package] 里没有 {key}"))
}

#[cfg(test)]
mod tests {
    use super::{Workspace, package_field};

    #[test]
    fn fields_come_from_the_workspace_package_section() {
        let manifest = "[package]\nversion = \"9.9.9\"\n\n[workspace.package]\nversion = \"2026.11.0\"\nlicense = \"AGPL-3.0-only\"\n\n[x]\nlicense = \"MIT\"\n";
        assert_eq!(package_field(manifest, "version").unwrap(), "2026.11.0");
        assert_eq!(package_field(manifest, "license").unwrap(), "AGPL-3.0-only");
        assert!(package_field("[package]\nversion = \"1.0.0\"\n", "version").is_err());
    }

    /// 读的是这个仓库自己的 `Cargo.toml`：版本、许可证照那里，迁移工具在不在照目录。
    #[test]
    fn the_workspace_is_read_from_this_repository() {
        let workspace = Workspace::get().unwrap();
        assert!(!workspace.version.is_empty());
        assert!(
            workspace.license.starts_with("AGPL-3.0"),
            "{}",
            workspace.license
        );
        assert_eq!(
            workspace.migrate,
            super::root().join("crates/lm2-migrate").is_dir()
        );
    }
}
