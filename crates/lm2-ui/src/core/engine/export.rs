//! `/export`（阶段 2 块三，T24；旧程序 `cli/export.rs`）：把会话照日志写成一份 Markdown。在引擎线程里一行行读日志、一轮轮写，
//! 不起子进程（程序文件被换掉以后照样导得出，审计 #068）；字（「你」「回答」、工具的显示名、结果那一句）编在程序里。
//!
//! 写法同旧程序：标题（没起的写会话编号），下面一轮一轮：`## 你`、`## 回答`，回答里做过的一步一行 `- <显示名> <参数> · <结果>`，
//! 最后是这一轮说的话。撤掉的、退回的不写（拼请求时也跳过它们）。

use std::fmt::Write as _;
use std::path::Path;

use lm2_core::record::read::{Kind, Record};
use lm2_core::store::{self, Log};

use super::replay::said_of;
use super::{Engine, Update};
use crate::human::Human;

/// 参数的值最多几个字；结果那一句最多几个字（旧程序 `cli/ask/steps.rs`）。
const SUBJECT: usize = 80;
const SUMMARY: usize = 120;

/// `resources/tui/cli/<语言>.json`（「你」「回答」是 `session.you`、`session.reply`）：去过空白的那一份（`crate::embedded::CLI`），
/// 和命令行读的是同一份。
const WORDS: [(&str, &str); 2] = crate::embedded::CLI;

/// 一轮：你说的话、每一步（调用编号、标题、结果那一句）、说的话。
#[derive(Default)]
struct Turn {
    user: Option<String>,
    steps: Vec<(String, String, Option<String>)>,
    text: String,
}

impl Turn {
    fn is_empty(&self) -> bool {
        self.user.is_none() && self.steps.is_empty() && self.text.is_empty()
    }
}

impl Engine {
    /// 把会话 `id` 写成 Markdown 写进 `target`（界面给的是终端所在目录下的绝对路径）。
    pub(super) fn export(&self, id: &str, target: &Path) {
        // 测试的口子（`LITEMIYU_TEST_ENGINE_SLOW_MS`）：导出以前先等这么久，演引擎线程卡在一件慢活上（`tests/pty/brake_queue.rs`）。
        if let Some(ms) = std::env::var("LITEMIYU_TEST_ENGINE_SLOW_MS")
            .ok()
            .and_then(|v| v.parse().ok())
        {
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
        let done = self.markdown(id).and_then(|text| {
            std::fs::write(target, &text)
                .map(|()| (target.to_path_buf(), text.len() as u64))
                .map_err(|e| {
                    let file = target.display().to_string();
                    said(
                        &self.language,
                        "write_failed",
                        &[("file", &file), ("reason", &e.to_string())],
                    )
                })
        });
        let _ = (self.deliver)(Update::Exported(done));
    }

    /// 会话 `id` 整份写成的 Markdown：正在说话的、只读打开的照它们自己的日志，别的只读地开（不拿锁）。
    fn markdown(&self, id: &str) -> Result<String, String> {
        let peeked;
        let (log, title) = match (&self.live, &self.view) {
            (Some(live), _) if live.id() == id => (&**live.log(), live.title()),
            (_, Some(view)) if view.id == id => (&view.log, String::new()),
            _ => {
                let paths = lm2_core::setup::Paths::from_env()?;
                let meta = store::list(&paths.data)
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .find(|m| m.id == id)
                    .ok_or_else(|| said(&self.language, "no_such_session", &[("id", id)]))?;
                peeked = store::peek(&paths.data, id).map_err(|e| e.to_string())?;
                (&peeked, meta.title)
            }
        };
        let title = if title.is_empty() {
            id.to_owned()
        } else {
            title
        };
        write(log, &title, &self.language).map_err(|e| e.to_string())
    }
}

/// 照日志一轮轮写。
fn write(log: &Log, title: &str, language: &str) -> std::io::Result<String> {
    let human = Human::load(language);
    let (you, reply) = (
        word(language, "session.you"),
        word(language, "session.reply"),
    );
    let mut text = format!("# {title}\n\n");
    let mut turn = Turn::default();
    let mut buf = Vec::new();
    for i in 0..log.len() {
        if log.skipped(i) {
            continue;
        }
        log.read(i, &mut buf)?;
        let Ok(rec) = Record::parse(&buf, false) else {
            continue;
        };
        match rec.kind {
            Kind::User => {
                let said = rec
                    .shell
                    .as_ref()
                    .map_or(rec.text.clone(), |s| s.command.clone());
                turn.user = Some(match turn.user.take() {
                    Some(before) => format!("{before}\n\n{said}"),
                    None => said,
                });
            }
            Kind::Assistant => {
                turn.text.push_str(&rec.text);
                if !rec.calls.is_empty() && !turn.text.is_empty() && !turn.text.ends_with('\n') {
                    turn.text.push('\n');
                }
                for call in &rec.calls {
                    turn.steps.push((
                        call.id.clone(),
                        title_of(&human, &call.name, &call.args),
                        None,
                    ));
                }
            }
            Kind::Tool => {
                let summary = said_of(&rec)
                    .and_then(|said| human.say(&said))
                    .map(|s| cut(&clean(&s), SUMMARY));
                if let Some(step) = turn.steps.iter_mut().find(|s| s.0 == rec.id) {
                    step.2 = summary;
                }
            }
            Kind::End => {
                section(&mut text, &std::mem::take(&mut turn), (&you, &reply));
            }
            _ => {}
        }
    }
    if !turn.is_empty() {
        section(&mut text, &turn, (&you, &reply));
    }
    Ok(text)
}

/// 写一轮。
fn section(text: &mut String, turn: &Turn, (you, reply): (&str, &str)) {
    if turn.is_empty() {
        return;
    }
    if let Some(user) = &turn.user {
        let _ = write!(text, "## {you}\n\n{user}\n\n");
    }
    let _ = write!(text, "## {reply}\n\n");
    for (_, title, summary) in &turn.steps {
        let said = summary
            .as_deref()
            .map(|s| format!(" · {s}"))
            .unwrap_or_default();
        let _ = writeln!(text, "- {title}{said}");
    }
    if !turn.steps.is_empty() {
        text.push('\n');
    }
    if !turn.text.is_empty() {
        text.push_str(turn.text.trim_end());
        text.push_str("\n\n");
    }
}

/// 一步的标题：显示名，跟着参数的值（照全屏时间线那一份字认跟哪个参数，只取第一行）。
fn title_of(human: &Human, tool: &str, args: &str) -> String {
    let name = human.tool_name(tool);
    let shaped = lm2_core::tools::canonical(tool, args);
    let args: crate::json::Value =
        crate::json::from_str(shaped.as_deref().unwrap_or(args)).unwrap_or_default();
    let subject = human
        .tool(tool)
        .and_then(|face| face.subject.as_deref())
        .and_then(|key| args.get(key))
        .and_then(crate::json::Value::as_str)
        .filter(|v| !v.is_empty());
    match subject {
        Some(value) => format!("{name} {}", first_line(value)),
        None => name,
    }
}

/// 只取第一行（有第二行的加 `…`），控制字符去掉，最多 [`SUBJECT`] 个字。
fn first_line(text: &str) -> String {
    let mut lines = text.lines();
    let line = cut(&clean(lines.next().unwrap_or_default()), SUBJECT);
    if lines.next().is_some() && !line.ends_with('…') {
        format!("{line}…")
    } else {
        line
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

/// 去掉控制字符（换行、制表照留）。
fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

/// `resources/tui/cli/<语言>.json` 里的一句。
fn word(language: &str, key: &str) -> String {
    let json = WORDS
        .iter()
        .find(|(code, _)| *code == language)
        .map_or(WORDS[1].1, |(_, json)| json);
    let value: crate::json::Value = crate::json::from_str(json).unwrap_or_default();
    value
        .get(key)
        .or_else(|| {
            value
                .as_object()
                .and_then(|m| m.values().find_map(|v| v.get(key)))
        })
        .and_then(crate::json::Value::as_str)
        .unwrap_or(key)
        .to_owned()
}

/// 导不成的那一句：`litemiyu: ` 打头（界面照原样弹）。
fn said(language: &str, key: &str, fields: &[(&str, &str)]) -> String {
    let mut text = word(language, key);
    for (k, v) in fields {
        text = text.replace(&format!("{{{k}}}"), v);
    }
    format!("litemiyu: {}", clean(&text)).trim().to_owned()
}

#[cfg(test)]
mod tests {
    /// HZ-3（2026-12-07）以前被拦下的高危命令留在旧日志里的那一条：`/export` 照旧写那一步和给人看的那一句（字表里留着的
    /// `shell/hazard-…`），中英文都有。
    #[test]
    fn an_old_refused_hazard_still_exports_with_its_reason() {
        let root = std::env::temp_dir().join(format!("lm2-export-hz3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let s = lm2_core::store::create(&root, "s1", std::path::Path::new("/w"), "p/m")
            .expect("建得了");
        for line in [
            r#"{"k":"user","text":"清理一下 😀","at":1000}"#,
            r#"{"k":"assistant","calls":[{"id":"call_1","name":"shell","args":"{\"command\":\"rm -rf ~\",\"description\":\"清理家目录\"}"}],"usage":{"input":1,"output":1,"cache_read":0,"cache_write":0},"model":"p/m","seen":1,"first":1,"ms":1,"at":2000}"#,
            r#"{"k":"tool","id":"call_1","name":"shell","ok":false,"output":"Not run: this command would delete the home directory. LiteMiyu does not run commands of this kind; the user can run it in a terminal themselves.\n","said":{"key":"shell/hazard-delete_home","fields":{}},"at":2100}"#,
            r#"{"k":"assistant","text":"不删了。","usage":{"input":1,"output":1,"cache_read":0,"cache_write":0},"model":"p/m","seen":3,"first":1,"ms":1,"at":3000}"#,
            r#"{"k":"end","reason":"completed","at":3100}"#,
        ] {
            s.append(line.as_bytes()).expect("写得进");
        }
        let zh = super::write(s.log(), "旧会话", "zh").expect("写得出");
        assert!(zh.contains("· 未执行：会删除家目录"), "{zh}");
        assert!(zh.contains("不删了。"), "{zh}");
        let en = super::write(s.log(), "old", "en").expect("写得出");
        assert!(
            en.contains("· not run: would delete the home directory"),
            "{en}"
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
