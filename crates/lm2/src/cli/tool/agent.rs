//! `litemiyu tool agent "任务"`（CT-1c）：派一个子代理做一件事。CT-9f2 起像 shell 的 `disown`：派出去就返回，打印会话答回的那一句
//! （同原生 `subagent` 的结果，带任务号），命令随即结束；子代理独立运行，做完的报告照原生派的那条路作为一句别处来的话送到会话
//! （闲着叫醒、在忙排到这一轮后面）。前台、后台跑没有区别；杀掉这条命令不影响已经派出去的子代理，停它用 `tool jobs stop`。
//!
//! 会话交来的工具说明里的 `subagent` 在命令里换成 `agent`（[`adopt`]），说明换成命令自己的（参数的写法不同）。任务是第一个位置
//! 参数（写 `-` 的从标准输入读，也可以写 `--prompt -`；单独的 `--` 以后的那一个是任务，`--` 开头的也是，CT-28）；`--description` 没写的取任务第一行的前 [`TITLE_CHARS`] 个字。参数照
//! `subagent` 的参数格式拼（[`super::arguments`]），经通道以 [`Op::Agent`] 交给会话。派出去了退出 0，没派出去的 1。

use lm2_core::door::Op;

use super::{
    BIN, DASHES, Exit, Spec, arguments, ask, asks_help, emit, kind_of, print, stdin_text, text_of,
    usage,
};

/// 命令里的名字。
pub(super) const NAME: &str = "agent";

/// 会话交来的说明里的名字。
const NATIVE: &str = "subagent";

/// 放任务的参数。
const PROMPT: &str = "prompt";

/// 短标题的参数。
const TITLE: &str = "description";

/// 没写 `--description` 的取任务第一行的前几个字。
const TITLE_CHARS: usize = 40;

/// 说明：第一行进 `list`。
const DESCRIPTION: &str =
    "Start a subagent.\nIt runs on its own and reports to this session when it finishes.";

/// 任务那一项的说明。
const TASK: &str =
    "The whole task for the subagent, as one argument. Write - to read it from standard input.";

/// `--description` 的说明。
const TITLE_HELP: &str = "Short title, 3 to 5 words. Default: the start of the task's first line.";

/// 说明后面接的那几句（同别的命令的，退出码照这一件写）。
const NOTES: &str = r#"--json prints the result as one line: {"ok":true|false,"output":"..."}.
Exit status: 0 the subagent started, 1 it could not start, 2 usage error, 3 the session cannot be reached.
"#;

/// 会话交来的 `subagent` 换成命令的 `agent`：名字、说明换掉；任务那一项挪到最前（`--help` 里它本来就排第一，[`positional`] 把任务
/// 写在 `--` 后面交给参数的拼法，照这个先后填进任务），别的参数照旧。
pub(super) fn adopt(specs: &mut [Spec]) {
    for spec in specs.iter_mut().filter(|s| s.name == NATIVE) {
        spec.name = NAME.to_owned();
        spec.description = DESCRIPTION.to_owned();
        if let Some(at) = spec.params.iter().position(|p| p.name == PROMPT) {
            let prompt = spec.params.remove(at);
            spec.params.insert(0, prompt);
        }
    }
}

/// `agent --help`。
fn help(spec: &Spec) -> String {
    let others: Vec<_> = spec.params.iter().filter(|p| p.name != PROMPT).collect();
    let mut line = format!("Usage: {BIN} {NAME} <task>");
    for p in &others {
        let one = match kind_of(p) {
            "boolean" => format!("--{}", p.name),
            kind => format!("--{} <{kind}>", p.name),
        };
        match p.required && p.name != TITLE {
            true => line.push_str(&format!(" {one}")),
            false => line.push_str(&format!(" [{one}]")),
        }
    }
    line.push_str(" [--json]");
    let mut out =
        format!("{line}\n\n{DESCRIPTION}\n\nParameters:\n  <task>, required\n      {TASK}\n");
    for p in others {
        out.push_str(&format!("  --{} <{}>", p.name, kind_of(p)));
        if p.required && p.name != TITLE {
            out.push_str(", required");
        }
        if !p.choices.is_empty() {
            out.push_str(&format!(", one of: {}", p.choices.join(", ")));
        }
        out.push('\n');
        let about = match p.name.as_str() {
            TITLE => TITLE_HELP,
            _ => &p.description,
        };
        for l in about.lines() {
            out.push_str(&format!("      {l}\n"));
        }
    }
    out.push('\n');
    out.push_str(NOTES);
    out
}

/// `agent …`：任务换成 `--prompt`，照参数格式拼好，补上短标题，交给会话派出去。
pub(super) fn run(spec: &Spec, rest: &[String]) -> Result<u8, Exit> {
    if asks_help(rest) {
        return print(&help(spec));
    }
    let rest = positional(spec, rest)?;
    let (args, json) = arguments(spec, &rest, &mut stdin_text)?;
    let args = titled(&args)?;
    let (status, output) = ask(Op::Agent, NAME, &args)?;
    emit(NAME, status, output, json)
}

/// 位置参数（任务，单独的 `--` 以后的也是）挪到最后、前面放一个 `--`（任务可以是 `--` 开头的，CT-28），参数的拼法照 [`adopt`]
/// 排好的先后填进 `--prompt`；别的照原样。位置参数只许一个；写了任务又写了 `--prompt` 的同写了两遍。
fn positional(spec: &Spec, rest: &[String]) -> Result<Vec<String>, Exit> {
    let param = |key: &str| {
        spec.params
            .iter()
            .find(|p| p.name == key || p.name.replace('_', "-") == key)
    };
    let is_value = |v: Option<&String>| v.is_some_and(|v| !(v.starts_with("--") && v.len() > 2));
    let mut out = Vec::with_capacity(rest.len() + 1);
    let mut task: Option<&String> = None;
    let mut prompted = false;
    let one_task = || {
        usage(format!(
            "{NAME} takes the task as one argument: put it in quotes, or write - and pass it on standard input. Run {BIN} {NAME} --help"
        ))
    };
    let mut i = 0;
    while i < rest.len() {
        let arg = &rest[i];
        i += 1;
        if arg == DASHES {
            for arg in &rest[i..] {
                if task.replace(arg).is_some() {
                    return Err(one_task());
                }
            }
            break;
        }
        if let Some(key) = arg.strip_prefix("--").filter(|k| !k.is_empty()) {
            prompted |= param(key).is_some_and(|p| p.name == PROMPT);
            out.push(arg.clone());
            let next = rest.get(i);
            let takes = match (key, param(key)) {
                ("json-args", _) => is_value(next),
                (_, Some(p)) if kind_of(p) == "boolean" => {
                    next.is_some_and(|v| v == "true" || v == "false")
                }
                (_, Some(_)) => is_value(next),
                ("json", _) => false,
                // 说明里没有的参数（一档模型都没填时的 `--model`，CT-5d）：连它的值一起留给参数的拼法，照「unknown parameter」报，
                // 不把值当成第二个任务。
                (_, None) => is_value(next),
            };
            if takes && let Some(v) = next {
                out.push(v.clone());
                i += 1;
            }
            continue;
        }
        if task.replace(arg).is_some() {
            return Err(one_task());
        }
    }
    if let Some(task) = task {
        if prompted {
            return Err(usage(format!(
                "--{PROMPT} was given twice. Run {BIN} {NAME} --help"
            )));
        }
        out.push(DASHES.to_owned());
        out.push(task.clone());
    }
    Ok(out)
}

/// 参数里要有任务；没写短标题的补上任务第一行的前 [`TITLE_CHARS`] 个字。
fn titled(args: &str) -> Result<String, Exit> {
    let (mut task, mut titled) = (None, false);
    let read = lm2_json::raw::fields(args.as_bytes(), &mut |key, v| {
        match key {
            PROMPT => task = Some(text_of(v)),
            TITLE => titled = true,
            _ => {}
        }
        Ok(())
    });
    let missing = || {
        usage(format!(
            "{NAME} needs the task, as {BIN} {NAME} \"<task>\" (or write - and pass it on standard input)"
        ))
    };
    if read.is_err() {
        return Err(usage(format!(
            "the parameters of {NAME} must be one JSON object"
        )));
    }
    let task = task.filter(|t| !t.trim().is_empty()).ok_or_else(missing)?;
    if titled {
        return Ok(args.to_owned());
    }
    let first = task
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default();
    let title: String = first.chars().take(TITLE_CHARS).collect();
    let mut head = Vec::new();
    let mut w = lm2_json::Writer::new(&mut head);
    let _ = w.string(&title);
    let head = String::from_utf8(head).unwrap_or_default();
    // 对象原文的 `{` 后面插上这一项（参数里至少有任务这一项，后面接逗号）。
    let at = args.find('{').map_or(0, |i| i + 1);
    Ok(format!("{}\"{TITLE}\":{head},{}", &args[..at], &args[at..]))
}

#[cfg(test)]
mod tests;
