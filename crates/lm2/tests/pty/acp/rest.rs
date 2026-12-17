//! 闲着的会话歇下、要用时照日志叫起来（LM-24，2026-11-28 帮手八十九）：编辑器开了几十个对话不关，线程、描述符不跟着涨；歇下的
//! 那个再说一句照常答，发给模型的请求和一直醒着的会话逐字节一样（会话编号换成同一个记号再比）。

// 整个文件只在 Linux 上有测试（照 `/proc` 数、`/proc/self/exe` 跳板）：别的系统上不编，不然帮手函数、导入在 clippy 里算没用到。
#![cfg(target_os = "linux")]

use serde_json::json;

use super::{Editor, prompt};
use crate::cli::{Home, serve, stream};
use crate::replies::says;

/// `/proc/<号>/task` 里有几条线程、`/proc/<号>/fd` 里有几个描述符。
fn counts(pid: u32) -> (usize, usize) {
    let n = |dir: &str| std::fs::read_dir(format!("/proc/{pid}/{dir}")).map_or(0, Iterator::count);
    (n("task"), n("fd"))
}

#[cfg(target_os = "linux")]
#[test]
fn idle_sessions_rest_and_wake_from_their_log() {
    let extra = 40;
    let server = serve(
        (0..4)
            .map(|_| stream(says(&["好的🙂，记下了。"])))
            .collect(),
    );
    let home = Home::new(Some(&server.base_url));
    let mut editor = Editor::start(&home);
    let first = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&first, "第一句：记住「甲乙丙🙂」"));
    assert_eq!(editor.answer(id)["result"]["stopReason"], "end_turn");
    let pid = editor.child.id();
    let (threads, fds) = counts(pid);
    let new = json!({"cwd": home.work.display().to_string(), "mcpServers": []});
    for _ in 0..extra {
        let id = editor.request("session/new", new.clone());
        let made = editor.answer(id);
        assert!(made["result"]["sessionId"].is_string(), "{made}");
    }
    // 原来每个对话一条会话线程、一把锁、一份日志：多 40 条线程、80 个以上的描述符。现在最多醒着 8 个。
    // 新开的那一个由它自己的会话线程回 `session/new`，主线程随后才让最久没用的那一个歇下、放掉它的线程和文件：编辑器收到回答
    // 的那一刻可能还多一个会话的份（FL-9：机器很忙时见过 9 个醒着，线程 +8、描述符 +32，半秒后落回 8 个）。同
    // `three_conversations_take_turns_and_each_rests_in_between`，等它落回上限以内，落不回的才算没放。
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let (more_threads, more_fds) = loop {
        let (more_threads, more_fds) = counts(pid);
        if (more_threads <= threads + 10 && more_fds <= fds + 30)
            || std::time::Instant::now() >= deadline
        {
            break (more_threads, more_fds);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert!(
        more_threads <= threads + 10,
        "线程 {threads} → {more_threads}"
    );
    assert!(more_fds <= fds + 30, "描述符 {fds} → {more_fds}");
    // 歇下了的第一个对话再说一句：照日志叫起来，照常答。
    let id = editor.request("session/prompt", prompt(&first, "第二句：刚才记的是什么😀"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    // 对照：一直醒着的一个对话说一样的两句。
    let id = editor.request("session/new", new.clone());
    let awake = editor.answer(id)["result"]["sessionId"]
        .as_str()
        .expect("编号")
        .to_owned();
    for text in ["第一句：记住「甲乙丙🙂」", "第二句：刚才记的是什么😀"] {
        let id = editor.request("session/prompt", prompt(&awake, text));
        assert_eq!(editor.answer(id)["result"]["stopReason"], "end_turn");
    }
    let talks = server.talks();
    assert_eq!(talks.len(), 4, "四次主请求");
    // 主请求照先后：第一个对话两句、对照的两句。
    let second = |at: usize, session: &str| {
        assert!(talks[at].contains("第二句"), "{}", talks[at]);
        talks[at].replace(session, "<会话>")
    };
    assert_eq!(
        second(1, &first),
        second(3, &awake),
        "歇下又叫起来的和一直醒着的发的一样"
    );
    assert!(second(1, &first).contains("甲乙丙🙂"), "第一句照日志带上了");
    assert_eq!(editor.close(), Some(0));
}

/// 这个进程开着的、指到会话目录里的描述符（日志、锁）有几个：歇下的会话的日志不许别处还拿着（审计 v3 提醒的那一类：子代理那边
/// 是父会话任务表里的 `AgentLink.log`）。
fn session_files(pid: u32) -> usize {
    std::fs::read_dir(format!("/proc/{pid}/fd"))
        .map(|dir| {
            dir.filter_map(Result::ok)
                .filter_map(|e| std::fs::read_link(e.path()).ok())
                .filter(|target| target.to_string_lossy().contains("/sessions/"))
                .count()
        })
        .unwrap_or(0)
}

/// 编辑器同时开着三个对话、轮流说话（协调人要的那一条）：中间开了几个别的对话，三个各歇过一次；轮回来时各自照日志叫起来、照常答，
/// 请求里带着各自前面说过的话。开着的会话文件（日志、锁）一直不多过同时醒着的那几个的份。
#[cfg(target_os = "linux")]
#[test]
fn three_conversations_take_turns_and_each_rests_in_between() {
    let server = serve((0..6).map(|_| stream(says(&["好的🙂"]))).collect());
    let home = Home::new(Some(&server.base_url));
    let mut editor = Editor::start(&home);
    let first = editor.session(&home);
    let new = json!({"cwd": home.work.display().to_string(), "mcpServers": []});
    let open = |editor: &mut Editor| {
        let id = editor.request("session/new", new.clone());
        editor.answer(id)["result"]["sessionId"]
            .as_str()
            .expect("编号")
            .to_owned()
    };
    let three = [first, open(&mut editor), open(&mut editor)];
    let words = ["甲🙂", "乙😀", "丙🎉"];
    for (session, word) in three.iter().zip(words) {
        let id = editor.request(
            "session/prompt",
            prompt(session, &format!("第一句：{word}")),
        );
        assert_eq!(editor.answer(id)["result"]["stopReason"], "end_turn");
    }
    let pid = editor.child.id();
    // 再开 8 个：醒着的多过 8 个，三个里最久没用的先歇下。
    for _ in 0..8 {
        open(&mut editor);
        // 新开的那一个先醒，最久没用的那一个随后才歇下、放掉它的文件：中间有一小会儿多一个会话的份（机器忙的时候看得到，
        // 2026-11-28 集成的门禁里整套跑时见过 19）。等它落回上限以内，落不回的才算没放。
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while session_files(pid) > 2 * 8 + 2 {
            assert!(
                std::time::Instant::now() < deadline,
                "会话文件 {}",
                session_files(pid)
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    for (session, word) in three.iter().zip(words) {
        let id = editor.request(
            "session/prompt",
            prompt(session, &format!("第二句：刚才是{word}吗")),
        );
        let done = editor.answer(id);
        assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
        assert!(
            session_files(pid) <= 2 * 8 + 2,
            "会话文件 {}",
            session_files(pid)
        );
    }
    let talks = server.talks();
    assert_eq!(talks.len(), 6);
    for (k, word) in words.iter().enumerate() {
        let later = &talks[3 + k];
        assert!(
            later.contains(&format!("第二句：刚才是{word}吗")),
            "{later}"
        );
        assert!(
            later.contains(&format!("第一句：{word}")),
            "照日志带上了自己的第一句：{later}"
        );
        for other in words.iter().filter(|w| *w != word) {
            assert!(
                !later.contains(&format!("第一句：{other}")),
                "没串到别的对话：{later}"
            );
        }
    }
    assert_eq!(editor.close(), Some(0));
}
