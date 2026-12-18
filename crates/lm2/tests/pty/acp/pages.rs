//! 分段重放（PG-1，2026-12-09）：`session/load` 带 `_meta.litemiyu.replay` 的只重放最近几轮，更早的照
//! `_litemiyu/session/history` 一段段取，`_litemiyu/session/spoken` 列你说过的话。没带的照旧整份重放，一个字节都不变。
//! 会话是照日志的写法直接造的（八轮：读文件、提问、`!` 命令、只有图的一句、子代理回报叫醒的一轮、清空、别的会话发来的、一句很长
//! 的话），轮号是开这一轮的那一行的序号。

use std::path::PathBuf;

use serde_json::{Value, json};

use super::{Editor, WAIT};
use crate::cli::Home;

// 会话往后长、清空、撤回以后的游标，分段载入以后的账（文件过 500 行，挪出去的后一截）。
mod more;

/// 会话的日志文件。
fn log_of(home: &Home, session: &str) -> PathBuf {
    home.data
        .join("data")
        .join("sessions")
        .join(session)
        .join("log.jsonl")
}

/// 很长的那一句：七十个中文字，末尾一个表情。
fn long() -> String {
    "长".repeat(70) + "🙂"
}

/// 造好的会话：新建一个（编辑器关掉、放开锁），往日志后面接上八轮。交回会话编号和这八轮的轮号。
fn made(home: &Home) -> (String, Vec<u64>) {
    let mut editor = Editor::start(home);
    let session = editor.session(home);
    assert_eq!(editor.close(), Some(0));
    let path = log_of(home, &session);
    let text = std::fs::read_to_string(&path).expect("读得了日志");
    let base = text.lines().count() as u64;
    let usage = r#""usage":{"input":100,"output":10},"model":"fake/m1""#;
    // 那张图的 blob 真的存着（FL-7 以前写的是不存在的 `0000`：模型看得了图时请求要编它）。
    let blob = lm2_core::drivers::media::put_blob(
        &home.data.join("data").join("blobs"),
        &crate::attach::png(0),
    )
    .expect("存得下");
    let lines = [
        r#"{"k":"user","text":"第一句：看看 notes.txt"}"#.to_owned(),
        format!(
            r#"{{"k":"assistant","reasoning":"想一想","text":"我读一下。","calls":[{{"id":"c1","name":"read","args":"{{\"file_path\":\"notes.txt\"}}"}}],{usage}}}"#
        ),
        r#"{"k":"tool","id":"c1","name":"read","ok":true,"output":"hello"}"#.to_owned(),
        format!(r#"{{"k":"assistant","text":"里面写着 hello。",{usage}}}"#),
        r#"{"k":"end","reason":"completed"}"#.to_owned(),
        r#"{"k":"user","text":"问我一个问题🙂"}"#.to_owned(),
        format!(
            r#"{{"k":"assistant","calls":[{{"id":"c2","name":"ask_user","args":"{{\"questions\":[{{\"question\":\"颜色？\"}}]}}"}}],{usage}}}"#
        ),
        r#"{"k":"ask","id":"c2"}"#.to_owned(),
        r#"{"k":"answer","id":"c2","decision":"answered","answers":[{"picked":["紫色"]}]}"#
            .to_owned(),
        r#"{"k":"tool","id":"c2","name":"ask_user","ok":true,"output":"紫色"}"#.to_owned(),
        format!(r#"{{"k":"assistant","text":"好，紫色。",{usage}}}"#),
        r#"{"k":"end","reason":"completed"}"#.to_owned(),
        r#"{"k":"user","text":"$ ls\na\nb","shell":"ls","exit":0,"output":"a\nb"}"#.to_owned(),
        r#"{"k":"end","reason":"completed"}"#.to_owned(),
        format!(
            r#"{{"k":"user","text":"","images":[{{"blob":"{blob}","type":"image/png","path":"/nowhere/图.png"}}]}}"#
        ),
        format!(r#"{{"k":"assistant","text":"这是一张图。",{usage}}}"#),
        r#"{"k":"end","reason":"completed"}"#.to_owned(),
        r#"{"k":"user","text":"<subagent-ended job=\"j1\">查完了✅</subagent-ended>","job":"j1","report":"done","agent":true,"session":"子会话"}"#
            .to_owned(),
        format!(r#"{{"k":"assistant","text":"子代理查完了。",{usage}}}"#),
        r#"{"k":"end","reason":"completed"}"#.to_owned(),
        format!(
            r#"{{"k":"compact","upto":{},"trigger":"clear"}}"#,
            base + 20
        ),
        r#"{"k":"end","reason":"completed"}"#.to_owned(),
        r#"{"k":"user","text":"别的会话说：你好","from":"01a207b5-c771-7633-99be-5508822ebe5c"}"#
            .to_owned(),
        format!(r#"{{"k":"assistant","text":"收到。",{usage}}}"#),
        r#"{"k":"end","reason":"completed"}"#.to_owned(),
        format!(r#"{{"k":"user","text":"{}"}}"#, long()),
        format!(
            r#"{{"k":"assistant","text":"长话短说。","calls":[{{"id":"c3","name":"shell","args":"{{\"command\":\"echo 1\"}}"}}],{usage}}}"#
        ),
        r#"{"k":"tool","id":"c3","name":"shell","ok":true,"output":"1"}"#.to_owned(),
        format!(r#"{{"k":"assistant","text":"完了。",{usage}}}"#),
        r#"{"k":"end","reason":"completed"}"#.to_owned(),
    ];
    let mut all = text;
    for line in &lines {
        all.push_str(line);
        all.push('\n');
    }
    std::fs::write(&path, all).expect("写得进");
    let turns = [0, 5, 12, 14, 17, 20, 22, 25]
        .map(|at| base + at + 1)
        .to_vec();
    (session, turns)
}

/// 握手。
fn hello(editor: &mut Editor) -> Value {
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    editor.answer(id)
}

/// 发一个请求，读到它的回答：路上的 `session/update` 原样的那一行照先后交回（斜杠命令的清单不算）。
fn raw(editor: &mut Editor, method: &str, params: Value) -> (Vec<String>, Value) {
    let id = editor.request(method, params);
    let mut lines = Vec::new();
    loop {
        let line = editor.lines.recv_timeout(WAIT).expect("等到了一行");
        let value: Value = serde_json::from_str(&line).expect("是 JSON");
        if value.get("method").is_none() && value["id"] == id {
            return (lines, value);
        }
        if value["method"] == "session/update"
            && value["params"]["update"]["sessionUpdate"] != "available_commands_update"
        {
            lines.push(line);
        }
    }
}

/// 载入：`replay` 有的带上。交回重放的那几行和回答。
fn load(
    editor: &mut Editor,
    home: &Home,
    session: &str,
    replay: Option<Value>,
) -> (Vec<String>, Value) {
    let mut params =
        json!({"sessionId": session, "cwd": home.work.display().to_string(), "mcpServers": []});
    if let Some(replay) = replay {
        params["_meta"] = json!({"litemiyu": {"replay": replay}});
    }
    raw(editor, "session/load", params)
}

/// 一行里的 `params.update`。
fn update(line: &str) -> Value {
    let value: Value = serde_json::from_str(line).expect("是 JSON");
    value["params"]["update"].clone()
}

/// 一条更新带的轮号。
fn turn(update: &Value) -> u64 {
    update["_meta"]["litemiyu"]["turn"]
        .as_u64()
        .unwrap_or_else(|| panic!("带着轮号：{update}"))
}

/// 去掉一行里的 `"_meta":{"litemiyu":{"turn":N}}`（连同它边上的逗号），别的字节不动。
fn untagged(line: &str) -> String {
    let head = r#""_meta":{"litemiyu":{"turn":"#;
    let Some(at) = line.find(head) else {
        return line.to_owned();
    };
    let digits = line[at + head.len()..]
        .bytes()
        .take_while(u8::is_ascii_digit)
        .count();
    let mut end = at + head.len() + digits;
    assert_eq!(&line[end..end + 2], "}}", "{line}");
    end += 2;
    if line[end..].starts_with(',') {
        end += 1;
        format!("{}{}", &line[..at], &line[end..])
    } else {
        let start = if line[..at].ends_with(',') {
            at - 1
        } else {
            at
        };
        format!("{}{}", &line[..start], &line[end..])
    }
}

/// 取一段：交回回答（出错的是整条回答）。
fn history(editor: &mut Editor, params: Value) -> Value {
    let id = editor.request("_litemiyu/session/history", params);
    editor.answer(id)
}

/// 一段的 `updates`。
fn updates_of(page: &Value) -> Vec<Value> {
    page["result"]["updates"]
        .as_array()
        .unwrap_or_else(|| panic!("有 updates：{page}"))
        .clone()
}

/// 一段里每一条的轮号，去重、照先后。
fn turns_of(updates: &[Value]) -> Vec<u64> {
    let mut out: Vec<u64> = Vec::new();
    for u in updates {
        let t = turn(u);
        if out.last() != Some(&t) {
            out.push(t);
        }
    }
    out
}

#[test]
fn a_load_without_replay_is_unchanged_and_one_with_it_sends_the_same_bytes_tagged() {
    let home = Home::new(Some("http://127.0.0.1:9"));
    let (session, turns) = made(&home);
    let mut editor = Editor::start(&home);
    let said = hello(&mut editor);
    assert_eq!(
        said["result"]["agentCapabilities"]["_meta"]["litemiyu"]["history"], 1,
        "握手说核心认分段：{said}"
    );
    let (whole, answer) = load(&mut editor, &home, &session, None);
    assert!(
        answer["result"].get("_meta").is_none(),
        "没要分段的回答里不加：{answer}"
    );
    assert!(
        whole.iter().all(|line| !line.contains("_meta")),
        "整份重放一格都不多：{whole:?}"
    );
    // 次序、内容同原来的整份重放（重放的读法没变）。
    let kinds: Vec<String> = whole
        .iter()
        .map(|l| {
            update(l)["sessionUpdate"]
                .as_str()
                .unwrap_or("?")
                .to_owned()
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "user_message_chunk",
            "agent_thought_chunk",
            "agent_message_chunk",
            "tool_call",
            "tool_call_update",
            "agent_message_chunk",
            "user_message_chunk",
            "tool_call",
            "tool_call_update",
            "agent_message_chunk",
            "user_message_chunk",
            // android 分支 AD-30：电脑上重放也报你附的图（resource_link），只有图的那一句也报一条。
            "user_message_chunk",
            "agent_message_chunk",
            "user_message_chunk",
            "agent_message_chunk",
            "user_message_chunk",
            "agent_message_chunk",
            "user_message_chunk",
            "agent_message_chunk",
            "tool_call",
            "tool_call_update",
            "agent_message_chunk",
        ]
    );
    // 要的轮数比会话长：一段就是整份，去掉轮号以后逐字节一样，每一条带着它那一轮的轮号。
    let (paged, answer) = load(&mut editor, &home, &session, Some(json!({"turns": 1000})));
    let meta = &answer["result"]["_meta"]["litemiyu"]["history"];
    assert_eq!(meta["more"], false, "{answer}");
    assert!(meta["before"].is_string(), "{answer}");
    let stripped: Vec<String> = paged.iter().map(|l| untagged(l)).collect();
    assert_eq!(stripped, whole);
    let tagged: Vec<u64> = paged.iter().map(|l| turn(&update(l))).collect();
    // 只有图的那一轮（第 3 轮）两条：图（android 分支 AD-30）、回答。
    let expected = [
        0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 3, 3, 4, 4, 6, 6, 7, 7, 7, 7, 7,
    ]
    .map(|k| turns[k]);
    assert_eq!(tagged, expected);
    // 再整份载入一次：又一个字节都不多。
    let (again, _) = load(&mut editor, &home, &session, None);
    assert_eq!(again, whole);
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn the_latest_turns_come_first_and_history_pages_both_ways() {
    let home = Home::new(Some("http://127.0.0.1:9"));
    let (session, turns) = made(&home);
    let mut editor = Editor::start(&home);
    hello(&mut editor);
    let (whole, _) = load(&mut editor, &home, &session, None);
    let whole: Vec<Value> = whole.iter().map(|l| update(l)).collect();
    let (latest, answer) = load(&mut editor, &home, &session, Some(json!({"turns": 2})));
    let latest: Vec<Value> = latest.iter().map(|l| update(l)).collect();
    assert_eq!(turns_of(&latest), [turns[6], turns[7]], "只有最近两轮");
    let meta = answer["result"]["_meta"]["litemiyu"]["history"].clone();
    assert_eq!(meta["more"], true, "{answer}");
    // 往前一段段翻到头：拼起来就是整份，没有缺的、重的，一次调用和它的结果在同一段里。
    let mut pages = vec![latest];
    let mut before = meta["before"].clone();
    let mut seen = Vec::new();
    loop {
        let page = history(
            &mut editor,
            json!({"sessionId": session, "before": before, "turns": 3}),
        );
        let updates = updates_of(&page);
        seen.push(turns_of(&updates));
        before = page["result"]["before"].clone();
        assert_eq!(page["result"]["moreAfter"], true, "{page}");
        let more = page["result"]["more"] == true;
        pages.push(updates);
        if !more {
            break;
        }
    }
    // 清空自己一轮（不发东西）：第 6 轮在第一段里数着，只是没有报文。
    assert_eq!(
        seen,
        [vec![turns[3], turns[4]], vec![turns[0], turns[1], turns[2]]],
        "往前三轮三轮地取：第 4～6 轮里清空那一轮不发东西"
    );
    let joined: Vec<Value> = pages.into_iter().rev().flatten().collect();
    let plain: Vec<Value> = joined
        .iter()
        .map(|u| {
            let mut u = u.clone();
            u.as_object_mut().expect("是对象").remove("_meta");
            u
        })
        .collect();
    assert_eq!(plain, whole);
    for page in [&joined] {
        for done in page
            .iter()
            .filter(|u| u["sessionUpdate"] == "tool_call_update")
        {
            let call = page
                .iter()
                .find(|u| {
                    u["sessionUpdate"] == "tool_call" && u["toolCallId"] == done["toolCallId"]
                })
                .expect("调用和结果在一起");
            assert_eq!(turn(call), turn(done));
        }
    }
    // 到头了：再往前取是空的，`more` 为假。
    let head = history(
        &mut editor,
        json!({"sessionId": session, "before": before, "turns": 5}),
    );
    assert_eq!(updates_of(&head), Vec::<Value>::new());
    assert_eq!(head["result"]["more"], false, "{head}");
    // 从头往后取（跳到很早的一句以后往下看）。
    let first = history(
        &mut editor,
        json!({"sessionId": session, "from": before, "turns": 2}),
    );
    assert_eq!(turns_of(&updates_of(&first)), [turns[0], turns[1]]);
    assert_eq!(first["result"]["more"], false);
    assert_eq!(first["result"]["moreAfter"], true);
    let mut after = first["result"]["after"].clone();
    let mut forward = Vec::new();
    loop {
        let page = history(
            &mut editor,
            json!({"sessionId": session, "from": after, "turns": 4}),
        );
        forward.extend(turns_of(&updates_of(&page)));
        after = page["result"]["after"].clone();
        if page["result"]["moreAfter"] == false {
            break;
        }
    }
    assert_eq!(forward, [turns[2], turns[3], turns[4], turns[6], turns[7]]);
    // 字节有上限的：一段至少一轮，到了上限就停在轮的边界。
    let small = history(
        &mut editor,
        json!({"sessionId": session, "before": after, "turns": 10, "maxBytes": 1}),
    );
    assert_eq!(turns_of(&updates_of(&small)), [turns[7]]);
    assert_eq!(small["result"]["more"], true);
    // 参数不对的照参数不对回。
    for bad in [
        json!({"sessionId": session, "before": after, "turns": 0}),
        json!({"sessionId": session, "before": after, "from": after, "turns": 1}),
        json!({"sessionId": session, "turns": 1}),
    ] {
        let refused = history(&mut editor, bad);
        assert_eq!(refused["error"]["code"], -32602, "{refused}");
        assert_eq!(refused["error"]["data"]["reason"], "bad_value", "{refused}");
    }
    let (_, refused) = load(&mut editor, &home, &session, Some(json!({"turns": -1})));
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
    assert_eq!(editor.close(), Some(0));
}

#[test]
fn spoken_lists_each_thing_you_said_and_a_jump_reads_from_there() {
    let home = Home::new(Some("http://127.0.0.1:9"));
    let (session, turns) = made(&home);
    let mut editor = Editor::start(&home);
    hello(&mut editor);
    load(&mut editor, &home, &session, Some(json!({"turns": 1})));
    let id = editor.request("_litemiyu/session/spoken", json!({"sessionId": session}));
    let listed = editor.answer(id);
    let items = listed["result"]["items"]
        .as_array()
        .expect("有 items")
        .clone();
    let texts: Vec<&str> = items
        .iter()
        .map(|i| i["text"].as_str().expect("有字"))
        .collect();
    let cut: String = long().chars().take(60).collect();
    // 回报、别的会话发来的不列；`!` 命令列命令；只有图的那一句字是空的、带附件的个数；很长的照字截到 60 个。
    assert_eq!(
        texts,
        [
            "第一句：看看 notes.txt",
            "问我一个问题🙂",
            "ls",
            "",
            cut.as_str()
        ],
        "{listed}"
    );
    let numbers: Vec<u64> = items
        .iter()
        .map(|i| i["turn"].as_u64().expect("有轮号"))
        .collect();
    assert_eq!(numbers, [turns[0], turns[1], turns[2], turns[3], turns[7]]);
    assert_eq!(items[3]["attachments"], 1);
    assert_eq!(items[0]["attachments"], 0);
    // 跳到第二句：从它那一轮往后取。
    let page = history(
        &mut editor,
        json!({"sessionId": session, "from": items[1]["cursor"], "turns": 1}),
    );
    let updates = updates_of(&page);
    assert_eq!(updates[0]["content"]["text"], "问我一个问题🙂", "{page}");
    assert_eq!(turns_of(&updates), [turns[1]]);
    assert_eq!(page["result"]["more"], true);
    assert_eq!(editor.close(), Some(0));
}
