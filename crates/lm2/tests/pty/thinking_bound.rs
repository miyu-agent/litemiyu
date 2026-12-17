//! CT-7a1：Anthropic 的思考块的签名绑着产生它时的 `system`、`tools`（照名字排的一组）和它前面的消息，之后这几样变了还回传它的，
//! 在被强制核对的账号上整个请求报 400；官方允许从最前面连续去掉一段思考块，或者全部去掉。
//!
//! 假服务器照这条规矩核对每一个对话请求（[`pick`]）：它回的每一块思考的签名是「前缀的指纹 + 上一块思考的指纹」，前缀是
//! `system` 的字、照名字排好的 `tools`（去掉打点）和这条回答前面的全部消息（去掉思考块和打点）；回传的思考块前缀对不上、
//! 或者上一块不是它产生时的那一块（最前面那一块不查上一块：允许从头去掉），回 Anthropic 文档里写的那一句 400。
//!
//! 三种会碰上的情况各一条（续旧会话换了工具组、会话中途关掉 view 再打开、改了 prompt.md），都先在底上证明是红的；签名对不上
//! 而指纹没变的（这里改了日志里前面的一句），一个思考块都不带重发一次、只重发一次，各一条。

use std::hash::{DefaultHasher, Hash, Hasher};

use lm2_testkit::Reply;
use serde_json::Value;

use crate::cli::{Home, Input, Served, serve_by, stream};
use crate::wire_replies::anthropic;

/// 配置：供应商走 Anthropic；模型收图片（CT-7c 起看不了图、也没配转述模型的会话没有 `view`，这里要切换它）。
fn config(base_url: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"anthropic\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\ninputs = [\"text\", \"image\"]\n[models]\nchat = \"fake/m1\"\n"
    )
}

/// 拒的那一句（Anthropic 文档里的原文）。
fn refused(k: usize) -> Reply {
    let message = format!(
        "messages.{k}.content.0: Invalid `signature` in `thinking` block. The block is bound to a different \
         conversation. Remove the block, or set `thinking.block_binding.prefix_mismatch_behavior` to \"drop_block\". \
         That setting requires the `thinking-binding-controls-2026-08-01` value in the `anthropic-beta` header."
    );
    let body = serde_json::json!({"type": "error", "error": {"type": "invalid_request_error", "message": message}});
    Reply::error(
        400,
        &[("content-type", "application/json")],
        &body.to_string(),
    )
}

fn hash(text: &str) -> String {
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    format!("{:016x}", h.finish())
}

/// 去掉打点（打点挪来挪去不算改了前缀）、思考块。
fn plain(v: &Value) -> Value {
    match v {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(k, _)| *k != "cache_control")
                .map(|(k, v)| (k.clone(), plain(v)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .filter(|b| b["type"] != "thinking" && b["type"] != "redacted_thinking")
                .map(plain)
                .collect(),
        ),
        other => other.clone(),
    }
}

/// 请求里第 `k` 条消息前面的前缀的指纹。
fn prefix(body: &Value, k: usize) -> String {
    let system: String = body["system"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| b["text"].as_str())
        .collect();
    let mut tools: Vec<Value> = body["tools"].as_array().cloned().unwrap_or_default();
    tools.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    let messages: Vec<Value> = body["messages"].as_array().expect("有消息")[..k]
        .iter()
        .map(plain)
        .collect();
    hash(&format!(
        "{system}\0{}\0{}",
        plain(&Value::Array(tools)),
        Value::Array(messages)
    ))
}

/// 一块思考的签名：`P<前缀>.C<上一块的指纹>`（没有上一块的是 `-`）。
fn signature(prefix: &str, previous: Option<&str>) -> String {
    format!(
        "P{prefix}.C{}",
        previous.map_or_else(|| "-".to_owned(), hash)
    )
}

/// 照规矩核对一个请求，交回对不上的那一条消息；都对得上的交回最后一块思考的签名。
fn check(body: &Value) -> Result<Option<String>, usize> {
    let mut previous: Option<String> = None;
    for (k, m) in body["messages"]
        .as_array()
        .expect("有消息")
        .iter()
        .enumerate()
    {
        for b in m["content"].as_array().into_iter().flatten() {
            if b["type"] != "thinking" {
                continue;
            }
            let sig = b["signature"].as_str().unwrap_or_default();
            let (p, c) = sig
                .strip_prefix('P')
                .and_then(|rest| rest.split_once(".C"))
                .ok_or(k)?;
            if p != prefix(body, k) {
                return Err(k);
            }
            if let Some(prev) = &previous
                && c != hash(prev)
            {
                return Err(k);
            }
            previous = Some(sig.to_owned());
        }
    }
    Ok(previous)
}

/// 假模型：对不上的回 400；最后一句里有「总是拒」的不管带没带思考块都回那一句 400；别的想一段、说「收到：<最后一句>」。
fn pick(raw: &str) -> Reply {
    let body: Value = serde_json::from_str(raw).expect("请求是 JSON");
    let messages = body["messages"].as_array().expect("有消息");
    let last = messages
        .last()
        .and_then(|m| m["content"].as_array())
        .and_then(|blocks| blocks.iter().rev().find_map(|b| b["text"].as_str()))
        .unwrap_or_default()
        .to_owned();
    if last.contains("总是拒") {
        return refused(0);
    }
    match check(&body) {
        Err(k) => refused(k),
        Ok(previous) => {
            let sig = signature(&prefix(&body, messages.len()), previous.as_deref());
            stream(anthropic("想一想😀", &sig, &format!("收到：{last}"), None))
        }
    }
}

/// 一次 `ask`：交回退出码、标准输出、标准错误。
fn ask(home: &Home, args: &[&str]) -> (Option<i32>, String, String) {
    let out = home.run(args, Input::Null);
    (out.code, out.stdout, out.stderr)
}

/// 一次请求里回传了几块思考。
fn thoughts(body: &str) -> usize {
    body.matches(r#""type":"thinking""#).count()
}

/// 对话请求从第 `from` 个起的几个。
fn since(server: &Served, from: usize) -> Vec<String> {
    server.talks().split_off(from)
}

/// 会话日志里的回答记录。
fn replies(home: &Home) -> Vec<Value> {
    let ids = home.sessions();
    let log = std::fs::read_to_string(
        home.data
            .join("data/sessions")
            .join(&ids[0])
            .join("log.jsonl"),
    )
    .expect("有日志");
    log.lines()
        .map(|l| serde_json::from_str::<Value>(l).expect("一行一个 JSON"))
        .filter(|v| v["k"] == "assistant")
        .collect()
}

/// 接着说一句：成了，只发了一个请求，回传了 `n` 块思考。
fn goes_on(home: &Home, server: &Served, args: &[&str], n: usize) {
    let before = server.talks().len();
    let (code, stdout, stderr) = ask(home, args);
    assert_eq!(code, Some(0), "{args:?}：{stderr}");
    assert!(stdout.contains("收到："), "{args:?}：{stdout}");
    let sent = since(server, before);
    assert_eq!(sent.len(), 1, "{args:?}：没有被拒、没有重发");
    assert_eq!(thoughts(&sent[0]), n, "{args:?}：{}", sent[0]);
}

#[test]
fn an_old_session_with_another_tool_set_goes_on() {
    let server = serve_by(pick);
    let home = Home::new(Some(&server.base_url));
    home.write_config(&config(&server.base_url));
    // 以前的程序写的一轮（没有指纹）：那时交给模型的工具是 read、write、edit，思考块的签名绑着那一组。
    let old = serde_json::json!({
        "tools": [
            {"name": "write", "description": "Write a file.", "input_schema": {"type": "object"}},
            {"name": "read", "description": "Read a file.", "input_schema": {"type": "object"}},
            {"name": "edit", "description": "Edit a file.", "input_schema": {"type": "object"}},
        ],
        "messages": [{"role": "user", "content": [{"type": "text", "text": "旧的一句😀"}]}],
    });
    let sig = signature(&prefix(&old, 1), None);
    let id = "01a27200-0000-7000-8000-000000000001";
    let dir = home.data.join("data/sessions").join(id);
    std::fs::create_dir_all(&dir).expect("建得了");
    let thought = "旧的思考\r\n结尾😀";
    let log = format!(
        "{{\"k\":\"user\",\"text\":\"旧的一句😀\",\"at\":1797196827274,\"preset\":{{\"name\":\"full\"}}}}\n\
         {{\"k\":\"assistant\",\"text\":\"旧的回答\",\"reasoning\":{},\"kept\":{{\"family\":\"anthropic\",\"blocks\":[{{\"reasoning\":{},\"signature\":\"{sig}\"}},{{\"text\":{}}}]}},\
         \"usage\":{{\"input\":0,\"output\":0,\"cache_read\":0,\"cache_write\":0}},\"model\":\"fake/m1\",\"seen\":1,\"first\":0,\"ms\":0,\"at\":1797196827276}}\n\
         {{\"k\":\"end\",\"reason\":\"completed\",\"at\":1797196827277}}\n",
        serde_json::to_string(thought).expect("转得了"),
        thought.len(),
        "旧的回答".len()
    );
    std::fs::write(dir.join("log.jsonl"), log).expect("写得进");
    let work = home.work.display().to_string();
    std::fs::write(
        dir.join("meta.json"),
        format!(
            "{{\"id\":\"{id}\",\"title\":\"\",\"created\":1797196827274,\"updated\":1797196827277,\"cwd\":{work:?},\
             \"model\":\"fake/m1\",\"preview\":\"旧的一句😀\",\"turns\":1}}"
        ),
    )
    .expect("写得进");
    // 接着说：旧回答的思考块不回传（正文照旧在），这一轮的回答记下指纹，再说一句时回传它。
    goes_on(&home, &server, &["ask", "-s", id, "接着说😀"], 0);
    let sent = server.talks();
    assert!(sent[0].contains("旧的回答"), "{}", sent[0]);
    goes_on(&home, &server, &["ask", "-s", id, "再说一句"], 1);
    let got = replies(&home);
    assert!(got[0].get("bound").is_none());
    assert!(
        got[1]["bound"].as_str().is_some_and(|b| b.len() == 16),
        "{:?}",
        got[1]
    );
}

/// 会话当中换预设：同 `/preset` 的「s 只切换」在日志里另记的那一条（`store/preset.rs`；重开、`ask -c` 照最后一条）。
fn switch(home: &Home, preset: &str) {
    use std::io::Write as _;
    let ids = home.sessions();
    let path = home
        .data
        .join("data/sessions")
        .join(&ids[0])
        .join("log.jsonl");
    let mut log = std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .expect("打得开");
    writeln!(
        log,
        r#"{{"k":"preset","preset":{preset},"at":1797196900000}}"#
    )
    .expect("写得进");
}

#[test]
fn switching_view_off_and_on_mid_session_goes_on() {
    let server = serve_by(pick);
    let home = Home::new(Some(&server.base_url));
    home.write_config(&config(&server.base_url));
    goes_on(&home, &server, &["ask", "一"], 0);
    goes_on(&home, &server, &["ask", "-c", "二"], 1);
    // 换成关掉 view 的预设：前两条回答的思考块不回传。
    switch(
        &home,
        r#"{"name":"nv","unlisted":true,"features":{"view":false}}"#,
    );
    goes_on(&home, &server, &["ask", "-c", "三\r\n"], 0);
    let sent = server.talks();
    assert!(
        !sent.last().expect("有").contains(r#""name":"view""#),
        "view 关掉了"
    );
    // 换回全部功能：头两条又对得上，第三条对不上，从头去到第三条（只去掉中间的会被拒）；第四条是这一份的，下一句回传它。
    switch(&home, r#"{"name":"full"}"#);
    goes_on(&home, &server, &["ask", "-c", "四"], 0);
    assert!(
        server
            .talks()
            .last()
            .expect("有")
            .contains(r#""name":"view""#),
        "view 又开了"
    );
    goes_on(&home, &server, &["ask", "-c", "五😀"], 1);
}

#[test]
fn changing_prompt_md_mid_session_goes_on() {
    let server = serve_by(pick);
    let home = Home::new(Some(&server.base_url));
    home.write_config(&config(&server.base_url));
    goes_on(&home, &server, &["ask", "一"], 0);
    goes_on(&home, &server, &["ask", "-c", "二"], 1);
    std::fs::write(
        home.data.join("config/prompt.md"),
        "你是小林的助手😀\r\n回答先给结论。\n",
    )
    .expect("写得进");
    goes_on(&home, &server, &["ask", "-c", "三"], 0);
    let sent = server.talks();
    assert!(sent.last().expect("有").contains("你是小林的助手😀"));
    goes_on(&home, &server, &["ask", "-c", "四"], 1);
}

#[test]
fn a_signature_refused_for_another_reason_is_sent_again_once_without_thinking() {
    let server = serve_by(pick);
    let home = Home::new(Some(&server.base_url));
    home.write_config(&config(&server.base_url));
    goes_on(&home, &server, &["ask", "一"], 0);
    // 前面的一句在日志里变了（系统提示、工具都没变，指纹认不出来）：头一次带着思考块被拒，一个都不带再发一次就成了。
    let ids = home.sessions();
    let path = home
        .data
        .join("data/sessions")
        .join(&ids[0])
        .join("log.jsonl");
    let log = std::fs::read_to_string(&path).expect("有日志");
    assert!(log.contains(r#""text":"一""#));
    std::fs::write(
        &path,
        log.replacen(r#""text":"一""#, r#""text":"一（改过）""#, 1),
    )
    .expect("写得进");
    let before = server.talks().len();
    let (code, stdout, stderr) = ask(&home, &["ask", "-c", "二😀"]);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stdout.contains("收到：二😀"), "{stdout}");
    let sent = since(&server, before);
    assert_eq!(sent.len(), 2, "被拒一次、再发一次");
    assert_eq!((thoughts(&sent[0]), thoughts(&sent[1])), (1, 0));
    // 再发的那一次产生的回答记着它没带思考块：下一句只回传它的，不再被拒。
    assert_eq!(replies(&home)[1]["alone"], true);
    goes_on(&home, &server, &["ask", "-c", "三"], 1);
}

#[test]
fn a_refusal_that_stays_is_sent_again_only_once() {
    let server = serve_by(pick);
    let home = Home::new(Some(&server.base_url));
    home.write_config(&config(&server.base_url));
    goes_on(&home, &server, &["ask", "一"], 0);
    let before = server.talks().len();
    let (code, _, stderr) = ask(&home, &["ask", "-c", "总是拒"]);
    assert_ne!(code, Some(0));
    assert!(
        stderr.contains("bound to a different conversation"),
        "{stderr}"
    );
    let sent = since(&server, before);
    assert_eq!(sent.len(), 2, "只再发一次");
    assert_eq!((thoughts(&sent[0]), thoughts(&sent[1])), (1, 0));
}
