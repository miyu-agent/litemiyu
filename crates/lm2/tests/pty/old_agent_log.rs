//! 「把别的 agent 当模型」去掉以前留下的会话（RM-1，2026-12-05）：日志是改前的程序（`0905ac1`）交给改前仓库里的假 ACP agent
//! 真跑出来的（`ask --yes` 说两句：对方报一次工具调用；对方要一次确认、`--yes` 放行），只把绝对路径换成 `/old` 下面的。里面有
//! `{"k":"acp",…}` 那一条、`acp_*` 的调用和结果、`hazard` 是 `agent` 的问人记录，带中文和表情。新程序照常打开、照常显示；换成
//! 普通的供应商再说一句，请求照常发，以前那几次调用当普通的工具调用编进去，不再去接对方 agent 的会话。

use crate::cli::{Home, Input, serve, stream};
use crate::replies::says;
use crate::support::{Options, Session};

/// 会话编号（同日志里 `<session id>` 写的）。
const ID: &str = "01a24514-0b98-7ac3-882f-a74aadc9da92";

/// 改前的程序写下的日志，原样。
const LOG: &str = r##"{"k":"skills","listing":"Skills you can use, each with its instructions in the file:\n- skill-creator: Write a new LiteMiyu skill or change one. Use when asked to make, write or improve a skill (写技能、做个技能). (/old/data/cache/skills/skill-creator/SKILL.md)","preset":{"name":"full"}}
{"k":"user","context":"<env time=\"Sat 2026-12-05 16:20–16:30\" timezone=\"UTC+09:00\" cwd=\"/old/work\"/>\n<session id=\"01a24514-0b98-7ac3-882f-a74aadc9da92\"/>\n<model provider=\"对方 🐚\" name=\"smart\" effort=\"default\"/>\n<memory folder=\"/old/data/data/memory\">\nMemories kept across sessions: one small Markdown file per memory in this folder, and MEMORY.md as the index with one line per memory, like `- [Title](file.md) — what it is about`. The index below is shown at the start of each session; read a file when its line looks relevant.\nAdding a memory: write a new file in the folder, then add its line to MEMORY.md. Changing one: edit the file and its line. Dropping one: delete the file and remove its line.\nWorth keeping: facts about the user, their preferences and decisions, and lessons that matter in later sessions. Not worth keeping: what the code, git history or project files already say, and details of the current task.\nIndex limits: a line is cut at 150 characters when shown, and only the first 300 lines are shown. When the index is full, merge duplicates and delete outdated memories before adding one.\n\nMEMORY.md:\n(empty)\n</memory>\n","text":"看看工具 😀","at":1796455271322}
{"k":"acp","agent":"agent","session":"fake-30553-1","at":1796455271379}
{"k":"assistant","calls":[{"id":"call_1","name":"acp_read","args":"{\"title\":\"Read notes.txt\",\"kind\":\"read\",\"input\":{\"path\":\"notes.txt\"}}"}],"usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"agent/smart","seen":2,"first":0,"ms":410,"spans":[[2,0,0]],"at":1796455271790}
{"k":"tool","id":"call_1","name":"acp_read","ok":true,"output":"hello","at":1796455271790}
{"k":"assistant","text":"读到了 hello。","usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"agent/smart","seen":2,"first":0,"ms":0,"spans":[[1,0,0]],"at":1796455271790}
{"k":"end","reason":"completed","at":1796455271790}
{"k":"user","text":"要权限 🙂","at":1796455271800}
{"k":"ask","id":"call_2","hazard":"agent","at":1796455271816}
{"k":"answer","id":"call_2","decision":"once","at":1796455271816}
{"k":"assistant","calls":[{"id":"call_2","name":"acp_execute","args":"{\"title\":\"Run touch made\",\"kind\":\"execute\",\"input\":{\"command\":\"touch made\"}}"}],"usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"agent/smart","seen":8,"first":0,"ms":0,"spans":[[2,0,0]],"at":1796455271816}
{"k":"tool","id":"call_2","name":"acp_execute","ok":true,"output":"done","at":1796455271816}
{"k":"assistant","text":"做了。","usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"agent/smart","seen":8,"first":0,"ms":0,"spans":[[1,0,0]],"at":1796455271817}
{"k":"end","reason":"completed","at":1796455271817}"##;

/// 放好那个旧会话：日志、`meta.json`（同改前的程序写的，模型是已经没有了的 `agent/smart`），配置里只有本机的假服务器那一家。
fn home_with_old_session(base_url: &str) -> Home {
    let home = Home::new(Some(base_url));
    let dir = home.data.join("data/sessions").join(ID);
    std::fs::create_dir_all(&dir).expect("建得了会话目录");
    std::fs::write(dir.join("log.jsonl"), format!("{LOG}\n")).expect("写得进");
    let meta = format!(
        "{{\"id\":\"{ID}\",\"title\":\"\",\"created\":1796455271321,\"updated\":1796455271817,\"cwd\":{:?},\
         \"model\":\"agent/smart\",\"preview\":\"看看工具 😀\",\"turns\":2}}",
        home.work.display().to_string()
    );
    std::fs::write(dir.join("meta.json"), meta).expect("写得进");
    home
}

#[test]
fn an_old_agent_session_opens_and_shows_as_it_did() {
    let server = serve(vec![]);
    let home = home_with_old_session(&server.base_url);
    let session = Session::spawn_at(
        (home.data.clone(), home.home.clone(), home.work.clone()),
        &["-s", ID],
        &Options::default(),
    );
    let screen = session.wait_for("做了。", "旧会话打开了");
    for shown in ["看看工具 😀", "读到了 hello。", "要权限 🙂"] {
        assert!(screen.contains(shown), "「{shown}」照常显示：\n{screen}");
    }
    assert!(
        !screen.contains("不允许"),
        "放行过的确认不留字（同别的旧确认）：\n{screen}"
    );
    assert!(!screen.contains("出错"), "{screen}");
    assert!(server.talks().is_empty(), "打开不发请求");
}

#[test]
fn switching_to_a_regular_provider_carries_the_old_calls_as_plain_tool_calls() {
    let server = serve(vec![stream(says(&["接着来。🙂"])), stream(says(&["标题"]))]);
    let home = home_with_old_session(&server.base_url);
    let out = home.run(
        &["ask", "-s", ID, "--model", "fake/m1", "接着说 😀"],
        Input::Null,
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(out.stdout, "接着来。🙂\n");
    let talks = server.talks();
    let body: serde_json::Value = serde_json::from_str(&talks[0]).expect("请求是 JSON");
    let messages = body["messages"].as_array().expect("有 messages");
    let calls: Vec<&str> = messages
        .iter()
        .flat_map(|m| m["tool_calls"].as_array().into_iter().flatten())
        .filter_map(|c| c["function"]["name"].as_str())
        .collect();
    assert_eq!(
        calls,
        ["acp_read", "acp_execute"],
        "以前的调用照普通的工具调用编进去：{body}"
    );
    let results: Vec<(&str, &str)> = messages
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| {
            (
                m["tool_call_id"].as_str().unwrap_or(""),
                m["content"].as_str().unwrap_or(""),
            )
        })
        .collect();
    assert_eq!(results, [("call_1", "hello"), ("call_2", "done")], "{body}");
    let texts = talks[0].as_str();
    for said in [
        "看看工具 😀",
        "读到了 hello。",
        "要权限 🙂",
        "做了。",
        "接着说 😀",
    ] {
        assert!(texts.contains(said), "「{said}」在上文里：{texts}");
    }
    assert!(
        !texts.contains("fake-30553-1"),
        "对方 agent 的会话编号不编进请求"
    );
    assert!(talks.len() <= 2, "只发了这一句（和起标题）：{talks:?}");
}
