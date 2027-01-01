//! 记忆：几个小的 Markdown 文件，由 AI 自己用命令读写，程序只在会话的头一句前面交给它两份目录（`MEMORY.md`）和怎样写。属于 core 层。
//!
//! 一份在数据目录的 `memory/`，每个项目都看得到；一份在 `projects/<键>/memory/`，只给这个项目。位置、键的算法和给模型看的字照旧版，两边写的互相认得
//! （不同的几处见 DESIGN.md）。什么时候带、带过没有，见 [`super::session`] 的 `memo`。
//!
//! 一个会话只走一次，读盘多半在临时的线程里（`ask` 就地读）：标着 [`boot`]，用完由会话放掉。

use std::path::{Path, PathBuf};

use super::jobs;
use super::tools::{Arg::S, fill};
use crate::base::split::boot;
use crate::base::{fmt, fsx, sys};

/// 一份目录给模型看的：一行至多几个字，至多几行；从文件里至多读几个字节。
const CHARS: usize = 150;
const LINES: usize = 300;
const MOST: u64 = 256 << 10;
/// 键里文件夹的名字至多几个字节。
const NAME: usize = 60;

/// 两块的开头，照它认（见 [`super::prompt::seen`]）；收尾。
pub const OPEN: &str = "<memory folder=";
pub const CLOSE: &str = "</memory>\n";
/// 每个项目都看得到的那一块、这个项目的那一块，写到目录为止。换进去的依次是文件夹、项目的根（两处）。
const EVERY: &str = r#"<memory folder="%" scope="all projects">
Memories kept across sessions: one small Markdown file per memory in a memory folder, and MEMORY.md as the index with one line per memory, like `- [Title](file.md) — what it is about`. There are two memory folders. This one holds memories for every project, and its index is shown at the start of each session in any project. The project folder below holds memories for one project, and its index is shown only at the start of sessions in that project. Read a file when its line looks relevant.
Adding a memory: write a new file in the folder, then add its line to that folder's MEMORY.md. Changing one: edit the file and its line. Dropping one: delete the file and remove its line.
Worth keeping: facts about the user, their preferences and decisions, and lessons that matter in later sessions. Not worth keeping: what the code, git history or project files already say, and details of the current task.
Index limits, for each folder: a line is cut at 150 characters when shown, and only the first 300 lines are shown. When an index is full, merge duplicates and delete outdated memories before adding one.

MEMORY.md:
"#;
const HERE: &str = r#"<memory folder="%" project="%">
Memories for the project at "%", in the same format as the folder above.

MEMORY.md:
"#;

/// 数据目录 `data` 里的记忆和工作目录 `cwd` 所在项目的记忆，两块接在一起。`mark` 是项目里自己的文件夹叫什么，见 [`root`]；`write` 是可以往硬盘上写。
#[boot("memory")]
#[inline(never)]
pub fn read(data: &Path, cwd: &Path, home: Option<PathBuf>, mark: &str, write: bool) -> String {
    let root = root(cwd, home, mark, Path::new(""));
    let place = data.join("projects").join(key(&root));
    // 文件夹是 AI 建的：记下它是哪个项目的，给人看。
    let kept = fsx::kind(&place, "memory", true) == fsx::DIR;
    if write && kept && fsx::kind(&place, "origin", false) == 0 {
        stamp(&place, &root);
    }
    let mut out = String::with_capacity(sys::ALONE);
    block(EVERY, data, None, &root, &mut out);
    block(HERE, &place, Some(kept), &root, &mut out);
    out
}

/// 只写一次。写不成的不管：没有别的地方看它。
#[cold]
#[inline(never)]
fn stamp(place: &Path, root: &Path) {
    let mut text = root.as_os_str().as_encoded_bytes().to_vec();
    text.push(b'\n');
    let _ = fsx::write_atomic(&place.join("origin"), &place.join("origin.new"), &text);
}

/// 以前带过的一份 `text` 的指纹；开头写着的文件夹不是会话目录 `dir` 所在的数据目录里的，是 0：数据搬过家，AI 照它去找，找不到。
#[boot("memory")]
#[inline(never)]
pub fn given(text: &str, dir: &Path) -> u64 {
    let mine = |data: &Path| text.get(OPEN.len() + 1..).and_then(|t| t.strip_prefix(&*plain(&data.join("memory")))).is_some_and(|rest| rest.starts_with('"'));
    if dir.ancestors().nth(2).is_none_or(mine) { print(text) } else { 0 }
}

/// 两块说成一个数，记得住带过的是哪一份：低 32 位是长度，不会是 0。
#[boot("memory")]
pub fn print(text: &str) -> u64 {
    fmt::fnv(text.as_bytes()) << 32 | text.len() as u64
}

/// 一条路径写进标签里的样子。几乎都不用改。
#[boot("memory")]
#[inline(never)]
pub(super) fn plain(p: &Path) -> String {
    let s = p.to_string_lossy().into_owned();
    if s.bytes().any(|b| b < b' ' || matches!(b, b'"' | b'\\' | b'<' | b'>' | b'&')) { safe(&s) } else { s }
}

#[cold]
#[inline(never)]
fn safe(s: &str) -> String {
    let s = jobs::escape(&fill("\"@\"", &[S(s)]));
    s[1..s.len() - 1].into()
}

/// `at` 里的 `memory/` 这一份。文件夹还不在的说一声：AI 用命令写，不知道的话要先看一眼，或者写一次、失败了再建。在不在，看过的放在 `there` 里。
#[boot("memory")]
fn block(form: &str, at: &Path, there: Option<bool>, root: &Path, out: &mut String) {
    let (root, folder) = (plain(root), at.join("memory"));
    out.push_str(&fill(form, &[S(&plain(&folder)), S(&root), S(&root)]));
    let from = out.len();
    show(&fsx::start(&folder.join("MEMORY.md"), MOST), out);
    if out[from..].trim_start().is_empty() {
        out.truncate(from);
        let there = there.unwrap_or_else(|| fsx::kind(at, "memory", true) == fsx::DIR);
        out.push_str(if there { "(empty)" } else { "(empty; the folder does not exist yet, create it with the first memory)" });
    }
    out.push('\n');
    out.push_str(CLOSE);
}

/// 目录接在 `out` 后面：每行截短，只要前面几行，末尾的空行不要；写着的收尾标签改掉，不能提前收尾。不是 UTF-8 的一行都不要。
#[boot("memory")]
fn show(raw: &[u8], out: &mut String) {
    let raw = &raw[..raw.len() - if raw.len() as u64 == MOST { fmt::torn(raw) } else { 0 }];
    for (i, line) in core::str::from_utf8(raw).unwrap_or("").trim_end().lines().take(LINES).enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let mut line = fmt::first(line, CHARS);
        while let Some(at) = fmt::find(line.as_bytes(), b"</memory") {
            out.push_str(&line[..at]);
            out.push_str("\\u003c");
            line = &line[at + 1..];
        }
        out.push_str(line);
    }
}

/// 工作目录 `cwd` 属于哪个项目：最近一层有 `.git` 的（工作树里它是文件）；都没有的，最近一层有 `AGENTS.md` 或者文件夹 `mark` 的，家目录、`/` 不算；
/// 再没有就是它自己。只往上找到 `top`，空的是一直找。
#[boot("memory")]
fn root(cwd: &Path, home: Option<PathBuf>, mark: &str, top: &Path) -> PathBuf {
    let (real, home) = (fsx::real(cwd.into()), home.map(fsx::real));
    for git in [true, false] {
        for dir in real.ancestors() {
            let own = |name| fsx::kind(dir, name, false) != 0;
            if if git { own(".git") } else { dir.parent().is_some() && home.as_ref().is_none_or(|h| h.as_os_str() != dir.as_os_str()) && (own("AGENTS.md") || marked(dir, mark)) } {
                return dir.into();
            }
            if dir.as_os_str() == top.as_os_str() {
                break;
            }
        }
    }
    real
}

/// `dir` 里有没有文件夹 `mark`，几个名字用空格隔开。按字节分：照字符分的那一份大，这里启动时就要用。
#[boot("memory")]
fn marked(dir: &Path, mark: &str) -> bool {
    // SAFETY: 空格是一个字节，在它那里断开，两边都还是完整的字。
    mark.as_bytes().split(|&b| b == b' ').any(|m| fsx::kind(dir, unsafe { core::str::from_utf8_unchecked(m) }, true) == fsx::DIR)
}

/// 根是 `root` 的项目的文件夹叫什么：它的名字（字母、数字、`.`、`_`、`-` 和 ASCII 以外的照原样，别的换成 `_`），接着整条路径的指纹。
#[boot("memory")]
fn key(root: &Path) -> String {
    let mut name = String::new();
    // 不用标准库的 `file_name`、`char_indices().nth()`（下面 [`show`] 里）：它们在少用的那一段代码里。
    for c in root.to_string_lossy().rsplit('/').next().unwrap_or_default().chars() {
        if name.len() + c.len_utf8() > NAME {
            break;
        }
        name.push(if !c.is_ascii() || c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '_' });
    }
    if name.is_empty() {
        name.push('_');
    }
    name.push('-');
    let print = fmt::fnv(root.as_os_str().as_encoded_bytes());
    (0..16).rev().for_each(|i| name.push(char::from(b"0123456789abcdef"[(print >> (i * 4) & 15) as usize])));
    name
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
