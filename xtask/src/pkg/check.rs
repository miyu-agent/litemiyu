//! `cargo xtask pkg-check`：查一个系统包（从旧 xtask 的 `pkg.rs` 拆出来，同一份逻辑；每个文件不超过 500 行）。

#![allow(unused_imports)]
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::*;

/// `cargo xtask pkg-check <包> --archive <压缩包>`。
pub fn check(args: &[String]) -> Result<(), String> {
    let [package, flag, archive] = args else {
        return Err("用法：cargo xtask pkg-check <包> --archive <压缩包>".to_owned());
    };
    if flag != "--archive" {
        return Err("用法：cargo xtask pkg-check <包> --archive <压缩包>".to_owned());
    }
    let package = PathBuf::from(package);
    let file = package
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("包的名字不是 UTF-8")?
        .to_owned();
    let format = Format::of_file(&file)
        .ok_or_else(|| format!("{file}：认不出是哪一种包（.deb、.rpm、.pkg.tar.zst）"))?;
    let work = root().join("target/pkg-check").join(format.name());
    let unpacked = unpack(Path::new(archive), &work.join("archive"))?;
    let mut problems = Vec::new();
    let wanted_name = file_name(format, &unpacked.version, unpacked.arch);
    if file != wanted_name {
        problems.push(format!("文件名该是 {wanted_name}"));
    }
    let package_text = dist::text(&package)?;
    let extracted = work.join("package");
    fresh(&extracted)?;
    let (metadata, listed) = match format {
        Format::Deb => {
            let fields = tool("dpkg-deb", &["-f", &package_text])?;
            let listed = deb_listing(&tool("dpkg-deb", &["-c", &package_text])?)?;
            tool("dpkg-deb", &["-x", &package_text, &dist::text(&extracted)?])?;
            (deb_metadata(&fields, &unpacked), listed)
        }
        Format::Rpm => {
            let fields = tool(
                "rpm",
                &[
                    "-qp",
                    "--qf",
                    "%{NAME}\\n%{VERSION}\\n%{RELEASE}\\n%{ARCH}\\n%{OS}\\n",
                    &package_text,
                ],
            )?;
            let requires = tool("rpm", &["-qp", "--requires", &package_text])?;
            let listed = rpm_listing(&tool("rpm", &["-qp", "--qf", RPM_LISTING, &package_text])?)?;
            tool(
                "bsdtar",
                &["-xf", &package_text, "-C", &dist::text(&extracted)?],
            )?;
            (rpm_metadata(&fields, &requires, &unpacked), listed)
        }
        Format::Pacman => {
            let (dots, listed): (Vec<Entry>, Vec<Entry>) =
                tar_listing(&tool("bsdtar", &["-tvf", &package_text])?)?
                    .into_iter()
                    .partition(|entry| entry.path.starts_with('.'));
            tool(
                "bsdtar",
                &["-xf", &package_text, "-C", &dist::text(&extracted)?],
            )?;
            let info = read_text(&extracted.join(".PKGINFO"))?;
            let mut found = pacman_metadata(&info, &unpacked);
            found.extend(pacman_dots(&dots));
            found.extend(mtree_problems(&extracted, &unpacked)?);
            (found, listed)
        }
    };
    problems.extend(metadata);
    problems.extend(listing_problems(&listed, &expected(format)));
    for (path, content, _) in layout(format) {
        let packed = extracted.join(path);
        if content == Content::Changelog {
            // 里面的日期照打包时的 SOURCE_DATE_EPOCH，查包的时候不一定还设着：只核对第一行的名字、版本。
            problems.extend(changelog_problems(&packed, &unpacked.version));
            continue;
        }
        match (fs::read(&packed), unpacked.bytes(content)) {
            (Ok(packed), Ok(wanted)) if packed == wanted => {}
            (Ok(_), Ok(_)) => problems.push(format!("包里的 /{path} 和压缩包里的不一样")),
            (Err(e), _) => problems.push(format!("读不了包里的 /{path}：{e}")),
            (_, Err(e)) => problems.push(e),
        }
    }
    let program_sum = dist::sha256(&extracted.join("usr/bin/litemiyu"))?;
    let archive_sum = dist::sha256(&unpacked.file(Content::Program))?;
    fs::remove_dir_all(&work).map_err(|e| format!("{}：{e}", work.display()))?;
    if problems.is_empty() {
        println!(
            "{file}：查过了（{} 版本 {}，{}；程序 SHA-256 {program_sum}，和压缩包里的一样）",
            format.name(),
            package_version(format, &unpacked.version),
            unpacked.arch.of(format)
        );
        Ok(())
    } else {
        Err(format!(
            "{file}：{}（程序 SHA-256 {program_sum}，压缩包里的 {archive_sum}）",
            problems.join("；")
        ))
    }
}

/// `dpkg-deb -f` 印的字段（`名字: 值`，续行以空格开头）。
pub(super) fn fields(printed: &str, separator: char) -> BTreeMap<String, String> {
    printed
        .lines()
        .filter(|line| !line.starts_with([' ', '#']))
        .filter_map(|line| line.split_once(separator))
        .map(|(key, value)| (key.trim().to_owned(), value.trim().to_owned()))
        .collect()
}

/// 依赖一类的字段：系统包不许有。
pub(super) const DEB_RELATIONS: [&str; 5] = [
    "Depends",
    "Pre-Depends",
    "Recommends",
    "Conflicts",
    "Breaks",
];

pub(super) fn deb_metadata(printed: &str, unpacked: &Unpacked) -> Vec<String> {
    let found = fields(printed, ':');
    let mut problems = Vec::new();
    for (key, wanted) in [
        ("Package", NAME.to_owned()),
        ("Version", package_version(Format::Deb, &unpacked.version)),
        ("Architecture", unpacked.arch.deb().to_owned()),
    ] {
        if found.get(key) != Some(&wanted) {
            problems.push(format!(
                "control 的 {key} 该是 {wanted}，是 {:?}",
                found.get(key)
            ));
        }
    }
    for key in DEB_RELATIONS {
        if found.contains_key(key) {
            problems.push(format!("control 里不该有 {key}"));
        }
    }
    problems
}

/// `rpm -qp --qf` 印的名字、版本、修订号、架构、系统各一行；`--requires` 只许是 `rpmlib(…)`（rpm 自己的格式要求）。
pub(super) fn rpm_metadata(printed: &str, requires: &str, unpacked: &Unpacked) -> Vec<String> {
    let mut problems = Vec::new();
    let found: Vec<&str> = printed.lines().collect();
    let wanted = [
        NAME.to_owned(),
        tilde(&unpacked.version),
        RELEASE.to_owned(),
        unpacked.arch.linux().to_owned(),
        "linux".to_owned(),
    ];
    if found != wanted.iter().map(String::as_str).collect::<Vec<_>>() {
        problems.push(format!(
            "rpm 的名字、版本、修订号、架构、系统该是 {wanted:?}，是 {found:?}"
        ));
    }
    for line in requires.lines().filter(|line| !line.trim().is_empty()) {
        if !line.starts_with("rpmlib(") {
            problems.push(format!("rpm 不该有依赖 {line}"));
        }
    }
    problems
}

pub(super) fn pacman_metadata(info: &str, unpacked: &Unpacked) -> Vec<String> {
    let found = fields(info, '=');
    let mut problems = Vec::new();
    for (key, wanted) in [
        ("pkgname", NAME.to_owned()),
        ("pkgver", package_version(Format::Pacman, &unpacked.version)),
        ("arch", unpacked.arch.pacman().to_owned()),
    ] {
        if found.get(key) != Some(&wanted) {
            problems.push(format!(
                ".PKGINFO 的 {key} 该是 {wanted}，是 {:?}",
                found.get(key)
            ));
        }
    }
    for key in found.keys() {
        if key.contains("depend") || key == "conflict" || key == "replaces" {
            problems.push(format!(".PKGINFO 里不该有 {key}"));
        }
    }
    problems
}

/// deb 的 `changelog.Debian.gz` 解得开，第一行是这个包的名字和版本。
pub(super) fn changelog_problems(packed: &Path, version: &str) -> Vec<String> {
    let wanted = format!(
        "{NAME} ({}) unstable; urgency=medium",
        package_version(Format::Deb, version)
    );
    match output(
        Command::new("gzip").arg("-dc").arg(packed),
        "gzip -dc changelog.Debian.gz",
    ) {
        Ok(text) if String::from_utf8_lossy(&text).lines().next() == Some(wanted.as_str()) => {
            Vec::new()
        }
        Ok(text) => vec![format!(
            "changelog.Debian.gz 的第一行该是 {wanted:?}，是 {:?}",
            String::from_utf8_lossy(&text).lines().next()
        )],
        Err(e) => vec![e],
    }
}

/// pacman 包顶上的元数据文件只许是 `.MTREE`、`.PKGINFO`，0644、root。
pub(super) fn pacman_dots(dots: &[Entry]) -> Vec<String> {
    let wanted: Vec<Entry> = [".MTREE", ".PKGINFO"]
        .iter()
        .map(|path| Entry {
            path: (*path).to_owned(),
            perms: perms(0o644, false),
            owner: "root".to_owned(),
            group: "root".to_owned(),
        })
        .collect();
    listing_problems(dots, &wanted)
}

/// `.MTREE`（gzip 压的）里 `./usr/bin/litemiyu` 那一行记的 SHA-256 和压缩包里的程序一样（`pacman -Qkk` 照它核对装上的文件）。
pub(super) fn mtree_problems(extracted: &Path, unpacked: &Unpacked) -> Result<Vec<String>, String> {
    let mtree = output(
        Command::new("gzip")
            .arg("-dc")
            .arg(extracted.join(".MTREE")),
        "gzip -dc .MTREE",
    )?;
    let mtree = String::from_utf8_lossy(&mtree);
    let wanted = format!(
        "sha256digest={}",
        dist::sha256(&unpacked.file(Content::Program))?
    );
    let line = mtree
        .lines()
        .find(|line| line.starts_with("./usr/bin/litemiyu "));
    Ok(match line {
        Some(line) if line.split_whitespace().any(|field| field == wanted) => Vec::new(),
        Some(line) => vec![format!(".MTREE 里程序的哈希不对：{line}")],
        None => vec![".MTREE 里没有 ./usr/bin/litemiyu".to_owned()],
    })
}
