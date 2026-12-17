//! `ask` 里的自动压缩（2026-11-28 帮手九十二，A-2、C-201；照旧程序 `cli/ask/text.rs`、`out.rs` 的 `Out::Compaction`，内核
//! `breaker.rs`）：压好了印一行「上下文已压缩」（`jsonl` 出 `compaction` 事件），摘要回复调了工具、改走隔离式的印一行「压缩失败」
//! （`jsonl` 出 `warning`）；到线自动压缩没成的这一轮出错结束、以 1 退出，连着三轮这样以后暂停自动压缩、照发主请求。

use crate::cli::{Home, Input, serve, stream};
use crate::replies::{calls, says};
use lm2_testkit::Reply;

/// 把一份回答报的输入用量换成 `input`（`says`、`calls` 报的是 120 或者没报）。
pub(crate) fn costing(body: String, input: u64) -> String {
    let usage = format!(
        r#","usage":{{"prompt_tokens":{input},"completion_tokens":12,"total_tokens":{}}}}}"#,
        input + 12
    );
    if body.contains("\"prompt_tokens\":120") {
        return body.replace(
            "\"prompt_tokens\":120",
            &format!("\"prompt_tokens\":{input}"),
        );
    }
    // 调工具的那一种没报用量：接在 `finish_reason` 那一条后面。
    body.replacen(
        r#""finish_reason":"tool_calls"}]}"#,
        &format!(r#""finish_reason":"tool_calls"}}]{usage}"#),
        1,
    )
}

pub(crate) fn compacting_config(base_url: &str, model: &str, compaction: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\n{model}\n\n[models]\nchat = \"fake/m1\"\n\n[compaction]\n{compaction}\n"
    )
}

#[test]
fn ask_tells_about_an_automatic_compaction_in_text_and_jsonl() {
    let big = "长".repeat(1200) + &"x ".repeat(1500);
    for (format, wanted) in [
        (
            "text",
            [
                "· 压缩失败：the summary reply called a tool; trying again without tools",
                "· 上下文已压缩：",
            ],
        ),
        (
            "jsonl",
            [
                r#""message":"· 压缩失败：the summary reply called a tool; trying again without tools","type":"warning""#,
                r#""type":"compaction""#,
            ],
        ),
    ] {
        let shell = || {
            costing(
                calls(
                    "shell",
                    r#"{"command":"printf '%05000d' 0","description":"Print"}"#,
                ),
                7000,
            )
        };
        // 第一步调命令；到线了压：摘要请求的回复调了工具（改走隔离式，隔离式的不带工具、假服务器回一句「题」当摘要），压完说完。
        let server = serve(vec![
            stream(shell()),
            stream(shell()),
            stream(says(&["做完了 ✅"])),
        ]);
        let home = Home::new(None);
        home.write_config(&compacting_config(
            &server.base_url,
            "window = 8000",
            "line = 50",
        ));
        let out = home.run(
            &[
                "ask",
                "--yes",
                "--format",
                format,
                &format!("看看 🙂 {big}"),
            ],
            Input::Null,
        );
        assert_eq!(out.code, Some(0), "{format}：{out:?}");
        let printed = match format {
            "text" => &out.stderr,
            _ => &out.stdout,
        };
        for line in wanted {
            assert!(printed.contains(line), "{format} 里有 {line}：{printed}");
        }
        let summaries = server
            .requests()
            .iter()
            .filter(|b| {
                b.contains("Write a detailed summary") || b.contains("You summarize a conversation")
            })
            .count();
        assert_eq!(summaries, 2, "fork 式一次、隔离式一次");
    }
}

#[test]
fn a_failed_automatic_compaction_ends_the_turn_and_three_in_a_row_pause_it() {
    let refused = || {
        Reply::error(
            400,
            &[("Content-Type", "application/json")],
            r#"{"error":{"message":"summary refused by policy 不行","type":"invalid_request_error"}}"#,
        )
    };
    let fine = || stream(costing(says(&["好。"]), 700));
    // 第一轮照常；第二到四轮到线压、摘要请求都被拒；之后暂停，照发主请求。
    let server = serve(vec![
        fine(),
        refused(),
        refused(),
        refused(),
        fine(),
        fine(),
    ]);
    let home = Home::new(None);
    home.write_config(&compacting_config(
        &server.base_url,
        "window = 21700",
        "prepare = false",
    ));
    let mut codes = Vec::new();
    for n in 1..=6 {
        let message = format!("第{n}轮：{}", "中文 lorem ipsum 🙂 ".repeat(20));
        let mut args = vec!["ask"];
        if n > 1 {
            args.push("-c");
        }
        args.push(&message);
        let out = home.run(&args, Input::Null);
        if (2..=4).contains(&n) {
            assert!(
                out.stderr
                    .contains("· 压缩失败：HTTP 400: summary refused by policy 不行")
                    && out.stderr.contains("出错：模型出错"),
                "第 {n} 轮说了压缩失败：{}",
                out.stderr
            );
            assert!(out.stdout.is_empty(), "第 {n} 轮不发主请求：{out:?}");
        } else {
            assert_eq!(out.stdout.trim_end(), "好。", "第 {n} 轮：{out:?}");
        }
        codes.push(out.code);
    }
    assert_eq!(
        codes,
        [Some(0), Some(1), Some(1), Some(1), Some(0), Some(0)],
        "压缩失败的三轮以 1 退出"
    );
    assert_eq!(server.talks().len(), 6, "暂停以后不再发摘要请求");
}

/// 摘要请求（fork 式、隔离式）有几个。
fn summaries(server: &crate::cli::Served) -> usize {
    server
        .requests()
        .iter()
        .filter(|b| {
            b.contains("Write a detailed summary") || b.contains("You summarize a conversation")
        })
        .count()
}

/// 压完很快又到线（旧程序 `breaker.rs` 的 `too_large`，2026-11-30 帮手一百零四）：窗口小到工具面和系统提示就过了压缩线，每一轮都
/// 到线。第二到四轮各压一次，第四轮那一次已经是连着第二次「很快又到线」；第五轮是第三次：不压、暂停（记在这一轮结束那一条上），
/// 放得下照发；第六轮暂停着，也不压。
#[test]
fn compacting_again_soon_three_times_in_a_row_pauses_automatic_compaction() {
    let fine = || stream(costing(says(&["好。"]), 700));
    // 改以前第五、六轮各多一次摘要请求：多备两份，那时照数目红，不卡在没有回答上。
    let server = serve((0..12).map(|_| fine()).collect());
    let home = Home::new(None);
    home.write_config(&compacting_config(
        &server.base_url,
        "window = 21700",
        "prepare = false",
    ));
    let mut compacted = Vec::new();
    for n in 1..=6 {
        let message = format!("第{n}轮：{}", "中文 lorem ipsum 🙂 ".repeat(20));
        let mut args = vec!["ask"];
        if n > 1 {
            args.push("-c");
        }
        args.push(&message);
        let out = home.run(&args, Input::Null);
        assert_eq!(out.code, Some(0), "第 {n} 轮：{out:?}");
        assert_eq!(out.stdout.trim_end(), "好。", "第 {n} 轮：{out:?}");
        compacted.push(out.stderr.contains("· 上下文已压缩"));
    }
    assert_eq!(
        compacted,
        [false, true, true, true, false, false],
        "第二到四轮压了，第五轮起暂停"
    );
    assert_eq!(summaries(&server), 3, "暂停以后不再发摘要请求");
    assert_eq!(server.talks().len(), 9, "六次主请求、三次摘要请求");
    let id = home.sessions().into_iter().next().expect("有会话");
    let log = std::fs::read_to_string(home.data.join("data/sessions").join(id).join("log.jsonl"))
        .expect("读得了");
    let paused = log
        .lines()
        .filter(|l| l.starts_with(r#"{"k":"end""#) && l.contains(r#""paused":"too_large""#))
        .count();
    assert_eq!(paused, 1, "暂停记在第五轮结束那一条上：{log}");
}

/// 暂停着、这一次明知放不下（用量加回答的下限超过窗口）：不发，这一轮以「自动压缩已暂停」出错结束（旧程序 `breaker.rs` 的
/// `Refuse`，2026-11-30 帮手一百零四）。放得下的照发（上面那条测试的第五、六轮）。
#[test]
fn a_request_that_cannot_fit_while_paused_is_not_sent() {
    let refused = || {
        Reply::error(
            400,
            &[("Content-Type", "application/json")],
            r#"{"error":{"message":"summary refused by policy 不行","type":"invalid_request_error"}}"#,
        )
    };
    let fine = || stream(costing(says(&["好。"]), 700));
    let server = serve(vec![
        fine(),
        refused(),
        refused(),
        refused(),
        fine(),
        fine(),
    ]);
    let home = Home::new(None);
    home.write_config(&compacting_config(
        &server.base_url,
        "window = 21700",
        "prepare = false",
    ));
    for n in 1..=4 {
        let message = format!("第{n}轮：{}", "中文 lorem ipsum 🙂 ".repeat(20));
        let mut args = vec!["ask"];
        if n > 1 {
            args.push("-c");
        }
        args.push(&message);
        home.run(&args, Input::Null);
    }
    assert_eq!(server.talks().len(), 4, "第二到四轮压缩没成，暂停了");
    // 三万个汉字：估出来远超过窗口减回答的下限。
    let big = format!("第五轮🙂：{}结尾😀", "长".repeat(30000));
    let out = home.run(&["ask", "-c", &big], Input::Null);
    assert_eq!(out.code, Some(1), "{out:?}");
    assert!(
        out.stderr.contains("自动压缩已暂停"),
        "照「自动压缩已暂停」出错：{}",
        out.stderr
    );
    assert!(out.stdout.is_empty(), "{out:?}");
    assert_eq!(server.talks().len(), 4, "明知放不下的不发");
    // 原话照中文界面写成中文（2026-11-30 帮手一百零五续：原来接的是英文的 `the request would not fit…`）；英文界面照旧是原话。
    assert!(
        out.stderr
            .contains("自动压缩已暂停：请求超出上下文窗口：已用 ")
            && out.stderr.contains(" token，超过了窗口的 21700 token")
            && !out.stderr.contains("would not fit"),
        "{}",
        out.stderr
    );
    let mut english = home.command(&["ask", "-c", &big]);
    english.env("LANG", "C.UTF-8");
    let out = crate::cli::run(&mut english, Input::Null);
    assert_eq!(out.code, Some(1), "{out:?}");
    assert!(
        out.stderr.contains("the request would not fit: ") && out.stderr.contains("> window 21700"),
        "{}",
        out.stderr
    );
    assert_eq!(server.talks().len(), 4, "英文界面同样不发");
}
