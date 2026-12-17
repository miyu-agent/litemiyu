//! 项目记忆（PM-1）：会话头一句里全局的目录后面接这个项目的目录；项目的没有条目也写明路径和范围；记忆关着的两处都不给；
//! 项目乙的会话里没有项目甲的条目。

use std::path::PathBuf;

use super::{Identity, facts};
use crate::presets::{Chosen, MEMORY, Pin};
use crate::setup::Paths;
use crate::store;

/// 测试的临时目录：`target/lm2-test/facts-project/<名>`（真实路径），里面放数据根 `home`、项目 `甲😀`、`乙`（根上各有 `.git`）。
struct Place {
    root: PathBuf,
    paths: Paths,
}

impl Place {
    fn new(name: &str) -> Place {
        let root = PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/lm2-test/facts-project"
        ))
        .join(name);
        let _ = std::fs::remove_dir_all(&root);
        for project in ["甲😀", "乙"] {
            std::fs::create_dir_all(root.join(project).join(".git")).unwrap();
        }
        let root = std::fs::canonicalize(root).unwrap();
        let paths = Paths::under(&root.join("home"));
        Place { root, paths }
    }

    fn project(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn global(&self, index: &str) {
        let folder = self.paths.data.join("memory");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("MEMORY.md"), index).unwrap();
    }

    fn local(&self, project: &str, index: &str) -> PathBuf {
        let (_, folder) = crate::project::memory_folder(&self.paths.data, &self.project(project));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("MEMORY.md"), index).unwrap();
        folder
    }

    /// 在项目 `project` 里开一个新会话（预设 `preset`），交回头一句前面带的那几块。
    fn first(&self, project: &str, session: &str, preset: &Chosen) -> String {
        let cwd = self.project(project);
        let s = store::create(&self.paths.data, session, &cwd, "p/m").expect("建得了");
        let who = Identity {
            cwd: &cwd,
            session,
            provider: "p",
            model: "m",
            effort: None,
            paths: &self.paths,
            model_after: false,
            preset,
            venue: None,
            mcp: None,
        };
        facts(s.log(), &who).expect("头一句")
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// 那一句里记忆的几块（`<memory folder=` 到 `</memory>\n`），照先后。
fn memory_blocks(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("<memory folder=\"") {
        let end = rest[at..].find("</memory>\n").unwrap() + at + "</memory>\n".len();
        out.push(&rest[at..end]);
        rest = &rest[end..];
    }
    out
}

#[test]
fn both_indexes_follow_each_other_with_their_paths_and_scopes() {
    let place = Place::new("both");
    place.global("- [全局](g.md) — 全局的一条 😀\n");
    let folder = place.local("甲😀", "- [甲](a.md) — 甲的一条 😀\n");
    let first = place.first("甲😀", "s1", &Chosen::Full);
    let blocks = memory_blocks(&first);
    assert_eq!(blocks.len(), 2, "{first}");
    let global = place.paths.data.join("memory");
    assert!(
        blocks[0].starts_with(&format!(
            "<memory folder=\"{}\" scope=\"all projects\">\n",
            global.display()
        )) && blocks[0].contains("\n- [全局](g.md) — 全局的一条 😀\n</memory>\n"),
        "{first}"
    );
    let root = place.project("甲😀");
    assert!(
        blocks[1].starts_with(&format!(
            "<memory folder=\"{}\" project=\"{}\">\n",
            folder.display(),
            root.display()
        )) && blocks[1].ends_with("MEMORY.md:\n- [甲](a.md) — 甲的一条 😀\n</memory>\n"),
        "{first}"
    );
    assert!(
        first.contains(&format!("{}{}", blocks[0], blocks[1])),
        "两块挨着：{first}"
    );
}

#[test]
fn an_empty_project_still_gets_its_path_and_scope() {
    let place = Place::new("empty");
    let first = place.first("乙", "s1", &Chosen::Full);
    let blocks = memory_blocks(&first);
    assert_eq!(blocks.len(), 2, "{first}");
    let (root, folder) = crate::project::memory_folder(&place.paths.data, &place.project("乙"));
    assert_eq!(root, place.project("乙"));
    assert!(
        blocks[1].starts_with(&format!("<memory folder=\"{}\"", folder.display()))
            && blocks[1].ends_with("MEMORY.md:\n(empty)\n</memory>\n"),
        "{first}"
    );
    assert!(!folder.exists(), "给模型看的时候不建文件夹");
}

#[test]
fn with_memory_off_neither_index_is_given() {
    let place = Place::new("off");
    place.global("- [全局](g.md) — 全局的一条\n");
    place.local("甲😀", "- [甲](a.md) — 甲的一条\n");
    let off = Chosen::Custom(Pin {
        name: "x".into(),
        unlisted: true,
        features: [(MEMORY.to_owned(), false)].into_iter().collect(),
    });
    let first = place.first("甲😀", "s1", &off);
    assert!(
        !first.contains("<memory ") && !first.contains("全局的一条") && !first.contains("甲的一条"),
        "{first}"
    );
}

#[test]
fn project_b_does_not_see_project_a() {
    let place = Place::new("apart");
    place.global("- [全局](g.md) — 全局的一条\n");
    let folder_a = place.local("甲😀", "- [甲](a.md) — 甲的一条\n");
    let a = place.first("甲😀", "s1", &Chosen::Full);
    let b = place.first("乙", "s2", &Chosen::Full);
    let (blocks_a, blocks_b) = (memory_blocks(&a), memory_blocks(&b));
    assert_eq!(blocks_a[0], blocks_b[0], "全局的那一块一字不差");
    assert!(
        !b.contains("甲的一条")
            && !b.contains(&*folder_a.to_string_lossy())
            && !b.contains(&*place.project("甲😀").to_string_lossy()),
        "{b}"
    );
    assert!(blocks_b[1].contains(&format!("project=\"{}\"", place.project("乙").display())));
}
