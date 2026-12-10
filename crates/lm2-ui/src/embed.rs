//! 对话里的设置页在一个短命的子进程里跑（CF-1，2026-12-05）：同一个程序文件 `litemiyu config`，对话进程把终端让给它，自己不装
//! 设置页的代码和数据；子进程关掉时整个退出，内存全还。
//!
//! 交接：对话进程不离开备用屏、不关任何模式、不改终端模式，读按键的线程只不读终端（信号照看，`reader.rs` 的 `mute`），主循环照常
//! 收引擎的消息、不画；子进程接过全屏（`terminal::Fullscreen::adopt`），一个字节都不写就画第一帧；退出时只写不画字的三句（同步
//! 输出收尾、指针还原、像素坐标关）。子进程退出以后对话进程整帧重画，照盘上的配置换上（`app/embed.rs`）。
//!
//! 两头经环境变量交接（不用参数：认不出这些变量的程序——换成了别的版本——照单独起来的 `litemiyu config` 自己进出全屏，对话进程
//! 回来以后重进全屏、整帧重画，宁可闪一下也不坏）：
//! - [`VERSION_VAR`]：交接的版本记号，两头对上了子进程才「嵌着」跑；
//! - [`PARENT_VAR`]：对话进程的进程号：子进程退出时父进程号变了（对话进程被 `SIGKILL` 了）的照单独运行把终端完全还原；
//! - [`KEYBOARD_VAR`]：kitty 键盘协议开着；[`TTY_VAR`]：对话进程起来以前终端的样子（`term::terminal::original_text`，设置页里
//!   开外部编辑器时交给编辑器的是它）；[`PAGE_VAR`]、[`NAME_VAR`]：进哪一页；[`REPORT_VAR`]：回报写在哪个文件里（[`Report`]）。
//!
//! 退出码：[`CODE_BASE`]，存过的加 1，要整个退出的加 2；别的退出码（崩了、被杀、起不来的程序）对话进程照「没有回报」办。

use std::io;
use std::path::PathBuf;
use std::process::{Command, ExitStatus};

use lm2_core::mpsc;

/// 交接的版本记号：两头的约定（环境变量、回报的写法、退出码）变了就换。
pub const VERSION: &str = "1";
/// 环境变量：交接的版本记号。
pub const VERSION_VAR: &str = "LITEMIYU_EMBED";
/// 环境变量：对话进程的进程号。
pub const PARENT_VAR: &str = "LITEMIYU_EMBED_PARENT";
/// 环境变量：kitty 键盘协议开着（`1`）。
pub const KEYBOARD_VAR: &str = "LITEMIYU_EMBED_KEYBOARD";
/// 环境变量：对话进程起来以前终端的样子。
pub const TTY_VAR: &str = "LITEMIYU_EMBED_TTY";
/// 环境变量：进哪一页（[`Page::word`]）。
pub const PAGE_VAR: &str = "LITEMIYU_EMBED_PAGE";
/// 环境变量：预设的名字（`/preset` 的框进来的）。
pub const NAME_VAR: &str = "LITEMIYU_EMBED_NAME";
/// 环境变量：回报写在哪个文件里。
pub const REPORT_VAR: &str = "LITEMIYU_EMBED_REPORT";
/// 环境变量：对话进程那头终端不答颜色（`1`），子进程照样用 Tokyo Night（`theme::hush`，TH-1）。
pub const QUIET_VAR: &str = "LITEMIYU_EMBED_QUIET";
/// 全部交接用的环境变量：子进程再起别的程序（编辑器、剪贴板）时去掉。
pub const VARS: [&str; 8] = [
    VERSION_VAR,
    PARENT_VAR,
    KEYBOARD_VAR,
    TTY_VAR,
    PAGE_VAR,
    NAME_VAR,
    REPORT_VAR,
    QUIET_VAR,
];
/// 退出码的底：64，存过的加 1，要整个退出的加 2。
pub const CODE_BASE: u8 = 64;

/// 进哪一页。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Page {
    /// 主菜单（`/config`）。
    Menu,
    /// 第一次运行的开头。
    Opening,
    /// `/preset` 的框里 `a`：新建预设。
    PresetNew,
    /// `/preset` 的框里 `e`：编辑这一个。
    PresetEdit(String),
    /// `/preset` 的框里空格：只看这一个。
    PresetView(String),
}

impl Page {
    fn word(&self) -> (&'static str, Option<&str>) {
        match self {
            Page::Menu => ("menu", None),
            Page::Opening => ("opening", None),
            Page::PresetNew => ("preset-new", None),
            Page::PresetEdit(name) => ("preset-edit", Some(name)),
            Page::PresetView(name) => ("preset-view", Some(name)),
        }
    }

    fn read(word: &str, name: Option<String>) -> Option<Page> {
        Some(match (word, name) {
            ("menu", _) => Page::Menu,
            ("opening", _) => Page::Opening,
            ("preset-new", _) => Page::PresetNew,
            ("preset-edit", Some(name)) => Page::PresetEdit(name),
            ("preset-view", Some(name)) => Page::PresetView(name),
            _ => return None,
        })
    }

    /// 是从 `/preset` 的框进来的（关上以后回那个框）。
    pub fn is_preset_page(&self) -> bool {
        matches!(
            self,
            Page::PresetNew | Page::PresetEdit(_) | Page::PresetView(_)
        )
    }
}

/// 子进程交回来的（写在 [`REPORT_VAR`] 那个文件里，一行一件，`键\t值`）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// 存过配置（要叫引擎换上）。
    pub changed: bool,
    /// 要整个程序退出（开头里的 `Ctrl+C`、第一步 `Esc`）。
    pub quit: bool,
    /// 最后编辑、新建的预设（回 `/preset` 的框时停在它上面）。
    pub preset: Option<String>,
    /// 还没拉完模型列表的几家（对话进程接着在后台拉）。
    pub lists: Vec<String>,
    /// 没存上：原因（对话进程照「没存上」说一句）。
    pub unsaved: Option<String>,
    /// 设置页开不了（配置读不懂、找不到家目录）：给人看的一句。开头的照它退出整个程序，别的提示一句。
    pub blocked: Option<String>,
}

impl Report {
    /// 写成文字。
    #[optimize(size)]
    pub fn text(&self) -> String {
        let one = |s: &str| s.replace(['\n', '\r', '\t'], " ");
        let mut out = String::new();
        if self.changed {
            out.push_str("changed\n");
        }
        if self.quit {
            out.push_str("quit\n");
        }
        if let Some(name) = &self.preset {
            out.push_str(&format!("preset\t{}\n", one(name)));
        }
        for id in &self.lists {
            out.push_str(&format!("list\t{}\n", one(id)));
        }
        if let Some(why) = &self.unsaved {
            out.push_str(&format!("unsaved\t{}\n", one(why)));
        }
        if let Some(said) = &self.blocked {
            out.push_str(&format!("blocked\t{}\n", one(said)));
        }
        out
    }

    /// 读回来；不认得的行不管。
    #[optimize(size)]
    pub fn read(text: &str) -> Report {
        let mut report = Report::default();
        for line in text.lines() {
            let (key, value) = line.split_once('\t').unwrap_or((line, ""));
            match key {
                "changed" => report.changed = true,
                "quit" => report.quit = true,
                "preset" => report.preset = Some(value.to_string()),
                "list" => report.lists.push(value.to_string()),
                "unsaved" => report.unsaved = Some(value.to_string()),
                "blocked" => report.blocked = Some(value.to_string()),
                _ => {}
            }
        }
        report
    }
}

/// 子进程这一头：交接的环境变量都对上了的才有（[`child`]）。
#[derive(Debug, Clone)]
pub struct Child {
    /// 对话进程的进程号。
    pub parent: i32,
    /// kitty 键盘协议开着。
    pub keyboard: bool,
    /// 对话进程起来以前终端的样子。
    pub tty: Option<String>,
    /// 进哪一页。
    pub page: Page,
    /// 回报写在哪里。
    pub report: PathBuf,
    /// 对话进程那头终端不答颜色。
    pub quiet: bool,
}

/// 这个进程是不是对话里起的设置页：版本记号对上、几样都读得懂的才算；别的（认不出的版本、少了哪一样）照单独起来办。
#[optimize(size)]
pub fn child(var: impl Fn(&str) -> Option<String>) -> Option<Child> {
    if var(VERSION_VAR)? != VERSION {
        return None;
    }
    Some(Child {
        parent: var(PARENT_VAR)?.parse().ok()?,
        keyboard: var(KEYBOARD_VAR).as_deref() == Some("1"),
        tty: var(TTY_VAR),
        page: Page::read(&var(PAGE_VAR)?, var(NAME_VAR))?,
        report: PathBuf::from(var(REPORT_VAR)?),
        quiet: var(QUIET_VAR).as_deref() == Some("1"),
    })
}

/// 对话进程这一头：开着的子进程。
#[derive(Debug)]
pub struct Running {
    /// 子进程的进程号。
    pub pid: u32,
    /// 进的哪一页。
    pub page: Page,
    /// 回报的文件。
    pub report: PathBuf,
    /// 等子进程的线程交回它怎么退的。
    done: mpsc::Receiver<io::Result<ExitStatus>>,
}

/// 子进程退出了：怎么退的、回报（读不到、退出码不对的是 `None`）。
#[derive(Debug)]
pub struct Ended {
    /// 进的哪一页。
    pub page: Page,
    /// 怎么退的（等不到的是错误）。
    pub status: io::Result<ExitStatus>,
    /// 回报：退出码是约定的那几个、回报读得到的才有。
    pub report: Option<Report>,
}

/// 子进程没起成（[`start`]）。
#[derive(Debug)]
pub enum Unstarted {
    /// 起进程这一下本身失败了（没有执行的权限、程序文件读不到、进程数到了上限、被沙箱拦了）：对话进程退回自己开设置页
    /// （`app/embed.rs` 的 `config_in_process`）。
    Spawn(io::Error),
    /// 别的（写不了回报的文件、起不了等它的线程——起来了的已经照编号结束了）：提示一句。
    Other(io::Error),
}

/// 起子进程（终端已经让出来了）：等它的是一条小线程，退出了先交回结果、再调 `wake`（往主循环的通道里投一条，不另醒）。
///
/// # Errors
///
/// 起不来（[`Unstarted`]）。
#[optimize(size)]
pub fn start(
    page: Page,
    keyboard: bool,
    wake: impl FnOnce() + Send + 'static,
) -> Result<Running, Unstarted> {
    let report = crate::scratch::write("settings", "").map_err(Unstarted::Other)?;
    let mut command = Command::new(own());
    let (word, name) = page.word();
    command
        .arg("config")
        .env(VERSION_VAR, VERSION)
        .env(PARENT_VAR, std::process::id().to_string())
        .env(KEYBOARD_VAR, if keyboard { "1" } else { "0" })
        .env(PAGE_VAR, word)
        .env(REPORT_VAR, &report)
        .env(QUIET_VAR, if crate::theme::silent() { "1" } else { "0" });
    match name {
        Some(name) => command.env(NAME_VAR, name),
        None => command.env_remove(NAME_VAR),
    };
    match crate::term::terminal::original_text() {
        Some(tty) => command.env(TTY_VAR, tty),
        None => command.env_remove(TTY_VAR),
    };
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            drop(std::fs::remove_file(&report));
            return Err(Unstarted::Spawn(error));
        }
    };
    let pid = child.id();
    let (tell, done) = mpsc::channel();
    let waiter = std::thread::Builder::new()
        .name("settings-wait".into())
        .stack_size(32 * 1024)
        .spawn(move || {
            tell.send(child.wait()).unwrap_or_default();
            wake();
        });
    if let Err(error) = waiter {
        // 闭包没交出去：子进程跟着闭包放掉了也照样跑着，照编号结束它。
        kill(pid, rustix::process::Signal::KILL);
        drop(std::fs::remove_file(&report));
        return Err(Unstarted::Other(error));
    }
    Ok(Running {
        pid,
        page,
        report,
        done,
    })
}

/// 测试的口子：起这个程序当设置页的子进程（演起不来、换成了别的版本的程序，`crates/lm2/tests/pty/settings_child.rs`）。
const TEST_PROGRAM: &str = "LITEMIYU_TEST_SETTINGS_PROGRAM";

/// 这一个程序文件：Linux 上 `/proc/self/exe`（程序文件被换掉、删掉了也还是正在跑的这一份），别的系统照路径。
fn own() -> PathBuf {
    if let Some(program) = std::env::var_os(TEST_PROGRAM) {
        return PathBuf::from(program);
    }
    if cfg!(target_os = "linux") {
        return PathBuf::from("/proc/self/exe");
    }
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("litemiyu"))
}

fn kill(pid: u32, signal: rustix::process::Signal) {
    let pid = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw);
    if let Some(pid) = pid
        && rustix::process::kill_process(pid, signal).is_err()
    {}
}

impl Running {
    /// 等线程交回来了（主循环收到它投的那一条以后调）：交回怎么退的、读回报（读完删掉）。还没交回的是 `Err(self)`。
    #[optimize(size)]
    pub fn ended(self) -> Result<Ended, Running> {
        let status = match self.done.try_recv() {
            Ok(status) => status,
            Err(lm2_core::mpsc::TryRecvError::Empty) => return Err(self),
            Err(_) => Err(io::Error::other("lost the settings process")),
        };
        Ok(self.finish(status))
    }

    fn finish(self, status: io::Result<ExitStatus>) -> Ended {
        let agreed = status
            .as_ref()
            .ok()
            .and_then(ExitStatus::code)
            .is_some_and(|code| u8::try_from(code).is_ok_and(|code| code & !3 == CODE_BASE));
        let text = std::fs::read_to_string(&self.report);
        drop(std::fs::remove_file(&self.report));
        let report = match (agreed, text) {
            (true, Ok(text)) => {
                let mut report = Report::read(&text);
                let code = status.as_ref().ok().and_then(ExitStatus::code).unwrap_or(0);
                report.changed |= code & 1 != 0;
                report.quit |= code & 2 != 0;
                Some(report)
            }
            _ => None,
        };
        Ended {
            page: self.page,
            status,
            report,
        }
    }

    /// 对话进程要退出了（收到信号）：叫子进程结束（`SIGTERM`），等它最多到 `until`，还不退的 `SIGKILL`。
    #[optimize(size)]
    pub fn stop(self, until: std::time::Instant) -> Ended {
        kill(self.pid, rustix::process::Signal::TERM);
        let left = until.saturating_duration_since(std::time::Instant::now());
        let status = match self.done.recv_timeout(left) {
            Ok(status) => status,
            Err(_) => {
                kill(self.pid, rustix::process::Signal::KILL);
                self.done
                    .recv_timeout(std::time::Duration::from_millis(200))
                    .unwrap_or_else(|_| Err(io::Error::other("settings process did not stop")))
            }
        };
        self.finish(status)
    }
}

/// 起子进程失败、退回在对话进程里开设置页（CF-1）：在状态目录的 [`FALLBACK_LOG`] 里记一行时刻、进哪一页、原因（不弹提示打扰
/// 人；排障时查得到）。应急模式不写盘（它也开不了设置页）。写不进的不管。
#[optimize(size)]
pub fn note_fallback(page: &Page, error: &io::Error) {
    let Ok(paths) = lm2_core::setup::Paths::from_env() else {
        return;
    };
    let time = crate::zone::now().strftime("%Y-%m-%d %H:%M:%S").to_string();
    let line = format!(
        "{time} {} could not start the settings process ({}), opened in this process instead: {error}\n",
        env!("CARGO_PKG_VERSION"),
        page.word().0
    );
    if lm2_core::private::dirs(&paths.state).is_ok()
        && let Ok(mut file) = lm2_core::private::options()
            .create(true)
            .append(true)
            .open(paths.state.join(FALLBACK_LOG))
    {
        use std::io::Write;
        if file.write_all(line.as_bytes()).is_err() {}
    }
}

/// 退回在对话进程里开设置页时记原因的文件（状态目录里，同 `crash.log`）。
pub const FALLBACK_LOG: &str = "settings-fallback.log";

/// 子进程这一头写回报（退出以前）。写不进的不管：退出码里还有「存过」「要退出」两样。
#[optimize(size)]
pub fn write_report(child: &Child, report: &Report) {
    drop(std::fs::write(&child.report, report.text()));
}

#[cfg(test)]
mod tests {
    use super::{Page, Report, child};

    #[test]
    fn a_report_reads_back_what_was_written_even_with_odd_names() {
        let report = Report {
            changed: true,
            quit: false,
            preset: Some("写代码\t🙂".to_string()),
            lists: vec!["deepseek".to_string(), "openai".to_string()],
            unsaved: Some("磁盘满了\n第二行".to_string()),
            blocked: None,
        };
        let back = Report::read(&report.text());
        assert!(back.changed && !back.quit);
        assert_eq!(back.preset.as_deref(), Some("写代码 🙂"));
        assert_eq!(back.lists, ["deepseek", "openai"]);
        assert_eq!(back.unsaved.as_deref(), Some("磁盘满了 第二行"));
    }

    #[test]
    fn only_the_same_version_with_every_piece_counts_as_embedded() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| (*v).to_string())
            }
        };
        let full: &[(&str, &str)] = &[
            ("LITEMIYU_EMBED", "1"),
            ("LITEMIYU_EMBED_PARENT", "42"),
            ("LITEMIYU_EMBED_PAGE", "preset-edit"),
            ("LITEMIYU_EMBED_NAME", "写代码"),
            ("LITEMIYU_EMBED_REPORT", "/x"),
        ];
        let got = child(env(full)).expect("对上了");
        assert_eq!(got.page, Page::PresetEdit("写代码".into()));
        assert_eq!(got.parent, 42);
        let other: &[(&str, &str)] = &[
            ("LITEMIYU_EMBED", "2"),
            ("LITEMIYU_EMBED_PARENT", "42"),
            ("LITEMIYU_EMBED_PAGE", "menu"),
            ("LITEMIYU_EMBED_REPORT", "/x"),
        ];
        assert!(child(env(other)).is_none(), "版本不对的照单独起来");
        let missing: &[(&str, &str)] = &[("LITEMIYU_EMBED", "1"), ("LITEMIYU_EMBED_PAGE", "menu")];
        assert!(child(env(missing)).is_none(), "少了一样的照单独起来");
    }
}
