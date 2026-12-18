//! 起伪终端里的 litemiyu（从旧 `support.rs` 拆出来）：临时的数据、家、工作目录，配置，放好的状态和模型目录。

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use portable_pty::{CommandBuilder, PtySize, native_pty_system};

use super::paths::Paths;
use super::whole::Whole;
use super::{COLS, Options, ROWS, Scratch, Session, contains};

/// 裁过的模型目录：litemiyu `02f0b081` 的 `crates/lm-kernel/testdata/models/models-dev-trimmed.json`，原样拷来。
pub const CATALOG: &str = include_str!("models-dev-trimmed.json");

/// 数据目录 `data` 的配置里，目录写着从本机的假目录服务取（`launch_with` 写的那一节）。
fn served_here(data: &std::path::Path) -> bool {
    std::fs::read_to_string(Paths::under(data).config_file())
        .is_ok_and(|text| text.contains("[models.catalog]\nurl = \"http://127.0.0.1:"))
}

/// 数据目录 `data` 的缓存里放好一份取到过的模型目录（2026-12-01 起缓存里不放原文：照那里的配置走取到以后的那一段，
/// `lm2_core::catalog::take_in`，盘上留下的和真取一次一样）。要先写好配置。
pub fn seed_catalog(data: &std::path::Path) {
    seed_catalog_text(data, CATALOG);
}

/// 同 [`seed_catalog`]，目录的原文是 `text`。
pub fn seed_catalog_text(data: &std::path::Path, text: &str) {
    let paths = lm2_core::setup::Paths::under(data);
    let doc = lm2_core::setup::config(&paths)
        .ok()
        .flatten()
        .unwrap_or_default();
    let want = lm2_core::catalog::Want::from_config(&paths, &doc, &Default::default());
    lm2_core::catalog::take_in(
        &paths.cache,
        "http://127.0.0.1:9/api.json",
        &mut text.as_bytes(),
        &want,
    )
    .expect("备得好目录");
}

impl Session {
    /// 起 litemiyu：数据都在临时目录（`LITEMIYU_HOME`），家目录也是它；供应商指向 `base_url`；工作目录里放好 `files`。
    pub fn start(base_url: &str, files: &[(&str, &str)]) -> Session {
        Session::start_with(base_url, files, &Options::default())
    }

    /// 同 [`Session::start`]，另外照 `options`。
    pub fn start_with(base_url: &str, files: &[(&str, &str)], options: &Options) -> Session {
        let config = format!(
            "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
             [providers.fake.models.\"m1\"]\ninputs = [\"text\", \"image\"]\n[models]\nchat = \"fake/m1\"\n"
        );
        Session::launch_with(Some(&config), files, &[], options)
    }

    /// 起 litemiyu，配置写成 `config`（`None` 的不写：第一次运行），命令行带 `args`；别的同 [`Session::start`]。
    pub fn launch(config: Option<&str>, files: &[(&str, &str)], args: &[&str]) -> Session {
        Session::launch_with(config, files, args, &Options::default())
    }

    /// 同 [`Session::launch`]，另外照 `options`。
    pub fn launch_with(
        config: Option<&str>,
        files: &[(&str, &str)],
        args: &[&str],
        options: &Options,
    ) -> Session {
        let scratch = Scratch::new();
        let home = scratch.0.join("home");
        let data = scratch.0.join("litemiyu");
        let work = scratch.0.join("work");
        for dir in [&home, &data, &work] {
            std::fs::create_dir_all(dir).expect("建得了目录");
        }
        for (name, text) in files {
            std::fs::write(work.join(name), text).expect("写得进");
        }
        let paths = Paths::under(&data);
        std::fs::create_dir_all(&paths.config).expect("建得了配置那一处");
        // 要目录的、写了配置的：起一个本机的假目录服务，配置里写上从它取（没配的一家要列模型时照样取得到）。第一次运行（不写配置）
        // 的不写：写了配置文件就不算第一次运行；缓存里备好的清单够开头列每一家。
        let served = options.catalog && config.is_some();
        let config = match config {
            Some(config) if served => {
                let (url, _) = crate::catalog::serve_catalog(CATALOG);
                Some(format!("{config}\n[models.catalog]\nurl = \"{url}\"\n"))
            }
            other => other.map(str::to_owned),
        };
        if let Some(config) = &config {
            std::fs::write(paths.config_file(), config).expect("写得进");
        }
        if let Some(record) = options.record {
            std::fs::create_dir_all(&paths.state).expect("建得了状态那一处");
            std::fs::write(paths.state.join("terminal-colors"), record).expect("写得进");
        }
        if let Some((config, secrets)) = &options.miyu {
            let private = home.join(".miyu/etc/private");
            std::fs::create_dir_all(&private).expect("建得了假 Miyu 的数据根");
            std::fs::write(home.join(".miyu/.miyu-layout"), "layout 3\n").expect("写得进");
            std::fs::write(home.join(".miyu/etc/config.toml"), config).expect("写得进");
            std::fs::write(private.join("secrets.toml"), secrets).expect("写得进");
        }
        if options.catalog {
            seed_catalog(&data);
        }
        if let Some(history) = options.history {
            std::fs::create_dir_all(&paths.state).expect("建得了状态那一处");
            std::fs::write(paths.state.join("history.jsonl"), history).expect("写得进");
        }
        Session::spawn_in((data, home, work), Some(scratch), args, options)
    }

    /// 在同一个数据目录、家目录、工作目录里再起一个（另一个窗口），命令行带 `args`：配置、会话都是第一个的那一份。
    /// 临时目录归第一个管，它先放下也不删（留给第一个放下时删）。
    pub fn another(&self, args: &[&str]) -> Session {
        self.another_with(args, &Options::default())
    }

    /// 同 [`Session::another`]，另外照 `options`。
    pub fn another_with(&self, args: &[&str], options: &Options) -> Session {
        let home = self
            .data
            .parent()
            .expect("数据目录在临时目录里")
            .join("home");
        Session::spawn_in(
            (self.data.clone(), home, self.work.clone()),
            None,
            args,
            options,
        )
    }

    /// 伪终端换成 `cols` 列、`rows` 行（不报像素）：程序收到 `SIGWINCH`、整屏重画（2026-11-28 帮手九十，`terminal_end.rs`）。
    pub fn resize(&self, cols: u16, rows: u16) {
        self._master
            .lock()
            .expect("锁得上")
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("改得了伪终端的大小");
    }

    /// 伪终端从端的设备名（`/dev/pts/3`、`/dev/ttys003`；2026-11-28 帮手九十，`terminal_end.rs` 另开一份往里写字，把终端的输出
    /// 堵满）。
    pub fn terminal_path(&self) -> PathBuf {
        self._master
            .lock()
            .expect("锁得上")
            .tty_name()
            .expect("有设备名")
    }

    /// 在 `dirs`（数据、家、工作目录）里起 litemiyu，临时目录归调的一方管（应急模式的测试，`rescue.rs`）。
    pub fn spawn_at(
        dirs: (PathBuf, PathBuf, PathBuf),
        args: &[&str],
        options: &Options,
    ) -> Session {
        Session::spawn_in(dirs, None, args, options)
    }

    /// 在 `dirs`（数据、家、工作目录）里起 litemiyu。
    pub(super) fn spawn_in(
        (data, home, work): (PathBuf, PathBuf, PathBuf),
        scratch: Option<Scratch>,
        args: &[&str],
        options: &Options,
    ) -> Session {
        enough_files();
        let cols = options.cols.unwrap_or(COLS);
        let rows = options.rows.unwrap_or(ROWS);
        let (cell_w, cell_h) = options.cell_pixels.unwrap_or((0, 0));
        let pty = native_pty_system()
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: cols.saturating_mul(cell_w),
                pixel_height: rows.saturating_mul(cell_h),
            })
            .expect("开得了伪终端");
        // 量切换耗时（`switching.rs` 的 `switch_times`）用发版那样编的程序：`LITEMIYU_PTY_BIN` 指它；不设的用这一次编的。
        let program = options
            .program
            .clone()
            .map(PathBuf::into_os_string)
            .or_else(|| std::env::var_os("LITEMIYU_PTY_BIN"))
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_litemiyu").into());
        let mut command = match options.stdin {
            None => CommandBuilder::new(program),
            Some(script) => {
                let mut sh = CommandBuilder::new("/bin/sh");
                sh.arg("-c");
                sh.arg(script);
                sh.arg(program);
                sh
            }
        };
        command.args(args);
        command.env_clear();
        command.cwd(&work);
        let usual = [
            ("LITEMIYU_HOME", data.as_os_str()),
            ("HOME", home.as_os_str()),
            ("LITEMIYU_TEST_KEY", std::ffi::OsStr::new("sk-test")),
            // 测试不连外网（LM-9）：配置界面、引擎都不去 models.dev 取目录。
            ("LITEMIYU_CATALOG_UPDATE", std::ffi::OsStr::new("false")),
        ];
        // `SHELL` 钉住：不给的话 portable-pty 每起一个进程都调 `getpwuid` 查登录 shell（不是线程安全的；musl 上几条
        // 测试线程同时调会把堆写坏，测试程序 SIGSEGV/SIGBUS，2026-11-20 本机 12 遍崩 3 遍），还把宿主的登录 shell
        // 带进被测程序的环境。
        let fixed = [
            ("SHELL", std::ffi::OsStr::new("/bin/sh")),
            ("PATH", std::ffi::OsStr::new("/usr/bin:/bin")),
            ("TERM", std::ffi::OsStr::new("xterm-256color")),
            ("LANG", std::ffi::OsStr::new("zh_CN.UTF-8")),
        ];
        let usual = usual.iter().filter(|_| options.only_env.is_empty());
        for (key, value) in fixed.iter().chain(usual) {
            command.env(key, value);
        }
        // 要目录的、配置里写着从本机的假目录服务取的（`launch_with`）：许它去取（只会连本机）。
        if options.catalog && served_here(&data) {
            command.env("LITEMIYU_CATALOG_UPDATE", "true");
        }
        for (key, value) in &options.only_env {
            command.env(key, value);
        }
        for (key, value) in &options.env {
            command.env(key, value);
        }
        for (key, value) in &options.more_env {
            command.env(key, value);
        }
        if cfg!(target_os = "macos") {
            keep_off_the_clipboard(&mut command);
        }
        let child = pty.slave.spawn_command(command).expect("起得来");
        drop(pty.slave);
        let mut reader = pty.master.try_clone_reader().expect("读得了");
        let writer = Arc::new(Mutex::new(pty.master.take_writer().expect("写得了")));
        let (drawn_rows, drawn_cols) = options.drawn.unwrap_or((rows, cols));
        let screen = Arc::new(Mutex::new(vt100::Parser::new(drawn_rows, drawn_cols, 0)));
        let raw = Arc::new(Mutex::new(Vec::new()));
        let stamps = Arc::new(Mutex::new(Vec::new()));
        let (feed, kept, answerer) = (Arc::clone(&screen), Arc::clone(&raw), Arc::clone(&writer));
        let stamped = Arc::clone(&stamps);
        let hold = options.hold.clone();
        let palette: String = options
            .sixteen
            .iter()
            .flat_map(|colors| {
                colors
                    .iter()
                    .enumerate()
                    .map(|(n, spec)| format!("\x1b]4;{n};rgb:{spec}\x1b\\"))
            })
            .collect();
        let answer = options.answer.map(|(fg, bg)| {
            format!("{palette}\x1b]10;rgb:{fg}\x1b\\\x1b]11;rgb:{bg}\x07").into_bytes()
        });
        let keyboard = options.keyboard.map(|supported| {
            let flags: &[u8] = if supported { b"\x1b[?0u" } else { b"" };
            [flags, b"\x1b[?62;22c"].concat()
        });
        let da1 = options.da1;
        let attributes = options.attributes;
        let scheme = options.scheme.clone();
        std::thread::spawn(move || {
            let mut buffer = [0u8; 8192];
            let mut asked = false;
            let mut asked_keyboard = false;
            let mut da1_answered = 0;
            let mut schemes_answered = 0;
            let mut whole = Whole::default();
            loop {
                while hold
                    .as_ref()
                    .is_some_and(|hold| hold.load(std::sync::atomic::Ordering::SeqCst))
                {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                let n = match reader.read(&mut buffer) {
                    Ok(0) | Err(_) => {
                        feed.lock().expect("锁得上").process(&whole.rest());
                        return;
                    }
                    Ok(n) => n,
                };
                // 先记字节和时刻，再喂给屏幕：倒过来的话，测试看到屏幕上有了（`wait_for`）就去数帧（`frames_since`），
                // 那几个字节可能还没记进来，数出来一帧都没有（2026-11-19 CI 上 recent 那条红在这）。
                let mut kept = kept.lock().expect("锁得上");
                kept.extend_from_slice(&buffer[..n]);
                let read_at = (kept.len(), Instant::now());
                stamped.lock().expect("锁得上").push(read_at);
                // 屏幕只照画完的帧更新（`support/whole.rs`）：一帧中间的字节等到这一帧的结尾再一起交。
                let ready = whole.pass(&buffer[..n]);
                if !ready.is_empty() {
                    feed.lock().expect("锁得上").process(&ready);
                }
                // 问了底色（问句的最后一句）就回，只回一次；不回的终端什么都不做。跟着的 DA1 要回的（[`Options::attributes`]）
                // 回在颜色后面，同真的终端照问的先后答。
                if (answer.is_some() || attributes) && !asked && contains(&kept, b"\x1b]11;?") {
                    asked = true;
                    let mut writer = answerer.lock().expect("锁得上");
                    if let Some(answer) = answer.as_ref() {
                        writer.write_all(answer).expect("写得进伪终端");
                    }
                    if attributes {
                        writer.write_all(b"\x1b[?62;22c").expect("写得进伪终端");
                    }
                    writer.flush().expect("写得进伪终端");
                }
                // 配色会变的终端（[`Options::scheme`]）：每问一次颜色照那时放着的回一次，再回问句最后那一句 DA1。
                if let Some(scheme) = scheme.as_ref() {
                    let asked = kept.windows(6).filter(|w| *w == b"\x1b]11;?").count();
                    while schemes_answered < asked {
                        schemes_answered += 1;
                        let reply = scheme.lock().expect("锁得上").clone().unwrap_or_default();
                        let mut writer = answerer.lock().expect("锁得上");
                        writer.write_all(&reply).expect("写得进伪终端");
                        writer.write_all(b"\x1b[?62;22c").expect("写得进伪终端");
                        writer.flush().expect("写得进伪终端");
                    }
                }
                // 问终端是什么（DA1）的每一次都回（[`Options::da1`]）：问句可能断在两次读之间，照到现在一共问了几次数，没回够的补上。
                let asked_da1 = match da1 {
                    true => kept.windows(4).filter(|w| *w == b"\x1b[0c").count(),
                    false => 0,
                };
                while da1_answered < asked_da1 {
                    da1_answered += 1;
                    let mut writer = answerer.lock().expect("锁得上");
                    writer.write_all(b"\x1b[?62;22c").expect("写得进伪终端");
                    writer.flush().expect("写得进伪终端");
                }
                // 问了键盘协议（接着问 DA1）就回，只回一次。
                if let Some(keyboard) = keyboard.as_ref().filter(|_| !asked_keyboard)
                    && contains(&kept, b"\x1b[?u\x1b[c")
                {
                    asked_keyboard = true;
                    let mut writer = answerer.lock().expect("锁得上");
                    writer.write_all(keyboard).expect("写得进伪终端");
                    writer.flush().expect("写得进伪终端");
                }
            }
        });
        // 主控端留着（关了子进程那头就读不了了），到会话放掉时才关（`Session::_master`）。
        Session {
            _master: Mutex::new(pty.master),
            writer,
            screen,
            raw,
            stamps,
            child: Mutex::new(child),
            data,
            work,
            _scratch: scratch,
        }
    }
}

/// 终端回问颜色的话（[`Options::scheme`]）：16 色（有的话，在前）、字色、底色，`rgb:` 后面那一截。
pub fn color_reply(fg: &str, bg: &str, sixteen: Option<[&str; 16]>) -> Vec<u8> {
    let palette: String = sixteen
        .iter()
        .flat_map(|colors| {
            colors
                .iter()
                .enumerate()
                .map(|(n, spec)| format!("\x1b]4;{n};rgb:{spec}\x1b\\"))
        })
        .collect();
    format!("{palette}\x1b]10;rgb:{fg}\x1b\\\x1b]11;rgb:{bg}\x07").into_bytes()
}

/// 测试程序自己能开的文件数抬到至少 1024（Linux 默认的软上限）。每条测试留下伪终端的主控端（`spawn_in` 末尾特地留着）、
/// 假服务器的监听口，整套跑下来同时开着七百上下；macOS 的软上限默认只有 256，不抬的话跑到一半起不了伪终端、绑不上回环
/// （2026-11-27 帮手四十八在一台 M1 的 Mac 上量到整套跑时最多 695 个）。只抬软上限、不超过硬上限；Linux 上本来就是 1024
/// 以上的什么都不改。被测的程序继承这个上限。
fn enough_files() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        use rustix::process::{Resource, getrlimit, setrlimit};
        let mut limit = getrlimit(Resource::Nofile);
        let want = limit.maximum.map_or(1024, |hard| hard.min(1024));
        if limit.current.is_some_and(|soft| soft < want) {
            limit.current = Some(want);
            // 抬不上的照旧跑：开不了的那几条会照实报 Too many open files。
            let _ = setrlimit(Resource::Nofile, limit);
        }
    });
}

/// macOS 上不碰这台机器真的剪贴板：程序复制时除了 OSC 52 还另交 `pbcopy`（本机、不经 SSH 时），`Ctrl+V` 问 `pbpaste`、
/// `osascript`，都照 `PATH` 找，测试的 `PATH` 里有 `/usr/bin`。这里在 `PATH` 最前面放一个目录，里面假的 `pbcopy` 收下就扔
/// （复制的字测试照旧从 OSC 52 里解，`Session::copied`），假的 `pbpaste`、`osascript` 什么都不交、以 1 退出（同 Linux 上测试里
/// 没有桌面时读不到剪贴板）。自己放了假剪贴板的测试（`attach.rs`、`pointer.rs`）的目录排在系统目录前面，这个目录插在系统目录前面、它们后面，照旧用它们的。
/// 2026-11-27 帮手四十八在 Mac 上跑整套时发现原来会写真的剪贴板（`side_select.rs`、`rescue.rs` 复制过）。Linux 上不加。
fn keep_off_the_clipboard(command: &mut CommandBuilder) {
    use std::os::unix::fs::PermissionsExt;
    let guard = no_clipboard();
    std::fs::create_dir_all(&guard).expect("建得了");
    for (name, body) in [
        ("pbcopy", "#!/bin/sh\ncat >/dev/null\n"),
        ("pbpaste", "#!/bin/sh\nexit 1\n"),
        ("osascript", "#!/bin/sh\nexit 1\n"),
    ] {
        let file = guard.join(name);
        if !file.exists() {
            // 几条测试（同一个进程里的几条线程，也可能是几个测试程序）同时写：先写到各自的临时名字，再换上去。
            let part = guard.join(format!(
                "{name}.{}.{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            std::fs::write(&part, body).expect("写得进");
            std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755))
                .expect("改得了权限");
            std::fs::rename(&part, &file).expect("换得上");
        }
    }
    let path = command
        .get_env("PATH")
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    // 插在系统的目录前面：测试自己的假剪贴板目录排在它们前面的，照旧在前面。
    let mut parts: Vec<String> = path.split(':').map(str::to_string).collect();
    let at = parts
        .iter()
        .position(|p| p.starts_with("/usr/") || p.starts_with("/bin") || p.starts_with("/sbin"))
        .unwrap_or(0);
    parts.insert(at, guard.display().to_string());
    command.env("PATH", parts.join(":"));
}

/// [`keep_off_the_clipboard`] 放假剪贴板的目录。
fn no_clipboard() -> PathBuf {
    std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("pty-no-clipboard")
}

/// 测试的 `PATH`（`/usr/bin:/bin`）在被测程序跑的命令里 `env` 印出来以什么开头：Linux 上是 `PATH=/usr/bin`，macOS 上前面
/// 多了 [`keep_off_the_clipboard`] 插的那个目录。
pub fn path_seen_by_commands() -> String {
    match cfg!(target_os = "macos") {
        true => format!("PATH={}:/usr/bin", no_clipboard().display()),
        false => "PATH=/usr/bin".to_string(),
    }
}
