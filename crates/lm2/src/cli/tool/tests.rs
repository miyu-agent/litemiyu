//! `litemiyu tool` 的说明和参数拼法（CT-1）：照会话交来的工具说明数组生成，不连会话。

use super::*;

/// 交给模型的工具说明里的三件（一件 MCP 的）。
const TOOLS: &str = r#"[{"type":"function","function":{"name":"read","description":"Read a file.\nSecond line.","parameters":{"type":"object","properties":{"file_path":{"type":"string","description":"Absolute path"},"offset":{"type":"integer"},"limit":{"type":"integer"}},"required":["file_path"]}}},
{"type":"function","function":{"name":"jobs","description":"Manage jobs","parameters":{"type":"object","properties":{"action":{"type":"string","enum":["list","output"]},"wait":{"type":"integer"},"watch":{"type":"boolean"},"edits":{"type":"array"}},"required":["action"]}}},
{"type":"function","function":{"name":"mcp__probe__echo","description":"Says it back.","parameters":{"type":"object","properties":{"text":{"type":"string","description":"What to say."}},"required":["text"]}}}]"#;

fn spec(name: &str) -> Spec {
    parse_specs(TOOLS)
        .into_iter()
        .find(|s| s.name == name)
        .expect("有")
}

fn args(name: &str, rest: &[&str], stdin: &str) -> Result<(String, bool), String> {
    let rest: Vec<String> = rest.iter().map(|s| (*s).to_owned()).collect();
    let mut reads = 0;
    arguments(&spec(name), &rest, &mut || {
        reads += 1;
        Ok(stdin.to_owned())
    })
    .map_err(|Exit(code, text)| format!("{code} {text}"))
}

#[test]
fn listing_shows_first_lines_and_mcp_tools_as_service_dot_tool() {
    let specs = parse_specs(TOOLS);
    assert_eq!(
        listing(&specs, &[]),
        "read: Read a file.\njobs: Manage jobs\nprobe.echo: Says it back.\n"
    );
    assert_eq!(listing(&specs, &["second".into()]), "read: Read a file.\n");
    assert_eq!(
        listing(&specs, &["probe".into(), "back".into()]),
        "probe.echo: Says it back.\n"
    );
    assert_eq!(listing(&specs, &["没有".into()]), "");
}

#[test]
fn help_lists_every_parameter_in_order_with_type_and_required() {
    let text = help(&spec("read"));
    assert!(text.starts_with(
        "Usage: \"$LITEMIYU_BIN\" tool read [--json] --file_path <string> [--offset <integer>] [--limit <integer>]\n\nRead a file.\nSecond line.\n\nParameters:\n  --file_path <string>, required\n      Absolute path\n  --offset <integer>\n  --limit <integer>\n\n"
    ), "{text}");
    assert!(help(&spec("jobs")).contains("  --action <string>, required, one of: list, output\n"));
}

#[test]
fn values_follow_the_schema_types() {
    assert_eq!(
        args(
            "read",
            &["--file_path", "/w/中文 \"引号\"😀", "--offset", "2"],
            ""
        ),
        Ok((
            r#"{"file_path":"/w/中文 \"引号\"😀","offset":2}"#.to_owned(),
            false
        ))
    );
    assert_eq!(
        args("jobs", &["--action", "list", "--watch", "--json"], ""),
        Ok((r#"{"action":"list","watch":true}"#.to_owned(), true))
    );
    let joined = args(
        "jobs",
        &["--watch", "false", "--edits", "[1,\"二\"]", "--action=x"],
        "",
    );
    assert!(joined.unwrap_err().starts_with("2 "), "不认 --键=值");
    assert_eq!(
        args(
            "jobs",
            &["--watch", "false", "--edits", "[1,\"二\"]", "--action", "x"],
            ""
        ),
        Ok((
            r#"{"watch":false,"edits":[1,"二"],"action":"x"}"#.to_owned(),
            false
        ))
    );
}

#[test]
fn long_text_comes_from_standard_input_once() {
    let long = "第一行\n\"引号\" $HOME `x`\n结尾😀";
    assert_eq!(
        args("read", &["--file_path", "-"], long),
        Ok((
            format!("{{\"file_path\":{}}}", {
                let mut out = Vec::new();
                lm2_json::Writer::new(&mut out).string(long).unwrap();
                String::from_utf8(out).unwrap()
            }),
            false
        ))
    );
    assert_eq!(
        args("read", &["--json-args", "-"], "{\"file_path\":\"/a\"}"),
        Ok(("{\"file_path\":\"/a\"}".to_owned(), false))
    );
    let twice = args("jobs", &["--action", "-", "--edits", "-"], "[]");
    assert!(twice.unwrap_err().starts_with("2 "));
}

#[test]
fn mistakes_are_usage_errors_with_the_right_way_to_write_it() {
    for (rest, needle) in [
        (
            &["--nope", "1"][..],
            "unknown parameter --nope for read. Parameters: --file_path, --offset, --limit",
        ),
        (
            &["--offset", "两"][..],
            "--offset expects <integer>, got \"两\"",
        ),
        (&["--file_path"][..], "--file_path needs a value"),
        (
            &["--file_path", "a", "--file_path", "b"][..],
            "--file_path was given twice",
        ),
        (
            &["/w/a", "1", "2", "3"][..],
            "unexpected argument \"3\" for read",
        ),
        (
            &["--json-args", "[1]"][..],
            "--json-args must be one JSON object",
        ),
    ] {
        let got = args("read", rest, "").unwrap_err();
        assert!(got.starts_with("2 ") && got.contains(needle), "{got}");
    }
}

/// 不带参数名的值照说明里参数的先后依次填进去（CT-13）：写了参数名的那几件跳过；`-` 从标准输入读；多出来的报用法错。
#[test]
fn values_without_a_parameter_name_fill_the_parameters_in_order() {
    assert_eq!(
        args("jobs", &["list"], ""),
        Ok((r#"{"action":"list"}"#.to_owned(), false))
    );
    assert_eq!(
        args("jobs", &["output", "7", "--json"], ""),
        Ok((r#"{"action":"output","wait":7}"#.to_owned(), true))
    );
    assert_eq!(
        args("jobs", &["--action", "output", "3"], ""),
        Ok((r#"{"action":"output","wait":3}"#.to_owned(), false))
    );
    assert_eq!(
        args("read", &["/w/中文😀", "--limit", "5", "2"], ""),
        Ok((
            r#"{"limit":5,"file_path":"/w/中文😀","offset":2}"#.to_owned(),
            false
        ))
    );
    assert_eq!(
        args("probe.echo", &["-"], "第一行\n结尾😀"),
        Ok((r#"{"text":"第一行\n结尾😀"}"#.to_owned(), false))
    );
    let wrong = args("read", &["/w/a", "两"], "").unwrap_err();
    assert!(
        wrong.starts_with("2 ") && wrong.contains("--offset expects <integer>, got \"两\""),
        "{wrong}"
    );
    let mixed = args("read", &["/w/a", "--json-args", "{}"], "").unwrap_err();
    assert!(
        mixed.starts_with("2 ") && mixed.contains("--json-args cannot be mixed"),
        "{mixed}"
    );
}

/// 唯一的不带参数名的值是一个 JSON 对象、每个键都是这件命令的参数（CT-15）：照对象的键填参数，同 `--json-args`。别的照旧照先后填。
#[test]
fn one_json_object_whose_keys_are_parameters_is_the_whole_arguments() {
    assert_eq!(
        args("probe.echo", &[r#"{"text":"你好😀"}"#], ""),
        Ok((r#"{"text":"你好😀"}"#.to_owned(), false))
    );
    assert_eq!(
        args(
            "read",
            &[r#" {"file_path":"/w/中文","limit":3}"#, "--json"],
            ""
        ),
        Ok((r#" {"file_path":"/w/中文","limit":3}"#.to_owned(), true))
    );
    // 键不全是参数的、空对象、不止一个值的、另写了带参数名的：照旧照先后填（字符串原样）。
    assert_eq!(
        args("probe.echo", &[r#"{"other":1}"#], ""),
        Ok((r#"{"text":"{\"other\":1}"}"#.to_owned(), false))
    );
    assert_eq!(
        args("probe.echo", &["{}"], ""),
        Ok((r#"{"text":"{}"}"#.to_owned(), false))
    );
    assert_eq!(
        args("read", &[r#"{"limit":3}"#, "2"], ""),
        Ok((
            r#"{"file_path":"{\"limit\":3}","offset":2}"#.to_owned(),
            false
        ))
    );
    assert_eq!(
        args("read", &["--limit", "5", r#"{"file_path":"/a"}"#], ""),
        Ok((
            r#"{"limit":5,"file_path":"{\"file_path\":\"/a\"}"}"#.to_owned(),
            false
        ))
    );
}

/// 只许几个值的参数写了别的（CT-18）：交给会话以前算用法错，说这个参数能取哪些值、给的是什么，接怎么看用法；`--json-args` 交的
/// 整份同样查。MCP 的照旧交给对方的服务。
#[test]
fn a_value_outside_the_choices_says_the_choices() {
    let jobs = spec("jobs");
    assert!(choices(&jobs, r#"{"action":"list"}"#).is_ok());
    assert!(choices(&jobs, r#"{"wait":3}"#).is_ok(), "没写的不管");
    let Err(Exit(code, text)) = choices(&jobs, r#"{"action":"read😀"}"#) else {
        panic!("该是用法错")
    };
    assert_eq!(code, 2);
    assert_eq!(
        text,
        "litemiyu tool: --action takes one of: list, output; got \"read😀\". Run \"$LITEMIYU_BIN\" tool jobs --help\n"
    );
    let mcp = parse_specs(
        r#"[{"type":"function","function":{"name":"mcp__probe__pick","parameters":{"type":"object","properties":{"color":{"type":"string","enum":["red"]}}}}}]"#,
    );
    assert!(
        choices(&mcp[0], r#"{"color":"blue"}"#).is_ok(),
        "MCP 的交给对方"
    );
}

/// 说明里的动词和取值的名字对不上的（CT-18）：`jobs` 的 `read` 排在 `output` 后面，`--help` 照实列出。
#[test]
fn jobs_also_takes_read_next_to_output() {
    let mut specs = parse_specs(
        r#"[{"type":"function","function":{"name":"jobs","description":"List, read or stop background jobs.","parameters":{"type":"object","properties":{"action":{"type":"string","enum":["list","output","stop"]}}}}}]"#,
    );
    args::also(&mut specs);
    args::also(&mut specs);
    assert_eq!(
        specs[0].params[0].choices,
        ["list", "output", "read", "stop"]
    );
    assert!(help(&specs[0]).contains("  --action <string>, one of: list, output, read, stop\n"));
    assert!(choices(&specs[0], r#"{"action":"read"}"#).is_ok());
}

/// 拼不成参数的用法错末尾接怎么看用法（CT-18）；已经说了的不再接。
#[test]
fn usage_errors_end_with_how_to_see_the_usage() {
    let pointer = ". Run \"$LITEMIYU_BIN\" tool read --help\n";
    for rest in [&["--offset", "两"][..], &["--nope", "1"], &["--file_path"]] {
        let got = args("read", rest, "").unwrap_err();
        assert!(got.starts_with("2 ") && got.ends_with(pointer), "{got}");
    }
    let extra = args("read", &["/w/a", "1", "2", "3"], "").unwrap_err();
    assert_eq!(extra.matches("--help").count(), 1, "{extra}");
}

/// `describe a b` 多写了词的用法错照写的那个词说（CT-18，原来说的是 `help`）。
#[test]
fn too_many_names_are_said_with_the_word_written() {
    let Err(Exit(code, text)) = help_of("describe", &["a".to_owned(), "b".to_owned()]) else {
        panic!("该是用法错")
    };
    assert_eq!(code, 2);
    assert_eq!(
        text,
        "litemiyu tool: describe takes one command name, as \"$LITEMIYU_BIN\" tool describe <command>\n"
    );
}

/// CT-28：单独的 `--` 以后全部是不带参数名的值，照 `--help` 的先后填：`--` 开头的、`--json`、JSON 对象都是值，`-` 照旧读标准
/// 输入；要值的参数后面紧跟的 `--` 是它的值（同 getopt），布尔的后面的 `--` 照分隔算。
#[test]
fn a_lone_double_dash_ends_the_parameter_names() {
    assert_eq!(
        args("read", &["--", "--json"], ""),
        Ok((r#"{"file_path":"--json"}"#.to_owned(), false))
    );
    assert_eq!(
        args("read", &["--offset", "2", "--", "--file_path"], ""),
        Ok((
            r#"{"offset":2,"file_path":"--file_path"}"#.to_owned(),
            false
        ))
    );
    assert_eq!(
        args("probe.echo", &["--json", "--", "--你好 😀"], ""),
        Ok((r#"{"text":"--你好 😀"}"#.to_owned(), true))
    );
    assert_eq!(
        args("read", &["--", "--", "3"], ""),
        Ok((r#"{"file_path":"--","offset":3}"#.to_owned(), false))
    );
    assert_eq!(
        args("probe.echo", &["--", r#"{"text":"x"}"#], ""),
        Ok((r#"{"text":"{\"text\":\"x\"}"}"#.to_owned(), false))
    );
    assert_eq!(
        args("probe.echo", &["--", "-"], "标准输入😀"),
        Ok((r#"{"text":"标准输入😀"}"#.to_owned(), false))
    );
    assert_eq!(
        args("jobs", &["--watch", "--", "list"], ""),
        Ok((r#"{"watch":true,"action":"list"}"#.to_owned(), false))
    );
    // 要值的参数后面紧跟的 `--` 是它的值。
    assert_eq!(
        args("read", &["--file_path", "--"], ""),
        Ok((r#"{"file_path":"--"}"#.to_owned(), false))
    );
    // 值比参数多的照旧是用法错。
    let more = args("read", &["--", "a", "1", "2", "--x"], "").unwrap_err();
    assert!(
        more.starts_with("2 ") && more.contains("unexpected argument \"--x\" for read"),
        "{more}"
    );
}
