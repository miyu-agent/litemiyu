//! 伪终端的测试零件：本机的假模型服务器（跑在自己的线程里），伪终端里的 litemiyu 和它的屏幕（照 vt100 解）。
//!
//! 从 litemiyu `02f0b081` 的 `tests/pty/support.rs` 拆来（那一份 669 行，超过 500 行）：起程序在 `support/start.rs`，看屏幕、
//! 按键在 `support/look.rs`，数据目录的路径在 `support/paths.rs`。屏幕只照画完的帧更新
//! （认同步输出的开头和结尾，2026-11-27 帮手四十六）在 `support/whole.rs`。

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lm2_testkit::{Piece, Received, Reply, Server};

mod answers;
pub mod base64;
mod frames;
mod look;
pub mod made;
pub mod paths;
pub mod process;
mod redrawn;
#[cfg(target_os = "linux")]
pub mod stacks;
pub mod start;
mod whole;
pub use answers::{Stream, served_by, served_by_streams};
pub use look::contains;
pub use start::{color_reply, path_seen_by_commands};

/// 等一样东西最多多久。
const WAIT: Duration = Duration::from_secs(30);
/// 伪终端多大：同量尺（`bench/pty_run.py`）。
/// 收尾行（做完的、被打断的）打头的符号（`layout.json` 的 `done_icon`：Miyu 以前「工作区」那一级的图标）。
pub const DONE: &str = "\u{25a3}";

const COLS: u16 = 160;
const ROWS: u16 = 45;

/// 跑着的假服务器：地址，和收到的请求体。
pub struct Served {
    /// `http://127.0.0.1:<端口>/v1`。
    pub base_url: String,
    server: Server,
}

impl Served {
    /// 收到的请求体，照先后。
    pub fn received(&self) -> Vec<Vec<u8>> {
        self.requests().into_iter().map(|r| r.body).collect()
    }

    /// 收到的请求（连同请求头），照先后。
    pub fn requests(&self) -> Vec<Received> {
        self.server.received()
    }
}

/// 起假服务器（它自己的线程里），照先后一个请求回一份 `bodies`（SSE 的流）。列模型的 GET（开配置页、`/model` 时界面在后台拉，
/// 配置 五）不占剧本，回一份空的列表（`{"data":[]}`），照样记进收到的请求。
pub fn served(bodies: Vec<String>) -> Served {
    served_listing(r#"{"data":[]}"#, bodies)
}

/// 同 [`served`]，列模型的 GET 一律回 `models`（JSON）。
pub fn served_listing(models: &str, bodies: Vec<String>) -> Served {
    let models = Reply::error(200, &[("Content-Type", "application/json")], models);
    let replies = bodies
        .into_iter()
        .map(|body| Reply::stream(vec![Piece::Bytes(body.into_bytes())]))
        .collect();
    // `lm2-testkit` 的服务器在自己的线程里一直跑到测试进程退出（旧的要另起一条线程跑 tokio）。
    let server = Server::start_listing(replies, models);
    Served {
        base_url: server.base_url.clone(),
        server,
    }
}

/// 同 [`served`]，回的是现成的 `replies`（报错的、流的都行；2026-11-27 帮手四十三）。
pub fn served_replies(replies: Vec<Reply>) -> Served {
    let models = Reply::error(
        200,
        &[("Content-Type", "application/json")],
        r#"{"data":[]}"#,
    );
    let server = Server::start_listing(replies, models);
    Served {
        base_url: server.base_url.clone(),
        server,
    }
}

/// 一个临时目录，用完删掉。放在 `CARGO_TARGET_TMPDIR`（`target/tmp`）下，不放系统的临时目录。
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        // 同一个测试程序里的几个测试并着跑：各用各的号，不共用一个目录。
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "litemiyu-pty-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("建得了临时目录");
        // 这一套目录在 `target/` 下面，也就是在这个仓库里面（旧的在系统的临时目录里，没有这个问题）：测试里让模型跑的
        // `git push --force`（`drawer.rs`；以前还有人放行的 `approval_wait.rs`，RM-1 删了）不许认到外面这个真的仓库。同 `cli.rs` 的 `Home::new`：放一个
        // 指向不存在的地方的 `.git` 文件，git 找到它就停下、报不是仓库，不再往上找。
        std::fs::write(dir.join(".git"), "gitdir: /nonexistent/litemiyu-tests\n").expect("写得进");
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // 删不掉的（被占着）留给下一次 `cargo clean`。
        if std::fs::remove_dir_all(&self.0).is_err() {}
    }
}

/// 起 litemiyu 时另外要的。
#[derive(Default)]
pub struct Options {
    /// 多设的环境变量（`COLORTERM` 这些）。
    pub env: Vec<(&'static str, &'static str)>,
    /// 终端照这两个颜色回问颜色的话（OSC 10、11）：字色、底色，`rgb:` 后面那一截；`None` 的不回。
    pub answer: Option<(&'static str, &'static str)>,
    /// 终端照这 16 个颜色回调色板（OSC 4，`rgb:` 后面那一截），跟着字色底色一起回（在它们前面，照问的先后）；`None` 的不回。
    pub sixteen: Option<[&'static str; 16]>,
    /// 起来以前在状态目录里放好的颜色记录（`theme/record.rs` 的那一行）。
    pub record: Option<&'static str>,
    /// 问颜色的那一句（问底色以后跟着 DA1，`ESC [ c`）答 DA1（TH-1）：答了颜色的跟在颜色后面，没答颜色的只答它（不答颜色、
    /// 只答 DA1 的终端）。`false` 的照旧什么都不回，同原来的伪终端。
    pub attributes: bool,
    /// 问认不认 kitty 键盘协议（`ESC [ ? u` 接 DA1）时怎么回：`Some(true)` 回认得（标志位 0）再回 DA1，`Some(false)` 只回 DA1
    /// （不认得），`None` 不回。
    pub keyboard: Option<bool>,
    /// 起来以前在状态目录里放好的输入历史（`input/saved.rs` 的几行）。
    pub history: Option<&'static str>,
    /// 伪终端多宽；`None` 照量尺的 160 列。
    pub cols: Option<u16>,
    /// 伪终端多高；`None` 照 45 行。
    pub rows: Option<u16>,
    /// 画面照几行几列读（`None` 照伪终端的大小）：伪终端报 0×0 时（串口控制台）照程序退到的大小读。
    pub drawn: Option<(u16, u16)>,
    /// 起来以前在家目录里造一个假的 Miyu 数据根（`.miyu`）：配置、密钥的字。
    pub miyu: Option<(String, String)>,
    /// 只设这几个环境变量（另加 `PATH`、`TERM`、`LANG`），不设 `LITEMIYU_HOME`、`HOME`、测试的 key：应急模式往坏里测用
    /// （`rescue.rs`）。空的照常设。
    pub only_env: Vec<(String, std::ffi::OsString)>,
    /// 再多设的环境变量，值是测试当场定的（假 herdr 的路径这些，`herdr.rs`）；排在最后，同名的照它。
    pub more_env: Vec<(String, std::ffi::OsString)>,
    /// 起这个程序（`None` 的照 `LITEMIYU_PTY_BIN`、这一次编的）：演程序文件被换掉（`/export` 审计 #068）。
    pub program: Option<PathBuf>,
    /// 起来以前在缓存目录里放好一份取到过的模型目录（真目录裁出来的那一份，`support/models-dev-trimmed.json`，照配置走取到以后
    /// 的那一段写，`start.rs` 的 `seed_catalog`）：LM-9 起程序不带目录，要照目录列供应商的测试放它。别的测试一律不去取目录
    /// （`LITEMIYU_CATALOG_UPDATE=false`）；放了的另起一个本机的假目录服务、配置里写它的地址，要列没配的一家的模型时照样能取。
    pub catalog: bool,
    /// 标准输入接什么（2026-11-27 帮手三十九，`stdin_redirected.rs`）：`None` 的接伪终端（平常）；有的是一段 `/bin/sh -c` 的脚本，
    /// 程序是 `$0`、命令行是 `"$@"`，脚本最后照它自己的重定向 `exec "$0" "$@" …` 换成 litemiyu（进程号不变）。脚本在 `work` 里跑，
    /// `..` 是这一次的临时目录。
    pub stdin: Option<&'static str>,
    /// 伪终端报的一格多大（像素，宽、高；2026-11-28 帮手九十）：`None` 的报 0（不报像素），程序不开像素坐标（`pixel_mouse.rs`）。
    pub cell_pixels: Option<(u16, u16)>,
    /// 每次看到问终端是什么（DA1，`ESC [ 0 c`）都照一个普通的终端回（2026-11-28 帮手八十二）：fish 4 起来时问、等回话才往下走，
    /// 跑真的 fish 的测试（`shellhook_edit.rs`）要它。
    pub da1: bool,
    /// 终端每一次被问颜色（问到底色那一句）都照这里现在放着的回话回（[`color_reply`]；`None` 的不回颜色），再回 DA1：
    /// 演一个配色会变的终端（`recolor.rs`），测试中途换掉里面的回话。
    pub scheme: Option<Arc<Mutex<Option<Vec<u8>>>>>,
    /// 置上的时候读屏的线程先不读伪终端（2026-11-28 帮手九十，`terminal_end.rs`）：演一个读得慢的终端，程序那头写不进去。
    pub hold: Option<Arc<std::sync::atomic::AtomicBool>>,
}

/// 伪终端里跑着的 litemiyu。
pub struct Session {
    writer: Arc<Mutex<Box<dyn std::io::Write + Send>>>,
    screen: Arc<Mutex<vt100::Parser>>,
    /// 程序写出来的原样字节，照先后。
    raw: Arc<Mutex<Vec<u8>>>,
    /// 每读到一截时 `raw` 有多长、什么时候读到的（逐帧计时，`support/frames.rs`）。
    stamps: Arc<Mutex<Vec<(usize, Instant)>>>,
    child: Mutex<Box<dyn portable_pty::Child + Send + Sync>>,
    /// 伪终端的主控端：活到这个会话放掉（`Drop` 先杀子进程，再关它；关了以后读屏的线程读到结尾、自己退出）。原来是
    /// `mem::forget` 掉的，每条测试留一个描述符（2026-11-27 帮手四十八）。
    _master: Mutex<Box<dyn portable_pty::MasterPty + Send>>,
    /// 数据目录（`LITEMIYU_HOME`）：配置界面的测试看写进去的配置、密钥。
    data: PathBuf,
    /// 工作目录。
    work: PathBuf,
    _scratch: Option<Scratch>,
}

impl Drop for Session {
    fn drop(&mut self) {
        let mut child = self.child.lock().expect("锁得上");
        // 已经退了的杀不了：没有要收拾的；杀了的收尸。
        if child.kill().is_ok() && child.wait().is_err() {
            eprintln!("伪终端里的 litemiyu 收不了尸");
        }
    }
}
