//! 经通道办的内层调用（CT-1d、CT-5）：模型在 shell 里跑 `litemiyu tool …` 时，每一次调用照原生工具的样子在外层那一步下面记成
//! 一步（[`Step::inner`]，画法在 `ui/timeline/inner.rs`）；人用 `!` 打的命令里办的记在那一条命令下面（`ui/shell_rows.rs`）。
//!
//! `apply_patch` 成了以后照补丁拆成一个文件一步，样子同原来的「编辑」（名字写 `edit`，参数是 [`HUNKS`] 这种，`diff.rs` 照它
//! 排差异）：改动文件的小账、文件修改那一页、差异都照原来编辑的那一套认。没成的不拆，一步，红，点开是为什么。

use super::steps::{Step, StepKind, ToolState};
use super::{Kind, Transcript};
use crate::compat::event::Said;
use crate::core::ToolStatus;
use crate::json::Value;

/// 拆出来的一个文件那一步的参数里，一行行差异的那一格：每一行打头一个字（` ` 不变、`-` 删掉、`+` 加上），两块之间一行 `@@`。
pub const HUNKS: &str = "hunks";
/// 拆出来的一个文件怎么动的（`add`、`delete`、`update`），和改名以前的路径。
pub const OP: &str = "op";
pub const FROM: &str = "from";
/// 拆出来的删掉的那个文件原来有几行（CT-7a3）：执行时记在结果那一句里（[`lm2_core::tools::PATCH_GONE`]），补丁里没有原来的内容。
pub const GONE: &str = "gone";

/// 改文件的命令。
const PATCH: &str = "apply_patch";
/// 拆出来的一个文件那一步的名字：同原来的编辑。
const EDIT: &str = "edit";

impl Transcript {
    /// 一次内层调用开始了：`call` 是外层调用的编号（找不到那一步的不记，例如那一轮已经放掉了）；`call` 是空的照 `shell`（`!` 命令的
    /// 序号）挂到那一条命令下面。
    pub(super) fn inner(
        &mut self,
        (call, shell): (&str, Option<u64>),
        id: String,
        name: String,
        (args, cwd): (String, String),
    ) {
        // 交了调用时的目录的（CT-9d）记着，跑完时照它摆补丁里的路径。
        if !cwd.is_empty() {
            self.inner_dirs.push((id.clone(), cwd));
        }
        let parsed = crate::json::from_str(&args).unwrap_or(Value::Null);
        let mut step = Step::starting(
            StepKind::Tool {
                name,
                args,
                parsed,
                state: ToolState::Running,
                output: String::new(),
                said: None,
            },
            self.clock.now(),
        );
        step.call_id = Some(id);
        if let Some(list) = self.inner_list(call, shell) {
            list.push(step);
        }
    }

    /// 那一次内层调用跑完了：停表，写状态、字、结果那一句；`apply_patch` 成了的照补丁拆开、记进改过的文件的小账。
    pub(super) fn inner_done(
        &mut self,
        (call, shell): (&str, Option<u64>),
        id: &str,
        (status, text, said): (ToolStatus, String, Option<Said>),
    ) {
        let now = self.clock.now();
        let dir = (self.inner_dirs.iter().position(|(i, _)| i == id))
            .map(|k| self.inner_dirs.swap_remove(k).1);
        let base = match dir {
            Some(_) => self
                .workdir
                .clone()
                .or_else(|| std::env::current_dir().ok()),
            None => None,
        };
        let at = self.call_at(call);
        let Some(list) = self.inner_list(call, shell) else {
            return;
        };
        let Some(k) = list.iter().rposition(|s| s.call_id.as_deref() == Some(id)) else {
            return;
        };
        let step = &mut list[k];
        step.stop_at(now);
        if let StepKind::Tool {
            state,
            output,
            said: had,
            ..
        } = &mut step.kind
        {
            *state = ToolState::Done(status);
            *output = text;
            *had = said;
        }
        let ok = matches!(status, ToolStatus::Ok | ToolStatus::Other);
        let files = match &step.kind {
            StepKind::Tool { name, parsed, .. } if ok && name == PATCH => {
                // 补丁里的相对路径照调用时的目录算，给人看的照会话的工作目录写（CT-9d）；没记目录的照原样。
                let place = |written: &str| match (dir.as_deref(), base.as_deref()) {
                    (Some(dir), Some(base)) => {
                        lm2_core::tools::patch_shown(written, Some(std::path::Path::new(dir)), base)
                            .into_owned()
                    }
                    _ => written.to_owned(),
                };
                split(step, parsed, &place)
            }
            _ => Vec::new(),
        };
        if files.is_empty() {
            return;
        }
        let n = files.len();
        list.splice(k..=k, files);
        // 外层那一步里改的文件记账（`!` 命令里改的不算，同原来命令行改的不算）。
        if let Some((i, _)) = at.filter(|_| !call.is_empty()) {
            for j in k..k + n {
                self.note_inner_change(i, at, j);
            }
        }
    }

    /// 一次内层调用挂在哪：外层那一步的、`!` 那一条命令的。
    fn inner_list(&mut self, call: &str, shell: Option<u64>) -> Option<&mut Vec<Step>> {
        if !call.is_empty() {
            let at = self.call_at(call)?;
            return self.step_mut(at).map(|s| &mut s.inner);
        }
        let seq = shell?;
        self.entries
            .iter_mut()
            .rev()
            .find(|e| e.kind == Kind::User && e.seq == Some(seq))
            .and_then(|e| e.shell.as_mut())
            .map(|s| &mut s.inner.0)
    }
}

/// 补丁删掉的 `path` 原来有几行：执行时记在结果那一句的 [`lm2_core::tools::PATCH_GONE`] 那一格（一个文件一行
/// `<行数>\t<补丁里写的路径>`）；没记的（CT-7a3 以前的、读不成文字的）是 `None`。
fn gone(step: &Step, path: &str) -> Option<u64> {
    let StepKind::Tool {
        said: Some(said), ..
    } = &step.kind
    else {
        return None;
    };
    said.fields
        .get(lm2_core::tools::PATCH_GONE)?
        .lines()
        .find_map(|line| {
            let (n, p) = line.split_once('\t')?;
            (p == path).then(|| n.parse().ok()).flatten()
        })
}

/// `apply_patch` 成了的那一步照补丁拆成一个文件一步（同原来的编辑）；读不懂的不拆（空的）。路径（连改名以前的）经 `place` 摆成
/// 给人看的写法（CT-9d）；删掉的文件原来几行照补丁里写的路径找。
fn split(step: &Step, parsed: &Value, place: &dyn Fn(&str) -> String) -> Vec<Step> {
    let patch = parsed["patch"]
        .as_str()
        .or_else(|| parsed["input"].as_str())
        .unwrap_or_default();
    let Some(files) = lm2_core::tools::touched(patch) else {
        return Vec::new();
    };
    files
        .iter()
        .map(|file| {
            let mut args = crate::json::Map::new();
            let mut hunks = String::new();
            let (op, path, from) = match &file.what {
                lm2_core::tools::Touch::Added(lines) => {
                    for l in lines {
                        hunks.push('+');
                        hunks.push_str(l);
                        hunks.push('\n');
                    }
                    ("add", file.path, None)
                }
                lm2_core::tools::Touch::Deleted => {
                    if let Some(n) = gone(step, file.path) {
                        args.insert(GONE.to_owned(), Value::from(n));
                    }
                    ("delete", file.path, None)
                }
                lm2_core::tools::Touch::Updated { to, hunks: blocks } => {
                    for (b, block) in blocks.iter().enumerate() {
                        if b > 0 {
                            hunks.push_str("@@\n");
                        }
                        for (mark, l) in block {
                            hunks.push(match mark {
                                lm2_core::tools::PatchMark::Keep => ' ',
                                lm2_core::tools::PatchMark::Removed => '-',
                                lm2_core::tools::PatchMark::Added => '+',
                            });
                            hunks.push_str(l);
                            hunks.push('\n');
                        }
                    }
                    match to {
                        Some(to) => ("update", *to, Some(file.path)),
                        None => ("update", file.path, None),
                    }
                }
            };
            args.insert("file_path".to_owned(), Value::from(place(path)));
            args.insert(OP.to_owned(), Value::from(op));
            if let Some(from) = from {
                args.insert(FROM.to_owned(), Value::from(place(from)));
            }
            args.insert(HUNKS.to_owned(), Value::from(hunks));
            let parsed = Value::Object(args);
            let mut one = step.clone();
            one.inner = Vec::new();
            // 照参数现算的几样（加减行数）各算各的，不接着整个补丁那一步的。
            one.kept = super::step_cache::Kept::default();
            if let StepKind::Tool {
                name,
                args,
                parsed: p,
                said,
                ..
            } = &mut one.kind
            {
                *name = EDIT.to_owned();
                *args = crate::json::to_string(&parsed).unwrap_or_default();
                *p = parsed;
                // 结果那一句是整个补丁的（「改了 2 个文件」这类），拆开的每一步不写。
                *said = None;
            }
            one
        })
        .collect()
}
