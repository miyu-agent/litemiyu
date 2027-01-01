//! `/export`：把会话写成一份 Markdown，放在启动时所在的目录里（怎么写见 [`export`]）。属于 head 层。

use crate::base::split::lean;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use super::status::tilde;
use super::{App, ev, fmt, sys, tx, words};
use crate::base::fmt::Arg::S;
use crate::base::fsx;
use crate::core::log;
use crate::head::tui::timeline::export::export;

/// 正在写的一份：写好了是写在哪里、多大，或者为什么没写成。
pub type Exporting = Arc<Mutex<Option<Result<(PathBuf, u64), String>>>>;

/// 在 `dir` 里新建 `<name>.md`；已经有了的不动它，接 `-2`、`-3`。
#[lean]
fn fresh(dir: &Path, name: &str) -> Result<(PathBuf, File), std::io::Error> {
    for n in 1.. {
        let mut file = String::from(name);
        if n > 1 {
            file.push('-');
            fmt::num(n, &mut file);
        }
        file.push_str(".md");
        let path = dir.join(file);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(f) => return Ok((path, f)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

/// 文件多大：`12 KB`、`3.4 MB`。
#[lean]
fn size(n: u64) -> String {
    let (mut out, tenths) = (String::new(), n * 10 >> 20);
    if tenths < 10 {
        fmt::num(n.div_ceil(1024), &mut out);
        return out + " KB";
    }
    fmt::num(tenths / 10, &mut out);
    out.push('.');
    fmt::num(tenths % 10, &mut out);
    out + " MB"
}

impl App {
    /// 在另一个线程里读、写，界面照常用；写好了 [`App::exported`] 说一声。不放在写盘线程里：几百 MB 的会话要写一两秒，那时候别的会话写不了日志，
    /// 回答也跟着停。
    #[lean]
    pub(super) fn export(&mut self) {
        let sid = self.view.sid;
        let (log, id) = (self.core.log(sid), self.core.id(sid));
        if self.exporting.is_some() {
            return self.say(tx::EXPORTING.get(), false);
        }
        if !log.entries().iter().any(#[cold] |e| matches!(e.kind, log::USER | log::ASSISTANT)) {
            return self.say(tx::NO_EXPORT.get(), false);
        }
        let title = Some(self.core.title(sid)).filter(|t| !t.is_empty()).unwrap_or(id).to_owned();
        let name = [concat!(own!(), "-session-"), &id[id.len().saturating_sub(8)..]].concat();
        let (log, dir, sub, done) = (log.copy(), self.cwd.clone(), self.view.sub, Exporting::default());
        let mine = done.clone();
        self.exporting = Some(done);
        sys::aside(256 << 10, #[cold] move || {
            let done = fresh(&dir, &name).map_err(#[cold] |e| fsx::strerror(e.raw_os_error().unwrap_or(0))).and_then(#[cold] |(path, mut file)| match export(&log, &title, sub, &mut #[cold] |b| file.write_all(b).map_or_else(#[cold] |e| e.raw_os_error().unwrap_or(sys::EIO), #[cold] |()| 0)) {
                Ok(n) => Ok((path, n)),
                // 半份的不留。
                Err(e) => {
                    let _ = std::fs::remove_file(&path);
                    Err(e)
                }
            });
            drop(log);
            *mine.lock().unwrap_or_else(PoisonError::into_inner) = Some(done);
            ev::poke();
        });
        self.wait();
    }

    /// 写好了没有；写好了说写在哪里，没写成的说为什么。
    #[lean]
    pub(super) fn exported(&mut self) {
        let Some(done) = self.exporting.as_ref().and_then(#[cold] |e| e.lock().unwrap_or_else(PoisonError::into_inner).take()) else { return };
        self.exporting = None;
        let mut out = String::new();
        match &done {
            Ok((path, n)) => tx::EXPORTED.put(&[S(&tilde(&path.to_string_lossy())), S(&size(*n))], &mut out),
            Err(e) => tx::NOT_EXPORTED.put(&[S(words::os(&words::told(e)))], &mut out),
        }
        self.say(&out, done.is_ok());
    }

    /// 要退出了：正在写的等它写完，只写了一半的文件看不出来少了什么。
    #[cold]
    pub(super) fn finish_export(&self) {
        while self.exporting.as_ref().is_some_and(#[cold] |e| e.lock().unwrap_or_else(PoisonError::into_inner).is_none()) {
            sys::ready(-1, false, 5);
        }
    }
}
