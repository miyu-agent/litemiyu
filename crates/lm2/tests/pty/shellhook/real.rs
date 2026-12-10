//! shell 集成在真的 bash、zsh、fish 里跑（2026-11-28 帮手八十六）：伪终端里起一个交互式的 shell，启动文件里只有装进去的那一行
//! （`eval "$(<程序> shellhook script …)"`，fish 是 `… | source`）加测试要的几行。家目录、`ZDOTDIR`、`XDG_*`、`TMPDIR`、
//! `XDG_RUNTIME_DIR` 都在测试自己的目录里，不读人的启动文件（bash `--noprofile --rcfile`、zsh `-d`、fish `-N`）。机器上没有那个
//! shell 的不测，测试里印一行说没测。
//!
//! fish 4 起来时问终端的主设备属性（`ESC [ c`），不回要等很久：读输出的线程照真终端那样回一句。

use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use portable_pty::{CommandBuilder, PtySize, native_pty_system};

use super::stay::Runtime;
use crate::cli::{Home, until};

/// 哪一种 shell。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Bash,
    Zsh,
    Fish,
}

impl Kind {
    pub(super) fn name(self) -> &'static str {
        match self {
            Kind::Bash => "bash",
            Kind::Zsh => "zsh",
            Kind::Fish => "fish",
        }
    }

    /// 机器上有没有、钩子在它上面跑不跑得了（bash 要 4.4 起，`foreground::hookable`）；没有的印一行说没测。
    pub(super) fn here(self) -> bool {
        let here = crate::foreground::hookable(self.name());
        if !here {
            eprintln!("机器上没有 {}（bash 要 4.4 起）：这一种没测", self.name());
        }
        here
    }

    /// 上一条命令的退出码。
    fn status(self) -> &'static str {
        match self {
            Kind::Fish => "$status",
            Kind::Bash | Kind::Zsh => "$?",
        }
    }
}

/// 测试里的提示符。
pub(super) const PROMPT: &str = "LMP$ ";

/// 伪终端里开着的一个交互式 shell。
pub(super) struct Real {
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    seen: Arc<Mutex<Vec<u8>>>,
    child: Option<Box<dyn portable_pty::Child + Send + Sync>>,
    master: Option<Box<dyn portable_pty::MasterPty + Send>>,
    reader: Option<std::thread::JoinHandle<()>>,
    /// shell 的进程号（`exec` 以后还是它）。
    pub(super) pid: u32,
    kind: Kind,
    ran: usize,
}

impl Real {
    /// 在 `home` 的工作目录里起 `kind`，钩子装好以后再跑 `after` 那几行；等到第一个提示符。放套接字、临时文件的目录是
    /// `runtime`。
    pub(super) fn start(home: &Home, runtime: &Runtime, kind: Kind, after: &str) -> Real {
        Real::start_with(home, runtime, kind, after, &[])
    }

    /// 同 [`Real::start`]，另设几个环境变量（`extra`，排在默认的后面，同名的盖过默认的）。
    pub(super) fn start_with(
        home: &Home,
        runtime: &Runtime,
        kind: Kind,
        after: &str,
        extra: &[(&str, &std::path::Path)],
    ) -> Real {
        let program = env!("CARGO_BIN_EXE_litemiyu");
        let zdot = home.home.join("zdot");
        std::fs::create_dir_all(&zdot).expect("建得了目录");
        let rc = home.home.join(format!("rc.{}", kind.name()));
        let hook = format!(
            "\"$PROGRAM\" shellhook script --shell {} --program \"$PROGRAM\"",
            kind.name()
        );
        let (text, argv) = match kind {
            Kind::Bash => (
                format!("PS1='{PROMPT}'\neval \"$({hook})\"\n{after}\n"),
                vec![
                    "bash".to_string(),
                    "--noprofile".into(),
                    "--rcfile".into(),
                    rc.display().to_string(),
                    "-i".into(),
                ],
            ),
            Kind::Zsh => (
                format!("PS1='{PROMPT}'\neval \"$({hook})\"\n{after}\n"),
                vec!["zsh".to_string(), "-d".into(), "-i".into()],
            ),
            Kind::Fish => (
                format!(
                    "set -g fish_greeting\nfunction fish_prompt; printf '{PROMPT}'; end\n{hook} | source\n{after}\n"
                ),
                vec![
                    "fish".to_string(),
                    "-N".into(),
                    "-i".into(),
                    "-C".into(),
                    format!("source {}", rc.display()),
                ],
            ),
        };
        let place = match kind {
            Kind::Zsh => zdot.join(".zshrc"),
            Kind::Bash | Kind::Fish => rc,
        };
        std::fs::write(&place, text).expect("写得进");
        let pty = native_pty_system()
            .openpty(PtySize {
                rows: 40,
                cols: 120,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("开得了伪终端");
        let mut command = CommandBuilder::new(&argv[0]);
        command.args(&argv[1..]);
        command.env_clear();
        command.cwd(&home.work);
        let dirs = [
            ("XDG_CONFIG_HOME", ".config"),
            ("XDG_DATA_HOME", ".local/share"),
            ("XDG_STATE_HOME", ".local/state"),
            ("XDG_CACHE_HOME", ".cache"),
        ];
        for (key, under) in dirs {
            command.env(key, home.home.join(under));
        }
        for (key, value) in [
            ("SHELL", format!("/bin/{}", kind.name())),
            ("PATH", "/usr/bin:/bin".to_string()),
            ("LANG", "zh_CN.UTF-8".to_string()),
            ("TERM", "xterm-256color".to_string()),
            ("LITEMIYU_TEST_KEY", "sk-test".to_string()),
            ("LITEMIYU_CATALOG_UPDATE", "false".to_string()),
            ("PROGRAM", program.to_string()),
        ] {
            command.env(key, value);
        }
        // Linux 上 shell 的语言环境用每台都有的 `C.UTF-8`，程序界面的中文改由 `LC_MESSAGES` 给（程序照 `LC_ALL`、
        // `LC_MESSAGES`、`LANG` 选语言）。机器上没生成 `zh_CN.UTF-8` 的（GitHub 的 Ubuntu），`LANG=zh_CN.UTF-8` 让 shell 整个
        // 退回 C：readline 把敲进去的中文、表情的高位字节当成 Meta 键（0xBF 是 M-?，列出全部补全）；只另设 `LC_CTYPE` 也不行，
        // bash 一半照 C、一半照 UTF-8，`READLINE_POINT` 和取子串对不上（CI-1，2026-12-10）。`LC_MESSAGES` 找不到时 shell 只是
        // 那一类退回 C。macOS 自带 `zh_CN.UTF-8`，照旧。
        #[cfg(target_os = "linux")]
        {
            command.env("LANG", "C.UTF-8");
            command.env("LC_MESSAGES", "zh_CN.UTF-8");
        }
        command.env("HOME", &home.home);
        command.env("ZDOTDIR", &zdot);
        command.env("LITEMIYU_HOME", &home.data);
        command.env("XDG_RUNTIME_DIR", &runtime.0);
        command.env("TMPDIR", &runtime.0);
        for (key, value) in extra {
            command.env(key, value);
        }
        let child = pty.slave.spawn_command(command).expect("起得来");
        drop(pty.slave);
        let pid = child.process_id().expect("有进程号");
        let mut reader = pty.master.try_clone_reader().expect("读得了");
        let writer: Arc<Mutex<Box<dyn Write + Send>>> =
            Arc::new(Mutex::new(pty.master.take_writer().expect("写得了")));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (into, answer) = (Arc::clone(&seen), Arc::clone(&writer));
        let reading = std::thread::Builder::new()
            .name("real-shell".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut buffer = [0u8; 4096];
                while let Ok(count) = reader.read(&mut buffer) {
                    if count == 0 {
                        break;
                    }
                    let got = &buffer[..count];
                    // 主设备属性的问句：照真终端回一句。
                    let asked = got.windows(3).filter(|w| *w == b"\x1b[c").count()
                        + got.windows(4).filter(|w| *w == b"\x1b[0c").count();
                    for _ in 0..asked {
                        let mut writer = answer.lock().expect("锁得上");
                        drop(writer.write_all(b"\x1b[?62;22c"));
                        drop(writer.flush());
                    }
                    into.lock().expect("锁得上").extend_from_slice(got);
                }
            })
            .expect("起得了线程");
        let real = Real {
            writer,
            seen,
            child: Some(child),
            master: Some(pty.master),
            reader: Some(reading),
            pid,
            kind,
            ran: 0,
        };
        until(&format!("{} 的第一个提示符", kind.name()), || {
            real.after(0).contains(PROMPT)
        });
        real
    }

    /// 到现在收到了多少字节（给 [`Real::after`] 当起点）。
    pub(super) fn len(&self) -> usize {
        self.seen.lock().expect("锁得上").len()
    }

    /// 从 `from` 起收到的（原样的字，控制序列都在）。
    pub(super) fn after(&self, from: usize) -> String {
        let seen = self.seen.lock().expect("锁得上");
        String::from_utf8_lossy(&seen[from.min(seen.len())..]).into_owned()
    }

    /// 终端照收到的字节画完以后，从上到下的每一行（行尾的空格去掉）。
    pub(super) fn screen(&self) -> Vec<String> {
        let mut terminal = vt100::Parser::new(1000, 120, 0);
        terminal.process(&self.seen.lock().expect("锁得上"));
        terminal
            .screen()
            .contents()
            .lines()
            .map(|line| line.trim_end().to_string())
            .collect()
    }

    /// 屏幕上有一行正好是 `line`。
    pub(super) fn shows_line(&self, line: &str) -> bool {
        self.screen().iter().any(|shown| shown == line)
    }

    /// 敲这些字（不带回车）。
    pub(super) fn typed(&self, text: &str) {
        let mut writer = self.writer.lock().expect("锁得上");
        writer.write_all(text.as_bytes()).expect("敲得进");
        writer.flush().expect("敲得进");
    }

    /// 按回车。
    pub(super) fn enter(&self) {
        self.typed("\r");
    }

    /// 跑一条命令，等它跑完回到提示符；交回这期间收到的。
    pub(super) fn run(&mut self, command: &str) -> String {
        self.ran += 1;
        let from = self.len();
        // 跑完印一行带退出码的记号；记号拆成两截拼，命令行的回显里没有连着的这一串。
        let status = self.kind.status();
        self.typed(&format!(
            "{command}; echo \"ran-{}\"\"-{status}-\"\r",
            self.ran
        ));
        let mark = format!("ran-{}-", self.ran);
        until(&format!("第 {} 条命令跑完", self.ran), || {
            let after = self.after(from);
            after
                .rfind(&mark)
                .is_some_and(|at| after[at..].contains(PROMPT))
        });
        self.after(from)
    }

    /// 那个 shell（或者它 `exec` 换成的程序）还在。
    pub(super) fn alive(&mut self) -> bool {
        self.child
            .as_mut()
            .is_some_and(|child| matches!(child.try_wait(), Ok(None)))
    }
}

/// 等 `ready` 成立，最多 `limit`；交回等到了没有（不到就红的那种用 [`until`]）。
pub(super) fn within(limit: Duration, mut ready: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + limit;
    while !ready() {
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

/// 会话号是 `leader` 的进程（伪终端里起的那一个和它没换会话的子孙）。
fn session_of(leader: u32) -> Vec<u32> {
    let Ok(listed) = std::process::Command::new("ps")
        .args(["-A", "-o", "pid=", "-o", "sess="])
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let pid = fields.next()?.parse::<u32>().ok()?;
            let session = fields.next()?.parse::<u32>().ok()?;
            (session == leader).then_some(pid)
        })
        .collect()
}

impl Drop for Real {
    /// 整个会话一起收掉（停住的全屏界面、留着的后台进程也在里面），再等伪终端关上。
    fn drop(&mut self) {
        for pid in session_of(self.pid) {
            if let Some(pid) = i32::try_from(pid)
                .ok()
                .and_then(rustix::process::Pid::from_raw)
            {
                let _gone = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
            }
        }
        if let Some(mut child) = self.child.take() {
            drop(child.kill());
            drop(child.wait());
        }
        drop(self.master.take());
        if let Some(reader) = self.reader.take() {
            drop(reader.join());
        }
    }
}
