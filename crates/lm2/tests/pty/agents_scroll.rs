//! 子代理状态行能滚（2026-11-28，项目主人：派了十几个子代理，焦点 `↓` 到列出来的最后一个就下不去了，下面还有 16 个够不着）：
//! 一次派 20 个挂着不结束的子代理，`↓` 一路走到第 20 个，每一步看焦点那一行是谁、上下的提示写着几个；`↑` 一路回主会话；
//! 中间让几个报完，焦点还在原来那一个上；`Enter` 切进第 17 个。中文、英文各一遍。
//!
//! 每个子代理等工作目录里自己的 `go-NN` 文件（或者 `go-all`；数着最多等 180 秒，测试中途失败也自己退出，不留进程；不写 GNU 的
//! `timeout`，macOS 上没有，LM-7）：测试要它报完时才放那个文件。

use crate::support::{Options, Session, served_by};

/// 子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";

/// 派几个。
const TOTAL: usize = 20;

/// 一次调 `calls` 里的每一件（OpenAI Chat 流式写法，一个 `tool_calls` 里好几件）。
fn calls_each(calls: &[(String, String)]) -> String {
    let tool_calls: Vec<serde_json::Value> = calls
        .iter()
        .enumerate()
        .map(|(i, (name, arguments))| {
            serde_json::json!({
                "index": i,
                "id": format!("call_{i}"),
                "type": "function",
                "function": { "name": name, "arguments": arguments }
            })
        })
        .collect();
    let first = serde_json::json!({
        "choices": [{ "index": 0, "delta": { "role": "assistant", "tool_calls": tool_calls }, "finish_reason": null }]
    });
    format!(
        "data: {first}\n\ndata: {}\n\ndata: [DONE]\n\n",
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#
    )
}

/// 主会话一次派 20 个（名字 `活01`…`活20`），派出去说一句，看到回报说一句；子会话跑一条等自己的 `go-NN` 的命令，等到了说一句。
fn twenty(body: &str) -> String {
    let tool = body.contains(r#""role":"tool""#);
    if body.contains(CHILD) {
        if tool {
            return crate::replies::says(&["child: done"]);
        }
        let mark = "Wait for the file go-";
        let at = body.find(mark).expect("交代里写着等哪个文件") + mark.len();
        let n = &body[at..at + 2];
        let command = format!(
            "sh -c 'i=0; until [ -e go-{n} ] || [ -e go-all ] || [ $i -ge 1800 ]; do sleep 0.1; i=$((i+1)); done'"
        );
        let args = serde_json::json!({ "command": command, "description": format!("Wait {n}") });
        return crate::replies::calls("shell", &args.to_string());
    }
    if body.contains("<subagent-report") {
        crate::replies::says(&["看到回报了。"])
    } else if tool {
        crate::replies::says(&["派出去了。"])
    } else {
        let calls: Vec<(String, String)> = (1..=TOTAL)
            .map(|i| {
                let args = serde_json::json!({
                    "description": format!("活{i:02}"),
                    "prompt": format!("Wait for the file go-{i:02}."),
                });
                (
                    "shell".to_string(),
                    crate::replies::agent_shell(&args.to_string()),
                )
            })
            .collect();
        calls_each(&calls)
    }
}

/// 两种语言的字：主会话那一行、两行提示认得出来的那一截。
struct Words {
    main: &'static str,
    above: &'static str,
    below: &'static str,
    tag: &'static str,
    shots: &'static str,
}

const ZH: Words = Words {
    main: "主会话",
    above: "上面还有",
    below: "还有",
    tag: "子代理 · 活17",
    shots: "zh",
};

const EN: Words = Words {
    main: "Main session",
    above: "more above",
    below: "more",
    tag: "Subagent · 活17",
    shots: "en",
};

/// 屏幕最底下这一块画出来的。
#[derive(Debug, Default, PartialEq)]
struct Block {
    /// 焦点那一行（`❯ ` 打头）的名字，主会话那一行是 `main`。
    focused: Option<String>,
    /// 实心圆的那一个（正在看的）。
    viewed: Option<String>,
    names: Vec<String>,
    above: Option<usize>,
    below: Option<usize>,
}

fn digits(text: &str) -> usize {
    text.chars()
        .filter(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .unwrap_or(0)
}

fn block(screen: &str, words: &Words) -> Option<Block> {
    let rows: Vec<&str> = screen.lines().collect();
    let main = rows.iter().rposition(|r| {
        let body = r.strip_prefix("❯ ").unwrap_or(r.trim_start());
        body.starts_with(&format!("● {}", words.main))
            || body.starts_with(&format!("○ {}", words.main))
    })?;
    let mut out = Block::default();
    if rows[main].starts_with("❯ ") {
        out.focused = Some("main".into());
    }
    for row in &rows[main + 1..] {
        let focused = row.starts_with("❯ ");
        let body = row
            .strip_prefix("❯ ")
            .unwrap_or(row.trim_start())
            .trim_end();
        if body.contains(words.above) {
            out.above = Some(digits(body));
        } else if body.starts_with("○ ") || body.starts_with("● ") {
            let name = body[4..]
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_string();
            if focused {
                out.focused = Some(name.clone());
            }
            if body.starts_with("● ") {
                out.viewed = Some(name.clone());
            }
            out.names.push(name);
        } else if body.contains(words.below) {
            out.below = Some(digits(body));
        }
    }
    Some(out)
}

/// 等这一块的焦点停在 `name` 上，交回那时画的。窗口里画的、上下写的几个要对得上：`total` 个一个不少。
fn focus_on(session: &Session, words: &Words, name: &str, total: usize) -> Block {
    let last = std::cell::RefCell::new(None);
    session.wait_until(&format!("焦点到 {name}"), |s| {
        let got = block(&s.screen(), words);
        let ok = got.as_ref().is_some_and(|b| {
            b.focused.as_deref() == Some(name)
                && b.above.unwrap_or(0) + b.names.len() + b.below.unwrap_or(0) == total
        });
        if ok {
            *last.borrow_mut() = got;
        }
        ok
    });
    last.into_inner().expect("等到了")
}

fn walk(words: &Words) {
    let mut options = Options {
        cols: Some(70),
        ..Options::default()
    };
    let config = |url: &str| {
        let ui = if words.shots == "en" {
            "\n[ui]\nlanguage = \"en\"\n"
        } else {
            ""
        };
        format!(
            "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
             [providers.fake.models.\"m1\"]\n\n[models]\nchat = \"fake/m1\"\n{ui}"
        )
    };
    options.rows = Some(40);
    let session = Session::launch_with(Some(&config(&served_by(twenty))), &[], &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text("派二十个子代理");
    session.press_enter();
    session.wait_for("派出去了。", "主会话派出去以后说的");
    session.wait_until("20 个都列着", |s| {
        block(&s.screen(), words).is_some_and(|b| b.names.len() + b.below.unwrap_or(0) == TOTAL)
    });
    let first = block(&session.screen(), words).expect("这一块在");
    assert_eq!(
        first.names,
        ["活01", "活02", "活03", "活04", "活05"],
        "照派的先后：{first:?}"
    );
    assert_eq!(first.below, Some(15), "{first:?}");
    // ↓ 到主会话那一行，再一路往下。
    session.press(b"\x1b[B");
    focus_on(&session, words, "main", TOTAL);
    for k in 1..=TOTAL {
        session.press(b"\x1b[B");
        let name = format!("活{k:02}");
        let b = focus_on(&session, words, &name, TOTAL);
        let (top, bottom) = (digits(&b.names[0]), digits(b.names.last().expect("画了")));
        assert_eq!(b.above.unwrap_or(0), top - 1, "第 {k} 个：{b:?}");
        assert_eq!(b.below.unwrap_or(0), TOTAL - bottom, "第 {k} 个：{b:?}");
        let rows = b.names.len() + usize::from(b.above.is_some()) + usize::from(b.below.is_some());
        assert_eq!(rows, 6, "这一块不变高：{b:?}");
        match k {
            5 => assert_eq!((b.above, b.below), (None, Some(15)), "{b:?}"),
            6 => assert_eq!((b.above, b.below), (Some(2), Some(14)), "{b:?}"),
            20 => assert_eq!((b.above, b.below), (Some(15), None), "{b:?}"),
            _ => {}
        }
        if k == 12 {
            session.shot(&format!("agents-scroll-{}-middle", words.shots));
        }
    }
    session.shot(&format!("agents-scroll-{}-last", words.shots));
    // 到头不绕回。
    session.press(b"\x1b[B");
    session.press(b"\x1b[A");
    focus_on(&session, words, "活19", TOTAL);
    for k in (1..19).rev() {
        session.press(b"\x1b[A");
        focus_on(&session, words, &format!("活{k:02}"), TOTAL);
    }
    session.press(b"\x1b[A");
    let b = focus_on(&session, words, "main", TOTAL);
    assert_eq!(
        b.names.first().map(String::as_str),
        Some("活01"),
        "回到最上面：{b:?}"
    );
    // 走到第 10 个，让第 3、4 个报完：焦点还在第 10 个上。
    for _ in 0..10 {
        session.press(b"\x1b[B");
    }
    focus_on(&session, words, "活10", TOTAL);
    for n in ["03", "04"] {
        std::fs::write(session.work().join(format!("go-{n}")), "").expect("写得进");
    }
    focus_on(&session, words, "活10", TOTAL - 2);
    // 它自己报完了：落到原来的下一个。
    std::fs::write(session.work().join("go-10"), "").expect("写得进");
    focus_on(&session, words, "活11", TOTAL - 3);
    // 走到第 17 个，Enter 切进去。
    for _ in 0..6 {
        session.press(b"\x1b[B");
    }
    focus_on(&session, words, "活17", TOTAL - 3);
    session.press_enter();
    session.wait_for(words.tag, "切进第 17 个：输入框上边框写它的名字");
    session.wait_for("Wait 17", "它正在跑的那一步");
    let b = focus_on(&session, words, "活17", TOTAL - 3);
    assert_eq!(
        b.viewed.as_deref(),
        Some("活17"),
        "切对了：它成了实心：{b:?}"
    );
    // Esc 回输入框：窗口照正在看的那一个摆，它还看得见。
    session.press(b"\x1b");
    session.wait_until(
        "焦点回输入框、正在看的那一个还在窗口里",
        |s| {
            block(&s.screen(), words)
                .is_some_and(|b| b.focused.is_none() && b.viewed.as_deref() == Some("活17"))
        },
    );
    session.shot(&format!("agents-scroll-{}-viewing", words.shots));
    std::fs::write(session.work().join("go-all"), "").expect("写得进");
}

#[test]
fn down_reaches_every_one_of_twenty_subagents_and_the_focus_follows_the_same_one() {
    walk(&ZH);
}

#[test]
fn the_same_in_english() {
    walk(&EN);
}
