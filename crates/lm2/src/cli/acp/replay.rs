//! 载入旧会话时把日志从头报给编辑器（`session/load` 要的重放，照 litemiyu `cli/acp/session.rs` 的 `replay`、`replay_log`）：
//! 一行一行读、读完就放，不另存。比平常多报一样：你说过的话（`user_message_chunk`；平常那一句是编辑器自己发来的），连同附的图
//! （一张一条，跟在那一句的字后面；只有图的那一句也报，2026-12-03 帮手二十八）。撤掉了、退回了的行不报；确认、提问是过去的事，
//! 不办。压缩、清空、换模型这些标记不报（Android 上压缩、清空照现场报，见下）。
//!
//! 图报成 `resource_link`（指向核心存在会话 `attachments/` 下的那一份），不带内容：照规范的图片块带上 base64 的内容，一个带十张
//! 2 MiB 图的会话载入时要多报约 28 MB、最长一行 2.8 MB，核心的内存峰值从 4.0 MB 涨到 12.2 MB（帮手二十八实测）；编辑器和核心
//! 在同一台机器上，照路径读得到。没有文件的图（应急模式贴的，只在内存里）才照图片块带内容。
//!
//! Android 上思考、工具调用另带时刻和用时（`replay/timed.rs`，2026-12-04 帮手四十四）；写进会话的回报照现场叫醒的那一行发、
//! 压缩和清空补上现场发的那几条（`replay/marked.rs`，2026-12-04 帮手五十四）。
//!
//! 分段重放（PG-1，`pages.rs`）只报日志的几段行，一行怎么报同整份重放（[`Lines`]，两处共用）。

use std::path::Path;

use lm2_core::drivers::Media;
use lm2_core::drivers::media::{self, Image};
#[cfg(not(target_os = "android"))]
use lm2_core::record::{Record, read::Kind};
#[cfg(not(target_os = "android"))]
use lm2_core::store::Log;
#[cfg(not(target_os = "android"))]
use lm2_ui::json::Value;

use super::rpc::{obj, put};
use super::session::Owner;
#[cfg(not(target_os = "android"))]
use super::wire::{call_id, chunk, tool_call, tool_done};
#[cfg(not(target_os = "android"))]
use crate::cli::ask::steps::Human;

#[cfg(target_os = "android")]
mod marked;
#[cfg(target_os = "android")]
pub(super) mod resume;
#[cfg(any(target_os = "android", test))]
pub(super) mod timed;

impl Owner {
    /// 把这个会话的日志报给编辑器。读不了的一行跳过。
    #[cfg(not(target_os = "android"))]
    pub(super) fn replay(&self) {
        let (rpc, session) = (&self.ctx.rpc, self.id.as_str());
        let log = self.session.log();
        // 一行怎么报同分段重放（主线 PG-1 的 [`Lines`]，你附的图跟在那一句的字后面报，AD-30）。
        let mut lines = Lines::new(&self.cwd, &self.ctx.human);
        let mut buf = Vec::new();
        for i in 0..log.len() {
            if log.skipped(i) || log.read(i, &mut buf).is_err() {
                continue;
            }
            let Ok(rec) = Record::parse(&buf, false) else {
                continue;
            };
            lines.line(i, rec, &mut |update| rpc.update(session, update));
        }
    }

    /// 同上（Android；`report` 是假的只读账：新建的、`session/resume` 接上的照日志起账，不报）：照 [`resume::Replayer`] 从头读
    /// 到尾，另把每一行交给用量明细的账 `book`（`usage.rs`），报的话每一轮结束的地方报一条带这一轮明细的 `usage_update`。
    #[cfg(target_os = "android")]
    pub(super) fn replay(
        &self,
        report: bool,
        book: Option<&std::cell::RefCell<lm2_ui::remote::usage::Book>>,
    ) {
        let jobs = self.session.jobs().map(|j| &**j);
        let at = (self.cwd.as_path(), self.paths.data.as_path());
        let mut replayer = resume::Replayer::new(&self.ctx, &self.id, at, jobs, 0);
        resume::whole(&mut replayer, self.session.log(), report, book);
    }
}

/// 你附的一张图报成的那一块（`user_message_chunk` 的 `content`）：存成了文件的报成 `resource_link`（`uri` 是 `file://` 加转义过
/// 的绝对路径；带名字、媒体类型；文件还在的带大小，被挪走、删掉了的不带，照样报）；没有文件的照图片块带内容（base64，边读 blob
/// 边编，同发给模型的那一路），blob 也取不出来的交回 `None`。
pub(super) fn shown(blobs: &Path, image: &Image) -> Option<lm2_ui::json::Value> {
    if let Some(path) = image.path.as_deref().map(Path::new) {
        let name = image.name.clone().unwrap_or_else(|| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        });
        let mut link = obj([
            ("type", "resource_link".into()),
            ("uri", file_uri(path).into()),
            ("name", name.into()),
            ("mimeType", image.media_type.as_str().into()),
        ]);
        if let Some(meta) = std::fs::metadata(path)
            .ok()
            .filter(std::fs::Metadata::is_file)
        {
            put(&mut link, "size", meta.len().into());
        }
        return Some(link);
    }
    let place = Media {
        sees: true,
        blobs,
        counting: false,
        replay: lm2_core::models::Replay::default(),
    };
    let mut data = Vec::new();
    media::base64(&place, image, &mut data).ok()?;
    let data = String::from_utf8(data).ok()?;
    Some(obj([
        ("type", "image".into()),
        ("mimeType", image.media_type.as_str().into()),
        ("data", data.into()),
    ]))
}

/// 本机文件的 `file://` 地址：路径的字节里字母、数字、`-._~/` 原样，别的（中文、空格、表情……）照 URI 的规矩写成 `%XX`。
fn file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for &b in path.as_os_str().as_encoded_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            uri.push(char::from(b));
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

/// 一行一行报成 `session/update`（整份重放、分段重放共用）：记着回答里开了、还没见到结果的调用（报给编辑器的编号、工具名、
/// 参数原文、模型起的编号），结果那一条照它报。电脑上的程序用（Android 上照 `replay/resume.rs`）。
#[cfg(not(target_os = "android"))]
pub struct Lines<'a> {
    cwd: &'a Path,
    human: &'a Human,
    calls: Vec<(String, String, String, String)>,
    /// 回答里每一次调用在第几行（模型起的编号、行）：内层调用（CT-5）的编号照外层那一次的行。最近的在后。
    outer: Vec<(String, usize)>,
    /// 经命令派的子代理（`tool agent`，CT-5）的任务编号：交给命令的那一份报告（`k` 是 `job`、`quiet`）不当你说的话报，命令的
    /// 输出里已经有它。
    commanded: Vec<String>,
    /// 存图的地方（没有文件的图照它带内容，`shown`）。
    blobs: std::path::PathBuf,
}

#[cfg(not(target_os = "android"))]
impl<'a> Lines<'a> {
    pub fn new(cwd: &'a Path, human: &'a Human) -> Lines<'a> {
        // 数据目录照环境认（同核心起来时），认不出的没有存着的图可取。
        let data = lm2_core::setup::Paths::from_env().map(|p| p.data);
        Lines {
            cwd,
            human,
            calls: Vec::new(),
            outer: Vec::new(),
            commanded: Vec::new(),
            blobs: data.map(|d| d.join("blobs")).unwrap_or_default(),
        }
    }

    /// 报日志第 `i` 行（从 0 数）的记录 `rec`：报出的每一条交给 `out`。
    pub fn line(&mut self, i: usize, rec: Record, out: &mut dyn FnMut(Value)) {
        let (cwd, human) = (self.cwd, self.human);
        match rec.kind {
            // 交给 `tool agent` 那条命令的报告（CT-5）：命令的输出里有，不再当你说的话报一遍。
            Kind::User
                if rec
                    .job
                    .as_ref()
                    .is_some_and(|n| n.agent && n.quiet && self.commanded.contains(&n.job)) => {}
            Kind::User => {
                let said = match &rec.shell {
                    Some(shell) => shell.command.as_str(),
                    None => rec.text.as_str(),
                };
                if !said.is_empty() {
                    out(chunk("user_message_chunk", said));
                }
                // 你附的图跟在那一句的字后面，一张一条，只有图的那一句也报（AD-30，整份、分段一样）。
                for image in &rec.images {
                    if let Some(content) = shown(&self.blobs, image) {
                        let update = obj([
                            ("sessionUpdate", "user_message_chunk".into()),
                            ("content", content),
                        ]);
                        out(update);
                    }
                }
            }
            Kind::Tool => {
                let at = self.calls.iter().position(|c| c.3 == rec.id);
                let (id, name, args, _) = at.map_or_else(
                    || {
                        (
                            rec.id.clone(),
                            rec.name.clone(),
                            String::new(),
                            String::new(),
                        )
                    },
                    |at| self.calls.remove(at),
                );
                out(tool_done(cwd, (&id, &name, &args), rec.ok, &rec.output));
            }
            Kind::Assistant => {
                if !rec.reasoning.is_empty() {
                    out(chunk("agent_thought_chunk", &rec.reasoning));
                }
                if !rec.text.is_empty() {
                    out(chunk("agent_message_chunk", &rec.text));
                }
                for call in rec.calls {
                    let id = call_id(i, &call.id);
                    self.outer.push((call.id.clone(), i));
                    out(tool_call(human, cwd, (&id, &call.name, &call.args)));
                    self.calls.push((id, call.name, call.args, call.id));
                }
            }
            // 经通道办的内层调用（CT-5）：同看着办的时候，一张卡片开头、一张结果。
            Kind::Inner => {
                let line = self
                    .outer
                    .iter()
                    .rev()
                    .find(|(id, _)| *id == rec.parent)
                    .map_or(i, |o| o.1);
                let id = call_id(line, &rec.id);
                // 补丁里的相对路径照调用时的目录补全（CT-9d）；没记的照会话的工作目录。
                let there = Path::new(&rec.cwd);
                let here = if there.is_absolute() { there } else { cwd };
                out(tool_call(human, here, (&id, &rec.name, &rec.args)));
                out(tool_done(
                    cwd,
                    (&id, &rec.name, &rec.args),
                    rec.ok,
                    &rec.output,
                ));
                if rec.name == "subagent"
                    && let Some(job) = rec.said.as_ref().and_then(|s| {
                        s.fields
                            .iter()
                            .find(|(k, _)| k == "job")
                            .map(|(_, v)| v.clone())
                    })
                {
                    self.commanded.push(job);
                }
            }
            _ => {}
        }
    }
}

/// 报日志第 `from` 到 `to` 行（半开）里没跳过的（分段重放的一轮）：报出的每一条交给 `out`。
#[cfg(not(target_os = "android"))]
pub fn range(
    log: &Log,
    (from, to): (usize, usize),
    lines: &mut Lines<'_>,
    out: &mut dyn FnMut(Value),
) {
    let mut buf = Vec::new();
    for i in from..to.min(log.len()) {
        if log.skipped(i) || log.read(i, &mut buf).is_err() {
            continue;
        }
        if let Ok(rec) = Record::parse(&buf, false) {
            lines.line(i, rec, out);
        }
        // 一行特别长的（大的命令输出）读完了不留着那一大块。
        if buf.capacity() > 256 * 1024 {
            buf = Vec::new();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use lm2_core::drivers::media::{self, Image};

    use super::{file_uri, shown};

    #[test]
    fn a_file_uri_escapes_everything_but_plain_letters() {
        assert_eq!(
            file_uri(Path::new("/data/会话 1/附件/图🙂 a+b.png")),
            "file:///data/%E4%BC%9A%E8%AF%9D%201/%E9%99%84%E4%BB%B6/%E5%9B%BE%F0%9F%99%82%20a%2Bb.png"
        );
        assert_eq!(
            file_uri(Path::new("/a/B-1._~x.gif")),
            "file:///a/B-1._~x.gif"
        );
    }

    /// 一个只给这条测试用的目录（在系统的临时目录下，图只有几十字节）。
    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("litemiyu-replay-{name}-{}", std::process::id()));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("删得了上次留下的");
        }
        std::fs::create_dir_all(&dir).expect("建得了");
        dir
    }

    #[test]
    fn a_kept_picture_is_a_link_and_one_held_in_memory_carries_its_bytes() {
        let dir = scratch("shown");
        let kept = dir.join("附件 图🙂.png");
        let bytes = b"\x89PNG then some bytes";
        std::fs::write(&kept, bytes).expect("写得进");
        let mut image = Image {
            blob: "00".repeat(32),
            media_type: "image/png".into(),
            name: None,
            path: Some(kept.display().to_string()),
            width: 1,
            height: 1,
        };
        let link = shown(&dir, &image).expect("报得出");
        assert_eq!(link["type"].as_str(), Some("resource_link"));
        assert_eq!(link["uri"].as_str(), Some(file_uri(&kept).as_str()));
        assert!(
            link["uri"]
                .as_str()
                .is_some_and(|u| u.ends_with("/%E9%99%84%E4%BB%B6%20%E5%9B%BE%F0%9F%99%82.png"))
        );
        assert_eq!(link["name"].as_str(), Some("附件 图🙂.png"));
        assert_eq!(link["mimeType"].as_str(), Some("image/png"));
        assert_eq!(link["size"].as_u64(), Some(bytes.len() as u64));
        // 会话目录被动过、文件不在了：照样报这一块，不带大小。
        std::fs::remove_file(&kept).expect("删得了");
        let gone = shown(&dir, &image).expect("照样报");
        assert_eq!(
            (gone["type"].as_str(), gone["uri"].as_str()),
            (Some("resource_link"), link["uri"].as_str())
        );
        assert!(gone["size"].is_null(), "大小不带");
        // 没有文件的（应急模式贴的）照图片块带内容。
        let blobs = dir.join("blobs");
        image.blob = media::put_blob(&blobs, b"hi").expect("存得下");
        image.path = None;
        let block = shown(&blobs, &image).expect("报得出");
        assert_eq!(block["type"].as_str(), Some("image"));
        assert_eq!(
            (block["mimeType"].as_str(), block["data"].as_str()),
            (Some("image/png"), Some("aGk="))
        );
        std::fs::remove_dir_all(&dir).expect("删得了");
    }
}
