//! 项目记忆（PM-1，2026-12-17）：照真的程序、假模型、临时的数据根走一遍。全局记忆里放一条；在项目甲（工作目录 `work`，根上
//! 有 `.git` 文件）里说一句，头一个请求里有全局的目录和甲的项目目录；往甲的项目记忆里放一条，再在项目乙（`other`，根上有 `.git`
//! 文件）里说一句：乙的请求里全局的那一块和甲的一字不差，项目那一块只有乙自己的（空的），没有甲的路径、甲的条目；再在甲里开一个
//! 新会话，甲的那一条在。工作目录、数据根都在这一次的临时目录里。

use std::path::{Path, PathBuf};

use crate::replies::says;
use crate::support::{Options, Served, Session, served};

const GLOBAL_LINE: &str = "- [全局](全局.md) — 每个项目都用得上的一条 😀";
const A_LINE: &str = "- [甲](甲.md) — 只在甲项目里的一条 😀";

/// 带着 `said` 那句话的头一个请求里那一句（连前面带的几块）。
fn said_with(server: &Served, said: &str) -> Option<String> {
    server.received().iter().find_map(|body| {
        let value: serde_json::Value = serde_json::from_slice(body).ok()?;
        value["messages"]
            .as_array()?
            .iter()
            .filter(|m| m["role"] == "user")
            .filter_map(|m| m["content"].as_str())
            .find(|c| c.ends_with(said))
            .map(str::to_owned)
    })
}

/// 说一句 `said`，等回答、等请求到了，交回那一句（连前面带的几块）。
fn say(session: &Session, server: &Served, said: &str) -> String {
    session.wait_for("❯", "输入框");
    session.type_text(said);
    session.press_enter();
    session.wait_for("在。", "回答");
    session.wait_until("请求到了", |_| said_with(server, said).is_some());
    said_with(server, said).expect("刚等到")
}

/// 那一句里的记忆的几块（`<memory folder=` 到 `</memory>\n`），照先后。
fn memory_blocks(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("<memory folder=\"") {
        let end =
            rest[at..].find("</memory>\n").expect("记忆那一块有结尾") + at + "</memory>\n".len();
        out.push(&rest[at..end]);
        rest = &rest[end..];
    }
    out
}

/// 一块的 `folder="…"`。
fn folder_of(block: &str) -> PathBuf {
    let start = block.find("folder=\"").expect("有 folder") + "folder=\"".len();
    let end = block[start..].find('"').expect("folder 有结尾") + start;
    PathBuf::from(&block[start..end])
}

fn real(path: &Path) -> String {
    std::fs::canonicalize(path)
        .expect("在")
        .to_string_lossy()
        .into_owned()
}

#[test]
fn each_project_sees_only_its_own_memory_and_the_same_global_one() {
    let server = served(vec![says(&["在。"]); 12]);
    let a = Session::start_with(
        &server.base_url,
        &[(".git", "gitdir: /nonexistent/litemiyu-tests\n")],
        &Options::default(),
    );
    let data = a.data().to_path_buf();
    let home = data.parent().expect("数据根在临时目录里").join("home");
    let global = crate::support::paths::Paths::under(&data)
        .data
        .join("memory");
    std::fs::create_dir_all(&global).expect("建得了全局记忆");
    std::fs::write(global.join("MEMORY.md"), format!("{GLOBAL_LINE}\n")).expect("写得进");
    let first = say(&a, &server, "甲一");
    let blocks = memory_blocks(&first);
    assert_eq!(blocks.len(), 2, "全局、项目各一块：{first}");
    assert_eq!(folder_of(blocks[0]), global, "{first}");
    assert!(blocks[0].contains(GLOBAL_LINE), "{first}");
    let work_a = real(&a.work());
    assert!(
        blocks[1].contains(&format!("project=\"{work_a}\"")),
        "{first}"
    );
    assert!(blocks[1].contains("(empty)"), "甲还没有项目记忆：{first}");
    // 往甲的项目记忆里放一条（文件夹照请求里写的建）。
    let folder_a = folder_of(blocks[1]);
    assert!(
        folder_a.starts_with(global.parent().unwrap().join("projects")),
        "{first}"
    );
    std::fs::create_dir_all(&folder_a).expect("建得了甲的项目记忆");
    std::fs::write(folder_a.join("MEMORY.md"), format!("{A_LINE}\n")).expect("写得进");

    let other = a
        .work()
        .parent()
        .expect("工作目录在临时目录里")
        .join("other");
    std::fs::create_dir_all(&other).expect("建得了乙");
    std::fs::write(other.join(".git"), "gitdir: /nonexistent/litemiyu-tests\n").expect("写得进");
    let b = Session::spawn_at(
        (data.clone(), home.clone(), other.clone()),
        &[],
        &Options::default(),
    );
    let second = say(&b, &server, "乙一");
    let blocks_b = memory_blocks(&second);
    assert_eq!(blocks_b.len(), 2, "{second}");
    assert_eq!(blocks_b[0], blocks[0], "全局的那一块两个项目一字不差");
    let work_b = real(&other);
    assert!(
        blocks_b[1].contains(&format!("project=\"{work_b}\"")),
        "{second}"
    );
    assert!(blocks_b[1].contains("(empty)"), "{second}");
    assert!(
        !second.contains(&work_a) && !second.contains(A_LINE) && folder_of(blocks_b[1]) != folder_a,
        "乙看不到甲的：{second}"
    );
    drop(b);

    let again = Session::spawn_at((data, home, a.work()), &[], &Options::default());
    let third = say(&again, &server, "甲二");
    let blocks = memory_blocks(&third);
    assert_eq!(blocks.len(), 2, "{third}");
    assert!(
        blocks[1].contains(A_LINE) && !third.contains(&work_b),
        "{third}"
    );
}
