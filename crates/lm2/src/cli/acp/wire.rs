//! 回合交出的事换成 `session/update`（照 litemiyu `cli/acp/session.rs` 的 `Wire`）。以前还有问人的那一头：模型问人的题
//! （`ask_user`）转成 `elicitation/create` 的表单，2026-12-14 随 `ask_user` 删了（CT-3b）；对方 agent 要的确认转成
//! `session/request_permission`，随「把别的 agent 当模型」2026-12-05 去掉了（RM-1）。
//!
//! 工具调用一报出来状态就是 `in_progress`，做完是 `completed`，出错、被拒、打断都是 `failed`（规范里只有这四种）。同一个编号只报一次
//! `tool_call`（2026-11-30 帮手九十四）。种类分 `read`、`edit`、`search`、`execute`、`other`。读、写、改文件的报文件的
//! 绝对路径（`locations`），改动照对比报（`content` 里 `type: diff` 的项）。
//!
//! 经通道办的内层调用（CT-5，模型在 shell 里跑的 `litemiyu tool …`）同原生的一步报：外层 `shell` 那一张卡片后面另起一张（规范里
//! 没有父子关系），编号是外层那一行接内层自己的编号。`apply_patch` 归 `edit`，补丁动了的每个文件报一处位置，每一块报一项对比。

use std::cell::Cell;
use std::path::Path;

use lm2_core::turn;
use lm2_ui::json::Value;

use super::compaction::Compactions;
use super::rpc::{Rpc, obj, put};
use crate::cli::ask::steps::{Human, Step};

/// 报给编辑器的调用编号：日志里第几行的回答（从 0 数）加模型起的编号。模型起的编号只在一次回答里不重（有的模型每次都从
/// `call_1` 数），规范要它在会话里不重；旧程序也是改写过的（`call_8_1` 这样）。
pub fn call_id(line: usize, id: &str) -> String {
    format!("{line}/{id}")
}

/// 流式的一段字。
pub fn chunk(kind: &str, text: &str) -> Value {
    obj([
        ("sessionUpdate", kind.into()),
        (
            "content",
            obj([("type", "text".into()), ("text", text.into())]),
        ),
    ])
}

/// 工具归到规范的哪一类（编辑器照它挑图标）：认不得的是 `other`。
pub(super) fn kind(tool: &str) -> &'static str {
    match tool {
        "read" | "view" => "read",
        "write" | "edit" | PATCH => "edit",
        "history" => "search",
        "shell" => "execute",
        _ => "other",
    }
}

/// 一步开始了：`tool_call`，带标题、原样的参数，读写改文件的带文件和对比。
pub fn tool_call(human: &Human, cwd: &Path, (id, name, args): (&str, &str, &str)) -> Value {
    let step = Step::new(human, id, name, args);
    let mut update = obj([
        ("sessionUpdate", "tool_call".into()),
        ("toolCallId", id.into()),
        ("title", step.title.as_str().into()),
        ("name", name.into()),
        ("kind", kind(name).into()),
        ("status", "in_progress".into()),
    ]);
    let input: Value = lm2_ui::json::from_str(args).unwrap_or_default();
    if !input.is_null() {
        put(&mut update, "rawInput", input.clone());
    }
    // 文件、改动照规整成标准写法的参数取（`lm2_core::tools::canonical`）；`rawInput` 照模型写的原样。
    let input = match lm2_core::tools::canonical(name, args) {
        Some(shaped) => lm2_ui::json::from_str(&shaped).unwrap_or_default(),
        None => input,
    };
    if name == PATCH {
        let (locations, diffs) = patched(cwd, &input);
        if !locations.is_empty() {
            put(&mut update, "locations", locations.into());
        }
        if !diffs.is_empty() {
            put(&mut update, "content", diffs.into());
        }
    }
    if let Some(path) = file(cwd, name, &input) {
        put(
            &mut update,
            "locations",
            vec![obj([("path", path.as_str().into())])].into(),
        );
        let diffs = diffs(name, &step, &input, &path);
        if !diffs.is_empty() {
            put(&mut update, "content", diffs.into());
        }
    }
    update
}

/// 一步做完了：`tool_call_update`。改文件做成了的不带内容（这一条里写内容会把开头报的对比整个换掉），别的带结果的字。
pub fn tool_done(cwd: &Path, (id, name, args): (&str, &str, &str), ok: bool, text: &str) -> Value {
    let mut update = obj([
        ("sessionUpdate", "tool_call_update".into()),
        ("toolCallId", id.into()),
        ("status", if ok { "completed" } else { "failed" }.into()),
    ]);
    // 补丁动了文件的（CT-5）同改文件：开头报的对比留着。
    let keep = ok
        && name == PATCH
        && !patched(cwd, &lm2_ui::json::from_str(args).unwrap_or_default())
            .0
            .is_empty();
    let keep = keep
        || ok && matches!(name, "edit" | "write") && {
            let shaped = lm2_core::tools::canonical(name, args);
            let input: Value =
                lm2_ui::json::from_str(shaped.as_deref().unwrap_or(args)).unwrap_or_default();
            file(cwd, name, &input).is_some()
        };
    if !keep && !text.is_empty() {
        let content = obj([("type", "text".into()), ("text", text.into())]);
        put(
            &mut update,
            "content",
            vec![obj([("type", "content".into()), ("content", content)])].into(),
        );
    }
    update
}

/// 这一步动的文件（参数 `file_path`）的绝对路径：相对的照工作目录补全。不是读、写、改文件的没有。
fn file(cwd: &Path, name: &str, input: &Value) -> Option<String> {
    let key = match name {
        "read" | "write" | "edit" => "file_path",
        "view" => "path",
        _ => return None,
    };
    let written = input[key].as_str().filter(|p| !p.is_empty())?;
    let path = Path::new(written);
    let whole = match path.is_absolute() {
        true => path.to_path_buf(),
        false => cwd.join(path),
    };
    Some(whole.to_string_lossy().into_owned())
}

/// 这一步的改动：`edit` 的每一处是「改掉的 → 改成的」；`write` 是整份新内容（原来的不知道，写 `null`）。
fn diffs(name: &str, step: &Step, input: &Value, path: &str) -> Vec<Value> {
    let diff = |old: Value, new: &str| {
        obj([
            ("type", "diff".into()),
            ("path", path.into()),
            ("oldText", old),
            ("newText", new.into()),
        ])
    };
    match name {
        "edit" => step
            .edits
            .iter()
            .map(|(old, new)| diff(old.as_str().into(), new))
            .collect(),
        "write" => input["content"]
            .as_str()
            .map(|new| diff(Value::Null, new))
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

/// 跟着一个回合报给编辑器。
pub struct Wire<'a> {
    pub rpc: &'a Rpc,
    pub session: &'a str,
    pub cwd: &'a Path,
    pub human: &'a Human,
    /// 开了、还没做完的步：编号、工具名、参数原文。
    pub steps: Vec<(String, String, String)>,
    /// 这一次请求的回答会记在日志的第几行（[`call_id`]）：问人的那一头也照它。
    pub line: &'a Cell<usize>,
    /// 压缩（编辑器声明了的才报）。
    pub compactions: Compactions<'a>,
    /// 这一轮报过 `tool_call` 的步：报过的交 `Step` 时照 `tool_call_update` 报，不再报一次 `tool_call`。
    pub told: &'a std::cell::RefCell<Vec<String>>,
    /// 用量明细的账和这时用的 `供应商/模型`（`usage.rs`，只在 Android 上）。
    #[cfg(target_os = "android")]
    pub book: (
        Option<&'a std::cell::RefCell<lm2_ui::remote::usage::Book>>,
        &'a str,
    ),
    /// 「准备……」的那几步和写字要的终端的字（`live.rs`，只在 Android 上）。
    #[cfg(target_os = "android")]
    pub live: (
        &'a super::live::Shared,
        Option<&'a lm2_ui::remote::usage::Words>,
    ),
}

impl Wire<'_> {
    pub fn event(&mut self, e: turn::Event<'_>) {
        self.compactions.event(&e);
        #[cfg(target_os = "android")]
        super::usage::event(self.rpc, self.session, self.book, &e);
        #[cfg(target_os = "android")]
        self.live(&e);
        // 放到后台、派了子代理的那一步：报完它的结果再发后台任务列表的通知（`session/jobs.rs`，只在 Android 上）。
        #[cfg(target_os = "android")]
        let started = super::session::jobs::started(&e);
        match e {
            turn::Event::Reasoning(t) => self
                .rpc
                .update(self.session, chunk("agent_thought_chunk", t)),
            turn::Event::Text(t) => self
                .rpc
                .update(self.session, chunk("agent_message_chunk", t)),
            turn::Event::Request { seen, .. } => {
                // 新的一次请求：上一次回答里的调用都跑完了，下一条从这次回答收完算起（Android 上，`replay/timed.rs` 的 `ran`）。
                #[cfg(target_os = "android")]
                {
                    self.live.0.borrow_mut().ran = None;
                }
                self.line.set(seen as usize);
            }
            turn::Event::Step { id, name, args } => self.started(id, name, args, None),
            turn::Event::Inner {
                id,
                name,
                args,
                cwd,
                ..
            } => self.started(id, name, args, cwd),
            turn::Event::StepDone {
                id,
                ok,
                output,
                said,
            } => {
                // 原生的这一步真跑的起止（`replay/timed.rs` 的 `ran`），报它做完的那一条时带上。
                #[cfg(target_os = "android")]
                {
                    let now = lm2_core::store::now_ms();
                    let mut live = self.live.0.borrow_mut();
                    live.ended = Some((live.ran.replace(now), now));
                }
                self.done(id, ok, &output, said);
                #[cfg(target_os = "android")]
                {
                    self.live.0.borrow_mut().ended = None;
                }
                #[cfg(target_os = "android")]
                if let Some(started) = started {
                    super::session::jobs::dispatched(self.session, started);
                }
            }
            turn::Event::InnerDone {
                id,
                ok,
                output,
                said,
                ..
            } => {
                self.done(id, ok, output, said);
                // 经命令派的子代理同原生的那一步发列表的通知（AD-104）。
                #[cfg(target_os = "android")]
                if let Some(started) = started {
                    super::session::jobs::dispatched(self.session, started);
                }
            }
            // 回答收完、落了盘：头一条调用从这一刻开始跑（Android 上；电脑上这一条照主线不看）。
            #[cfg(target_os = "android")]
            turn::Event::Replied { .. } => {
                self.live.0.borrow_mut().ran = Some(lm2_core::store::now_ms());
            }
            // 一段段到的参数、重试：不报（同旧程序；Android 上另报，`live.rs`）；压缩的照上面（`compaction.rs`）。
            _ => {}
        }
    }

    /// 开始了一步（原生的、内层的）：报 `tool_call`（同一个编号报过的报 `tool_call_update`）。内层调用交了调用时的目录的，补丁里的
    /// 相对路径照它补全（CT-9d）。
    fn started(&mut self, id: &str, name: &str, args: &str, cwd: Option<&Path>) {
        let id = call_id(self.line.get(), id);
        #[cfg(target_os = "android")]
        let (id, prepared) = self.live.0.borrow_mut().prep.take(id);
        let mut update = tool_call(self.human, cwd.unwrap_or(self.cwd), (&id, name, args));
        #[cfg(target_os = "android")]
        if prepared {
            lm2_ui::remote::live::prepared(&mut update);
        }
        let mut told = self.told.borrow_mut();
        match told.contains(&id) {
            true => put(&mut update, "sessionUpdate", "tool_call_update".into()),
            false => told.push(id.clone()),
        }
        drop(told);
        self.rpc.update(self.session, update);
        self.steps.push((id, name.to_owned(), args.to_owned()));
    }

    /// 一步做完了（原生的、内层的）：照开头报的那一张报 `tool_call_update`。
    fn done(&mut self, id: &str, ok: bool, output: &str, said: Option<&lm2_core::tools::Said>) {
        let id = call_id(self.line.get(), id);
        #[cfg(target_os = "android")]
        let id = self.live.0.borrow().prep.alias(id);
        let Some(at) = self.steps.iter().position(|s| s.0 == id) else {
            return;
        };
        let (id, name, args) = self.steps.remove(at);
        let summary = said.and_then(|s| self.human.summary(s)).unwrap_or_default();
        let text = if output.is_empty() { &summary } else { output };
        let done = tool_done(self.cwd, (&id, &name, &args), ok, text);
        #[cfg(target_os = "android")]
        let done = super::session::peers::tagged(self.session, (&name, &args), done);
        #[cfg(target_os = "android")]
        let done = match self.live.0.borrow_mut().ended.take() {
            Some((from, to)) => super::replay::timed::ran(done, from, Some(to)),
            None => done,
        };
        self.rpc.update(self.session, done);
    }

    /// Android 上另报的（`live.rs`）：模型开始写一个工具调用就报「准备……」，说完了对上编号，重试、下一次请求收掉没成的。
    #[cfg(target_os = "android")]
    fn live(&mut self, e: &turn::Event<'_>) {
        let (prep, words) = self.live;
        let at = (self.rpc, self.session);
        if let Some(id) = super::live::event(prep, at, (self.human, words), self.line.get(), e) {
            self.told.borrow_mut().push(id);
        }
    }
}

/// 闲着时（后台命令里）经通道办的内层调用（CT-5）：同 [`Wire`] 报，编号接在开始办时日志的行数后面。
pub struct Idle<'a> {
    pub rpc: &'a Rpc,
    pub session: &'a str,
    pub cwd: &'a Path,
    pub human: &'a Human,
    pub line: usize,
    /// 开了、还没做完的：编号、工具名、参数原文。
    pub steps: Vec<(String, String, String)>,
}

impl Idle<'_> {
    pub fn event(&mut self, e: turn::Event<'_>) {
        // 后台命令里经命令派的子代理：报完结果发后台任务列表的通知（同 [`Wire`]，只在 Android 上，AD-104）。
        #[cfg(target_os = "android")]
        let started = super::session::jobs::started(&e);
        match e {
            turn::Event::Inner {
                id,
                name,
                args,
                cwd,
                ..
            } => {
                let id = call_id(self.line, id);
                // 补丁里的相对路径照调用时的目录补全（CT-9d）。
                let update = tool_call(self.human, cwd.unwrap_or(self.cwd), (&id, name, args));
                self.rpc.update(self.session, update);
                self.steps.push((id, name.to_owned(), args.to_owned()));
            }
            turn::Event::InnerDone {
                id,
                ok,
                output,
                said,
                ..
            } => {
                let id = call_id(self.line, id);
                let Some(at) = self.steps.iter().position(|s| s.0 == id) else {
                    return;
                };
                let (id, name, args) = self.steps.remove(at);
                let summary = said.and_then(|s| self.human.summary(s)).unwrap_or_default();
                let text = if output.is_empty() { &summary } else { output };
                let done = tool_done(self.cwd, (&id, &name, &args), ok, text);
                // 发话的同 [`Wire`] 带上发给了谁（只在 Android 上，AD-104）。
                #[cfg(target_os = "android")]
                let done = super::session::peers::tagged(self.session, (&name, &args), done);
                self.rpc.update(self.session, done);
                #[cfg(target_os = "android")]
                if let Some(started) = started {
                    super::session::jobs::dispatched(self.session, started);
                }
            }
            _ => {}
        }
    }
}

/// 改文件的命令（CT-5）。
const PATCH: &str = "apply_patch";

/// 补丁（`apply_patch` 的参数 `patch`，Codex 的写法 `input` 也认）动了的文件：每个文件的绝对路径（改名的报新的路径）、每一块
/// 一项对比（改掉的连上下文、改成的连上下文；新建的整份是改成的，原来的写 `null`；删掉的补丁里没有原来的内容，只报位置）。
/// 读不懂的补丁什么都没有。
fn patched(cwd: &Path, input: &Value) -> (Vec<Value>, Vec<Value>) {
    use lm2_core::tools::{PatchMark, Touch};
    let text = input["patch"].as_str().or_else(|| input["input"].as_str());
    let Some(files) = text.and_then(lm2_core::tools::touched) else {
        return (Vec::new(), Vec::new());
    };
    // 相对的照工作目录补全（经命令调的照调用时的目录，CT-9d），照字面去掉 `.`、`..`。
    let whole = |written: &str| {
        lm2_core::tools::patch_whole(written, cwd)
            .to_string_lossy()
            .into_owned()
    };
    let diff = |path: &str, old: Value, new: String| {
        obj([
            ("type", "diff".into()),
            ("path", path.into()),
            ("oldText", old),
            ("newText", new.into()),
        ])
    };
    let (mut locations, mut diffs) = (Vec::new(), Vec::new());
    for file in files {
        let path = match &file.what {
            Touch::Updated { to: Some(to), .. } => whole(to),
            _ => whole(file.path),
        };
        locations.push(obj([("path", path.as_str().into())]));
        match &file.what {
            Touch::Added(lines) => diffs.push(diff(&path, Value::Null, joined(lines))),
            Touch::Deleted => {}
            Touch::Updated { hunks, .. } => {
                for hunk in hunks {
                    let side = |skip: PatchMark| {
                        let lines: Vec<&str> = hunk
                            .iter()
                            .filter(|(m, _)| *m != skip)
                            .map(|(_, l)| *l)
                            .collect();
                        joined(&lines)
                    };
                    let old = side(PatchMark::Added);
                    diffs.push(diff(&path, old.into(), side(PatchMark::Removed)));
                }
            }
        }
    }
    (locations, diffs)
}

/// 几行接成一段，每一行后面一个换行。
fn joined(lines: &[&str]) -> String {
    let mut out = String::new();
    for line in lines {
        out.push_str(line);
        out.push('\n');
    }
    out
}
