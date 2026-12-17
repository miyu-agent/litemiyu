//! 发给模型的请求和发行版 2026.11.2 一样（阶段 3 的 P10、P13、回答写一半断了、提前压缩；新写的，不是搬来的。帮手二十八拿同一个
//! 假模型、同样的按键和发行版逐字节比过，下面期望的字就是发行版发出去的；项目说明那一处 2026-11-28 起有意不同，见下）：
//!
//! - 技能列在系统提示里（人放的在前、自带的在后，照名字排）；会话头一句话时定下，以后加了技能，系统提示照旧，下一句前面交一份新的
//!   完整列表（`ask -c` 另起的进程也是）。
//! - 项目说明（`AGENTS.md`、`CLAUDE.md`）：发行版自动带，2026-11-28 项目主人定去掉这个功能。仓库根、工作目录、子目录里有这几份
//!   文件的，头一句前面、改了以后的下一句前面、读了子目录里的文件以后的工具结果里都不带（有意和发行版不同）。
//! - 回答写到一半连接断了：留下的那一截，接一句 `<reply-cut>` 再请求；写到输出上限、截掉了调用的接一句 `<output-limit>`。
//! - 自动压缩提前在后台压好一份：到线的那一次主请求照发、带 `max_tokens`，下一次到线换上压好的那一份，压完的头一次请求在那一句
//!   前面补环境、会话编号、模型那几行。

use lm2_testkit::{Piece, Reply};

use crate::cli::{Home, Input, serve, stream};
use crate::replies::{calls, says};
use crate::support::{Session, served};
use crate::tool_guide::GUIDE;

/// 一次请求的系统提示（没有 system 那一条的是 `None`，SY-3：提示词是空的不发）和别的消息：(角色, 内容)。
fn messages(body: &str) -> (Option<String>, Vec<(String, String)>) {
    let json: serde_json::Value = serde_json::from_str(body).expect("请求体是 JSON");
    let all = json["messages"].as_array().expect("有消息");
    let system = all
        .iter()
        .find(|m| m["role"] == "system")
        .map(|m| m["content"].as_str().unwrap_or_default().to_owned());
    let rest = all
        .iter()
        .filter(|m| m["role"] != "system")
        .map(|m| {
            (
                m["role"].as_str().unwrap_or_default().to_owned(),
                m["content"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    (system, rest)
}

fn put(path: &std::path::Path, text: &str) {
    std::fs::create_dir_all(path.parent().expect("有上一层")).expect("建得了");
    std::fs::write(path, text).expect("写得进");
}

/// 记忆的目录那一块（`resources/core/memory/index.txt`，照发行版拼）。
fn memory_block(folder: &std::path::Path, index: &str) -> String {
    include_str!("../../../../resources/core/memory/index.txt")
        .replace("{folder}", &folder.display().to_string())
        .replace("{index}", index)
}

/// 工作目录 `work` 的项目记忆那一块（`resources/core/memory/project.txt`，PM-1），目录是空的。
fn project_block(data: &std::path::Path, work: &std::path::Path) -> String {
    let (root, folder) = lm2_core::project::memory_folder(data, work);
    include_str!("../../../../resources/core/memory/project.txt")
        .replace("{folder}", &folder.display().to_string())
        .replace("{root}", &root.display().to_string())
        .replace("{index}", "(empty)")
}

const SKILL_CREATOR: &str = "- skill-creator: Write a new LiteMiyu skill or change one.";

#[test]
fn skills_and_memory_reach_the_model_like_the_release_and_project_docs_do_not() {
    let server = serve(vec![stream(says(&["好"])), stream(says(&["又好"]))]);
    let home = Home::new(Some(&server.base_url));
    let root = home.data.parent().expect("有上一层").to_path_buf();
    put(&root.join("AGENTS.md"), "Root rules.\n");
    put(&home.work.join("CLAUDE.md"), "Work rules.\n");
    put(
        &home.data.join("data/memory/MEMORY.md"),
        "- [A](a.md) — a\n",
    );
    let skills = home.data.join("config/skills");
    put(
        &skills.join("notes/SKILL.md"),
        "---\nname: notes\ndescription: Keeps short notes in a file.\n---\nbody\n",
    );
    assert_eq!(home.run(&["ask", "你好"], Input::Null).code, Some(0));
    put(&home.work.join("AGENTS.md"), "New rules.\n");
    put(
        &skills.join("extra/SKILL.md"),
        "---\nname: extra\ndescription: Extra one.\n---\nx\n",
    );
    put(
        &home.data.join("data/memory/MEMORY.md"),
        "- [B](b.md) — changed\n",
    );
    let out = home.run(&["ask", "-c", "再说"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let talks = server.talks();
    let (system, first) = messages(&talks[0]);
    let cache = home.data.join("cache/skills/skill-creator/SKILL.md");
    let notes = skills.join("notes/SKILL.md");
    // 出厂不带提示词（2026-11-27 项目主人定去掉原来那一句），不发 system 那一条（SY-3；SY-1：技能列表、本机、版本在头一句前面）。
    assert_eq!(system, None);
    let listing = format!(
        "Skills you can use, each with its instructions in the file:\n- notes: Keeps short notes in a file. ({})\n{SKILL_CREATOR} ({})\n",
        notes.display(),
        cache.display()
    );
    // 项目说明不带（发行版在环境说明后面、记忆前面带着仓库根的 `AGENTS.md`、工作目录的 `CLAUDE.md`）。技能列表接在记忆后面；
    // 环境说明和记忆之间是工具使用教学（EG-1）。
    let memory = memory_block(&home.data.join("data/memory"), "- [A](a.md) — a")
        + &project_block(&home.data.join("data"), &home.work);
    assert!(
        first[0].1.starts_with("The local machine runs ")
            && first[0].1.ends_with(&format!(
                "effort=\"default\"/>\n{GUIDE}{memory}{listing}你好"
            )),
        "{}",
        first[0].1
    );
    assert!(!first[0].1.contains("rules."));
    // 第二次：系统提示照旧；技能列表交新的；记忆的目录不再带；改过的 `AGENTS.md` 也不带。
    let (system2, second) = messages(&talks[1]);
    assert_eq!(system2, system);
    let changed = format!(
        "<skills-changed>\nSkills you can use, each with its instructions in the file:\n- extra: Extra one. ({e})\n- notes: Keeps short notes in a file. ({n})\n{SKILL_CREATOR} ({c})\n</skills-changed>\n再说",
        e = skills.join("extra/SKILL.md").display(),
        n = notes.display(),
        c = cache.display()
    );
    let last = &second.last().expect("有").1;
    assert!(last.ends_with(&changed), "{last}");
    assert!(
        !last.contains("<memory ") && !last.contains("rules."),
        "{last}"
    );
    let _ = root;
}

#[test]
fn project_docs_of_subfolders_no_longer_follow_the_tool_result() {
    let server = serve(vec![
        stream(calls("view", r#"{"path":"sub/deep/a.txt"}"#)),
        stream(calls("view", r#"{"path":"sub/deep/a.txt"}"#)),
        stream(says(&["好"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    put(&home.work.join("sub/AGENTS.md"), "Sub rules.\n");
    put(&home.work.join("sub/deep/CLAUDE.md"), "Deep rules.\n");
    put(&home.work.join("sub/deep/a.txt"), "hello\n");
    assert_eq!(home.run(&["ask", "读一下"], Input::Null).code, Some(0));
    let (_, third) = messages(&server.talks()[2]);
    let tools: Vec<&str> = third
        .iter()
        .filter(|(r, _)| r == "tool")
        .map(|(_, c)| c.as_str())
        .collect();
    // 发行版头一次的结果后面接着那两层的项目说明（2026-11-28 起不接）。
    assert_eq!(tools, ["1\thello\n", "1\thello\n"]);
}

/// 审计 LM-35（2026-11-28）：以前回合开始、文件工具碰到子目录时会整份读 `AGENTS.md`、`CLAUDE.md`，指向 `/dev/zero` 的吃爆内存，
/// 指向没人写的 FIFO 的卡死会话线程。去掉自动注入以后程序再不读它们：放一个指向 `/dev/zero` 的、一个 FIFO，说一句、让假模型读一次
/// 子目录里的文件，照常结束，请求里没有它们。
#[cfg(unix)]
#[test]
fn agents_md_pointing_at_dev_zero_or_a_fifo_is_never_read() {
    let server = serve(vec![
        stream(calls("view", r#"{"path":"sub/a.txt"}"#)),
        stream(says(&["好"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    put(&home.work.join("sub/a.txt"), "hello\n");
    std::os::unix::fs::symlink("/dev/zero", home.work.join("AGENTS.md")).expect("建得了链接");
    std::os::unix::fs::symlink("/dev/zero", home.work.join("sub/AGENTS.md")).expect("建得了链接");
    let fifo = home.work.join("CLAUDE.md");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("有 mkfifo");
    assert!(made.success());
    let out = home.run(&["ask", "读一下"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let talks = server.talks();
    assert_eq!(talks.len(), 2);
    for talk in &talks {
        assert!(
            !talk.contains("\\u0000") && !talk.contains("project-instructions"),
            "{talk}"
        );
    }
}

/// 回答的流在半段 JSON 上断了。
fn cut(first: &str) -> Reply {
    let body = says(&[first, "没写完"]);
    let at = body.find("没写完").expect("有") - 40;
    Reply::stream(vec![Piece::Bytes(body.as_bytes()[..at].to_vec())])
}

#[test]
fn a_reply_cut_off_halfway_is_continued_after_a_reply_cut_line() {
    let server = serve(vec![cut("写到一半"), stream(says(&["接着写完"]))]);
    let home = Home::new(Some(&server.base_url));
    let out = home.run(&["ask", "写长的"], Input::Null);
    assert_eq!(
        (out.code, out.stdout.as_str()),
        (Some(0), "写到一半接着写完\n")
    );
    let (_, second) = messages(&server.talks()[1]);
    assert_eq!(second[1], ("assistant".to_owned(), "写到一半".to_owned()));
    assert_eq!(
        second[2].1,
        include_str!("../../../../resources/core/facts/reply-cut.txt")
    );
}

#[test]
fn a_reply_that_hits_the_output_limit_runs_none_of_its_calls() {
    let limited = calls(
        "shell",
        r#"{"command":"echo ran > ran.txt","description":"Run"}"#,
    )
    .replace(
        "\"finish_reason\":\"tool_calls\"",
        "\"finish_reason\":\"length\"",
    );
    let server = serve(vec![stream(limited), stream(says(&["拆小了"]))]);
    let home = Home::new(Some(&server.base_url));
    let out = home.run(&["ask", "跑一下"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(!home.work.join("ran.txt").exists(), "调用一个都不派");
    let (_, second) = messages(&server.talks()[1]);
    // 回答里只有调用、没写字：不留回答，那一句和你说的话并成一条（同发行版）。
    let last = &second.last().expect("有").1;
    let limit = include_str!("../../../../resources/core/facts/output-limit.txt");
    assert!(last.ends_with(&format!("跑一下\n{limit}")), "{last}");
}

#[test]
fn compaction_is_prepared_in_the_background_and_swapped_in_at_the_line() {
    let server = served((0..8).map(|_| says(&["好"])).collect());
    let config = format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 40000\n\n[models]\nchat = \"fake/m1\"\n",
        server.base_url
    );
    let session = Session::launch(Some(&config), &[], &[]);
    session.wait_for("❯", "输入框");
    let mains = || -> Vec<String> {
        server
            .received()
            .into_iter()
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .filter(|b| !b.contains("Write a detailed summary of the conversation above"))
            .collect()
    };
    // 一轮一轮地说：每一轮答完（时间线上多一个 ▣）再说下一句，免得成了插话。
    let finished =
        |n: usize| move |s: &Session| s.screen().matches(crate::support::DONE).count() >= n;
    for (n, (said, long)) in [("头一句", 'y'), ("第二句", 'z')].into_iter().enumerate() {
        session.type_text(said);
        session.paste(&long.to_string().repeat(60_000));
        session.press_enter();
        session.wait_until("这一轮答完", finished(n + 1));
    }
    for (n, said) in ["第三句", "第四句"].into_iter().enumerate() {
        session.type_text(said);
        session.press_enter();
        session.wait_until("这一轮答完", finished(n + 3));
    }
    let all: Vec<String> = server
        .received()
        .into_iter()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .collect();
    let summaries = all.len() - mains().len();
    assert_eq!(summaries, 2, "到线前在后台起压两回，到线时不再当场压");
    let mains = mains();
    let capped = |b: &str| {
        serde_json::from_str::<serde_json::Value>(b).expect("JSON")["max_tokens"].is_u64()
    };
    assert!(
        capped(&mains[1]) && capped(&mains[2]),
        "到线照发的两次带输出上限"
    );
    assert!(!capped(&mains[3]), "换上以后放得下");
    let (_, fourth) = messages(&mains[3]);
    assert!(
        fourth[0].1.starts_with("<conversation-checkpoint>\n"),
        "{fourth:?}"
    );
    let last = &fourth.last().expect("有").1;
    // SY-1：压完补的那几行还有本机、版本两行（在前）和技能列表（在后，原来在系统提示里，压缩拿不走）；EG-1 起模型那一行后面
    // 还有工具使用教学（压缩拿走了的补回来）。
    assert!(
        last.starts_with("The local machine runs ")
            && last.contains(".\n<env ")
            && last.contains(&format!("<model provider=\"fake\" name=\"m1\" effort=\"default\"/>\n{GUIDE}Skills you can use, each with its instructions in the file:\n"))
            && last.ends_with(")\n第四句"),
        "压完的头一次请求补那几行：{last}"
    );
}
