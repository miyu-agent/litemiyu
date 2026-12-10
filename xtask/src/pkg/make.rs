//! 出三种包：deb、rpm、pacman（从旧 xtask 的 `pkg.rs` 拆出来，同一份逻辑；每个文件不超过 500 行）。

#![allow(unused_imports)]
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::*;

/// deb 的 `control`。`installed_kib` 照 dpkg-gencontrol 的算法：每个文件向上取整到 KiB，每个目录 1 KiB。
pub(super) fn deb_control(
    version: &str,
    arch: Arch,
    installed_kib: u64,
    maintainer: &str,
) -> String {
    let mut text = format!(
        "Package: {NAME}\n\
         Version: {}\n\
         Architecture: {}\n\
         Maintainer: {maintainer}\n\
         Installed-Size: {installed_kib}\n\
         Section: devel\n\
         Priority: optional\n\
         Homepage: {HOMEPAGE}\n\
         Description: {SUMMARY}\n",
        package_version(Format::Deb, version),
        arch.deb()
    );
    for line in DESCRIPTION {
        text.push(' ');
        text.push_str(line);
        text.push('\n');
    }
    text
}

/// 照 dpkg-gencontrol 算 `Installed-Size`（KiB）：文件的大小各自向上取整，目录各算 1。
pub(super) fn installed_kib(sizes: &[u64], dirs: usize) -> u64 {
    sizes.iter().map(|size| size.div_ceil(1024)).sum::<u64>() + dirs as u64
}

/// 用 `dpkg-deb` 打 deb：属主 root（`--root-owner-group`），xz 压、单线程（多线程的分块随核数变），时刻照 `SOURCE_DATE_EPOCH`。
pub(super) fn deb(unpacked: &Unpacked, work: &Path, package: &Path) -> Result<(), String> {
    let root_dir = work.join("deb");
    stage(Format::Deb, unpacked, &root_dir)?;
    let mut sizes = Vec::new();
    let mut sums = String::new();
    for (path, content, _) in layout(Format::Deb) {
        let bytes = unpacked.bytes(content)?;
        sizes.push(bytes.len() as u64);
        let printed = output(
            Command::new("md5sum").arg(path).current_dir(&root_dir),
            "md5sum",
        )?;
        sums.push_str(&String::from_utf8_lossy(&printed));
    }
    let control = root_dir.join("DEBIAN");
    make_dir(&control)?;
    let kib = installed_kib(&sizes, dirs(Format::Deb).len());
    write(
        &control.join("control"),
        deb_control(&unpacked.version, unpacked.arch, kib, &unpacked.maintainer).as_bytes(),
        0o644,
    )?;
    write(&control.join("md5sums"), sums.as_bytes(), 0o644)?;
    touch_all(&root_dir, unpacked.epoch)?;
    output(
        Command::new("dpkg-deb")
            .args(["--root-owner-group", "-Zxz", "--threads-max=1", "--build"])
            .arg(&root_dir)
            .arg(package)
            .env("SOURCE_DATE_EPOCH", unpacked.epoch.to_string()),
        "dpkg-deb --build",
    )?;
    Ok(())
}

/// rpm 的 spec：从解开的压缩包（`%{_sourcedir}`）原样装进去。去符号、调试包、build-id 链接、装完以后的那串 brp 脚本、自动找依赖
/// 都关掉：程序和压缩包里的一字不差，也没有依赖。
pub(super) fn rpm_spec(version: &str, epoch: u64, maintainer: &str) -> String {
    let spdx = spdx();
    let mut spec = format!(
        "# cargo xtask pkg 生成：从发行的压缩包出包，不编译。\n\
         %global debug_package %{{nil}}\n\
         %global __strip /bin/true\n\
         %global __os_install_post %{{nil}}\n\
         %global __arch_install_post %{{nil}}\n\
         %global _build_id_links none\n\
         %global _missing_build_ids_terminate_build 0\n\
         \n\
         Name: {NAME}\n\
         Version: {}\n\
         Release: {RELEASE}\n\
         Summary: {SUMMARY}\n\
         License: {spdx}\n\
         URL: {HOMEPAGE}\n\
         AutoReqProv: no\n\
         \n\
         %description\n",
        tilde(version)
    );
    for line in DESCRIPTION {
        spec.push_str(line);
        spec.push('\n');
    }
    spec.push_str(
        "\n\
         %install\n\
         install -D -m 0755 %{_sourcedir}/litemiyu %{buildroot}/usr/bin/litemiyu\n\
         install -D -m 0644 %{_sourcedir}/LICENSE %{buildroot}/usr/share/licenses/litemiyu/LICENSE\n\
         install -D -m 0644 %{_sourcedir}/THIRD-PARTY-LICENSES.txt %{buildroot}/usr/share/licenses/litemiyu/THIRD-PARTY-LICENSES.txt\n",
    );
    // 随程序带的技能（WS-2b）：压缩包里的 `skills/web/…` 放进 `/usr/share/litemiyu/`，`SKILL.md` 里的 `{dir}` 换成它装到的
    // 文件夹（同 deb、pacman 的 [`Unpacked::bytes`]）。
    for file in dist::SKILLS {
        spec.push_str(&format!(
            "install -D -m 0644 %{{_sourcedir}}/{file} %{{buildroot}}/usr/share/litemiyu/{file}\n"
        ));
        if let Some(dir) = file.strip_suffix("/SKILL.md") {
            spec.push_str(&format!(
                "sed -i 's|{{dir}}|/usr/share/litemiyu/{dir}|g' %{{buildroot}}/usr/share/litemiyu/{file}\n"
            ));
        }
    }
    spec.push_str(
        "\n\
         %files\n\
         %defattr(-,root,root,-)\n\
         %attr(0755,root,root) /usr/bin/litemiyu\n\
         %dir %attr(0755,root,root) /usr/share/licenses/litemiyu\n\
         %license %attr(0644,root,root) /usr/share/licenses/litemiyu/LICENSE\n\
         %license %attr(0644,root,root) /usr/share/licenses/litemiyu/THIRD-PARTY-LICENSES.txt\n",
    );
    for dir in dist::SKILL_DIRS {
        spec.push_str(&format!(
            "%dir %attr(0755,root,root) /usr/share/litemiyu/{dir}\n"
        ));
    }
    spec.push_str("%dir %attr(0755,root,root) /usr/share/litemiyu\n");
    for file in dist::SKILLS {
        spec.push_str(&format!(
            "%attr(0644,root,root) /usr/share/litemiyu/{file}\n"
        ));
    }
    // rpmlint 没有它报错（`no-changelogname-tag`）。日期照打包的时刻，星期要和日期对得上，rpm 自己核对。
    let date = Date::of(epoch);
    spec.push_str(&format!(
        "\n%changelog\n* {} {} {:02} {} {maintainer} - {}\n- {}\n",
        date.weekday,
        date.month,
        date.day,
        date.year,
        package_version(Format::Rpm, version),
        changelog_line(version)
    ));
    spec
}

/// 两种 changelog 里写的那一句：deb 的那一行连前面的 `  * ` 不过 80 列（lintian 的 `debian-changelog-line-too-long`）。
pub(super) fn changelog_line(version: &str) -> String {
    format!("LiteMiyu {version}, repackaged from the release archive.")
}

/// deb 的 `changelog.Debian.gz` 里的那一条（没压的）：照 Debian 的格式，时刻照打包的时刻。
pub(super) fn deb_changelog(version: &str, epoch: u64, maintainer: &str) -> String {
    let date = Date::of(epoch);
    format!(
        "{NAME} ({}) unstable; urgency=medium\n\n  * {}\n\n -- {maintainer}  {}, {:02} {} {} {:02}:{:02}:{:02} +0000\n",
        package_version(Format::Deb, version),
        changelog_line(version),
        date.weekday,
        date.day,
        date.month,
        date.year,
        date.hour,
        date.minute,
        date.second
    )
}

/// 一个时刻（UTC）的日期：changelog 里要写成字，不为它带一个日期库。
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Date {
    pub(super) year: u64,
    pub(super) month: &'static str,
    pub(super) day: u64,
    pub(super) weekday: &'static str,
    pub(super) hour: u64,
    pub(super) minute: u64,
    pub(super) second: u64,
}

impl Date {
    /// 从 1970-01-01 00:00:00 UTC 起的秒数换成日期（Howard Hinnant 的 `civil_from_days`，只算 1970 年以后）。
    pub(super) fn of(epoch: u64) -> Self {
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        // 1970-01-01 是星期四。
        const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
        let days = epoch / 86_400;
        let seconds = epoch % 86_400;
        let z = days + 719_468;
        let era = z / 146_097;
        let doe = z % 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        // mp 从三月数起：0 是三月，10、11 是第二年的一月、二月。
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + u64::from(month <= 2);
        Self {
            year,
            month: MONTHS[usize::try_from(month - 1).unwrap_or(0)],
            day,
            weekday: WEEKDAYS[usize::try_from(days % 7).unwrap_or(0)],
            hour: seconds / 3600,
            minute: seconds % 3600 / 60,
            second: seconds % 60,
        }
    }
}

/// gzip 压一段（`-9n`：不记文件名和时刻，同一段压出来一样）。
pub(super) fn gzip(bytes: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = Command::new("gzip")
        .args(["-9", "-n", "-c"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("gzip 起不来：{e}"))?;
    child
        .stdin
        .take()
        .ok_or("gzip 没有标准输入")?
        .write_all(bytes)
        .map_err(|e| format!("写给 gzip 没成：{e}"))?;
    let done = child
        .wait_with_output()
        .map_err(|e| format!("gzip 没跑完：{e}"))?;
    if done.status.success() {
        Ok(done.stdout)
    } else {
        Err(format!(
            "gzip 没成：{}",
            String::from_utf8_lossy(&done.stderr).trim()
        ))
    }
}

/// 用 `rpmbuild` 打 rpm：xz 压；打包时刻、文件时刻照 `SOURCE_DATE_EPOCH`，打包的机器名写死，打两次一样。
pub(super) fn rpm(unpacked: &Unpacked, work: &Path, package: &Path) -> Result<(), String> {
    let top = work.join("rpm");
    fresh(&top)?;
    let spec = work.join("litemiyu.spec");
    write(
        &spec,
        rpm_spec(&unpacked.version, unpacked.epoch, &unpacked.maintainer).as_bytes(),
        0o644,
    )?;
    let arch = unpacked.arch.linux();
    let define = |name: &str, value: &str| format!("{name} {value}");
    output(
        Command::new("rpmbuild")
            .args(["-bb", "--quiet", "--target", arch])
            .args(["--define", &define("_topdir", &dist::text(&top)?)])
            .args([
                "--define",
                &define("_sourcedir", &dist::text(&unpacked.dir)?),
            ])
            .args(["--define", &define("_buildhost", "reproducible")])
            .args(["--define", &define("source_date_epoch_from_changelog", "0")])
            .args([
                "--define",
                &define("use_source_date_epoch_as_buildtime", "1"),
            ])
            .args(["--define", &define("clamp_mtime_to_source_date_epoch", "1")])
            .args(["--define", &define("_binary_payload", "w9.xzdio")])
            .args(["--define", &define("_binary_filedigest_algorithm", "8")])
            .arg(&spec)
            .env("SOURCE_DATE_EPOCH", unpacked.epoch.to_string())
            .env("LC_ALL", "C"),
        "rpmbuild -bb",
    )?;
    let built = top.join("RPMS").join(arch).join(format!(
        "{NAME}-{}.{arch}.rpm",
        package_version(Format::Rpm, &unpacked.version)
    ));
    fs::copy(&built, package)
        .map_err(|e| format!("rpmbuild 出的 {} 拷不过去：{e}", built.display()))?;
    Ok(())
}

/// pacman 的 `.PKGINFO`（照 makepkg 写的先后）。
pub(super) fn pkginfo(
    version: &str,
    arch: Arch,
    epoch: u64,
    size: u64,
    maintainer: &str,
) -> String {
    let spdx = spdx();
    format!(
        "# Generated by cargo xtask pkg (LiteMiyu)\n\
         pkgname = {NAME}\n\
         pkgbase = {NAME}\n\
         xdata = pkgtype=pkg\n\
         pkgver = {}\n\
         pkgdesc = {PKGDESC}\n\
         url = {HOMEPAGE}\n\
         builddate = {epoch}\n\
         packager = {maintainer}\n\
         size = {size}\n\
         arch = {}\n\
         license = {spdx}\n",
        package_version(Format::Pacman, version),
        arch.linux()
    )
}

/// 打 pacman 包时 bsdtar 统一带的：属主属组写 root，不带文件系统的扩展属性、ACL、标志（同 makepkg 的 `--no-fflags`）。
pub(super) const BSDTAR_OWNER: [&str; 11] = [
    "--uid",
    "0",
    "--gid",
    "0",
    "--uname",
    "root",
    "--gname",
    "root",
    "--no-xattrs",
    "--no-acls",
    "--no-fflags",
];

/// 照格式自己打 pacman 的包（CI 是 Ubuntu，没有 makepkg）：`.PKGINFO`、`.MTREE`（同 makepkg：`bsdtar --format=mtree`、
/// gzip 压），再 `bsdtar` 打成 tar、`zstd` 压。项目先后照 C 的字节序排（同 makepkg 的 `LC_COLLATE=C`）。
pub(super) fn pacman(unpacked: &Unpacked, work: &Path, package: &Path) -> Result<(), String> {
    let root_dir = work.join("pacman");
    let size = stage(Format::Pacman, unpacked, &root_dir)?;
    write(
        &root_dir.join(".PKGINFO"),
        pkginfo(
            &unpacked.version,
            unpacked.arch,
            unpacked.epoch,
            size,
            &unpacked.maintainer,
        )
        .as_bytes(),
        0o644,
    )?;
    touch_all(&root_dir, unpacked.epoch)?;
    let mut entries: Vec<&str> = dirs(Format::Pacman)
        .iter()
        .copied()
        .chain(layout(Format::Pacman).iter().map(|(path, _, _)| *path))
        .collect();
    entries.push(".PKGINFO");
    entries.sort_unstable();
    let mtree = work.join("mtree");
    output(
        Command::new("bsdtar")
            .arg("-cnf")
            .arg(&mtree)
            .args([
                "--format=mtree",
                "--options=!all,use-set,type,uid,gid,mode,time,size,md5,sha256,link",
            ])
            .args(BSDTAR_OWNER)
            .args(&entries)
            .current_dir(&root_dir)
            .env("LANG", "C"),
        "bsdtar --format=mtree",
    )?;
    output(
        Command::new("gzip").args(["-n", "-9", "-f"]).arg(&mtree),
        "gzip .MTREE",
    )?;
    let dot_mtree = root_dir.join(".MTREE");
    fs::rename(work.join("mtree.gz"), &dot_mtree)
        .map_err(|e| format!("{}：{e}", dot_mtree.display()))?;
    fs::set_permissions(&dot_mtree, fs::Permissions::from_mode(0o644))
        .map_err(|e| format!("{}：{e}", dot_mtree.display()))?;
    touch_all(&root_dir, unpacked.epoch)?;
    entries.push(".MTREE");
    entries.sort_unstable();
    let tarball = work.join("package.tar");
    output(
        Command::new("bsdtar")
            .arg("-cnf")
            .arg(&tarball)
            .args(BSDTAR_OWNER)
            .args(&entries)
            .current_dir(&root_dir)
            .env("LANG", "C"),
        "bsdtar -c",
    )?;
    output(
        Command::new("zstd")
            .args(["-q", "-19", "-T1", "-f"])
            .arg(&tarball)
            .arg("-o")
            .arg(package),
        "zstd",
    )?;
    Ok(())
}
