//! 参数写错时回给模型的那一句（CT-18）：说哪个参数、能取哪些值、缺哪个，命令的末尾接怎么看用法；不是解析库的原文（`unknown
//! variant …`、`at line 1 column N`）。`jobs` 的说明写的是「List, read or stop」：`tool jobs read j1` 同 `tool jobs output j1`。

use crate::cli::{Home, Input, serve, stream};
use crate::replies::{calls, says};

fn config(url: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\ninputs = [\"text\", \"image\"]\n\n[models]\nchat = \"fake/m1\"\n"
    )
}

/// 跑一遍 `ask --yes`：模型依次做 `steps` 里的每一步，最后说一句；交回每一步之后那次请求里最后一条工具结果。
fn results(home: &Home, steps: &[(&str, String)]) -> Vec<String> {
    let mut replies: Vec<_> = steps
        .iter()
        .map(|(name, args)| stream(calls(name, args)))
        .collect();
    replies.push(stream(says(&["好了😀"])));
    let server = serve(replies);
    home.write_config(&config(&server.base_url));
    let out = home.run(&["ask", "--yes", "参数写错"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let talks = server.talks();
    assert!(talks.len() > steps.len(), "{talks:?}");
    talks[1..=steps.len()]
        .iter()
        .map(|talk| {
            let body: serde_json::Value = serde_json::from_str(talk).expect("请求是 JSON");
            let messages = body["messages"].as_array().expect("有 messages");
            let tool = messages.iter().rev().find(|m| m["role"] == "tool");
            tool.expect("有工具结果")["content"]
                .as_str()
                .expect("结果是字")
                .to_owned()
        })
        .collect()
}

/// `<名>` 和 `</名>` 之间的那一段。
fn part<'a>(text: &'a str, name: &str) -> &'a str {
    let (from, to) = (format!("<{name}>\n"), format!("</{name}>"));
    let start = text
        .find(&from)
        .unwrap_or_else(|| panic!("有 {from}: {text}"))
        + from.len();
    let len = text[start..]
        .find(&to)
        .unwrap_or_else(|| panic!("有 {to}: {text}"));
    &text[start..start + len]
}

fn wrapped(name: &str, args: &str) -> String {
    format!(r#"echo "<{name}>"; "$B" {args} 2>&1; echo "code=$?"; echo "</{name}>"; "#)
}

#[test]
fn jobs_read_works_as_output_and_wrong_arguments_say_what_to_write() {
    let home = Home::new(None);
    // 等后台的 j1 跑完，两次读到的是同一份输出。
    let mut command = String::from(
        r#"B="$LITEMIYU_BIN"; for i in $(seq 100); do "$B" tool jobs list | grep -q running || break; sleep 0.1; done; "#,
    );
    for (name, args) in [
        ("read", "tool jobs read j1"),
        ("readnamed", "tool jobs --action read --id j1"),
        ("output", "tool jobs output j1"),
        ("frob", "tool jobs frob"),
        ("frobjson", r#"tool jobs --json-args '{"action":"frob"}'"#),
        ("type", "tool jobs list --offset 两"),
        ("unknown", "tool jobs --nope 1"),
        ("describe", "tool describe a b"),
        ("help", "tool jobs --help"),
    ] {
        command.push_str(&wrapped(name, args));
    }
    let steps = [
        (
            "shell",
            r#"{"command":"echo bg-out😀","description":"bg","run_in_background":true}"#.to_owned(),
        ),
        (
            "shell",
            serde_json::json!({"command": command, "description": "写错"}).to_string(),
        ),
        ("shell", r#"{"description":"no command"}"#.to_owned()),
    ];
    let got = results(&home, &steps);
    let text = &got[1];
    let pointer = r#". Run "$LITEMIYU_BIN" tool jobs --help"#;

    assert_eq!(part(text, "output"), "bg-out😀\ncode=0\n", "{text}");
    assert_eq!(part(text, "read"), part(text, "output"), "{text}");
    assert_eq!(part(text, "readnamed"), part(text, "output"), "{text}");
    let frob = format!(
        "litemiyu tool: --action takes one of: list, output, read, stop; got \"frob\"{pointer}\ncode=2\n"
    );
    assert_eq!(part(text, "frob"), frob, "{text}");
    assert_eq!(part(text, "frobjson"), frob, "{text}");
    assert_eq!(
        part(text, "type"),
        format!("litemiyu tool: --offset expects <integer>, got \"两\"{pointer}\ncode=2\n"),
        "{text}"
    );
    assert_eq!(
        part(text, "unknown"),
        format!(
            "litemiyu tool: unknown parameter --nope for jobs. Parameters: --action, --id, --offset{pointer}\ncode=2\n"
        ),
        "{text}"
    );
    assert_eq!(
        part(text, "describe"),
        "litemiyu tool: describe takes one command name, as \"$LITEMIYU_BIN\" tool describe <command>\ncode=2\n",
        "{text}"
    );
    assert!(
        part(text, "help").contains("  --action <string>, one of: list, output, read, stop\n"),
        "{text}"
    );
    for word in ["variant", "line 1", "column"] {
        assert!(!text.contains(word), "{word}: {text}");
    }
    // 原生调用缺了必填的参数：说缺哪个。
    assert_eq!(got[2], "Bad arguments: `command` is required.\n");
}
