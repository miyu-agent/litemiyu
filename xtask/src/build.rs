//! 发行包编哪一种：目标三元组（旧 xtask 的 `build.rs` 搬来，去掉了 PIE 的开关：发的程序不是位置无关的，项目主人 2026-11-25 定；
//! macOS 上的程序只有位置无关的一种，`tools/order.py` 只管 Linux）。
//!
//! `--target <三元组>` 不写的，默认是这台机器对应的发行目标（[`release_target`]：Linux x86_64 → `x86_64-unknown-linux-musl`，
//! Linux aarch64 → `aarch64-unknown-linux-musl`，Linux loongarch64 → `loongarch64-unknown-linux-musl`，macOS aarch64 →
//! `aarch64-apple-darwin`）。Android 的两份（Termux 里用，照 bionic 编，2026-12-07 TX-1）在 Linux x86_64 的机器上用 NDK 交叉编，
//! 龙芯的（只管新世界）在 Linux x86_64 的机器上交叉编、照仓库里录好的清单排函数（[`LISTED`]），都要写 `--target`。

use std::path::{Path, PathBuf};

/// 发行的六份：三元组、压缩包名里写的平台。下标有别处照着取，新加的接在最后。
pub const RELEASES: [(&str, &str); 6] = [
    ("x86_64-unknown-linux-musl", "linux-x86_64"),
    ("aarch64-unknown-linux-musl", "linux-aarch64"),
    ("aarch64-apple-darwin", "macos-aarch64"),
    ("aarch64-linux-android", "android-aarch64"),
    ("x86_64-linux-android", "android-x86_64"),
    ("loongarch64-unknown-linux-musl", "linux-loongarch64"),
];

/// 照仓库里录好的清单排函数的 Linux 目标：三元组、清单（`tools/order.py --listed`）。发版的机器里没有这个架构的，在 Linux x86_64
/// 上交叉编；清单是在这个架构的机器上（真内核）录的，录法见 `bench/loongarch64_order.py`。
pub const LISTED: [(&str, &str); 1] = [(
    "loongarch64-unknown-linux-musl",
    "bench/loongarch64-order.txt",
)];

/// 这台机器（编 xtask 的那一种）对应的发行目标；不出发行包的（macOS x86_64、BSD……）没有。
pub fn release_target() -> Option<&'static str> {
    host_release(std::env::consts::OS, std::env::consts::ARCH)
}

/// [`release_target`] 照的那张表：系统、架构 → 发行目标。
fn host_release(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("linux", "x86_64") => Some(RELEASES[0].0),
        ("linux", "aarch64") => Some(RELEASES[1].0),
        ("macos", "aarch64") => Some(RELEASES[2].0),
        ("linux", "loongarch64") => Some(RELEASES[5].0),
        _ => None,
    }
}

/// 编哪一种。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Build {
    /// 目标三元组。
    pub target: String,
}

impl Build {
    /// 从参数里取 `--target <三元组>`，交回它和剩下的参数（照原来的先后）。
    ///
    /// # Errors
    ///
    /// `--target` 后面没有东西；没写 `--target`、这台机器又不出发行包；三元组不是 [`RELEASES`] 里的。
    pub fn take(args: &[String]) -> Result<(Self, Vec<String>), String> {
        let mut target = release_target().unwrap_or_default().to_owned();
        let mut rest = Vec::new();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            if arg == "--target" {
                args.next()
                    .ok_or("--target 后面要写三元组")?
                    .clone_into(&mut target);
            } else {
                rest.push(arg.clone());
            }
        }
        if target.is_empty() {
            return Err(format!(
                "这台机器（{} {}）不出发行包：写 --target <三元组>",
                std::env::consts::OS,
                std::env::consts::ARCH
            ));
        }
        if !RELEASES.iter().any(|(known, _)| *known == target) {
            let known: Vec<&str> = RELEASES.iter().map(|(t, _)| *t).collect();
            return Err(format!("--target {target}：发行只编 {}", known.join("、")));
        }
        Ok((Self { target }, rest))
    }

    /// 是不是 Linux 的目标（musl 全静态，`tools/order.py` 排函数）。Android 的三元组里也有 `-linux-`，不算。
    pub fn is_linux(&self) -> bool {
        self.target.contains("-linux-") && !self.is_android()
    }

    /// 是不是 Android 的目标（bionic，用 NDK 交叉编，`dist/android.rs`）。
    pub fn is_android(&self) -> bool {
        self.target.ends_with("-linux-android")
    }

    /// 是不是 macOS 的目标。
    pub fn is_macos(&self) -> bool {
        self.target == "aarch64-apple-darwin"
    }

    /// 照仓库里录好的清单排函数的（[`LISTED`]）：清单在仓库里的路径。
    pub fn listed(&self) -> Option<&'static str> {
        LISTED
            .iter()
            .find(|(target, _)| *target == self.target)
            .map(|(_, path)| *path)
    }

    /// 三元组的第一段：`x86_64`、`aarch64`、`loongarch64`。
    pub fn arch(&self) -> &str {
        self.target.split('-').next().unwrap_or_default()
    }

    /// 压缩包名里写的平台（`linux-x86_64`、`linux-aarch64`、`linux-loongarch64`、`macos-aarch64`……）。
    pub fn platform(&self) -> &'static str {
        RELEASES
            .iter()
            .find(|(target, _)| *target == self.target)
            .map_or("", |(_, name)| name)
    }

    /// 排过函数的 Linux 程序放在哪（`tools/order.py --target <三元组>` 写的）：`target/ordered/<三元组>/`。
    pub fn ordered_dir(&self, root: &Path) -> PathBuf {
        root.join("target/ordered").join(&self.target)
    }
}

#[cfg(test)]
mod tests {
    use super::{Build, host_release, release_target};
    use std::path::Path;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|&arg| arg.to_owned()).collect()
    }

    #[test]
    fn the_default_follows_the_machine() {
        assert_eq!(
            host_release("linux", "x86_64"),
            Some("x86_64-unknown-linux-musl")
        );
        assert_eq!(
            host_release("linux", "aarch64"),
            Some("aarch64-unknown-linux-musl")
        );
        assert_eq!(
            host_release("macos", "aarch64"),
            Some("aarch64-apple-darwin")
        );
        assert_eq!(
            host_release("linux", "loongarch64"),
            Some("loongarch64-unknown-linux-musl")
        );
        assert_eq!(host_release("macos", "x86_64"), None);
        assert_eq!(host_release("freebsd", "x86_64"), None);
        if let Some(host) = release_target() {
            let (build, rest) = Build::take(&strings(&["a.tar.gz"])).unwrap();
            assert_eq!(build.target, host);
            assert_eq!(rest, strings(&["a.tar.gz"]));
        }
    }

    #[test]
    fn only_the_release_targets_are_taken() {
        let (mac, rest) =
            Build::take(&strings(&["x", "--target", "aarch64-apple-darwin", "y"])).unwrap();
        assert!(mac.is_macos() && !mac.is_linux());
        assert_eq!(mac.platform(), "macos-aarch64");
        assert_eq!(rest, strings(&["x", "y"]), "别的参数照原来的先后");
        let (arm, _) = Build::take(&strings(&["--target", "aarch64-unknown-linux-musl"])).unwrap();
        assert!(arm.is_linux() && !arm.is_android() && arm.arch() == "aarch64");
        for (triple, platform) in [
            ("aarch64-linux-android", "android-aarch64"),
            ("x86_64-linux-android", "android-x86_64"),
        ] {
            let (android, _) = Build::take(&strings(&["--target", triple])).unwrap();
            assert!(android.is_android() && !android.is_linux() && !android.is_macos());
            assert_eq!(android.platform(), platform);
        }
        assert_eq!(arm.platform(), "linux-aarch64");
        assert_eq!(arm.listed(), None);
        let (loong, _) =
            Build::take(&strings(&["--target", "loongarch64-unknown-linux-musl"])).unwrap();
        assert!(loong.is_linux() && !loong.is_android() && loong.arch() == "loongarch64");
        assert_eq!(loong.platform(), "linux-loongarch64");
        assert_eq!(loong.listed(), Some("bench/loongarch64-order.txt"));
        assert_eq!(
            arm.ordered_dir(Path::new("/r")),
            Path::new("/r/target/ordered/aarch64-unknown-linux-musl")
        );
        for refused in [
            "x86_64-unknown-linux-gnu",
            "x86_64-apple-darwin",
            "riscv64gc-unknown-linux-musl",
            "armv7-linux-androideabi",
            "i686-linux-android",
        ] {
            assert!(
                Build::take(&strings(&["--target", refused])).is_err(),
                "{refused}"
            );
        }
        assert!(Build::take(&strings(&["--target"])).is_err());
    }
}
