//! 技能（阶段 3 的 P10；照 litemiyu `02f0b081` 的 `lm-engine/src/skills.rs`、`skills/links.rs`、`skills/listing.rs`、
//! `skills/shipped.rs`、`skills/switches.rs` 搬）：一个技能是一个文件夹，里面一份 `SKILL.md`（开头的读法在 [`head`]）。她平时
//! 只看到名字、一句说明和路径，用得上时自己用 `read` 读正文。从三处找（[`find`]），同名的先找到的赢：
//!
//! 1. 人自己放的：配置目录的 `skills/<名字>/SKILL.md`；
//! 2. 自带的：`skill-creator`，原文编在程序里，开会话时写进缓存目录的 `skills/`（[`write_shipped`]）。缓存目录里别的文件夹不认。
//! 3. 随程序带的（WS-2b）：联网搜索的 `web` 不编进程序，原文在仓库的 `assets/skills/web/`，随发行包和各种包放在程序文件旁边
//!    （[`bundled_dir`]），只读。`SKILL.md` 里的 `{dir}` 由安装脚本、打包时换成那里的绝对路径；还没换的（只解开了发行包、
//!    没经安装脚本）不认，不把一个错的路径交给她。人在自己的技能文件夹里放了同名的，以人的为准，不报「已忽略」。
//!
//! 开关是配置里的 `features.skill-<名字>`，没写的算开（[`crate::mcp::config::switched_on`]，同 MCP 服务的）。系统提示里列出来
//! 的那一块（[`listing`]）在会话头一句话时定下、记进日志（`prompt/pin.rs`）；会话中途列表变了，回合开始在那一句前面交一份新的
//! 完整列表（`prompt/facts.rs`，旧程序 `skills/watch.rs`），系统提示不改，前缀缓存不掉。
//!
//! 什么时候找：会话的头一句话，和配置界面的技能页。起来时、空闲时什么都不找（P12）。以后每个回合开始（`prompt::facts`）照旧程序
//! `skills/watch.rs` 先量一个小指纹（[`watch::Stamp`]：人放技能的文件夹里有哪几项、各自的 `SKILL.md` 的样子，加上技能的开关），
//! 和上一次的一样就什么都不读、不交；不一样的再找一遍（[`watch::again`]，不再写自带的）。

use std::path::{Path, PathBuf};

use crate::setup::Paths;
use crate::toml;

mod front;
pub mod head;
pub mod watch;

pub use head::Head;

/// 技能文件的名字。
pub const FILE: &str = "SKILL.md";

/// 随程序带的技能的 `SKILL.md` 里换成它自己文件夹的占位（安装脚本、打包时换）：还在的说明没换过。
const OWN_DIR: &str = "{dir}";

/// 自带的技能：文件夹名、`SKILL.md` 的原文。
const SHIPPED: &[(&str, &str)] = &[(
    "skill-creator",
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../resources/skills/skill-creator/SKILL.md"
    )),
)];

/// 原文里换成人放技能的文件夹的占位。
const SKILLS_DIR: &str = "{skills}";

macro_rules! skill_text {
    ($name:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/core/skills/",
            $name
        ))
    };
}

/// 列出来的那一块的头一行；一个技能一行（`name`、`description`、`path`）。
const OPEN: &str = skill_text!("open.txt");
const LINE: &str = skill_text!("line.txt");

/// 一个找到的技能。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    /// 开头读出来的。
    pub head: Head,
    /// `SKILL.md` 在哪：她照它读。
    pub file: PathBuf,
    /// 自带的：写在缓存目录里的那一份，和随程序带的（[`bundled_dir`]）。界面上照它写「自带」。
    pub shipped: bool,
}

/// 跳过的一个：在哪、为什么（英文一句）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// 那份 `SKILL.md`，或者撞了名的、链接断了的文件夹。
    pub path: PathBuf,
    pub why: String,
}

impl Skipped {
    /// 给人看的名字（那条「已忽略」提示点名用）：`skills/<名字>/SKILL.md` 的那个文件夹名，撞了名的文件夹本身的名字。
    pub fn name(&self) -> String {
        let path = &self.path;
        let dir = match path.file_name().is_some_and(|name| name == FILE) {
            true => path.parent().unwrap_or(path),
            false => path,
        };
        dir.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    }
}

/// 自带的技能放在哪：缓存目录的 `skills/`。
pub fn shipped_dir(paths: &Paths) -> PathBuf {
    paths.cache.join("skills")
}

/// 随程序带的技能放在哪（WS-2b）：程序文件的真实位置（解开符号链接）旁边的 `skills/`（发行包解开的样子，安装脚本装的
/// `<库>/releases/<版本>/`），没有的再看上一层的 `share/litemiyu/skills/`（系统包的 `/usr/bin` 对 `/usr/share`，Homebrew 的
/// `Cellar/litemiyu/<版本>/bin` 对 `…/share`，npm 主包的 `bin` 对 `share`）。都没有的是 `None`。
pub fn bundled_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let dir = exe.parent()?;
    let beside = dir.join("skills");
    let share = dir.parent().map(|up| up.join("share/litemiyu/skills"));
    std::iter::once(beside)
        .chain(share)
        .find(|place| place.is_dir())
}

/// 找技能：人自己放的先，自带的、随程序带的（[`bundled_dir`]）后，同名的先找到的赢；读不了的、开头写错的、撞了名的跳过并说
/// 为什么（随程序带的被人放的盖过是有意的，不算）。照名字排。
pub fn find(paths: &Paths) -> (Vec<Skill>, Vec<Skipped>) {
    find_with(paths, bundled_dir())
}

/// 同 [`find`]，随程序带的在 `bundled`（单元测试另给）。
fn find_with(paths: &Paths, bundled: Option<PathBuf>) -> (Vec<Skill>, Vec<Skipped>) {
    let mut skills: Vec<Skill> = Vec::new();
    let mut skipped = Vec::new();
    let fence = Fence::of(paths);
    let places = [
        (Some(paths.skills()), false, false),
        (Some(shipped_dir(paths)), true, false),
        (bundled, true, true),
    ];
    for (place, shipped, beside) in places {
        let Some(place) = place else { continue };
        let (entries, unlisted) = list(&place, &fence);
        skipped.extend(unlisted);
        for (at, name, real) in entries {
            // 缓存目录里只认程序现在自带的：以前的版本写在那里、现在不再自带的（WS-1 的 `web`）不算，不然它和随程序带的那一份
            // 撞名，回回报「已忽略」。
            if shipped && !beside && !SHIPPED.iter().any(|(folder, _)| *folder == name) {
                continue;
            }
            // 跳过的照它在 `skills/` 里的位置说；读照真实的位置。
            let dir = real.unwrap_or_else(|| at.clone());
            let file = dir.join(FILE);
            let head = match std::fs::read_to_string(&file) {
                // 随程序带的、`{dir}` 还没换成路径的（只解开了发行包）：不认，正文里的脚本路径是错的。
                Ok(text) if beside && text.contains(OWN_DIR) => continue,
                Ok(text) => match (shipped && !beside)
                    .then(|| shipped_head(&name, &text))
                    .flatten()
                {
                    Some(head) => Ok(head),
                    None => head::read(&name, &text).map_err(|p| p.to_string()),
                },
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => Err(format!("not readable: {e}")),
            };
            match head {
                Err(why) => skipped.push(Skipped {
                    path: at.join(FILE),
                    why,
                }),
                Ok(head) => match skills.iter().find(|found| found.head.name == head.name) {
                    Some(_) if beside => {}
                    Some(winner) => skipped.push(Skipped {
                        why: format!(
                            "skill {:?} is already provided by {}",
                            head.name,
                            winner.file.display()
                        ),
                        path: at,
                    }),
                    None => skills.push(Skill {
                        head,
                        file,
                        shipped,
                    }),
                },
            }
        }
    }
    skills.sort_by(|a, b| a.head.name.cmp(&b.head.name));
    (skills, skipped)
}

/// 开会话时找一遍（旧程序 `skills::look`）：先把自带的写进缓存目录（写不进的照找得到的用），再找、照配置 `doc` 里的开关筛。
/// 交回开着的技能和跳过的那几个的名字（[`Skipped::name`]）。
pub fn look(paths: &Paths, doc: &toml::Doc) -> (Vec<Skill>, Vec<String>) {
    drop(write_shipped(paths));
    let (found, skipped) = find(paths);
    let on = found
        .into_iter()
        .filter(|s| crate::mcp::config::switched_on(doc, &feature_id(&s.head.name)))
        .collect();
    (on, skipped.iter().map(Skipped::name).collect())
}

/// 自带的技能读好的开头（同旧程序 `skills/shipped.rs` 的 `HEADS`）：缓存里那一份的开头和编进程序的原文一字不差的（平常都是：每次
/// 开会话先照原文写一遍）就用它，不跑 YAML 的读法（没放自己的技能时，回合开始一行 YAML 都不读，那一截代码不进内存）。单元测试
/// 核对它和照原文读出来的一样。
fn shipped_head(folder: &str, text: &str) -> Option<Head> {
    let (_, raw) = SHIPPED.iter().find(|(name, _)| *name == folder)?;
    if folder != "skill-creator" || !text.starts_with(front_of(raw)?) {
        return None;
    }
    let pairs = |p: &[(&str, &str)]| {
        p.iter()
            .map(|(l, t)| ((*l).to_owned(), (*t).to_owned()))
            .collect()
    };
    Some(Head {
        name: "skill-creator".to_owned(),
        description: "Write a new LiteMiyu skill or change one. Use when asked to make, write or improve a skill (写技能、做个技能).".to_owned(),
        display_name: pairs(&[("en", "Write a skill"), ("zh", "写技能")]),
        summary: pairs(&[
            ("en", "Write a skill into the skills folder"),
            ("zh", "在技能文件夹里写一个技能"),
        ]),
        model_invocable: true,
        user_invocable: true,
    })
}

/// 原文的开头：第一行 `---` 到收尾那一行 `---`（连它的换行）。
fn front_of(raw: &str) -> Option<&str> {
    let rest = raw.strip_prefix("---\n")?;
    let end = rest.find("\n---\n")?;
    raw.get(..4 + end + 5)
}

/// 技能 `name` 的开关的编号：`skill-<名字>`。
pub fn feature_id(name: &str) -> String {
    format!("skill-{name}")
}

/// 系统提示里列出来的那一块（旧程序 `listing::lines`）：头一行，一个技能一行（名字、说明、`SKILL.md` 的路径，照模板转义）。
/// 只许人点名用的不列；一个都没有的没有。
pub fn listing(skills: &[Skill]) -> Option<String> {
    let skills: Vec<&Skill> = skills.iter().filter(|s| s.head.model_invocable).collect();
    if skills.is_empty() {
        return None;
    }
    let mut lines = vec![OPEN.trim_end().to_string()];
    for skill in skills {
        let path = skill.file.to_string_lossy();
        let fields = [
            ("name", skill.head.name.as_str()),
            ("description", skill.head.description.as_str()),
            ("path", &path),
        ];
        lines.push(
            crate::jobs::render::fill(LINE, &fields)
                .trim_end()
                .to_string(),
        );
    }
    Some(lines.join("\n"))
}

/// 把自带的技能写进缓存目录：原文里的 `{skills}` 换成人放技能的文件夹的真实路径；内容一样的不动。
///
/// # Errors
///
/// 建不了目录、写不进去。
pub fn write_shipped(paths: &Paths) -> std::io::Result<()> {
    let own = paths.skills();
    let own = std::fs::canonicalize(&own).unwrap_or(own);
    let own = own.to_string_lossy();
    for (name, text) in SHIPPED {
        let dir = shipped_dir(paths).join(name);
        let text = text.replace(SKILLS_DIR, &own);
        let file = dir.join(FILE);
        if std::fs::read(&file).is_ok_and(|now| now == text.as_bytes()) {
            continue;
        }
        crate::private::dirs(&dir)?;
        // 写到旁边的临时文件再改名：几个窗口同时开会话，读的一方不会读到写了一半的。
        let temporary = file.with_extension(format!("md.{}", std::process::id()));
        crate::private::write(&temporary, text.as_bytes())?;
        std::fs::rename(&temporary, &file)?;
    }
    Ok(())
}

/// LiteMiyu 自己的几处里认的地方（旧程序 `links.rs` 的 `Fence`）：真实位置落在配置、数据、缓存、状态里的，只认技能的两个文件夹
/// 下面，不然一个链接就能把密钥文件、会话日志拉进技能的目录里。
struct Fence {
    roots: Vec<PathBuf>,
    own: Vec<PathBuf>,
}

impl Fence {
    fn of(paths: &Paths) -> Fence {
        Fence {
            roots: [&paths.config, &paths.data, &paths.cache, &paths.state]
                .into_iter()
                .map(|dir| real(dir))
                .collect(),
            own: [paths.skills(), shipped_dir(paths)]
                .iter()
                .map(|dir| real(dir))
                .collect(),
        }
    }

    fn admits(&self, real: &Path) -> bool {
        !self.roots.iter().any(|root| real.starts_with(root))
            || self.own.iter().any(|dir| real.starts_with(dir))
    }
}

/// `place` 下面的目录（在这一层里的位置、名字、是链接的照它指到的真实位置），照名字排；没有这个目录的是空的，点开头的不算。照
/// 链接指到的认种类，不是目录的不算；断了的、真实位置不在 `fence` 认的地方的，另交回跳过，照位置排。
fn list(place: &Path, fence: &Fence) -> (Vec<Entry>, Vec<Skipped>) {
    let Ok(entries) = std::fs::read_dir(place) else {
        return (Vec::new(), Vec::new());
    };
    let mut found = Vec::new();
    let mut skipped = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let linked = entry.file_type().is_ok_and(|kind| kind.is_symlink());
        let metadata = match std::fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) => {
                if linked {
                    skipped.push(Skipped {
                        path,
                        why: format!("broken link: {error}"),
                    });
                }
                continue;
            }
        };
        if !metadata.is_dir() {
            continue;
        }
        let Ok(real) = std::fs::canonicalize(&path) else {
            continue;
        };
        if !fence.admits(&real) {
            let why = format!(
                "links to {} inside the LiteMiyu folders, outside the skills folders",
                real.display()
            );
            skipped.push(Skipped { path, why });
            continue;
        }
        found.push((path, name, linked.then_some(real)));
    }
    found.sort_by(|a, b| a.1.cmp(&b.1));
    skipped.sort_by(|a, b| a.path.cmp(&b.path));
    (found, skipped)
}

/// 一层里认了的一项：在这一层里的位置（是链接的就是链接本身）、名字、是链接的照它最终指到的真实位置。
type Entry = (PathBuf, String, Option<PathBuf>);

/// 真实的位置，换不成的照原样（还没建的目录）。
fn real(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests;
