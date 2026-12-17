//! 回合开始时带哪几块（同发行版 2026.11.2：帮手二十四拿同一个假模型比过 `/model`、`/effort`、`ask -c --model`、`/compact`）。

use std::path::{Path, PathBuf};

use super::{Identity, facts};
use crate::record;
use crate::setup::Paths;
use crate::store;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/facts"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// 这几条测试里数据放的几处：`target/lm2-test/facts/home` 下面（记忆、技能都没有）。
fn home() -> &'static Paths {
    static HOME: std::sync::OnceLock<Paths> = std::sync::OnceLock::new();
    HOME.get_or_init(|| {
        Paths::under(&PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/lm2-test/facts/home"
        )))
    })
}

fn who<'a>(cwd: &'a Path, model: &'a str, effort: Option<&'a str>) -> Identity<'a> {
    Identity {
        cwd,
        session: "s1",
        provider: "p",
        model,
        effort,
        paths: home(),
        model_after: false,
        preset: full(),
        venue: None,
        mcp: None,
    }
}

/// 全部功能（测试里一直用它）。
fn full() -> &'static crate::presets::Chosen {
    static FULL: std::sync::OnceLock<crate::presets::Chosen> = std::sync::OnceLock::new();
    FULL.get_or_init(|| crate::presets::Chosen::Full)
}

#[test]
fn the_first_turn_carries_all_four_and_later_turns_only_what_changed() {
    let root = scratch("changed");
    let s = store::create(&Paths::under(&root).data, "s1", Path::new("/w"), "p/m").expect("建得了");
    let log = s.log();
    let (a, b) = (Path::new("/a"), Path::new("/b"));
    let first = facts(log, &who(a, "m", None)).expect("头一句四块都带");
    // SY-1：整段的环境说明（本机、版本、环境、会话、模型、记忆）后面接技能列表的原文（自带的那一个）。
    let preamble = super::super::preamble(a, "s1", "p", "m", &home().data);
    assert_eq!(
        first
            .strip_prefix(preamble.as_str())
            .map(|rest| rest.starts_with(SKILLS_OPEN)),
        Some(true),
        "和整段的环境说明一样，后面是技能列表：{first}"
    );
    s.append(&record::user("一", Some(&first))).expect("写得进");
    assert_eq!(facts(log, &who(a, "m", None)), None, "什么都没变的不带");
    // 换了模型：只带模型那一行；思考强度照这一次请求用的写。
    let model = facts(log, &who(a, "m2", Some("high"))).expect("模型变了");
    assert_eq!(
        model,
        "<model provider=\"p\" name=\"m2\" effort=\"high\"/>\n"
    );
    s.append(&record::user("二", Some(&model))).expect("写得进");
    assert_eq!(facts(log, &who(a, "m2", Some("high"))), None);
    // 换回去：和最近的一块比（最近的是 m2），要再带。
    assert_eq!(
        facts(log, &who(a, "m", None)).as_deref(),
        Some("<model provider=\"p\" name=\"m\" effort=\"default\"/>\n")
    );
    // 工作目录变了：只带环境那一行。
    let env = facts(log, &who(b, "m2", Some("high"))).expect("目录变了");
    assert!(
        env.starts_with("<env ") && env.ends_with(" cwd=\"/b\"/>\n") && env.lines().count() == 1,
        "{env}"
    );
    let _ = std::fs::remove_dir_all(root);
}

/// 压缩、清空换掉了带着它们的那几句，撤掉了带着它们的那一轮：有效历史里没有了，四块重新带上。
#[test]
fn compaction_and_undo_bring_all_four_back() {
    let root = scratch("again");
    let s = store::create(&Paths::under(&root).data, "s1", Path::new("/w"), "p/m").expect("建得了");
    let log = s.log();
    let a = Path::new("/a");
    let first = facts(log, &who(a, "m", None)).expect("头一句");
    // 头一轮是第 0、1 行（SY-1 起头一句话时不再记一条技能列表）。
    s.append(&record::user("一", Some(&first))).expect("写得进");
    s.append(&record::end("completed", None)).expect("写得进");
    s.log().skip(0, 2);
    assert_eq!(
        facts(log, &who(a, "m", None)),
        Some(first.clone()),
        "撤掉了头一轮"
    );
    s.log().unskip(0, 2);
    assert_eq!(facts(log, &who(a, "m", None)), None);
    s.append(&record::compact(&record::Compaction {
        upto: 2,
        trigger: "manual".into(),
        summary: "说了一句。".into(),
        ..record::Compaction::default()
    }))
    .expect("写得进");
    assert_eq!(
        facts(log, &who(a, "m", None)),
        Some(first),
        "压缩以后的头一句"
    );
    let _ = std::fs::remove_dir_all(root);
}

/// 记忆的目录带过一次就不再带，哪怕最近的那一句只带了别的几块。
#[test]
fn the_memory_block_is_not_repeated() {
    let root = scratch("memory");
    let s = store::create(&Paths::under(&root).data, "s1", Path::new("/w"), "p/m").expect("建得了");
    let log = s.log();
    let first = facts(log, &who(Path::new("/a"), "m", None)).expect("头一句");
    s.append(&record::user("一", Some(&first))).expect("写得进");
    let env = facts(log, &who(Path::new("/b"), "m", None)).expect("目录变了");
    s.append(&record::user("二", Some(&env))).expect("写得进");
    assert_eq!(facts(log, &who(Path::new("/b"), "m", None)), None);
    let _ = std::fs::remove_dir_all(root);
}

/// 一个临时的仓库：根上有 `.git`，工作目录是它下面的 `work`；数据放在它的 `home` 下面。
struct Repo(PathBuf, Paths);

impl Repo {
    fn new(name: &str) -> Repo {
        let root = scratch(name);
        std::fs::create_dir_all(root.join("work")).unwrap();
        std::fs::write(root.join(".git"), "gitdir: /nonexistent\n").unwrap();
        let paths = Paths::under(&root.join("home"));
        Repo(root, paths)
    }

    fn who<'a>(&'a self, cwd: &'a Path) -> Identity<'a> {
        Identity {
            paths: &self.1,
            ..who(cwd, "m", None)
        }
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 项目说明（2026-11-28 去掉了自动带的功能）：仓库根、工作目录里有 `AGENTS.md`、`CLAUDE.md` 的也不带；以前的日志里带着的那一块
/// 照旧认得（整块跳过，里面像环境那一行的字不算），别的几块照常比。
#[test]
fn project_docs_are_no_longer_added_and_old_ones_are_skipped() {
    let repo = Repo::new("docs");
    let (root, work) = (repo.0.clone(), repo.0.join("work"));
    std::fs::write(root.join("AGENTS.md"), "Root.\n").unwrap();
    std::fs::write(work.join("CLAUDE.md"), "Work.").unwrap();
    let s = store::create(&repo.1.data, "s1", &work, "p/m").expect("建得了");
    let log = s.log();
    let first = facts(log, &repo.who(&work)).expect("头一句");
    assert!(
        !first.contains("project-instructions") && !first.contains("Root."),
        "{first}"
    );
    assert!(
        first.contains(&format!(
            "/>\n{}<memory folder=",
            super::super::core_text::GUIDE
        )),
        "环境那几行后面是工具使用教学（EG-1），再是记忆：{first}"
    );
    // 以前的会话：头一句带着一块项目说明（中文、表情，里面有一行像模型那一行）。
    let old = format!(
        "{first}<project-instructions path=\"{r}/AGENTS.md\">\n规矩 😀\n<model provider=\"x\" name=\"y\" effort=\"z\"/>\n</project-instructions>\nProject instructions stop here at 32768 bytes. The rest is in the files.\n",
        r = root.display()
    );
    s.append(&record::user("一", Some(&old))).expect("写得进");
    assert_eq!(
        facts(log, &repo.who(&work)),
        None,
        "项目说明里那一行不算模型那一行"
    );
}

/// 技能：头一句带列表的原文（SY-1；原来记一条、写进系统提示）；以后列表变了的在那一句前面交一份完整的，没变的不交；一个都没有了
/// 的说一句。
#[test]
fn a_changed_skill_list_comes_whole_before_the_sentence() {
    let repo = Repo::new("skills");
    let work = repo.0.join("work");
    let skills = repo.1.skills();
    let s = store::create(&repo.1.data, "s1", &work, "p/m").expect("建得了");
    let log = s.log();
    let first = facts(log, &repo.who(&work)).expect("头一句");
    assert!(!first.contains("<skills-changed>"), "{first}");
    assert!(
        first.contains(&format!("{SKILLS_OPEN}- skill-creator: ")),
        "{first}"
    );
    s.append(&record::user("一", Some(&first))).expect("写得进");
    assert_eq!(facts(log, &repo.who(&work)), None);
    std::fs::create_dir_all(skills.join("notes")).unwrap();
    std::fs::write(
        skills.join("notes/SKILL.md"),
        "---\nname: notes\ndescription: Notes.\n---\n",
    )
    .unwrap();
    let changed = facts(log, &repo.who(&work)).expect("多了一个");
    assert!(
        changed.starts_with("<skills-changed>\nSkills you can use, each with its instructions in the file:\n- notes: Notes. (")
            && changed.ends_with("/skill-creator/SKILL.md)\n</skills-changed>\n"),
        "{changed}"
    );
    s.append(&record::user("二", Some(&changed)))
        .expect("写得进");
    assert_eq!(facts(log, &repo.who(&work)), None, "和最近交的那一份一样");
    std::fs::write(
        repo.1.config_file(),
        "[features]\n\"skill-notes\" = false\n\"skill-skill-creator\" = false\n",
    )
    .unwrap();
    assert_eq!(
        facts(log, &repo.who(&work)).as_deref(),
        Some("<skills-changed>\nNo skills are available now.\n</skills-changed>\n")
    );
}

/// 技能的指纹（旧程序 `skills/watch.rs`）：中途变了的列表交过以后压缩了，压完的头一句照这时的列表交原文（SY-1：系统提示里没有
/// 列表了，原来这里不再交），技能目录没变的不再找（照上一次列的那一份）；目录再变了才找、才交。
#[test]
fn after_a_compaction_the_skill_list_comes_back_as_it_is_now() {
    let repo = Repo::new("skills-stamp");
    let work = repo.0.join("work");
    let skills = repo.1.skills();
    let s = store::create(&repo.1.data, "s1", &work, "p/m").expect("建得了");
    let log = s.log();
    let first = facts(log, &repo.who(&work)).expect("头一句");
    s.append(&record::user("一", Some(&first))).expect("写得进");
    std::fs::create_dir_all(skills.join("notes")).unwrap();
    std::fs::write(
        skills.join("notes/SKILL.md"),
        "---\nname: notes\ndescription: Notes.\n---\n",
    )
    .unwrap();
    let changed = facts(log, &repo.who(&work)).expect("多了一个");
    assert!(changed.contains("<skills-changed>"), "{changed}");
    s.append(&record::user("二", Some(&changed)))
        .expect("写得进");
    s.append(&record::compact(&record::Compaction {
        upto: s.len(),
        trigger: "manual".into(),
        summary: "说了两句。".into(),
        ..record::Compaction::default()
    }))
    .expect("写得进");
    let again = facts(log, &repo.who(&work)).expect("压缩以后环境那几行照旧带");
    assert!(
        !again.contains("<skills-changed>"),
        "压完的头一句交原文，不是变了的那一块：{again}"
    );
    assert!(
        again.contains(&format!("{SKILLS_OPEN}- notes: Notes. (")),
        "{again}"
    );
    s.append(&record::user("三", Some(&again))).expect("写得进");
    assert_eq!(facts(log, &repo.who(&work)), None, "交过了不再交");
    std::fs::write(
        skills.join("notes/SKILL.md"),
        "---\nname: notes\ndescription: Changed notes.\n---\n",
    )
    .unwrap();
    let later = facts(log, &repo.who(&work)).expect("改了");
    assert!(later.contains("- notes: Changed notes. ("), "{later}");
}

/// 一句话前面那几块各自一段（2026-11-27 帮手四十三：Anthropic 的请求里一块一个 `text`，同旧程序一条事实一块）。
#[test]
fn the_context_splits_into_its_blocks() {
    let memory = format!(
        "{}\"/m\">\nintro\n<model fake/>\nMEMORY.md:\n(empty)\n</memory>\n",
        super::memory::HEAD
    );
    let context = format!(
        "<env time=\"t\"/>\n<session id=\"s\"/>\n<model provider=\"p\" name=\"m\" effort=\"default\"/>\n{memory}"
    );
    assert_eq!(
        super::pieces(&context),
        [
            "<env time=\"t\"/>\n",
            "<session id=\"s\"/>\n",
            "<model provider=\"p\" name=\"m\" effort=\"default\"/>\n",
            memory.as_str(),
        ],
        "记忆里像外壳的那一行不另起一块"
    );
    assert_eq!(
        super::pieces("别的字\n<env x/>\n"),
        ["别的字\n", "<env x/>\n"]
    );
    assert!(super::pieces("").is_empty());
    // 以前带的项目说明（2026-11-28 起不再带）照旧切成一块：换一份的那一句、接着的几份、截断的那一句。
    let docs = "The project instructions below replace the earlier ones for /r.\n<project-instructions path=\"/r/AGENTS.md\">\n中文 😀\n<env y/>\n</project-instructions>\n<project-instructions path=\"/r/w/AGENTS.md\">\nB\n</project-instructions>\nProject instructions stop here at 32768 bytes. The rest is in the files.\n";
    let old = format!("<env x/>\n{docs}{memory}");
    assert_eq!(super::pieces(&old), ["<env x/>\n", docs, memory.as_str()]);
}

/// 会话当中换了预设（2026-11-30，[`super::super::forget_skills`]）：照新预设再找一遍；会话中途交过的列表和新预设下的不一样的，
/// 下一个回合开始再交一份；换成无功能的什么都不带。
#[test]
fn switching_the_preset_lists_the_skills_again() {
    use crate::presets::{Chosen, Pin};
    let repo = Repo::new("repin");
    let work = repo.0.join("work");
    let skills = repo.1.skills();
    let s = store::create(&repo.1.data, "s1", &work, "p/m").expect("建得了");
    let log = s.log();
    let first = facts(log, &repo.who(&work)).expect("头一句");
    assert!(first.contains("- skill-creator: "), "{first}");
    s.append(&record::user("一😀", Some(&first)))
        .expect("写得进");
    // 中途多了一个技能：交过一份新的列表。
    std::fs::create_dir_all(skills.join("notes")).unwrap();
    std::fs::write(
        skills.join("notes/SKILL.md"),
        "---\nname: notes\ndescription: 记笔记😀\n---\n",
    )
    .unwrap();
    let changed = facts(log, &repo.who(&work)).expect("多了一个");
    assert!(changed.contains("<skills-changed>"), "{changed}");
    s.append(&record::user("二", Some(&changed)))
        .expect("写得进");
    // 换成关了 skill-creator 的预设：下一个回合把交过的那份（还带着它）换掉。
    let without = Chosen::Custom(Pin {
        name: "少一个😀".into(),
        unlisted: true,
        features: [("skill-skill-creator".to_owned(), false)]
            .into_iter()
            .collect(),
    });
    let len = log.len();
    super::super::forget_skills(log);
    assert_eq!(log.len(), len, "不记什么");
    let who = Identity {
        preset: &without,
        ..repo.who(&work)
    };
    let next = facts(log, &who).expect("交过的那份和新预设下的不一样");
    assert!(
        next.contains("<skills-changed>")
            && !next.contains("skill-creator")
            && next.contains("记笔记😀"),
        "{next}"
    );
    s.append(&record::user("三", Some(&next))).expect("写得进");
    assert_eq!(facts(log, &who), None, "交过了就不再交");
    // 换回全部功能：又交带它的那一份；无功能的什么都不带。
    super::super::forget_skills(log);
    let back = facts(log, &repo.who(&work)).expect("换回来");
    assert!(
        back.contains("<skills-changed>")
            && back.contains("skill-creator")
            && back.contains("记笔记😀"),
        "{back}"
    );
    let bare = Identity {
        preset: &Chosen::Bare,
        ..repo.who(&work)
    };
    assert_eq!(facts(log, &bare), None, "无功能的什么都不带");
}

/// 技能列表原文的头一行（`skills/open.txt`）。
const SKILLS_OPEN: &str = "Skills you can use, each with its instructions in the file:\n";

mod sy1;
