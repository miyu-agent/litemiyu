//! 写一条记录（[`super`] 的模块文档写了每一种有哪几格）。
//!
//! 阶段 2 块二另记了几格给重开会话、读回放掉的段时画：每条的时刻 `at`（毫秒）；回答的这一次请求
//! 带上了日志的前几行 `seen`、出第一个字和整次用了多少毫秒（`first`、`ms`）、每一块的起止 `spans`；工具结果给人看的那一句
//! `said`、是不是被打断的 `cancelled`；`!` 命令的输出 `output`；一轮结束的 `end`。拼请求时这些格都不读。

use std::io;

use lm2_json::Writer;

use crate::openai::Reply;
use crate::store::now_ms;
use crate::tools::Said;

/// 一次回答怎么来的（重开会话时照它画用时、每一块的起止）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Timing {
    /// 这一次请求带上了日志的前几行。
    pub seen: u64,
    /// 出第一个字用了多少毫秒。
    pub first: Option<u64>,
    /// 整次用了多少毫秒。
    pub ms: u64,
    /// 每一块：哪一块（0 是思考、1 是回答、2 起是第几次调用加 2）、从请求发出去算起的起止毫秒，照块的编号排好。
    pub spans: Vec<(u64, u64, u64)>,
}

pub(super) fn record(build: &mut dyn FnMut(&mut Writer<'_>) -> io::Result<()>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut w = Writer::new(&mut out);
    // 写进 Vec 不会出错。
    let _ = build(&mut w);
    out
}

pub(super) fn at(w: &mut Writer<'_>) -> io::Result<()> {
    w.key("at")?;
    w.u64(now_ms())
}

pub fn user(text: &str, context: Option<&str>) -> Vec<u8> {
    user_by(text, context, None)
}

/// 同 [`user`]，另记写下它的命令 `cause`（重做重发的那句，同撤掉那一轮的 `revert` 的 `cause`，阶段 2 块三）。
pub fn user_by(text: &str, context: Option<&str>, cause: Option<&str>) -> Vec<u8> {
    user_with(text, context, cause, &[])
}

/// 同 [`user_by`]，另带附的图（阶段 2 块四：`images`，跟在字后面，[`crate::drivers::media::Image`]）。
pub fn user_with(
    text: &str,
    context: Option<&str>,
    cause: Option<&str>,
    images: &[crate::drivers::media::Image],
) -> Vec<u8> {
    super::user_pasted(text, context, cause, images, &[])
}

/// 别的会话发来的一句（阶段 3 P1、P3）：`text` 是交给模型的那一块（父会话写的交代原样，别处来的包了标签的），`from` 是发话的
/// 会话，`shown` 是给人看的原话（和交给模型的一样的不写）。
pub fn user_from(text: &str, context: Option<&str>, from: &str, shown: Option<&str>) -> Vec<u8> {
    told(text, context, Some(from), shown)
}

/// 子会话里人直接说的一句（阶段 3 P1）：`text` 是包了 `<user-message>` 标签交给模型的那一块，`shown` 是原话。
pub fn user_told(text: &str, context: Option<&str>, shown: &str) -> Vec<u8> {
    told(text, context, None, Some(shown))
}

fn told(text: &str, context: Option<&str>, from: Option<&str>, shown: Option<&str>) -> Vec<u8> {
    record(&mut |w| {
        w.begin_object()?;
        w.key("k")?;
        w.string("user")?;
        if let Some(c) = context {
            w.key("context")?;
            w.string(c)?;
        }
        w.key("text")?;
        w.string(text)?;
        if let Some(from) = from {
            w.key("from")?;
            w.string(from)?;
        }
        if let Some(shown) = shown {
            w.key("shown")?;
            w.string(shown)?;
        }
        at(w)?;
        w.end_object()
    })
}

/// 人从命令行对开着的会话说的一句（阶段 3 P4，`ask -s`）：同你说的话，另记那一句的编号 `say`（命令行照它在日志里认出这一句）。
pub fn user_cli(text: &str, context: Option<&str>, say: &str) -> Vec<u8> {
    record(&mut |w| {
        w.begin_object()?;
        w.key("k")?;
        w.string("user")?;
        if let Some(c) = context {
            w.key("context")?;
            w.string(c)?;
        }
        w.key("text")?;
        w.string(text)?;
        w.key("say")?;
        w.string(say)?;
        at(w)?;
        w.end_object()
    })
}

/// 循环、定时触发到点交进来的一句（阶段 3 P6）：`text` 是包了标签交给模型的那一块（[`crate::schedule::wrapped`]），另记任务的
/// 编号 `woke`、哪一种 `pace`（[`crate::schedule::Kind`]）、原话 `shown`，人亲手敲 `/loop` 开的那一刻交的另记人敲的那一行 `typed`
/// （界面照原文画）。
pub fn user_woke(
    text: &str,
    context: Option<&str>,
    (woke, pace): (&str, crate::schedule::Kind),
    shown: &str,
    typed: Option<&str>,
) -> Vec<u8> {
    record(&mut |w| {
        w.begin_object()?;
        w.key("k")?;
        w.string("user")?;
        if let Some(c) = context {
            w.key("context")?;
            w.string(c)?;
        }
        w.key("text")?;
        w.string(text)?;
        w.key("woke")?;
        w.string(woke)?;
        w.key("pace")?;
        w.string(pace.name())?;
        w.key("shown")?;
        w.string(shown)?;
        if let Some(typed) = typed {
            w.key("typed")?;
            w.string(typed)?;
        }
        at(w)?;
        w.end_object()
    })
}

/// 循环开着没有（阶段 3 P6）：开了、她定了下一次的记 `on`，停了、结束了的记不 `on`；重开会话时照最后一条认上一次关窗口时
/// 循环还开着没有（[`crate::store::Log::last_mark`]），开着的记一条 `closed`（界面照它写一行「循环和定时触发已停止」）。拼请求不读。
pub fn looped(on: bool, closed: bool) -> Vec<u8> {
    record(&mut |w| {
        w.begin_object()?;
        w.key("k")?;
        w.string("loop")?;
        w.key("on")?;
        w.bool(on)?;
        if closed {
            w.key("closed")?;
            w.bool(true)?;
        }
        at(w)?;
        w.end_object()
    })
}

/// 订了「空了告诉我」的会话 `peer` 来的通知（阶段 3 P3）：`text` 是交给模型的那一块，另记原因、`idle` 的那一行；不叫醒她的记
/// `quiet`（界面重开会话时照它们画）。
pub fn peer_idle(text: &str, peer: &str, reason: &str, status: Option<&str>) -> Vec<u8> {
    record(&mut |w| {
        w.begin_object()?;
        w.key("k")?;
        w.string("user")?;
        w.key("text")?;
        w.string(text)?;
        w.key("peer")?;
        w.string(peer)?;
        w.key("reason")?;
        w.string(reason)?;
        if let Some(status) = status {
            w.key("status")?;
            w.string(status)?;
        }
        at(w)?;
        w.end_object()
    })
}

/// 人用 `!` 跑完的一条命令（[`crate::bang`]）：`block` 是交给模型的那一块。
pub fn shell(block: &str, context: Option<&str>, command: &str, ran: &crate::bang::Ran) -> Vec<u8> {
    record(&mut |w| {
        w.begin_object()?;
        w.key("k")?;
        w.string("user")?;
        if let Some(c) = context {
            w.key("context")?;
            w.string(c)?;
        }
        w.key("text")?;
        w.string(block)?;
        w.key("shell")?;
        w.string(command)?;
        for (k, v) in [("exit", ran.exit), ("signal", ran.signal)] {
            if let Some(v) = v {
                w.key(k)?;
                w.i64(i64::from(v))?;
            }
        }
        w.key("ms")?;
        w.u64(ran.ms)?;
        if let Some(reason) = ran.reason {
            w.key("reason")?;
            w.string(reason)?;
        }
        w.key("output")?;
        w.string(&ran.text)?;
        at(w)?;
        w.end_object()
    })
}

pub fn assistant(reply: &Reply, model: &str) -> Vec<u8> {
    assistant_timed(reply, model, None)
}

/// 同 [`assistant`]，另记这一次请求怎么来的。
/// `text` 是不是正好一个 JSON 对象。
fn is_object(text: &str) -> bool {
    let mut src = text.as_bytes();
    let mut r = lm2_json::Reader::new(&mut src);
    r.object(&mut |_, r| r.skip())
        .and_then(|()| r.finish())
        .is_ok()
}

pub fn assistant_timed(reply: &Reply, model: &str, timing: Option<&Timing>) -> Vec<u8> {
    assistant_cut(reply, model, timing, None)
}

/// 同 [`assistant_timed`]，另记回答后面模型编的下一轮截在哪（`cut`：从原文的第几个字节起、截掉多少字节、哪个角色词，同旧程序
/// `model.called` 的 `cut`；截掉的原文不记，`text` 是截剩下的。没截的不写这一格）。
pub(crate) fn assistant_cut(
    reply: &Reply,
    model: &str,
    timing: Option<&Timing>,
    cut: Option<&crate::turn::forged::Cut>,
) -> Vec<u8> {
    record(&mut |w| {
        w.begin_object()?;
        w.key("k")?;
        w.string("assistant")?;
        if !reply.text.is_empty() {
            w.key("text")?;
            w.string(&reply.text)?;
        }
        if !reply.reasoning.is_empty() {
            w.key("reasoning")?;
            w.string(&reply.reasoning)?;
        }
        if !reply.calls.is_empty() {
            w.key("calls")?;
            w.begin_array()?;
            for c in &reply.calls {
                w.begin_object()?;
                w.key("id")?;
                w.string(&c.id)?;
                w.key("name")?;
                w.string(&c.name)?;
                w.key("args")?;
                // 不是一个 JSON 对象的参数（读不懂的、截断的）记成 `{}`：同旧程序的内核，再发给模型时也是它（结果里照
                // 原来的说「不是 JSON 对象」）。
                w.string(if is_object(&c.arguments) {
                    &c.arguments
                } else {
                    "{}"
                })?;
                w.end_object()?;
            }
            w.end_array()?;
        }
        if !reply.kept.is_empty() {
            w.key("kept")?;
            w.raw(std::str::from_utf8(&reply.kept).map_err(io::Error::other)?)?;
        }
        let u = &reply.usage;
        w.key("usage")?;
        w.begin_object()?;
        for (k, v) in [
            ("input", u.input),
            ("output", u.output),
            ("cache_read", u.cache_read),
            ("cache_write", u.cache_write),
        ] {
            w.key(k)?;
            w.u64(v)?;
        }
        w.end_object()?;
        w.key("model")?;
        w.string(model)?;
        if let Some(c) = cut {
            w.key("cut")?;
            w.begin_array()?;
            w.begin_object()?;
            for (k, v) in [("at", c.at), ("bytes", c.bytes)] {
                w.key(k)?;
                w.u64(v as u64)?;
            }
            w.key("role")?;
            w.string(c.role)?;
            w.end_object()?;
            w.end_array()?;
        }
        if let Some(t) = timing {
            timed(w, t)?;
        }
        w.end_object()
    })
}

fn timed(w: &mut Writer<'_>, t: &Timing) -> io::Result<()> {
    w.key("seen")?;
    w.u64(t.seen)?;
    if let Some(first) = t.first {
        w.key("first")?;
        w.u64(first)?;
    }
    w.key("ms")?;
    w.u64(t.ms)?;
    if !t.spans.is_empty() {
        w.key("spans")?;
        w.begin_array()?;
        for &(block, from, to) in &t.spans {
            w.begin_array()?;
            for v in [block, from, to] {
                w.u64(v)?;
            }
            w.end_array()?;
        }
        w.end_array()?;
    }
    at(w)
}

pub fn tool(id: &str, name: &str, ok: bool, output: &str) -> Vec<u8> {
    tool_said(id, name, ok, output, None, false)
}

/// 同 [`tool`]，另记给人看的那一句、是不是被打断的。
pub fn tool_said(
    id: &str,
    name: &str,
    ok: bool,
    output: &str,
    said: Option<&Said>,
    cancelled: bool,
) -> Vec<u8> {
    tool_with(id, name, ok, output, said, cancelled, &[], &[])
}

/// 同 [`tool_said`]，另记交给模型看的图（`images`，同你说的话那一格：blob 的哈希、媒体类型、宽高）和这一步读过、写过的文件
/// （`files`：`[[真实的位置, 整份内容的哈希], …]`，[`crate::tools::seen`]；2026-11-27 帮手四十一）。没有的格不写。
#[allow(clippy::too_many_arguments)]
pub fn tool_with(
    id: &str,
    name: &str,
    ok: bool,
    output: &str,
    said: Option<&Said>,
    cancelled: bool,
    images: &[crate::drivers::media::Image],
    files: &[(std::path::PathBuf, String)],
) -> Vec<u8> {
    tool_pieces(id, name, ok, output, said, cancelled, images, files, &[])
}

/// 同 [`tool_with`]，另记结果是哪几段接起来的（`pieces`：`[[起, 止], …]`，`output` 里的字节范围；只有一段的不写，
/// [`crate::tools::More::pieces`]）。
#[allow(clippy::too_many_arguments)]
pub fn tool_pieces(
    id: &str,
    name: &str,
    ok: bool,
    output: &str,
    said: Option<&Said>,
    cancelled: bool,
    images: &[crate::drivers::media::Image],
    files: &[(std::path::PathBuf, String)],
    pieces: &[(usize, usize)],
) -> Vec<u8> {
    record(&mut |w| {
        w.begin_object()?;
        w.key("k")?;
        w.string("tool")?;
        w.key("id")?;
        w.string(id)?;
        w.key("name")?;
        w.string(name)?;
        w.key("ok")?;
        w.bool(ok)?;
        w.key("output")?;
        w.string(output)?;
        if !images.is_empty() {
            w.key("images")?;
            w.begin_array()?;
            for image in images {
                image.write(w)?;
            }
            w.end_array()?;
        }
        if pieces.len() > 1 {
            w.key("pieces")?;
            w.begin_array()?;
            for &(from, to) in pieces {
                w.begin_array()?;
                w.u64(from as u64)?;
                w.u64(to as u64)?;
                w.end_array()?;
            }
            w.end_array()?;
        }
        if !files.is_empty() {
            w.key("files")?;
            w.begin_array()?;
            for (path, hash) in files {
                w.begin_array()?;
                w.string(&path.to_string_lossy())?;
                w.string(hash)?;
                w.end_array()?;
            }
            w.end_array()?;
        }
        if let Some(s) = said {
            w.key("said")?;
            w.begin_object()?;
            w.key("key")?;
            w.string(s.key)?;
            if s.one {
                w.key("one")?;
                w.bool(true)?;
            }
            w.key("fields")?;
            w.begin_object()?;
            for (k, v) in &s.fields {
                w.key(k)?;
                w.string(v)?;
            }
            w.end_object()?;
            w.end_object()?;
        }
        if cancelled {
            w.key("cancelled")?;
            w.bool(true)?;
        }
        at(w)?;
        w.end_object()
    })
}

/// 一轮结束了：`reason` 是 `completed`、`interrupted`、`error`；出错的另记错的种类和原话。
pub fn end(reason: &str, failure: Option<(&str, &str)>) -> Vec<u8> {
    end_paused(reason, failure, false)
}

/// 同 [`end`]；`too_large` 的另带 `"paused":"too_large"`：这一轮压完很快又到线、暂停了自动压缩（`turn/breaker.rs`）。
pub fn end_paused(reason: &str, failure: Option<(&str, &str)>, too_large: bool) -> Vec<u8> {
    record(&mut |w| {
        w.begin_object()?;
        w.key("k")?;
        w.string("end")?;
        w.key("reason")?;
        w.string(reason)?;
        if let Some((class, error)) = failure {
            w.key("class")?;
            w.string(class)?;
            w.key("error")?;
            w.string(error)?;
        }
        if too_large {
            w.key("paused")?;
            w.string("too_large")?;
        }
        at(w)?;
        w.end_object()
    })
}
