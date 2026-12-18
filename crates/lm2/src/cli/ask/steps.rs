//! 每一步的标题和结果那一句（照 litemiyu `cli/ask/steps.rs`、`human.rs`）：`<符号> <显示名> <参数的值> · <结果那一句>`；
//! 符号、显示名、跟哪个参数、结果那一句的模板照全屏时间线的那一份字（`resources/tui/human/basesystem/<语言>.json`）。

use lm2_json::{Reader, Token};

use crate::cli::words::{clean, fill, pairs};
use lm2_core::tools::Said;

/// 和全屏界面读的是同一份（[`lm2_ui::embedded::BASESYSTEM`]）。
const TABLES: [(&str, &str); 2] = lm2_ui::embedded::BASESYSTEM;

/// 定时触发（`schedule_wakeup`）的样子和说法（同旧程序 `human.rs` 的 `software/loop` 那一份）：说法的编号前面接 `software/loop/`。
const LOOP: [(&str, &str); 2] = lm2_ui::embedded::LOOP;

/// 替工具写的那几句（被拒、没人确认、跳过……，阶段 3）：编号前面接 `core/`（同全屏界面的 `human.rs`）。
const CORE: [(&str, &str); 2] = lm2_ui::embedded::CORE_HUMAN;

/// 参数的值最多几个字。
const SUBJECT: usize = 80;
/// 结果那一句最多几个字。
const SUMMARY: usize = 120;

/// 标题下面印哪一块。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Block {
    /// 执行命令：`$ 命令`，下面是输出。
    Command,
    /// 编辑：每一处改掉的、改成的。
    Edits,
}

/// 一件工具的样子。
#[derive(Default)]
struct Face {
    tool: String,
    name: String,
    subject: String,
    icon: String,
    block: String,
}

/// 读好的一种语言的那一份。
pub struct Human {
    faces: Vec<Face>,
    /// `apply_patch` 拆出来的一个文件标题后面的字（CT-5）：新建、删掉、改名（`{from}`），最后一个是空的（只是改）。
    patch: [String; 4],
    said: Vec<(String, String)>,
    /// 这一种语言（[`crate::cli::why::Why`] 照它读，要的时候才读）。
    code: String,
}

impl Human {
    pub fn load(code: &str) -> Human {
        let json = TABLES
            .iter()
            .find(|(c, _)| *c == code)
            .unwrap_or(&TABLES[1])
            .1;
        let mut human = Human {
            patch: patch_words(code),
            code: code.to_owned(),
            faces: Vec::new(),
            said: Vec::new(),
        };
        human.table(json, "");
        let looping = LOOP.iter().find(|(c, _)| *c == code).unwrap_or(&LOOP[1]).1;
        human.table(looping, "software/loop/");
        let core = CORE.iter().find(|(c, _)| *c == code).unwrap_or(&CORE[1]).1;
        let mut said = Vec::new();
        crate::cli::words::section(core, "said", &mut said);
        human
            .said
            .extend(said.into_iter().map(|(k, v)| (format!("core/{k}"), v)));
        human
    }

    /// 读一份表：工具的样子、说法（编号前面接 `prefix`）。编进程序的读不懂的（测试守着）当没有：照工具的原名写。
    fn table(&mut self, json: &str, prefix: &str) {
        let mut said = Vec::new();
        let mut src = json.as_bytes();
        let mut r = Reader::new(&mut src);
        let _ = r.object(&mut |k, r| match k {
            "said" => pairs(r, &mut said),
            "tools" => r.object(&mut |tool, r| {
                let mut face = Face {
                    tool: tool.to_owned(),
                    ..Face::default()
                };
                r.object(&mut |k, r| match k {
                    "name" => r.string_into(&mut face.name),
                    "subject" => r.string_into(&mut face.subject),
                    "icon" => r.string_into(&mut face.icon),
                    "block" => r.string_into(&mut face.block),
                    _ => r.skip(),
                })?;
                self.faces.push(face);
                Ok(())
            }),
            _ => r.skip(),
        });
        self.said
            .extend(said.into_iter().map(|(k, v)| (format!("{prefix}{k}"), v)));
    }

    /// 这一种语言（Android 上核心给人看的提示照它写，`acp/live.rs`）。
    #[cfg(target_os = "android")]
    pub fn code(&self) -> &str {
        &self.code
    }

    /// 结果那一句：照说法换出字（管着的数是 1 的先找单数的写法），超长的截掉；表里没有的没有。
    pub fn summary(&self, said: &Said) -> Option<String> {
        let fields: Vec<(&str, &str)> = said.fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
        self.summary_of(said.key, said.one, &fields)
    }

    /// 同 [`Human::summary`]，照日志里读回来的那一句（阶段 3 P4：跟着别的窗口的日志）。
    pub fn summary_of(&self, key: &str, one: bool, fields: &[(&str, &str)]) -> Option<String> {
        let find = |key: &str| self.said.iter().find(|(k, _)| k == key).map(|(_, v)| v);
        let single = format!("{key}/one");
        let template = one.then(|| find(&single)).flatten().or_else(|| find(key))?;
        // 字段里引擎、系统的原话（读不了的为什么、路径说不清的为什么）换成句子（同旧程序、全屏界面的 `human.rs`，LM-39）。
        let raw = |f: &str| {
            matches!(f, "error" | "why")
                || (f == "reason" && key.ends_with("permissions/unresolvable"))
        };
        let said: Vec<(&str, String)> = if fields.iter().any(|(f, _)| raw(f)) {
            let why = crate::cli::why::Why::load(&self.code);
            fields
                .iter()
                .map(|(f, v)| (*f, if raw(f) { why.say(v) } else { (*v).to_owned() }))
                .collect()
        } else {
            fields.iter().map(|(f, v)| (*f, (*v).to_owned())).collect()
        };
        let said: Vec<(&str, &str)> = said.iter().map(|(f, v)| (*f, v.as_str())).collect();
        Some(cut(&clean(&fill(template, &said)), SUMMARY))
    }
}

/// 一步：回复里的一次工具调用。
pub struct Step {
    pub id: String,
    pub tool: String,
    /// 符号：没有的写 `⚙`。
    pub icon: String,
    /// 显示名加参数的值（`读取 notes.md`）。
    pub title: String,
    pub block: Option<Block>,
    /// 执行命令的命令（几行的整段）。
    pub command: Option<String>,
    /// 编辑的每一处：改掉的、改成的。
    pub edits: Vec<(String, String)>,
    /// `apply_patch`（CT-5）：补丁动了的每个文件一步，样子同原来的编辑；成了的照它们印，不印这一步自己（`text.rs`）。
    pub files: Vec<Step>,
}

impl Step {
    /// 照工具名和参数（JSON 原文）造；读不懂参数的只写显示名。
    pub fn new(human: &Human, id: &str, tool: &str, args: &str) -> Step {
        Step::placed(human, (id, tool, args), &str::to_owned)
    }

    /// 同 [`Step::new`]，`apply_patch` 动了的文件的路径经 `place` 摆成给人看的写法（CT-9d：在 shell 里 `cd` 了以后经命令改的）。
    pub fn placed(
        human: &Human,
        (id, tool, args): (&str, &str, &str),
        place: &dyn Fn(&str) -> String,
    ) -> Step {
        let face = human.faces.iter().find(|f| f.tool == tool);
        // MCP 服务的工具（`mcp__<服务>__<工具>`，阶段 3）没有显示名的写「服务 · 工具」（同旧程序、全屏界面的 `human.rs`）。
        let mcp = lm2_core::mcp::spec::service_of(tool).map(|service| {
            let rest = &tool[lm2_core::mcp::spec::prefix(service).len()..];
            format!("{service} · {rest}")
        });
        let name = face.map_or(mcp.as_deref().unwrap_or(tool), |f| f.name.as_str());
        let block = match face.map(|f| f.block.as_str()) {
            Some("command") => Some(Block::Command),
            Some("edits") => Some(Block::Edits),
            _ => None,
        };
        let key = face.map_or("", |f| f.subject.as_str());
        // 工具认的别的写法照工具跑的时候那样规整成标准的再读（`lm2_core::tools::canonical`）。
        let shaped = lm2_core::tools::canonical(tool, args);
        let shaped = shaped.as_deref().unwrap_or(args);
        let (subject, edits) = read_args(shaped, key, block == Some(Block::Edits));
        let subject = subject.filter(|s| !s.is_empty());
        let title = match &subject {
            Some(value) => format!("{name} {}", first_line(value, SUBJECT)),
            None => name.to_owned(),
        };
        let files = match tool {
            PATCH => read_args(shaped, "patch", false)
                .0
                .and_then(|patch| {
                    Some(patch_files(
                        human,
                        id,
                        lm2_core::tools::touched(&patch)?,
                        place,
                    ))
                })
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        Step {
            id: id.to_owned(),
            tool: tool.to_owned(),
            icon: face
                .map(|f| f.icon.clone())
                .filter(|i| !i.is_empty())
                .unwrap_or_else(|| "⚙".to_owned()),
            title,
            block,
            command: subject.filter(|_| block == Some(Block::Command)),
            edits,
            files,
        }
    }
}

/// 改文件的命令（CT-5）。
const PATCH: &str = "apply_patch";

/// 补丁动了的每个文件一步，样子同原来的编辑（`编辑 路径`，下面每一处删掉的、加上的）：新建的整份是加上的；删掉、改名的标题后面写
/// 一句（同全屏界面，`resources/tui/text/<语言>.json` 的 `patch_*`）。改的照上下文行分成几处，上下文行不印（同原来编辑印的）。
fn patch_files(
    human: &Human,
    id: &str,
    files: Vec<lm2_core::tools::Touched<'_>>,
    place: &dyn Fn(&str) -> String,
) -> Vec<Step> {
    use lm2_core::tools::{PatchMark, Touch};
    let edit = Step::new(human, id, "edit", "{}");
    files
        .into_iter()
        .map(|file| {
            let (path, note, edits) = match &file.what {
                Touch::Added(lines) => (
                    file.path,
                    &human.patch[0],
                    vec![(String::new(), lines.join("\n"))],
                ),
                Touch::Deleted => (file.path, &human.patch[1], Vec::new()),
                Touch::Updated { to, hunks } => {
                    let mut edits = Vec::new();
                    for hunk in hunks {
                        let (mut old, mut new) = (Vec::new(), Vec::new());
                        for (mark, line) in
                            hunk.iter().chain(std::iter::once(&(PatchMark::Keep, "")))
                        {
                            match mark {
                                PatchMark::Removed => old.push(*line),
                                PatchMark::Added => new.push(*line),
                                PatchMark::Keep if old.is_empty() && new.is_empty() => {}
                                PatchMark::Keep => {
                                    edits.push((old.join("\n"), new.join("\n")));
                                    (old, new) = (Vec::new(), Vec::new());
                                }
                            }
                        }
                    }
                    let empty = &human.patch[3];
                    match to {
                        Some(to) => (*to, &human.patch[2], edits),
                        None => (file.path, empty, edits),
                    }
                }
            };
            let mut title = format!("{} {}", edit.title, first_line(&place(path), SUBJECT));
            if !note.is_empty() {
                title.push_str(" · ");
                title.push_str(&note.replace("{from}", &first_line(&place(file.path), SUBJECT)));
            }
            Step {
                title,
                edits,
                ..Step::new(human, id, "edit", "{}")
            }
        })
        .collect()
}

/// 从参数里取 `key` 那一格（字符串）和 `edits` 的每一处（`want_edits` 时）；读不懂的当没有。
fn read_args(args: &str, key: &str, want_edits: bool) -> (Option<String>, Vec<(String, String)>) {
    let mut subject = None;
    let mut edits = Vec::new();
    let mut src = args.as_bytes();
    let mut r = Reader::new(&mut src);
    let _ = r.object(&mut |k, r| {
        if k == key && r.peek()? == Some(Token::Str) {
            subject = Some(r.string()?);
            return Ok(());
        }
        if k != "edits" || !want_edits {
            return r.skip();
        }
        r.array(&mut |r| {
            let (mut old, mut new) = (None, None);
            r.object(&mut |k, r| match k {
                "old_string" if r.peek()? == Some(Token::Str) => r.string().map(|s| old = Some(s)),
                "new_string" if r.peek()? == Some(Token::Str) => r.string().map(|s| new = Some(s)),
                _ => r.skip(),
            })?;
            if let (Some(old), Some(new)) = (old, new) {
                edits.push((old, new));
            }
            Ok(())
        })
    });
    (subject, edits)
}

/// 只取第一行（有第二行的加 `…`），控制字符换掉，最多 `max` 个字。
fn first_line(text: &str, max: usize) -> String {
    let mut lines = text.lines();
    let first = clean(lines.next().unwrap_or_default());
    let cut_line = cut(&first, max);
    if lines.next().is_some() && !cut_line.ends_with('…') {
        format!("{cut_line}…")
    } else {
        cut_line
    }
}

/// 最多 `max` 个字，多的去掉、接 `…`。
fn cut(text: &str, max: usize) -> String {
    if text.chars().count() > max {
        format!("{}…", text.chars().take(max).collect::<String>())
    } else {
        text.to_owned()
    }
}

/// 全屏界面的字（[`lm2_ui::embedded::TEXT`]）里 `apply_patch` 拆出来的一个文件标题后面的那几句（CT-5）。
fn patch_words(code: &str) -> [String; 4] {
    let texts = lm2_ui::embedded::TEXT;
    let json = texts
        .iter()
        .find(|(c, _)| *c == code)
        .unwrap_or(&texts[1])
        .1;
    let mut out: [String; 4] = Default::default();
    let mut src = json.as_bytes();
    let mut r = Reader::new(&mut src);
    let _ = r.object(&mut |k, r| match k {
        "patch_added" => r.string_into(&mut out[0]),
        "patch_deleted" => r.string_into(&mut out[1]),
        "patch_moved" => r.string_into(&mut out[2]),
        _ => r.skip(),
    });
    out
}

#[cfg(test)]
mod tests {
    use super::{Block, Human, Step};
    use lm2_core::tools::Said;

    #[test]
    fn titles_and_summaries_follow_the_timeline_words() {
        let zh = Human::load("zh");
        let step = Step::new(&zh, "c1", "read", r#"{"file_path":"notes.txt"}"#);
        assert_eq!(
            (step.icon.as_str(), step.title.as_str()),
            ("→", "读取 notes.txt")
        );
        let shell = Step::new(&zh, "c2", "shell", r#"{"command":"ls\npwd"}"#);
        assert!(shell.block == Some(Block::Command));
        assert_eq!(shell.title, "执行命令 ls…");
        let edit = Step::new(
            &zh,
            "c3",
            "edit",
            r#"{"file_path":"a","edits":[{"old_string":"x","new_string":"y"}]}"#,
        );
        assert_eq!(edit.edits, [("x".to_owned(), "y".to_owned())]);
        assert_eq!(Step::new(&zh, "c4", "nope", "{}").title, "nope");
        let one = Said {
            key: "read/lines",
            fields: vec![("count", "1".to_owned())],
            one: true,
        };
        assert_eq!(zh.summary(&one).as_deref(), Some("1 行"));
        assert_eq!(Human::load("en").summary(&one).as_deref(), Some("1 line"));
    }

    /// 定时触发照循环那一份字（C-308，同旧程序 `human.rs` 读的 `software/loop`）：显示名、符号、跟着的原因、结果那一句。
    #[test]
    fn the_wakeup_tool_reads_the_loop_words() {
        let zh = Human::load("zh");
        let step = Step::new(&zh, "c5", "schedule_wakeup", r#"{"reason":"等构建😀"}"#);
        assert_eq!(
            (step.icon.as_str(), step.title.as_str()),
            ("◷", "定时触发 等构建😀")
        );
        let said = Said {
            key: "software/loop/wakeup/no-delay",
            fields: Vec::new(),
            one: false,
        };
        assert_eq!(zh.summary(&said).as_deref(), Some("没有填写间隔"));
        assert_eq!(
            Human::load("en")
                .summary(&said)
                .as_deref()
                .map(str::is_empty),
            Some(false)
        );
    }
}
