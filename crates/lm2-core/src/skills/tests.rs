//! 找技能、列出来的那一块（旧程序 `lm-engine/src/skills/tests.rs` 里管这几样的，照新的零件写）。

use std::path::PathBuf;

use super::*;

/// 一个临时的数据目录（`target/lm2-test/` 下面，用完删掉）。
struct Root(PathBuf);

impl Root {
    fn new(name: &str) -> Root {
        let dir = PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/lm2-test"
        ))
        .join(format!("skills-{name}-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        Root(dir)
    }

    fn paths(&self) -> Paths {
        Paths::under(&self.0)
    }

    fn skill(&self, folder: &str, text: &str) {
        let dir = self.paths().skills().join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FILE), text).unwrap();
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

fn head(name: &str, description: &str) -> String {
    format!("---\nname: {name}\ndescription: {description}\n---\nbody\n")
}

#[test]
fn own_skills_come_first_and_win_a_name_the_shipped_one_also_has() {
    let root = Root::new("order");
    let paths = root.paths();
    write_shipped(&paths).unwrap();
    root.skill("notes", &head("notes", "Keeps notes."));
    root.skill("mine", &head("skill-creator", "My own writer."));
    root.skill("broken", "no head\n");
    std::fs::create_dir_all(paths.skills().join("empty")).unwrap();
    std::fs::create_dir_all(paths.skills().join(".hidden")).unwrap();
    let (found, skipped) = find(&paths);
    let names: Vec<(&str, bool)> = found
        .iter()
        .map(|s| (s.head.name.as_str(), s.shipped))
        .collect();
    assert_eq!(names, [("notes", false), ("skill-creator", false)]);
    let skipped: Vec<String> = skipped.iter().map(Skipped::name).collect();
    assert_eq!(skipped, ["broken", "skill-creator"], "读不成的、撞了名的");
}

#[test]
fn the_shipped_skill_names_the_real_skills_folder_and_is_written_once() {
    let root = Root::new("shipped");
    let paths = root.paths();
    std::fs::create_dir_all(paths.skills()).unwrap();
    write_shipped(&paths).unwrap();
    let file = shipped_dir(&paths).join("skill-creator").join(FILE);
    let text = std::fs::read_to_string(&file).unwrap();
    let real = std::fs::canonicalize(paths.skills()).unwrap();
    assert!(text.contains(&format!("`{}`", real.display())), "{text}");
    assert!(!text.contains("{skills}"));
    let before = std::fs::metadata(&file).unwrap().modified().unwrap();
    write_shipped(&paths).unwrap();
    assert_eq!(
        std::fs::metadata(&file).unwrap().modified().unwrap(),
        before,
        "一样的不重写"
    );
}

#[test]
fn the_listing_escapes_fields_and_leaves_out_manual_only_skills() {
    let root = Root::new("listing");
    let paths = root.paths();
    root.skill("a", &head("a", "\"Say <hi> & bye\""));
    root.skill(
        "b",
        "---\nname: b\ndescription: Manual.\ndisable-model-invocation: true\n---\n",
    );
    let (found, _) = find(&paths);
    let text = listing(&found).expect("有一个");
    let path = paths.skills().join("a").join(FILE);
    assert_eq!(
        text,
        format!(
            "Skills you can use, each with its instructions in the file:\n- a: Say \\u003chi\\u003e \\u0026 bye ({})",
            path.display()
        )
    );
    assert_eq!(listing(&found[1..]), None, "只许人点名用的不列");
}

#[test]
fn switches_turn_skills_off_and_links_into_litemiyu_folders_are_refused() {
    let root = Root::new("switch");
    let paths = root.paths();
    root.skill("a", &head("a", "A."));
    root.skill("b", &head("b", "B."));
    std::fs::create_dir_all(&paths.data).unwrap();
    std::os::unix::fs::symlink(&paths.data, paths.skills().join("data")).unwrap();
    std::os::unix::fs::symlink(root.0.join("gone"), paths.skills().join("dead")).unwrap();
    let doc =
        toml::parse("[features]\n\"skill-b\" = false\n\"skill-skill-creator\" = false\n").unwrap();
    let (on, skipped) = look(&paths, &doc);
    let names: Vec<&str> = on.iter().map(|s| s.head.name.as_str()).collect();
    assert_eq!(names, ["a"]);
    assert_eq!(skipped, ["data", "dead"]);
}

/// 自带的技能读好的开头和照原文读出来的一样（[`shipped_head`] 不跑 YAML）。
#[test]
fn the_shipped_head_matches_reading_the_text() {
    let (folder, raw) = SHIPPED[0];
    let written = raw.replace(SKILLS_DIR, "/somewhere/skills");
    assert_eq!(
        shipped_head(folder, &written),
        Some(head::read(folder, &written).expect("读得成"))
    );
    assert_eq!(
        shipped_head(folder, "---\nname: other\n---\n"),
        None,
        "开头改过的照常读"
    );
}

/// WS-2：`web` 不再自带，跟着安装装进人放技能的文件夹。以前的版本（WS-1）写在缓存目录里的那一份留着也不认：不列出来，也不和装进来
/// 的那一份撞名、报「已忽略」。缓存目录里别的不是自带的文件夹同样不认。
#[test]
fn a_skill_left_in_the_cache_by_an_older_version_is_not_listed() {
    let root = Root::new("stale");
    let paths = root.paths();
    let stale = shipped_dir(&paths).join("web");
    std::fs::create_dir_all(&stale).unwrap();
    std::fs::write(stale.join(FILE), head("web", "Old copy.")).unwrap();
    let other = shipped_dir(&paths).join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join(FILE), head("other", "Not shipped.")).unwrap();
    root.skill("web", &head("web", "Installed copy."));
    let (on, skipped) = look(&paths, &toml::parse("").unwrap());
    let names: Vec<(&str, bool)> = on
        .iter()
        .map(|s| (s.head.name.as_str(), s.shipped))
        .collect();
    assert_eq!(names, [("skill-creator", true), ("web", false)]);
    assert_eq!(on[1].head.description, "Installed copy.");
    assert!(skipped.is_empty(), "{skipped:?}");
}

/// WS-2b：随程序带的技能（程序旁边的 `skills/`）排在最后、算自带的；`{dir}` 没换过的不认；人在自己的技能文件夹里放了同名的，
/// 以人的为准，不报「已忽略」；随程序带的目录不在就当没有。
#[test]
fn skills_beside_the_program_come_last_and_yield_to_the_own_ones_quietly() {
    let root = Root::new("beside");
    let paths = root.paths();
    let beside = root.0.join("release/skills");
    let put = |folder: &str, text: &str| {
        std::fs::create_dir_all(beside.join(folder)).unwrap();
        std::fs::write(beside.join(folder).join(FILE), text).unwrap();
    };
    put("web", &head("web", "Search the web."));
    put(
        "raw",
        "---\nname: raw\ndescription: Not installed.\n---\nsh \"{dir}/x.sh\"\n",
    );
    let (found, skipped) = find_with(&paths, Some(beside.clone()));
    let names: Vec<(&str, bool)> = found
        .iter()
        .map(|s| (s.head.name.as_str(), s.shipped))
        .collect();
    assert_eq!(names, [("web", true)]);
    assert_eq!(found[0].file, beside.join("web").join(FILE));
    assert!(skipped.is_empty(), "{skipped:?}");
    root.skill("web", &head("web", "My own copy."));
    let (found, skipped) = find_with(&paths, Some(beside));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].head.description, "My own copy.");
    assert!(!found[0].shipped);
    assert!(skipped.is_empty(), "同名的以人的为准，不报：{skipped:?}");
    assert!(find_with(&paths, Some(root.0.join("gone"))).0.len() == 1);
}
