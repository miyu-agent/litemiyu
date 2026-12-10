use super::check::*;
use super::*;

const RC: &str = "2026.11.0-rc.1";
/// 测试里的维护者：编出来的样例（真的那个照 PKGBUILD 模板读，见 `the_maintainer_comes_from_the_pkgbuild_template`）。
const WHO: &str = "Alice <a@example.com>";

#[test]
fn prerelease_versions_use_each_formats_own_spelling() {
    assert_eq!(package_version(Format::Deb, RC), "2026.11.0~rc.1-1");
    assert_eq!(package_version(Format::Rpm, RC), "2026.11.0~rc.1-1");
    assert_eq!(package_version(Format::Pacman, RC), "2026.11.0rc1-1");
    assert_eq!(package_version(Format::Deb, "2026.11.0"), "2026.11.0-1");
    assert_eq!(package_version(Format::Pacman, "2026.11.0"), "2026.11.0-1");
    assert_eq!(tilde(RC), "2026.11.0~rc.1");
}

/// 文件名里没有 `~`（GitHub 的 Release 会把它换成 `.`）：deb、rpm 照发版标签的写法，pacman 照 pkgver。
#[test]
fn file_names_follow_each_formats_custom_without_a_tilde() {
    let names: Vec<String> = [Arch::X86_64, Arch::Aarch64]
        .iter()
        .flat_map(|arch| {
            [Format::Deb, Format::Rpm, Format::Pacman].map(|format| file_name(format, RC, *arch))
        })
        .collect();
    assert_eq!(
        names,
        [
            "litemiyu_2026.11.0-rc.1-1_amd64.deb",
            "litemiyu-2026.11.0-rc.1-1.x86_64.rpm",
            "litemiyu-2026.11.0rc1-1-x86_64.pkg.tar.zst",
            "litemiyu_2026.11.0-rc.1-1_arm64.deb",
            "litemiyu-2026.11.0-rc.1-1.aarch64.rpm",
            "litemiyu-2026.11.0rc1-1-aarch64.pkg.tar.zst",
        ]
    );
    assert!(names.iter().all(|name| !name.contains('~')));
    assert_eq!(
        file_name(Format::Deb, "2026.11.0", Arch::X86_64),
        "litemiyu_2026.11.0-1_amd64.deb"
    );
    for name in &names {
        assert!(Format::of_file(name).is_some(), "{name}");
    }
}

#[test]
fn only_release_versions_are_packaged() {
    for good in ["2026.11.0", "2026.11.0-rc.1", "2026.12.10-rc.12"] {
        assert!(release_version(good).is_ok(), "{good}");
    }
    for bad in [
        "2026.11",
        "2026.11.0-rc.",
        "2026.11.0-rc.1a",
        "2026.11.0-beta.1",
        "2026.11.0~rc.1",
        "v2026.11.0",
        "",
    ] {
        assert!(release_version(bad).is_err(), "{bad}");
    }
}

#[test]
fn the_archive_name_gives_version_and_architecture() {
    assert_eq!(
        archive_name("litemiyu-2026.11.0-rc.1-linux-x86_64.tar.gz").unwrap(),
        (RC.to_owned(), Arch::X86_64)
    );
    assert_eq!(
        archive_name("litemiyu-2026.11.0-linux-aarch64.tar.gz").unwrap(),
        ("2026.11.0".to_owned(), Arch::Aarch64)
    );
    for bad in [
        "litemiyu-2026.11.0-macos-aarch64.tar.gz",
        "litemiyu-2026.11.0-linux-riscv64.tar.gz",
        "litemiyu-2026.11.0-linux-x86_64.tar.zst",
        "other-2026.11.0-linux-x86_64.tar.gz",
        "litemiyu-2026.11-linux-x86_64.tar.gz",
    ] {
        assert!(archive_name(bad).is_err(), "{bad}");
    }
}

#[test]
fn perms_read_like_ls() {
    assert_eq!(perms(0o755, true), "drwxr-xr-x");
    assert_eq!(perms(0o755, false), "-rwxr-xr-x");
    assert_eq!(perms(0o644, false), "-rw-r--r--");
}

/// 三种包都装程序和两份许可证，各自照自家的地方放；rpm 不带 `/usr`、`/usr/bin`。
#[test]
fn each_format_lays_out_the_program_and_the_licenses() {
    for format in [Format::Deb, Format::Rpm, Format::Pacman] {
        let files = layout(format);
        assert_eq!(files[0], ("usr/bin/litemiyu", Content::Program, 0o755));
        assert!(
            files
                .iter()
                .any(|(_, content, _)| *content == Content::Notices)
        );
        // 每个文件的上层目录都在包里（rpm 的 /usr/bin 归 filesystem 那个包）。
        for (path, _, _) in files {
            let parent = path.rsplit_once('/').map(|(dir, _)| dir).unwrap();
            assert!(
                dirs(format).contains(&parent) || (format == Format::Rpm && parent == "usr/bin"),
                "{format:?} {path}"
            );
        }
    }
    assert!(!dirs(Format::Rpm).contains(&"usr"));
    assert!(layout(Format::Deb).iter().any(|(path, content, _)| *path
        == "usr/share/doc/litemiyu/copyright"
        && *content == Content::Copyright));
    // WS-2 起三种包都多了技能 `web` 的三层目录、三个文件（`/usr/share/litemiyu/skills/web/`）。
    assert_eq!(expected(Format::Pacman).len(), 8 + 6);
    assert_eq!(expected(Format::Rpm).len(), 4 + 6);
    for format in [Format::Deb, Format::Rpm, Format::Pacman] {
        let skills: Vec<_> = layout(format)
            .into_iter()
            .filter_map(|(path, content, mode)| match content {
                Content::Skill(file) => Some((path, file, mode)),
                _ => None,
            })
            .collect();
        assert_eq!(skills.len(), 3, "{format:?}");
        for (path, file, mode) in skills {
            assert_eq!(path, format!("usr/share/litemiyu/{file}"), "{format:?}");
            assert_eq!(mode, 0o644, "{format:?} {path}");
        }
    }
}

#[test]
fn the_deb_listing_is_read_and_compared() {
    let printed = "drwxr-xr-x root/root         0 1970-01-01 00:00 ./\n\
                   drwxr-xr-x root/root         0 1970-01-01 00:00 ./usr/\n\
                   drwxr-xr-x root/root         0 1970-01-01 00:00 ./usr/bin/\n\
                   -rwxr-xr-x root/root   8123456 1970-01-01 00:00 ./usr/bin/litemiyu\n\
                   drwxr-xr-x root/root         0 1970-01-01 00:00 ./usr/share/\n\
                   drwxr-xr-x root/root         0 1970-01-01 00:00 ./usr/share/doc/\n\
                   drwxr-xr-x root/root         0 1970-01-01 00:00 ./usr/share/doc/litemiyu/\n\
                   -rw-r--r-- root/root    426162 1970-01-01 00:00 ./usr/share/doc/litemiyu/THIRD-PARTY-LICENSES.txt\n\
                   -rw-r--r-- root/root       200 1970-01-01 00:00 ./usr/share/doc/litemiyu/changelog.Debian.gz\n\
                   -rw-r--r-- root/root     35000 1970-01-01 00:00 ./usr/share/doc/litemiyu/copyright\n\
                   drwxr-xr-x root/root         0 1970-01-01 00:00 ./usr/share/litemiyu/\n\
                   drwxr-xr-x root/root         0 1970-01-01 00:00 ./usr/share/litemiyu/skills/\n\
                   drwxr-xr-x root/root         0 1970-01-01 00:00 ./usr/share/litemiyu/skills/web/\n\
                   -rw-r--r-- root/root       421 1970-01-01 00:00 ./usr/share/litemiyu/skills/web/SKILL.md\n\
                   -rw-r--r-- root/root     15454 1970-01-01 00:00 ./usr/share/litemiyu/skills/web/web-fetch.sh\n\
                   -rw-r--r-- root/root     15590 1970-01-01 00:00 ./usr/share/litemiyu/skills/web/web-search.sh\n";
    let listed = deb_listing(printed).unwrap();
    assert_eq!(listed.len(), 9 + 6);
    assert!(listing_problems(&listed, &expected(Format::Deb)).is_empty());
    let wrong = printed.replace(
        "-rwxr-xr-x root/root   8123456",
        "-rwxr-xr-x alice/alice 8123456",
    );
    let problems = listing_problems(&deb_listing(&wrong).unwrap(), &expected(Format::Deb));
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("/usr/bin/litemiyu"), "{problems:?}");
    assert!(deb_listing("garbage\n").is_err());
}

#[test]
fn the_pacman_listing_is_read_and_extra_or_missing_files_are_reported() {
    let printed = "-rw-r--r--  0 root   root     1234 Jan  1  1970 .MTREE\n\
                   -rw-r--r--  0 root   root      456 Jan  1  1970 .PKGINFO\n\
                   drwxr-xr-x  0 root   root        0 Jan  1  1970 usr/\n\
                   drwxr-xr-x  0 root   root        0 Jan  1  1970 usr/bin/\n\
                   -rwxr-xr-x  0 root   root  8123456 Jan  1  1970 usr/bin/litemiyu\n\
                   drwxr-xr-x  0 root   root        0 Jan  1  1970 usr/share/\n\
                   drwxr-xr-x  0 root   root        0 Jan  1  1970 usr/share/licenses/\n\
                   drwxr-xr-x  0 root   root        0 Jan  1  1970 usr/share/licenses/litemiyu/\n\
                   -rw-r--r--  0 root   root    34523 Jan  1  1970 usr/share/licenses/litemiyu/LICENSE\n\
                   drwxr-xr-x  0 root   root        0 Jan  1  1970 usr/share/litemiyu/\n\
                   drwxr-xr-x  0 root   root        0 Jan  1  1970 usr/share/litemiyu/skills/\n\
                   drwxr-xr-x  0 root   root        0 Jan  1  1970 usr/share/litemiyu/skills/web/\n\
                   -rw-r--r--  0 root   root      421 Jan  1  1970 usr/share/litemiyu/skills/web/SKILL.md\n\
                   -rw-r--r--  0 root   root    15454 Jan  1  1970 usr/share/litemiyu/skills/web/web-fetch.sh\n\
                   -rw-r--r--  0 root   root    15590 Jan  1  1970 usr/share/litemiyu/skills/web/web-search.sh\n";
    let (dots, listed): (Vec<Entry>, Vec<Entry>) = tar_listing(printed)
        .unwrap()
        .into_iter()
        .partition(|entry| entry.path.starts_with('.'));
    assert!(pacman_dots(&dots).is_empty());
    let problems = listing_problems(&listed, &expected(Format::Pacman));
    assert_eq!(
        problems,
        ["包里没有 /usr/share/licenses/litemiyu/THIRD-PARTY-LICENSES.txt"]
    );
    let extra = format!("{printed}-rw-r--r--  0 root   root  1 Jan  1  1970 .BUILDINFO\n");
    let (dots, _): (Vec<Entry>, Vec<Entry>) = tar_listing(&extra)
        .unwrap()
        .into_iter()
        .partition(|entry| entry.path.starts_with('.'));
    assert_eq!(pacman_dots(&dots), ["包里多了 /.BUILDINFO"]);
}

#[test]
fn the_rpm_listing_is_read() {
    let printed = "-rwxr-xr-x root root /usr/bin/litemiyu\n\
                   drwxr-xr-x root root /usr/share/licenses/litemiyu\n\
                   -rw-r--r-- root root /usr/share/licenses/litemiyu/LICENSE\n\
                   -rw-r--r-- root root /usr/share/licenses/litemiyu/THIRD-PARTY-LICENSES.txt\n\
                   drwxr-xr-x root root /usr/share/litemiyu\n\
                   drwxr-xr-x root root /usr/share/litemiyu/skills\n\
                   drwxr-xr-x root root /usr/share/litemiyu/skills/web\n\
                   -rw-r--r-- root root /usr/share/litemiyu/skills/web/SKILL.md\n\
                   -rw-r--r-- root root /usr/share/litemiyu/skills/web/web-fetch.sh\n\
                   -rw-r--r-- root root /usr/share/litemiyu/skills/web/web-search.sh\n";
    let listed = rpm_listing(printed).unwrap();
    assert!(listing_problems(&listed, &expected(Format::Rpm)).is_empty());
    let more = format!("{printed}-rw-r--r-- root root /usr/lib/.build-id/ab/cdef\n");
    assert_eq!(
        listing_problems(&rpm_listing(&more).unwrap(), &expected(Format::Rpm)),
        ["包里多了 /usr/lib/.build-id/ab/cdef"]
    );
}

fn unpacked(arch: Arch) -> Unpacked {
    Unpacked {
        dir: PathBuf::new(),
        version: RC.to_owned(),
        arch,
        epoch: 0,
        maintainer: WHO.to_owned(),
    }
}

#[test]
fn the_deb_control_names_version_architecture_and_no_dependency() {
    let control = deb_control(RC, Arch::Aarch64, 8400, WHO);
    assert!(
        control.contains("\nVersion: 2026.11.0~rc.1-1\n"),
        "{control}"
    );
    assert!(control.contains("\nArchitecture: arm64\n"), "{control}");
    assert!(control.contains("\nInstalled-Size: 8400\n"), "{control}");
    assert!(control.ends_with("(litemiyu --rescue).\n"), "{control}");
    assert!(deb_metadata(&control, &unpacked(Arch::Aarch64)).is_empty());
    assert_eq!(deb_metadata(&control, &unpacked(Arch::X86_64)).len(), 1);
    let depends = format!("{control}Depends: libc6\n");
    assert_eq!(
        deb_metadata(&depends, &unpacked(Arch::Aarch64)),
        ["control 里不该有 Depends"]
    );
    assert!(!SUMMARY.to_lowercase().contains(NAME));
    assert!(SUMMARY.len() < 80);
}

#[test]
fn installed_size_rounds_each_file_up_and_counts_directories() {
    assert_eq!(installed_kib(&[1, 1024, 1025], 5), 1 + 1 + 2 + 5);
    assert_eq!(installed_kib(&[], 0), 0);
}

#[test]
fn the_rpm_spec_turns_off_stripping_and_automatic_dependencies() {
    let spec = rpm_spec(RC, 1_795_264_188, WHO);
    for wanted in [
        "Version: 2026.11.0~rc.1\n",
        "Release: 1\n",
        "AutoReqProv: no\n",
        "%global __strip /bin/true\n",
        "%global debug_package %{nil}\n",
        "%global _build_id_links none\n",
        "%global __os_install_post %{nil}\n",
        "/usr/share/licenses/litemiyu/THIRD-PARTY-LICENSES.txt\n",
        "install -D -m 0644 %{_sourcedir}/skills/web/SKILL.md %{buildroot}/usr/share/litemiyu/skills/web/SKILL.md\n",
        "sed -i 's|{dir}|/usr/share/litemiyu/skills/web|g' %{buildroot}/usr/share/litemiyu/skills/web/SKILL.md\n",
        "%dir %attr(0755,root,root) /usr/share/litemiyu/skills/web\n",
        "%attr(0644,root,root) /usr/share/litemiyu/skills/web/web-search.sh\n",
    ] {
        assert!(spec.contains(wanted), "{wanted}");
    }
    let fields = "litemiyu\n2026.11.0~rc.1\n1\nx86_64\nlinux\n";
    let rpmlib = "rpmlib(CompressedFileNames) <= 3.0.4-1\nrpmlib(TildeInVersions) <= 4.10.0-1\n";
    assert!(rpm_metadata(fields, rpmlib, &unpacked(Arch::X86_64)).is_empty());
    assert_eq!(
        rpm_metadata(fields, rpmlib, &unpacked(Arch::Aarch64)).len(),
        1
    );
    assert_eq!(
        rpm_metadata(fields, "/bin/sh\n", &unpacked(Arch::X86_64)),
        ["rpm 不该有依赖 /bin/sh"]
    );
}

#[test]
fn the_pkginfo_matches_what_the_check_reads() {
    let info = pkginfo(RC, Arch::X86_64, 1_763_700_000, 8_500_000, WHO);
    assert!(info.contains("\npkgver = 2026.11.0rc1-1\n"), "{info}");
    assert!(info.contains("\nbuilddate = 1763700000\n"), "{info}");
    assert!(info.contains(&format!("\npkgdesc = {PKGDESC}\n")));
    assert!(pacman_metadata(&info, &unpacked(Arch::X86_64)).is_empty());
    let depends = format!("{info}depend = glibc\n");
    assert_eq!(
        pacman_metadata(&depends, &unpacked(Arch::X86_64)),
        [".PKGINFO 里不该有 depend"]
    );
    // pkgdesc 和 AUR 的 PKGBUILD 一字不差。
    let pkgbuild = fs::read_to_string(root().join("packaging/aur/litemiyu/PKGBUILD.in")).unwrap();
    assert!(pkgbuild.contains(&format!("pkgdesc='{PKGDESC}'")));
    assert!(info.contains(&format!("\npackager = {WHO}\n")));
}

/// 维护者照 PKGBUILD 模板读：仓库里的那一份读得出来，没有那一行、没写邮箱的报错。
#[test]
fn the_maintainer_comes_from_the_pkgbuild_template() {
    let pkgbuild = fs::read_to_string(root().join(PKGBUILD)).unwrap();
    let who = maintainer(&pkgbuild).unwrap();
    assert!(who.contains(" <") && who.ends_with('>'), "{who}");
    assert_eq!(
        maintainer("# Maintainer: Alice <a@example.com>\npkgname=x\n").unwrap(),
        WHO
    );
    assert!(maintainer("pkgname=x\n").is_err());
    assert!(maintainer("# Maintainer: Alice\n").is_err());
}

/// 日期照 `date -u` 核对过的几个时刻：1970-01-01（星期四）、闰年的 2 月 29 日、年底、LM-35 演练用的提交时刻。
#[test]
fn dates_are_spelled_like_date_does() {
    let spell = |epoch| {
        let date = Date::of(epoch);
        format!(
            "{} {} {:02} {} {:02}:{:02}:{:02}",
            date.weekday, date.month, date.day, date.year, date.hour, date.minute, date.second
        )
    };
    assert_eq!(spell(0), "Thu Jan 01 1970 00:00:00");
    assert_eq!(spell(951_782_400), "Tue Feb 29 2000 00:00:00");
    assert_eq!(spell(1_798_761_599), "Thu Dec 31 2026 23:59:59");
    assert_eq!(spell(1_795_264_188), "Sat Nov 21 2026 12:29:48");
}

#[test]
fn both_changelogs_name_the_package_version() {
    let deb = deb_changelog(RC, 1_795_264_188, WHO);
    assert!(deb.lines().all(|line| line.len() <= 80), "{deb}");
    // 版本号最长的写法（年.月.两位-rc.两位）也不过 80 列。
    assert!(
        deb_changelog("2026.12.10-rc.12", 0, WHO)
            .lines()
            .all(|line| line.len() <= 80)
    );
    assert!(
        deb.starts_with(
            "litemiyu (2026.11.0~rc.1-1) unstable; urgency=medium\n\n  * LiteMiyu 2026.11.0-rc.1, "
        ),
        "{deb}"
    );
    assert!(
        deb.ends_with(&format!(" -- {WHO}  Sat, 21 Nov 2026 12:29:48 +0000\n")),
        "{deb}"
    );
    let spec = rpm_spec(RC, 1_795_264_188, WHO);
    assert!(
        spec.contains(&format!(
            "\n%changelog\n* Sat Nov 21 2026 {WHO} - 2026.11.0~rc.1-1\n- LiteMiyu 2026.11.0-rc.1, "
        )),
        "{spec}"
    );
}

#[test]
fn the_copyright_file_carries_the_license_text_verbatim() {
    let text = copyright("GNU AFFERO GENERAL PUBLIC LICENSE\nfull text\n");
    assert!(text.ends_with("\n\nGNU AFFERO GENERAL PUBLIC LICENSE\nfull text\n"));
    assert!(text.contains(&format!("License: {}\n", spdx())));
}

/// WS-2b：三种包里技能的 `SKILL.md` 的 `{dir}` 打包时换成 `/usr/share/litemiyu/skills/web`（程序照 `/usr/bin` 旁边的
/// `../share/litemiyu/skills` 认它）；两个脚本照原样。
#[test]
fn the_packaged_skill_names_its_fixed_folder() {
    let work = crate::root().join(format!("target/pkg-skill-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&work));
    std::fs::create_dir_all(work.join("skills/web")).unwrap();
    std::fs::write(
        work.join("skills/web/SKILL.md"),
        "a sh \"{dir}/x.sh\" b {dir}\n",
    )
    .unwrap();
    std::fs::write(work.join("skills/web/web-search.sh"), "echo {dir}\n").unwrap();
    let unpacked = Unpacked {
        dir: work.clone(),
        ..unpacked(Arch::X86_64)
    };
    assert_eq!(
        unpacked
            .bytes(Content::Skill("skills/web/SKILL.md"))
            .unwrap(),
        b"a sh \"/usr/share/litemiyu/skills/web/x.sh\" b /usr/share/litemiyu/skills/web\n"
    );
    assert_eq!(
        unpacked
            .bytes(Content::Skill("skills/web/web-search.sh"))
            .unwrap(),
        b"echo {dir}\n"
    );
    drop(std::fs::remove_dir_all(&work));
}
