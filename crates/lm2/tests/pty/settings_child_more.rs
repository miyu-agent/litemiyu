//! 设置页子进程（CF-1）拆开以后要保住的几样：开外部编辑器时编辑器拿到的终端模式同 shell 的（D4）；对话进程被 `kill -9` 了，子进程
//! 关上时自己把终端还原（D5）；配置写不进去时关上以后说清没存上（D3）；加一家、马上关上，它的模型列表照样在后台拉完（D1）。
//!
//! 程序由一段 `/bin/sh` 起（同 `editor_modes.rs`）：起程序以前、程序退出以后各用 `stty -g` 记一份伪终端的模式。

use std::path::PathBuf;
use std::time::{Duration, Instant};

use lm2_testkit::{Piece, Reply, Server};

use crate::settings_child::{children, close, open, script};
use crate::support::{Options, Session, served};

const DOWN: &[u8] = b"\x1b[B";
const ESC: &[u8] = b"\x1b";

/// 起程序的那一段 `sh`：程序退出以后等 `../go` 出现才记退出以后的模式（D5：对话进程没了，子进程还拿着终端）。
const WRAP: &str = "stty -g > ../modes-before; \"$0\" \"$@\"; echo $? > ../exit-code; \
                    while [ ! -e ../go ]; do sleep 0.1; done; stty -g > ../modes-after; exec sleep 60";

/// 临时目录里 `name` 写完了（末尾有换行）的内容。
fn written(session: &Session, name: &str) -> String {
    let file: PathBuf = session.work().join("..").join(name);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(text) = std::fs::read_to_string(&file)
            && text.ends_with('\n')
        {
            return text.trim().to_string();
        }
        assert!(
            Instant::now() < deadline,
            "没写下 {name}：\n{}",
            session.screen()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `stty -g` 的一份去掉 `PENDIN`（macOS 的 `lflag` 里 `0x20000000`）：从原始模式切回行编辑时内核自己设上它（「有没读的输入，下次读时
/// 重打一遍」），不是程序设的；Linux 的 `stty -g` 是另一种写法，原样交回。
fn without_pendin(modes: &str) -> String {
    modes
        .split(':')
        .map(|part| match part.strip_prefix("lflag=") {
            Some(hex) => match u64::from_str_radix(hex, 16) {
                Ok(bits) => format!("lflag={:x}", bits & !0x2000_0000),
                Err(_) => part.to_string(),
            },
            None => part.to_string(),
        })
        .collect::<Vec<_>>()
        .join(":")
}

/// 回到主菜单（一下一下按 `Esc`：挨着到的两个 `Esc` 会被认成 `Alt+Esc`）。
fn back_to_menu(session: &Session) {
    for _ in 0..5 {
        let screen = session.screen();
        if screen.contains("Enter 进入") && !screen.contains("◉") {
            return;
        }
        session.press(ESC);
        std::thread::sleep(Duration::from_millis(400));
    }
    session.wait_for("Enter 进入", "回到主菜单");
}

/// 照 `options`（另加 [`WRAP`]）起一个窗口，等到输入框；交回窗口、程序本身的进程号。
fn wrapped(base_url: &str, mut options: Options) -> (Session, u32) {
    options.stdin = Some(WRAP);
    let session = Session::launch_with(Some(&crate::cli::config(base_url)), &[], &[], &options);
    session.wait_for("❯", "输入框");
    let sh = session.pid().expect("窗口有进程号");
    let pid = crate::support::process::table()
        .into_iter()
        .find(|(_, parent, line)| *parent == sh && line.contains("litemiyu"))
        .map(|(pid, _, _)| pid)
        .expect("找得到 sh 起的程序");
    (session, pid)
}

#[test]
fn the_editor_opened_from_the_settings_gets_the_terminal_as_the_shell_had_it() {
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "settings-child-{}-editor-modes",
        std::process::id()
    ));
    let editor = script(
        "editor",
        &format!(
            "#!/bin/sh\nstty -g > '{}.tmp' && mv '{}.tmp' '{}'\necho 改过 >> \"$1\"\n",
            out.display(),
            out.display(),
            out.display()
        ),
    );
    let server = served(Vec::new());
    let options = Options {
        more_env: vec![("VISUAL".into(), editor.clone().into_os_string())],
        ..Options::default()
    };
    let (session, _) = wrapped(&server.base_url, options);
    open(&session);
    // 第四页「提示词」，进去第一行就是 AI 提示词：回车开写几行字的窗，`Ctrl+G` 交给外部编辑器。
    for _ in 0..3 {
        session.press(DOWN);
    }
    session.press_enter();
    session.wait_for("◉ 提示词", "提示词页");
    session.press_enter();
    std::thread::sleep(Duration::from_millis(500));
    session.press(b"\x07");
    let deadline = Instant::now() + Duration::from_secs(20);
    while !out.exists() {
        assert!(
            Instant::now() < deadline,
            "编辑器没起来：\n{}",
            session.screen()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    session.wait_for("改过", "编辑器写的字放回了窗里");
    let seen = std::fs::read_to_string(&out).expect("记下了");
    assert_eq!(
        without_pendin(seen.trim()),
        without_pendin(&written(&session, "modes-before")),
        "编辑器拿到的终端模式同起来以前 shell 的"
    );
    drop(std::fs::remove_file(out));
    drop(std::fs::remove_file(editor));
}

#[test]
fn a_child_left_alone_restores_the_terminal_when_it_closes() {
    let server = served(Vec::new());
    let (session, pid) = wrapped(&server.base_url, Options::default());
    open(&session);
    let child = children(&session);
    assert_eq!(child.len(), 1, "开着时有子进程：{child:?}");
    let status = std::process::Command::new("kill")
        .args(["-9", &pid.to_string()])
        .status()
        .expect("有 kill");
    assert!(status.success());
    assert_eq!(written(&session, "exit-code"), "137", "对话进程被杀了");
    let mark = session.raw().len();
    session.press(ESC);
    let gone = Instant::now() + Duration::from_secs(20);
    while !crate::support::process::still_running(&child).is_empty() {
        assert!(Instant::now() < gone, "子进程没退出");
        std::thread::sleep(Duration::from_millis(50));
    }
    let after = session.raw()[mark..].to_vec();
    assert!(
        crate::support::contains(&after, b"\x1b[?1049l"),
        "子进程离开了备用屏"
    );
    std::fs::write(session.work().join("../go"), "").expect("写得进");
    assert_eq!(
        written(&session, "modes-after"),
        written(&session, "modes-before"),
        "终端模式还回起来以前的样子"
    );
}

/// 放下时把目录改回可写。
struct Writable(PathBuf);

impl Drop for Writable {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        drop(std::fs::set_permissions(
            &self.0,
            std::fs::Permissions::from_mode(0o700),
        ));
    }
}

#[test]
fn closing_with_a_config_that_cannot_be_written_says_it_was_not_saved() {
    use std::os::unix::fs::PermissionsExt;
    let server = served(Vec::new());
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    let dir = crate::support::paths::Paths::under(session.data()).config;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).expect("改得了权限");
    // 断言失败也改回可写（不然临时目录删不掉）。
    let _writable = Writable(dir.clone());
    open(&session);
    session.press_enter();
    session.wait_for("◉ 通用", "通用页");
    for _ in 0..40 {
        if session
            .screen()
            .lines()
            .any(|l| l.contains("┃ 自动折叠时间线"))
        {
            break;
        }
        session.press(DOWN);
        std::thread::sleep(Duration::from_millis(100));
    }
    session.press_enter();
    // 写不进去：开着时状态行当场说（关上时还没写完的，交回对话进程说「配置保存失败」，同改前关上以后的说法）。
    session.wait_until("说了没存上", |s| {
        let screen = s.screen();
        screen.contains("保存失败") || screen.contains("配置保存失败")
    });
    back_to_menu(&session);
    close(&session);
    assert!(children(&session).is_empty(), "子进程退出了");
}

#[test]
fn a_provider_added_right_before_closing_still_gets_its_model_list() {
    // 列模型的那一下慢慢回：加完马上关上，子进程不等它；对话进程照 `/model` 那一路在后台接着拉，`/model` 里列得出来。
    // （以前这里从 Miyu 导入一家，MV-2 去掉导入以后换成「自定义…」手加一家：存完同样排一次后台列模型。）
    let listing = Reply {
        status: 200,
        headers: vec![("Content-Type".to_string(), "application/json".to_string())],
        body: vec![
            Piece::HoldHead(Duration::from_millis(6000)),
            Piece::Bytes(br#"{"data":[{"id":"listed-late"}]}"#.to_vec()),
        ],
    };
    let relay = Server::start_listing(Vec::new(), listing);
    let fake = served(Vec::new());
    let session = Session::start_with(&fake.base_url, &[], &Options::default());
    session.wait_for("❯", "输入框");
    open(&session);
    session.press(DOWN);
    session.press(DOWN);
    session.press_enter();
    session.wait_for("◉ 供应商和模型", "供应商和模型");
    session.type_text("a");
    session.wait_for("自定义…", "目录窗最后一行");
    for _ in 0..60 {
        session.press(DOWN);
    }
    session.press_enter();
    session.wait_for("小写字母开头，字母、数字、-、_", "自定义的编辑窗");
    // ID、显示名称、地址：填 ID，往下两格填地址，`s` 存。
    session.press_enter();
    session.type_text("relay");
    session.press_enter();
    session.type_text("jj");
    session.press_enter();
    session.paste(&relay.base_url);
    session.press_enter();
    session.wait_for(&relay.base_url, "填好的地址");
    session.type_text("s");
    session.wait_for("┃ relay", "存完选中新加的一家");
    back_to_menu(&session);
    close(&session);
    let stored = crate::support::paths::Paths::under(session.data())
        .model_cache()
        .join("providers/relay.json");
    assert!(!stored.exists(), "关上的时候它的列表还没拉完（子进程不等）");
    session.type_text("/model");
    session.press_enter();
    session.wait_until("列出了后台拉到的模型", |s| {
        if s.screen().contains("listed-late") {
            return true;
        }
        // 框开着时拉到的不一定当场多出来：关了再开一次。
        s.press(ESC);
        std::thread::sleep(Duration::from_millis(300));
        s.type_text("/model");
        s.press_enter();
        std::thread::sleep(Duration::from_millis(300));
        false
    });
    assert!(stored.exists(), "对话进程在后台拉完、存下了");
}
