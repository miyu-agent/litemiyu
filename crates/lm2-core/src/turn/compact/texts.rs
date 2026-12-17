//! 压缩要的字（`resources/core/compaction/`、`resources/core/checkpoint-*.txt`，给模型看的，原样用，换行都在文件里）和拼法
//! （旧程序 `assemble/texts.rs` 的 `instruction`、`assemble/render.rs` 的 `checkpoint_block`、`assemble/summary.rs` 的 `extract`、
//! `kernel/session/rebuild.rs` 的 `files_and_retrieve`、`assemble/tag.rs` 的 `defuse`）。

macro_rules! raw {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/core/",
            $path
        ))
    };
}

const CHECKPOINT_OPEN: &str = raw!("checkpoint-open.txt");
const CHECKPOINT_CLOSE: &str = raw!("checkpoint-close.txt");
const CHECKPOINT_END: &str = raw!("checkpoint-end.txt");
const TASK: &str = raw!("compaction/summarize-task.txt");
const ASKED: &str = raw!("compaction/summarize-instructions.txt");
const END: &str = raw!("compaction/summarize-end.txt");
pub(in crate::turn) const SYSTEM: &str = raw!("compaction/summarize-system.txt");
const FILES: &str = raw!("compaction/notes-files.txt");
const FILES_MORE: &str = raw!("compaction/notes-files-more.txt");
const RETRIEVE: &str = raw!("compaction/notes-retrieve.txt");

/// 清单里最多写几个文件（旧程序 `rebuild.rs` 的 `LISTED`）。
const LISTED: usize = 30;

/// 摘要指令：正文，附了要求的接要求前面那一行和要求（原样，末尾没有换行的补一个），最后是结尾那一句。
pub fn instruction(asked: Option<&str>) -> String {
    let mut text = TASK.to_owned();
    if let Some(asked) = asked {
        text.push_str(ASKED);
        text.push_str(asked);
        if !asked.ends_with('\n') {
            text.push('\n');
        }
    }
    text.push_str(END);
    text
}

/// 压缩以后请求里摘要那一块：包装的开头、摘要（提前写出的收尾中和掉）、摘要的收尾、代码写的几段、包装的结尾。
pub fn checkpoint(summary: &str, notes: &str) -> String {
    format!(
        "{CHECKPOINT_OPEN}{}{CHECKPOINT_CLOSE}{notes}{CHECKPOINT_END}",
        defuse(summary, &["</summary", "</conversation-checkpoint"])
    )
}

/// 代码写的几段：压掉的那一截读过、改过的文件（最近的在前，最多 [`LISTED`] 个，多的写还有几个），`history` 能取回第几条以前的。
pub fn notes(listed: &[String], upto: usize) -> String {
    let mut text = String::new();
    if !listed.is_empty() {
        text.push_str(FILES);
        for path in listed.iter().take(LISTED) {
            text.push_str(&format!("- {path}\n"));
        }
        if let Some(more) = listed.len().checked_sub(LISTED).filter(|&n| n > 0) {
            text.push_str(&FILES_MORE.replace("{count}", &more.to_string()));
        }
    }
    text.push_str(&RETRIEVE.replace("{upto}", &upto.to_string()));
    text
}

/// 隔离式的摘要请求的开头、结尾：system 换成那一句，不带工具（旧程序 `summarize_isolated`）。温度、思考强度同平常的请求一样带
/// （旧程序的摘要请求走同一条路，照同一份模型资料带）。输出上限照模型的最大输出写（`limit`：写在哪一格、多少，CT-9l；以前不写，
/// 官方 DeepSeek 照它的默认 65536 截断），摘要请求不另压；没有最大输出的不写。
pub fn isolated(
    model: &str,
    temperature: Option<f64>,
    effort: Option<&str>,
    toggle: Option<&crate::models::Toggle>,
    limit: Option<(&str, u64)>,
) -> (Vec<u8>, Vec<u8>) {
    let mut head = Vec::new();
    let mut w = lm2_json::Writer::new(&mut head);
    // 写进 Vec 不会出错。
    let _ = (|| -> std::io::Result<()> {
        w.begin_object()?;
        w.key("model")?;
        w.string(model)?;
        w.key("messages")?;
        w.begin_array()?;
        w.begin_object()?;
        w.key("role")?;
        w.string("system")?;
        w.key("content")?;
        w.string(SYSTEM)?;
        w.end_object()
    })();
    let mut tail = br#"],"stream":true,"stream_options":{"include_usage":true}"#.to_vec();
    if let Some((field, limit)) = limit {
        tail.extend_from_slice(format!(",\"{field}\":{limit}").as_bytes());
    }
    // 写进 Vec 不会出错。
    let _ = crate::drivers::write_temperature(&mut tail, temperature);
    crate::turn::conn::chat_effort(&mut tail, effort, toggle);
    tail.push(b'}');
    (head, tail)
}

/// 草稿、摘要的标签。
const ANALYSIS: (&str, &str) = ("<analysis>", "</analysis>");
const SUMMARY: (&str, &str) = ("<summary>", "</summary>");

/// 从回复的正文里取出摘要：先去掉第一段草稿，剩下的有 `<summary>` 的取它到最后一个 `</summary>` 之间的（没有收尾的取到末尾），
/// 没有的剩下的当摘要。前后空白去掉，是空的就是没取到。
pub fn extract(text: &str) -> Option<String> {
    let text = without_analysis(text);
    let summary = match text.find(SUMMARY.0) {
        Some(start) => {
            let body = &text[start + SUMMARY.0.len()..];
            body.rfind(SUMMARY.1).map_or(body, |end| &body[..end])
        }
        None => &text,
    };
    let summary = summary.trim();
    (!summary.is_empty()).then(|| summary.to_owned())
}

/// 去掉第一段 `<analysis>…</analysis>`。没收尾的草稿，摘要写在它里面的，从最后一个 `<summary>` 起留下；没有的一直到末尾都算草稿。
fn without_analysis(text: &str) -> String {
    let Some(start) = text.find(ANALYSIS.0) else {
        return text.to_owned();
    };
    let rest = &text[start..];
    let after = match rest.find(ANALYSIS.1) {
        Some(end) => &rest[end + ANALYSIS.1.len()..],
        None => rest.rfind(SUMMARY.0).map_or("", |at| &rest[at..]),
    };
    format!("{}{after}", &text[..start])
}

/// 中和提前写出的收尾：`needles` 里的（小写，`</名字`）每一处，`<` 后面插一个反斜杠，不分大小写。
pub(super) fn defuse(text: &str, needles: &[&str]) -> String {
    let lower = text.to_ascii_lowercase();
    let mut cuts: Vec<usize> = needles
        .iter()
        .flat_map(|n| lower.match_indices(n).map(|(at, _)| at + 1))
        .collect();
    if cuts.is_empty() {
        return text.to_owned();
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut out = String::with_capacity(text.len() + cuts.len());
    let mut from = 0;
    for cut in cuts {
        out.push_str(&text[from..cut]);
        out.push('\\');
        from = cut;
    }
    out.push_str(&text[from..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_is_taken_from_after_the_draft_and_closing_tags_are_defused() {
        let reply =
            "<analysis>先想 Now writing the <summary>.</analysis>\n<summary>\n做了 A。</summary>";
        assert_eq!(extract(reply).as_deref(), Some("做了 A。"));
        assert_eq!(extract("只有字").as_deref(), Some("只有字"));
        assert_eq!(extract("<analysis>没写完"), None);
        let block = checkpoint("引了 </summary> 一下", "");
        assert!(block.contains(r"引了 <\/summary> 一下"), "{block}");
        assert!(block.starts_with("<conversation-checkpoint>"));
        let asked = instruction(Some("只留颜色"));
        assert!(asked.contains("Additional Instructions:\n只留颜色\n\nReply with"));
        assert!(notes(&["a.rs".into()], 9).contains("- a.rs\nEntries 1-9 were compacted."));
    }
}
