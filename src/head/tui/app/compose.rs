//! `keys.editor`（`Ctrl+G`）：用外部编辑器写输入框里的话（照旧版的 `app/compose.rs`、`editor.rs`）。少用的代码。属于 head 层。

use crate::base::split::lean;
use std::io::ErrorKind::NotFound;
use std::io::Write;

use super::*;
use crate::head::line::cause;

/// 借给外部编辑器的一份草稿。
pub(super) struct Loan {
    pub file: PathBuf,
    /// 编辑器开着的时候退回来的几句（回合停下了）：它写好的字会把框里的整个换掉，所以等它退出了再放进去。
    pub back: Vec<Said>,
}

impl App {
    /// 框里的字写进一个只有自己读得到的文件，终端借给编辑器；它退出了见 [`App::composed`]。等它的时候循环照常转，后台的会话不停。
    #[lean]
    pub(super) fn compose(&mut self) {
        if self.input.rescued() {
            return self.say(tx::NOT_IN_RESCUE.get(), false);
        }
        // 剪贴板还没有读到：框里占着位置的那几个字交出去，读到的就接不回来了。
        if self.clip.is_some() && self.input.held() {
            return self.say(tx::CLIP_FIRST.get(), false);
        }
        let Some(dir) = env::cache_dir() else { return };
        let mut name = String::from(concat!("edit/", own!(), "-"));
        fmt::num(std::process::id() as u64, &mut name);
        name.push('-');
        fmt::num(fmt::now_ms(), &mut name);
        name.push_str(".md");
        let file = dir.join(name);
        let wrote = fsx::mkdir_p(&dir.join("edit")).and_then(#[cold] |()| fsx::create_new(&file)?.write_all(self.input.written().as_bytes()));
        if let Err(e) = wrote {
            return self.unread(tx::NO_DRAFT, &cause(&e), &file);
        }
        term::watch(&mut self.lp, T_KEYS, false);
        self.term.leave();
        // 编辑器可以带参数（`code --wait`），所以经过 shell；密钥不给它。
        let mut run = term::editor().into_encoded_bytes();
        run.extend_from_slice(b" \"$1\"");
        let [run, at] = [run, file.as_os_str().as_encoded_bytes().to_vec()].map(#[cold] |s| CString::new(s).unwrap_or_default());
        let child = sys::spawn(sys::SH, &[c"-c", &run, const { env::c(concat!(own!(), "-edit\0")) }, &at], &#[cold] |name| name != own!("KEY").as_bytes(), &[], None);
        match child {
            Ok(child) => (self.child, self.draft) = (Some(child), Some(Box::new(Loan { file, back: Vec::new() }))),
            Err(e) => {
                self.regain();
                self.unread(tx::EDITOR_UNSTARTED, words::os(&fsx::strerror(e)), &file);
            }
        }
    }

    /// 编辑器退出了：拿回终端，写好的放回框里，块接回去。没有好好退出的、写的读不成的，框里不动，说草稿在哪。
    #[lean]
    pub(super) fn composed(&mut self) {
        let ended = self.child.take().and_then(#[cold] |mut c| c.try_wait());
        let Some(loan) = self.draft.take() else { return };
        self.regain();
        self.written(ended, loan.file);
        if !loan.back.is_empty() {
            self.put_back(loan.back);
        }
    }

    /// 编辑器这样退出的，它写的放回框里，或者说为什么没有放。
    #[lean]
    fn written(&mut self, ended: Option<std::process::ExitStatus>, file: PathBuf) {
        let mut why = String::new();
        let said = if let Some(n) = ended.and_then(sys::exit_signal) {
            fmt::num(n as u64, &mut why);
            tx::EDITOR_KILLED
        } else if let Some(n) = ended.and_then(#[cold] |st| st.code()).filter(#[cold] |n| *n != 0) {
            fmt::num(n as u64, &mut why);
            tx::EDITOR_EXIT
        } else {
            match std::fs::read(&file).map(String::from_utf8) {
                Ok(Ok(text)) => {
                    let text = text.strip_suffix('\n').unwrap_or(&text);
                    self.input.rewritten(text.strip_prefix("\u{feff}").unwrap_or(text));
                    self.refresh_menu();
                    let _ = std::fs::remove_file(file);
                    return;
                }
                Ok(Err(_)) => tx::EDITOR_NOT_UTF8,
                Err(e) if e.kind() == NotFound => return self.say(tx::EDITOR_GONE.get(), false),
                Err(e) => {
                    why = cause(&e);
                    tx::EDITOR_UNREAD
                }
            }
        };
        self.unread(said, &why, &file);
    }

    /// 从编辑器拿回终端。
    #[cold]
    fn regain(&mut self) {
        term::watch(&mut self.lp, T_KEYS, true);
        self.resize();
        self.resume_screen();
    }

    /// 写的没有放回框里：为什么、草稿在哪，停到人动键盘。
    #[lean]
    fn unread(&mut self, said: tx::T, why: &str, file: &Path) {
        let (mut out, at) = (String::new(), status::tilde(&file.to_string_lossy()));
        // 不写为什么的只有一个空。
        let both = [Arg::S(why), Arg::S(&at)];
        said.put(if why.is_empty() { &both[1..] } else { &both }, &mut out);
        self.say(&out, false);
        self.held = true;
    }
}
