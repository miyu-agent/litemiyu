//! 工具结果那一条（[`super::tool_pieces`]）和经通道来的内层调用的结果（CT-1，[`inner_pieces`]）共用的写法：内层的 `k` 写 `inner`、
//! 另记外层调用的编号，后面逐格一样。

use super::write::{at, record};
use crate::tools::Said;

/// 这一行是不是经通道来的内层调用的结果（CT-1，[`inner_pieces`]）。
pub fn is_inner(line: &[u8]) -> bool {
    line.starts_with(br#"{"k":"inner""#)
}

/// 经通道来的一次内层调用的结果（CT-1，[`crate::door`]）：`{"k":"inner","parent":外层调用的编号,` 后面和 [`tool_pieces`] 写的
/// 那一条逐格一样，只在名字后面多一格 `args`：调用的参数原文（CT-5：界面、ACP 读回时照它画差异、报改了哪些文件；`tool` 那一条的
/// 参数在回答的 `calls` 里，不另记）；命令交了调用时 shell 所在的目录的，再多一格 `cwd`（CT-9d：参数里的相对路径照它算；没有的
/// 照会话的工作目录，CT-9d 以前的记录都没有；不是 UTF-8 的目录写不进 JSON 的字，不记）。拼请求不带它（不是哪一次回答里的调用的
/// 结果，`body/plan.rs` 照「别的」跳过）。
#[allow(clippy::too_many_arguments)]
pub fn inner_pieces(
    (parent, args, cwd): (&str, &str, Option<&std::path::Path>),
    (id, name, ok, output): (&str, &str, bool, &str),
    said: Option<&Said>,
    cancelled: bool,
    images: &[crate::drivers::media::Image],
    files: &[(std::path::PathBuf, String)],
    pieces: &[(usize, usize)],
) -> Vec<u8> {
    result(
        Some((parent, args, cwd.and_then(std::path::Path::to_str))),
        (id, name, ok, output),
        said,
        cancelled,
        images,
        files,
        pieces,
    )
}

/// 工具结果那一条：`parent` 有的是内层调用（`k` 写 `inner`、另记外层的编号），没有的是 `tool`。
pub(super) fn result(
    parent: Option<(&str, &str, Option<&str>)>,
    (id, name, ok, output): (&str, &str, bool, &str),
    said: Option<&Said>,
    cancelled: bool,
    images: &[crate::drivers::media::Image],
    files: &[(std::path::PathBuf, String)],
    pieces: &[(usize, usize)],
) -> Vec<u8> {
    record(&mut |w| {
        w.begin_object()?;
        w.key("k")?;
        w.string(if parent.is_some() { "inner" } else { "tool" })?;
        if let Some((parent, _, _)) = parent {
            w.key("parent")?;
            w.string(parent)?;
        }
        w.key("id")?;
        w.string(id)?;
        w.key("name")?;
        w.string(name)?;
        if let Some((_, args, cwd)) = parent {
            w.key("args")?;
            w.string(args)?;
            if let Some(cwd) = cwd {
                w.key("cwd")?;
                w.string(cwd)?;
            }
        }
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

#[cfg(test)]
mod tests {
    use super::inner_pieces;
    use crate::record::Record;
    use std::path::Path;

    /// 调用时的目录（CT-9d）记成 `cwd` 一格、读得回来，中文、空格、表情原样；没交的不写这一格，读出来是空的（同 CT-9d 以前的记录）。
    #[test]
    fn the_directory_of_the_call_is_kept_and_read_back() {
        let line = |cwd: Option<&Path>| {
            inner_pieces(
                ("c1", r#"{"patch":"x"}"#, cwd),
                ("c1.i1", "apply_patch", true, "Done😀\r\n"),
                None,
                false,
                &[],
                &[],
                &[],
            )
        };
        let at = line(Some(Path::new("/w/sub/中 文😀")));
        let text = String::from_utf8(at.clone()).expect("是 UTF-8");
        assert!(
            text.starts_with(
                r#"{"k":"inner","parent":"c1","id":"c1.i1","name":"apply_patch","args":"{\"patch\":\"x\"}","cwd":"/w/sub/中 文😀","ok":true"#
            ),
            "{text}"
        );
        let rec = Record::parse(&at, false).expect("读得懂");
        assert_eq!(rec.cwd, "/w/sub/中 文😀");
        assert_eq!(rec.output, "Done😀\r\n");
        let none = line(None);
        assert!(!String::from_utf8_lossy(&none).contains("\"cwd\""));
        assert_eq!(Record::parse(&none, false).expect("读得懂").cwd, "");
    }
}
