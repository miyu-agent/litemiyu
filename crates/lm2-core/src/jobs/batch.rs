//! 监视的命令出的行攒成批（照旧程序 `jobs/batch.rs`、内核 `session/watch.rs` 的 `merge`、`session/report.rs` 的 `cut`）：标准
//! 输出读到第一行起 200 毫秒的窗口里攒成一批交一次；一批最多 [`LINE_CHARS`] 个字，多了留头尾各一半、中间一行写省了多少个字。
//! 一行太长（4096 个字还没换行）的先切开算一行。

use crate::mpsc::{self, RecvTimeoutError};
use std::sync::Weak;
use std::time::{Duration, Instant};

use super::Jobs;

/// 攒一批的窗口（同旧程序 `WINDOW`）。
const WINDOW: Duration = Duration::from_millis(200);
/// 一行最多几个字，没换行的到这里切开（同旧程序 `HALF_LINE`）。
const HALF_LINE: usize = 4096;
/// 一批最多几个字（同旧程序 `LINE_CHARS`）。
pub(crate) const LINE_CHARS: usize = 4000;
/// 截在中间的那一行（同旧程序 `Reports` 的 `omitted`，带着末尾的换行）。
const OMITTED: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/core/jobs/subagent-omitted.txt"
));

/// 攒好的一批：字（截过的中间有一行省了多少）、原来几行、截掉了几个字。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Batch {
    pub text: String,
    pub lines: u64,
    pub omitted: u64,
}

/// 截一段字：超过 `chars` 个字的留头尾各一半，中间接一行省了多少个字（同旧程序 `Reports::cut`）。
pub(crate) fn cut(text: &str, chars: usize) -> (String, bool) {
    let total = text.chars().count();
    if total <= chars {
        return (text.to_string(), false);
    }
    let head_chars = chars / 2;
    let tail_chars = chars - head_chars;
    let head: String = text.chars().take(head_chars).collect();
    let tail: String = text.chars().skip(total - tail_chars).collect();
    (join(&head, &tail, total - chars), true)
}

/// 截过的样子：头、一行省了 `count` 个字、尾（同旧程序 `Reports::join`）。
pub(crate) fn join(head: &str, tail: &str, count: usize) -> String {
    let seam = OMITTED.replace("{count}", &count.to_string());
    format!("{head}\n{seam}{tail}")
}

impl Batch {
    /// 一轮在跑时同一条命令又到了一批：接在后面，再截一次（同旧程序内核 `watch.rs` 的 `merge`）。
    pub(crate) fn merge(&mut self, more: Batch) {
        let joined = format!("{}\n{}", self.text, more.text);
        let total = joined.chars().count();
        let (text, shortened) = cut(&joined, LINE_CHARS);
        let dropped = if shortened {
            (total.saturating_sub(LINE_CHARS)) as u64
        } else {
            0
        };
        self.text = text;
        self.lines = self.lines.saturating_add(more.lines);
        self.omitted = self
            .omitted
            .saturating_add(more.omitted)
            .saturating_add(dropped);
    }
}

/// 起攒批的线程：读的那一头交来的字切成行，攒好一批交给表。
pub(crate) fn spawn(
    table: Weak<Jobs>,
    job: String,
    chunks: mpsc::Receiver<String>,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("job-lines".into())
        .stack_size(64 * 1024)
        .spawn(move || {
            run(&chunks, &mut |batch| {
                if let Some(jobs) = table.upgrade() {
                    jobs.lines(&job, batch);
                }
            });
        })
        .map(|_| ())
}

/// 攒批：头一行到了起 [`WINDOW`]，到点交一批；读完了剩下的交最后一批。
pub(crate) fn run(chunks: &mpsc::Receiver<String>, send: &mut dyn FnMut(Batch)) {
    let mut partial = String::new();
    let mut gather = Gather::default();
    let mut closes: Option<Instant> = None;
    loop {
        let next = match closes {
            None => chunks.recv().ok(),
            Some(at) => match chunks.recv_timeout(at.saturating_duration_since(Instant::now())) {
                Ok(chunk) => Some(chunk),
                Err(RecvTimeoutError::Timeout) => {
                    send(gather.take());
                    closes = None;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => None,
            },
        };
        let Some(chunk) = next else {
            break;
        };
        partial.push_str(&chunk);
        while let Some(line) = next_line(&mut partial) {
            gather.push(&line);
        }
        if gather.lines > 0 && closes.is_none() {
            closes = Some(Instant::now() + WINDOW);
        }
    }
    if !partial.is_empty() {
        gather.push(&partial);
    }
    if gather.lines > 0 {
        send(gather.take());
    }
}

/// 下一行：到换行为止（不带换行），没换行的到 [`HALF_LINE`] 个字切开；都没有的是 `None`。
fn next_line(partial: &mut String) -> Option<String> {
    let mut end = None;
    for (count, (at, c)) in partial.char_indices().enumerate() {
        if c == '\n' {
            let line = partial[..at].to_string();
            partial.drain(..=at);
            return Some(line);
        }
        if count + 1 == HALF_LINE {
            end = Some(at + c.len_utf8());
            break;
        }
    }
    let end = end?;
    Some(partial.drain(..end).collect())
}

/// 攒着的一批：超过上限两倍的头留一半、尾留最后一半，中间的只记字数（同旧程序 `Gather`）。
#[derive(Default)]
struct Gather {
    head: String,
    tail: String,
    chars: usize,
    lines: u64,
    cut: bool,
}

impl Gather {
    fn push(&mut self, line: &str) {
        let piece = if self.lines == 0 {
            line.to_string()
        } else {
            format!("\n{line}")
        };
        self.lines += 1;
        self.chars += piece.chars().count();
        if self.cut {
            self.tail.push_str(&piece);
            if self.tail.chars().count() > LINE_CHARS * 2 {
                self.trim();
            }
        } else {
            self.head.push_str(&piece);
            if self.chars > LINE_CHARS * 2 {
                let whole = std::mem::take(&mut self.head);
                self.head = whole.chars().take(LINE_CHARS / 2).collect();
                self.tail = whole.chars().skip(LINE_CHARS / 2).collect();
                self.cut = true;
                self.trim();
            }
        }
    }

    /// 尾只留最后 `LINE_CHARS - LINE_CHARS / 2` 个字。
    fn trim(&mut self) {
        let keep = LINE_CHARS - LINE_CHARS / 2;
        let count = self.tail.chars().count();
        if count > keep {
            self.tail = self.tail.chars().skip(count - keep).collect();
        }
    }

    /// 交出这一批，清空了接着攒。
    fn take(&mut self) -> Batch {
        let mut taken = std::mem::take(self);
        let lines = taken.lines;
        if !taken.cut {
            let (text, shortened) = cut(&taken.head, LINE_CHARS);
            let omitted = if shortened {
                (taken.chars - LINE_CHARS) as u64
            } else {
                0
            };
            return Batch {
                text,
                lines,
                omitted,
            };
        }
        taken.trim();
        let omitted = taken.chars - LINE_CHARS;
        Batch {
            text: join(&taken.head, &taken.tail, omitted),
            lines,
            omitted: omitted as u64,
        }
    }
}
