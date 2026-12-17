//! `tool agent` 的说明和参数拼法（CT-1c）：照会话交来的 `subagent` 说明生成，不连会话。

use super::super::{Exit, listing, parse_specs};
use super::*;

/// 会话交来的说明（同出厂的 `subagent`）和另一件。
const TOOLS: &str = r#"[{"type":"function","function":{"name":"subagent","description":"Start a subagent in a new session to do one task in the background.","parameters":{"type":"object","properties":{"description":{"type":"string","description":"Short title, 3 to 5 words."},"prompt":{"type":"string"},"fork":{"type":"boolean","description":"true: it continues from a copy of this conversation, with your model."},"model":{"type":"string","enum":["flagship","normal","lite"],"description":"Model for the subagent."}},"required":["description","prompt"]}}},
{"type":"function","function":{"name":"jobs","description":"Manage jobs","parameters":{"type":"object","properties":{}}}}]"#;

fn agent_spec() -> Spec {
    let mut specs = parse_specs(TOOLS);
    adopt(&mut specs);
    specs.into_iter().find(|s| s.name == NAME).expect("有")
}

/// 照命令行拼成交给会话的参数；用法错的写成「退出码 报错」。
fn built(rest: &[&str], stdin: &str) -> Result<String, String> {
    let spec = agent_spec();
    let rest: Vec<String> = rest.iter().map(|s| (*s).to_owned()).collect();
    let rest = positional(&spec, &rest).map_err(|Exit(c, t)| format!("{c} {t}"))?;
    let (args, _) = arguments(&spec, &rest, &mut || Ok(stdin.to_owned()))
        .map_err(|Exit(c, t)| format!("{c} {t}"))?;
    titled(&args).map_err(|Exit(c, t)| format!("{c} {t}"))
}

#[test]
fn subagent_is_listed_and_searched_as_agent() {
    let mut specs = parse_specs(TOOLS);
    adopt(&mut specs);
    assert_eq!(
        listing(&specs, &[]),
        "agent: Start a subagent.\njobs: Manage jobs\n"
    );
    assert_eq!(listing(&specs, &["subagent".into()]).lines().count(), 1);
    assert!(specs.iter().all(|s| s.name != "subagent"));
}

#[test]
fn help_puts_the_task_first_and_the_title_as_optional() {
    let got = help(&agent_spec());
    let first = got.lines().next().unwrap_or_default();
    assert_eq!(
        first,
        r#"Usage: "$LITEMIYU_BIN" tool agent <task> [--description <string>] [--fork] [--model <string>] [--json]"#
    );
    assert!(got.contains("  <task>, required\n"), "{got}");
    assert!(
        got.contains("  --description <string>\n      Short title, 3 to 5 words. Default:"),
        "{got}"
    );
    assert!(
        got.contains("  --model <string>, one of: flagship, normal, lite\n"),
        "{got}"
    );
    assert!(!got.contains("--prompt"), "{got}");
    assert!(got.ends_with("3 the session cannot be reached.\n"), "{got}");
}

#[test]
fn the_task_becomes_the_prompt_and_its_first_line_the_title() {
    assert_eq!(
        built(&["画一只鹈鹕\n第二行"], ""),
        Ok(r#"{"description":"画一只鹈鹕","prompt":"画一只鹈鹕\n第二行"}"#.to_owned())
    );
    // 标题最多 40 个字（按字符数，不按字节）；首行空的取第一个有字的行。
    let long = format!("\n  {}😀尾巴", "字".repeat(39));
    let want_title = format!("{}😀", "字".repeat(39));
    let got = built(&[&long], "").expect("拼得出");
    assert!(
        got.starts_with(&format!("{{\"description\":\"{want_title}\",")),
        "{got}"
    );
    // 写了标题的照写的；选项放在任务前后都行，布尔不带值。
    assert_eq!(
        built(
            &["--fork", "做事", "--description", "短", "--model", "lite"],
            ""
        ),
        Ok(r#"{"fork":true,"description":"短","model":"lite","prompt":"做事"}"#.to_owned())
    );
    assert_eq!(
        built(&["做事", "--fork", "false"], ""),
        Ok(r#"{"description":"做事","fork":false,"prompt":"做事"}"#.to_owned())
    );
}

#[test]
fn the_task_can_come_from_standard_input() {
    let task = "第一行 \"引号\"\r\n第二行😀";
    for rest in [&["-"][..], &["--prompt", "-"][..]] {
        assert_eq!(
            built(rest, task),
            Ok(
                r#"{"description":"第一行 \"引号\"","prompt":"第一行 \"引号\"\r\n第二行😀"}"#
                    .to_owned()
            )
        );
    }
}

#[test]
fn mistakes_are_usage_errors() {
    for (rest, needle) in [
        (&[][..], "agent needs the task"),
        (&["   "][..], "agent needs the task"),
        (&["一", "二"][..], "takes the task as one argument"),
        (&["做事", "--model", "huge"][..], ""),
        (
            &["做事", "--nope"][..],
            "unknown parameter --nope for agent",
        ),
        // 说明里没有的参数带着值（CT-5d：一档模型都没填时的 `--model`）：照「没有这个参数」报，不把值当成第二个任务。
        (
            &["--nope", "值", "做事"][..],
            "unknown parameter --nope for agent",
        ),
        (
            &["做事", "--nope", "值"][..],
            "unknown parameter --nope for agent",
        ),
        (
            &["做事", "--prompt", "又一个"][..],
            "--prompt was given twice",
        ),
    ] {
        match built(rest, "") {
            Err(got) => assert!(got.starts_with("2 ") && got.contains(needle), "{got}"),
            // 取值不对的照会话那一头的参数核对报（同原生的 `subagent`）。
            Ok(got) => assert!(needle.is_empty() && got.contains("huge"), "{got}"),
        }
    }
}

/// CT-28：单独的 `--` 以后的那一个是任务，`--` 开头的也是；选项写在 `--` 前面照旧；任务只许一个，写了 `--prompt` 又写任务的同写了两遍。
#[test]
fn after_a_lone_double_dash_comes_the_task() {
    assert_eq!(
        built(&["--", "--不是参数 的任务😀"], ""),
        Ok(r#"{"description":"--不是参数 的任务😀","prompt":"--不是参数 的任务😀"}"#.to_owned())
    );
    assert_eq!(
        built(&["--description", "短", "--fork", "--", "--help"], ""),
        Ok(r#"{"description":"短","fork":true,"prompt":"--help"}"#.to_owned())
    );
    assert_eq!(
        built(&["--", "-"], "从标准输入"),
        Ok(r#"{"description":"从标准输入","prompt":"从标准输入"}"#.to_owned())
    );
    for (rest, needle) in [
        (&["一", "--", "二"][..], "takes the task as one argument"),
        (&["--", "一", "二"][..], "takes the task as one argument"),
        (
            &["--prompt", "一", "--", "二"][..],
            "--prompt was given twice",
        ),
    ] {
        let got = built(rest, "").unwrap_err();
        assert!(got.starts_with("2 ") && got.contains(needle), "{got}");
    }
}
