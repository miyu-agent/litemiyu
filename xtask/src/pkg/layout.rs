//! 系统包里的东西怎么摆、清单怎么读、压缩包怎么解（从旧 xtask 的 `pkg.rs` 拆出来，同一份逻辑；每个文件不超过 500 行）。

#![allow(unused_imports)]
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::*;

/// 包里一个文件的内容从哪来。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Content {
    /// 压缩包里的 `litemiyu`。
    Program,
    /// 压缩包里的 `LICENSE`。
    License,
    /// 压缩包里的 `THIRD-PARTY-LICENSES.txt`。
    Notices,
    /// deb 的 `copyright`：一段说明加 `LICENSE` 原文（[`copyright`]）。
    Copyright,
    /// deb 的 `changelog.Debian.gz`：这一版一条（[`deb_changelog`]），gzip 压。lintian 没有它报错（`no-changelog`）。
    Changelog,
    /// 压缩包里随程序带的技能（[`dist::SKILLS`] 里的一个，WS-2b）：放在 `/usr/share/litemiyu/` 下同样的路径，程序照 `/usr/bin`
    /// 旁边的 `../share/litemiyu/skills` 认它。`SKILL.md` 里的 `{dir}` 打包时换好（[`Unpacked::bytes`]）。
    Skill(&'static str),
}

/// 包里装的目录（相对 `/`，从上往下），各家的习惯：deb、pacman 的包把路上的目录都带上；rpm 只带自己的目录（`/usr`、`/usr/bin`
/// 归 `filesystem` 那个包）。
pub(super) fn dirs(format: Format) -> &'static [&'static str] {
    match format {
        Format::Deb => &[
            "usr",
            "usr/bin",
            "usr/share",
            "usr/share/doc",
            "usr/share/doc/litemiyu",
            "usr/share/litemiyu",
            "usr/share/litemiyu/skills",
            "usr/share/litemiyu/skills/web",
        ],
        Format::Rpm => &[
            "usr/share/licenses/litemiyu",
            "usr/share/litemiyu",
            "usr/share/litemiyu/skills",
            "usr/share/litemiyu/skills/web",
        ],
        Format::Pacman => &[
            "usr",
            "usr/bin",
            "usr/share",
            "usr/share/licenses",
            "usr/share/licenses/litemiyu",
            "usr/share/litemiyu",
            "usr/share/litemiyu/skills",
            "usr/share/litemiyu/skills/web",
        ],
    }
}

/// 包里装的文件（相对 `/`）、内容、权限。每种都另有 [`dist::SKILLS`]，在 `/usr/share/litemiyu/` 下，0644。
pub(super) fn layout(format: Format) -> Vec<(&'static str, Content, u32)> {
    let mut files = own_layout(format);
    files.extend(
        [
            ("usr/share/litemiyu/skills/web/SKILL.md", 0),
            ("usr/share/litemiyu/skills/web/web-fetch.sh", 1),
            ("usr/share/litemiyu/skills/web/web-search.sh", 2),
        ]
        .map(|(path, i)| (path, Content::Skill(dist::SKILLS[i]), 0o644)),
    );
    files
}

fn own_layout(format: Format) -> Vec<(&'static str, Content, u32)> {
    let program = ("usr/bin/litemiyu", Content::Program, 0o755);
    match format {
        Format::Deb => vec![
            program,
            (
                "usr/share/doc/litemiyu/changelog.Debian.gz",
                Content::Changelog,
                0o644,
            ),
            (
                "usr/share/doc/litemiyu/copyright",
                Content::Copyright,
                0o644,
            ),
            (
                "usr/share/doc/litemiyu/THIRD-PARTY-LICENSES.txt",
                Content::Notices,
                0o644,
            ),
        ],
        Format::Rpm | Format::Pacman => vec![
            program,
            (
                "usr/share/licenses/litemiyu/LICENSE",
                Content::License,
                0o644,
            ),
            (
                "usr/share/licenses/litemiyu/THIRD-PARTY-LICENSES.txt",
                Content::Notices,
                0o644,
            ),
        ],
    }
}

/// `ls -l` 那样的权限：`drwxr-xr-x`、`-rw-r--r--`。
pub(super) fn perms(mode: u32, dir: bool) -> String {
    let mut text = String::from(if dir { "d" } else { "-" });
    for shift in [6, 3, 0] {
        let bits = (mode >> shift) & 0o7;
        text.push(if bits & 0o4 == 0 { '-' } else { 'r' });
        text.push(if bits & 0o2 == 0 { '-' } else { 'w' });
        text.push(if bits & 0o1 == 0 { '-' } else { 'x' });
    }
    text
}

/// 包里一项：权限、属主、属组、路径（相对 `/`，目录不带末尾的 `/`）。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Entry {
    pub(super) path: String,
    pub(super) perms: String,
    pub(super) owner: String,
    pub(super) group: String,
}

/// 照 [`dirs`]、[`layout`] 该有的清单，照路径排。
pub(super) fn expected(format: Format) -> Vec<Entry> {
    let entry = |path: &str, perms: String| Entry {
        path: path.to_owned(),
        perms,
        owner: "root".to_owned(),
        group: "root".to_owned(),
    };
    let mut entries: Vec<Entry> = dirs(format)
        .iter()
        .map(|dir| entry(dir, perms(0o755, true)))
        .chain(
            layout(format)
                .iter()
                .map(|(path, _, mode)| entry(path, perms(*mode, false))),
        )
        .collect();
    entries.sort();
    entries
}

/// 清单和该有的比，交回不一样的地方。
pub(super) fn listing_problems(listed: &[Entry], wanted: &[Entry]) -> Vec<String> {
    let mut listed = listed.to_vec();
    listed.sort();
    let mut problems = Vec::new();
    for entry in &listed {
        match wanted.iter().find(|want| want.path == entry.path) {
            None => problems.push(format!("包里多了 /{}", entry.path)),
            Some(want) if want != entry => problems.push(format!(
                "/{} 是 {} {}/{}，该是 {} {}/{}",
                entry.path,
                entry.perms,
                entry.owner,
                entry.group,
                want.perms,
                want.owner,
                want.group
            )),
            Some(_) => {}
        }
    }
    for want in wanted {
        if !listed.iter().any(|entry| entry.path == want.path) {
            problems.push(format!("包里没有 /{}", want.path));
        }
    }
    if problems.is_empty() && listed.len() != wanted.len() {
        problems.push("包里有重复的项".to_owned());
    }
    problems
}

/// `dpkg-deb -c` 的清单：`drwxr-xr-x root/root 0 1970-01-01 00:00 ./usr/`。根目录 `./` 不算。
pub(super) fn deb_listing(printed: &str) -> Result<Vec<Entry>, String> {
    let mut entries = Vec::new();
    for line in printed.lines().filter(|line| !line.trim().is_empty()) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [perms, owners, _, _, _, path] = fields.as_slice() else {
            return Err(format!("dpkg-deb -c 印的这一行认不出：{line}"));
        };
        let (owner, group) = owners
            .split_once('/')
            .ok_or_else(|| format!("dpkg-deb -c 印的这一行认不出属主：{line}"))?;
        let path = path.trim_start_matches("./").trim_end_matches('/');
        if path.is_empty() {
            continue;
        }
        entries.push(Entry {
            path: path.to_owned(),
            perms: (*perms).to_owned(),
            owner: owner.to_owned(),
            group: group.to_owned(),
        });
    }
    Ok(entries)
}

/// `bsdtar -tvf` 的清单（pacman 的包）：`-rw-r--r--  0 root   root    1234 Jan  1  1970 usr/bin/litemiyu`。
pub(super) fn tar_listing(printed: &str) -> Result<Vec<Entry>, String> {
    printed
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() != 9 {
                return Err(format!("bsdtar -tv 印的这一行认不出：{line}"));
            }
            Ok(Entry {
                path: fields[8]
                    .trim_start_matches("./")
                    .trim_end_matches('/')
                    .to_owned(),
                perms: fields[0].to_owned(),
                owner: fields[2].to_owned(),
                group: fields[3].to_owned(),
            })
        })
        .collect()
}

/// rpm 的清单，照 [`RPM_LISTING`] 的格式：`-rwxr-xr-x root root /usr/bin/litemiyu`。
pub(super) fn rpm_listing(printed: &str) -> Result<Vec<Entry>, String> {
    printed
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            match fields.as_slice() {
                [perms, owner, group, path] => Ok(Entry {
                    path: path.trim_start_matches('/').to_owned(),
                    perms: (*perms).to_owned(),
                    owner: (*owner).to_owned(),
                    group: (*group).to_owned(),
                }),
                _ => Err(format!("rpm -qp 印的这一行认不出：{line}")),
            }
        })
        .collect()
}

/// `rpm -qp --qf` 列文件用的格式。
pub(super) const RPM_LISTING: &str =
    "[%{FILEMODES:perms} %{FILEUSERNAME} %{FILEGROUPNAME} %{FILENAMES}\n]";

/// 解开的压缩包。
pub(super) struct Unpacked {
    /// 解开的那一层目录：`litemiyu`、`LICENSE`、`THIRD-PARTY-LICENSES.txt`、`skills/web/`。
    pub(super) dir: PathBuf,
    pub(super) version: String,
    pub(super) arch: Arch,
    /// 打包的时刻（秒）：`SOURCE_DATE_EPOCH`，没设的照压缩包里程序的时刻。
    pub(super) epoch: u64,
    /// 维护者（[`maintainer`]）。
    pub(super) maintainer: String,
}

impl Unpacked {
    pub(super) fn file(&self, content: Content) -> PathBuf {
        match content {
            Content::Program => self.dir.join("litemiyu"),
            // copyright 是照 LICENSE 写出来的（[`copyright`]）。
            Content::License | Content::Copyright | Content::Changelog => self.dir.join("LICENSE"),
            Content::Notices => self.dir.join("THIRD-PARTY-LICENSES.txt"),
            Content::Skill(file) => self.dir.join(file),
        }
    }

    /// 包里这一个文件的内容。
    pub(super) fn bytes(&self, content: Content) -> Result<Vec<u8>, String> {
        match content {
            Content::Copyright => Ok(copyright(&read_text(&self.file(content))?).into_bytes()),
            Content::Changelog => {
                gzip(deb_changelog(&self.version, self.epoch, &self.maintainer).as_bytes())
            }
            // 技能的 `SKILL.md`：`{dir}` 换成它在包里装到的那个文件夹（路径固定，打包时换；程序照 `/usr/bin` 旁边的
            // `../share/litemiyu/skills` 找到它，WS-2b）。
            Content::Skill(file) if file.ends_with("/SKILL.md") => {
                let text = read_text(&self.file(content))?;
                let dir = file.trim_end_matches("/SKILL.md");
                Ok(text
                    .replace("{dir}", &format!("/{SHARE}/{dir}"))
                    .into_bytes())
            }
            _ => read_bytes(&self.file(content)),
        }
    }
}

/// 技能在包里装到哪：`/usr/share/litemiyu/` 加压缩包里的路径（`skills/web/…`）。
pub(super) const SHARE: &str = "usr/share/litemiyu";

/// 解开压缩包到 `work`（先清空），查名字、里面有什么（同 `dist-check`：一层同名目录、三个文件、属主 0/0）、程序可执行。
pub(super) fn unpack(archive: &Path, work: &Path) -> Result<Unpacked, String> {
    let file = archive
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("压缩包的名字不是 UTF-8")?;
    let (version, arch) = archive_name(file)?;
    let name = file.trim_end_matches(".tar.gz");
    let archive_text = dist::text(archive)?;
    let listed = tool("tar", &["-tzf", &archive_text])?;
    let mut entries: Vec<&str> = listed.lines().collect();
    entries.sort_unstable();
    let wanted = dist::MAIN.entries(name);
    if entries != wanted {
        return Err(format!("{file} 里该是 {wanted:?}，是 {entries:?}"));
    }
    let owners = tool("tar", &["--numeric-owner", "-tvzf", &archive_text])?;
    if owners.lines().any(|line| !line.contains(" 0/0 ")) {
        return Err(format!("{file} 里有属主不是 0/0 的"));
    }
    fresh(work)?;
    tool("tar", &["-xzf", &archive_text, "-C", &dist::text(work)?])?;
    let dir = work.join(name);
    let program = dir.join("litemiyu");
    let meta = fs::metadata(&program).map_err(|e| format!("{}：{e}", program.display()))?;
    if meta.permissions().mode() & 0o111 == 0 {
        return Err(format!("{file} 里的 litemiyu 不可执行"));
    }
    let epoch = match std::env::var("SOURCE_DATE_EPOCH") {
        Ok(text) => text
            .trim()
            .parse()
            .map_err(|_| format!("SOURCE_DATE_EPOCH={text} 不是秒数"))?,
        Err(_) => meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |since| since.as_secs()),
    };
    let maintainer = maintainer(&read_text(&root().join(PKGBUILD))?)?;
    Ok(Unpacked {
        dir,
        version,
        arch,
        epoch,
        maintainer,
    })
}

/// PKGBUILD 模板里 `# Maintainer: 名字 <邮箱>` 那一行的名字和邮箱。
pub(super) fn maintainer(pkgbuild: &str) -> Result<String, String> {
    pkgbuild
        .lines()
        .find_map(|line| line.strip_prefix("# Maintainer: "))
        .map(str::trim)
        .filter(|who| who.contains('<') && who.ends_with('>'))
        .map(str::to_owned)
        .ok_or_else(|| format!("{PKGBUILD} 里没有「# Maintainer: 名字 <邮箱>」那一行"))
}

/// deb 的 `copyright`：Debian 要这个文件写明版权和许可证全文（AGPL 不在 `/usr/share/common-licenses` 里，只能放全文）。
pub(super) fn copyright(license: &str) -> String {
    let spdx = spdx();
    // 照 SPDX 写那一句：`-or-later` 是「第 3 版或者（由你选）更新的版本」，`-only` 是只照第 3 版。
    let terms = if spdx.ends_with("-or-later") {
        "version 3\nor (at your option) any later version"
    } else {
        "version 3\nonly (no later version)"
    };
    format!(
        "LiteMiyu\n\
         Upstream: {HOMEPAGE}\n\
         License: {spdx}\n\
         \n\
         LiteMiyu is distributed under the GNU Affero General Public License, {terms}.\n\
         The full text of the license follows.\n\
         \n\
         The third-party code statically linked into /usr/bin/litemiyu, and the licenses\n\
         it is distributed under, are listed in\n\
         /usr/share/doc/litemiyu/THIRD-PARTY-LICENSES.txt.\n\
         \n\
         {license}"
    )
}

/// 在 `stage` 下照 [`dirs`]、[`layout`] 摆好包里的东西；时刻都设成 `epoch`。交回装上以后占多少字节（文件大小相加）。
pub(super) fn stage(format: Format, unpacked: &Unpacked, stage: &Path) -> Result<u64, String> {
    fresh(stage)?;
    for dir in dirs(format) {
        make_dir(&stage.join(dir))?;
    }
    let mut size = 0;
    for (path, content, mode) in layout(format) {
        let bytes = unpacked.bytes(content)?;
        size += bytes.len() as u64;
        write(&stage.join(path), &bytes, mode)?;
    }
    Ok(size)
}

/// `stage` 下所有东西（连它自己）的时刻都设成 `epoch`。
pub(super) fn touch_all(stage: &Path, epoch: u64) -> Result<(), String> {
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(epoch);
    let mut paths = vec![stage.to_path_buf()];
    let mut index = 0;
    while let Some(path) = paths.get(index).cloned() {
        index += 1;
        if path.is_dir() {
            let mut children: Vec<PathBuf> = fs::read_dir(&path)
                .map_err(|e| format!("{}：{e}", path.display()))?
                .map(|entry| entry.map(|entry| entry.path()))
                .collect::<Result<_, _>>()
                .map_err(|e| format!("{}：{e}", path.display()))?;
            children.sort();
            paths.extend(children);
        }
    }
    for path in &paths {
        fs::File::open(path)
            .and_then(|file| file.set_modified(time))
            .map_err(|e| format!("{} 设不了时刻：{e}", path.display()))?;
    }
    Ok(())
}
