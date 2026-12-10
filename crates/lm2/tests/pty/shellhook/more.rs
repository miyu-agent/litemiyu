//! shell 集成：`doctor`、选择框开着时关终端、清旧记录、几个选择框、改终端大小（旧文件第 1329～1642 行）。

use std::time::Duration;

use portable_pty::{CommandBuilder, PtySize, native_pty_system};

use super::slash::two_models;
use super::stay::Runtime;
use super::{Said, nothing, say, say_probed, say_with, slow, terminal};
use crate::cli::{Home, Input, processes_with, serve, stream, until, wait_child_in_pty};
use crate::replies::says;

#[test]
fn doctor_checks_each_thing_and_fails_when_something_is_wrong() {
    let runtime = Runtime::new("doctor");
    let doctor = |home: &Home| {
        let mut command = home.command(&["shellhook", "doctor", "--shell", "zsh"]);
        command.env("XDG_RUNTIME_DIR", &runtime.0);
        crate::cli::run(&mut command, Input::Null)
    };

    // 没装、没配模型：各说一句怎么办，退出码 1；查得了的照样一条条列。
    let home = Home::new(None);
    let out = doctor(&home);
    assert_eq!(out.code, Some(1), "{out:?}");
    for listed in [
        "fish：未安装",
        "bash：未安装",
        "zsh：未安装",
        "后台命令和循环的回报：可用",
        "终端的颜色：还没有记录",
    ] {
        assert!(out.stdout.contains(listed), "{listed}：{out:?}");
    }
    assert!(!out.stdout.contains("模型：已配置"), "{out:?}");
    for told in [
        "当前使用的 zsh 没有安装 shell 集成",
        "litemiyu shellhook install --shell zsh",
        "没有可用的模型",
    ] {
        assert!(out.stderr.contains(told), "{told}：{out:?}");
    }

    // 配了模型、装了：都对，退出码 0，没有报错的字。
    let server = serve(vec![]);
    let home = Home::new(Some(&server.base_url));
    let installed = home.run(&["shellhook", "install", "--shell", "zsh"], Input::Null);
    assert_eq!(installed.code, Some(0), "{installed:?}");
    let out = doctor(&home);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.contains("zsh：已安装"), "{out:?}");
    assert!(out.stdout.contains("模型：已配置"), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    assert!(server.talks().is_empty(), "检查不发请求");

    // 不写 `--shell`、认不出是哪种 shell（测试进程的上一层不是 shell）：不查「当前这一种」，别的照查。
    let out = {
        let mut command = home.command(&["shellhook", "doctor"]);
        command.env("XDG_RUNTIME_DIR", &runtime.0);
        crate::cli::run(&mut command, Input::Null)
    };
    assert_eq!(out.code, Some(0), "{out:?}");
}

#[test]
fn shellhook_remove_is_another_spelling_of_uninstall() {
    // `shellhook remove` 和 `shellhook uninstall` 是同一条命令（项目主人 2026-12-02 定）：说的话、退出码、启动文件的结果都一样。
    let server = serve(vec![]);
    let outcome = |verb: &str| {
        let home = Home::new(Some(&server.base_url));
        let zshrc = home.home.join(".zshrc");
        std::fs::write(&zshrc, "# 自己的设置 😀\nexport EDITOR=vi\n").expect("写得进");
        let installed = home.run(&["shellhook", "install", "--shell", "zsh"], Input::Null);
        assert_eq!(installed.code, Some(0), "{installed:?}");
        let with_hook = std::fs::read_to_string(&zshrc).expect("读得到");
        assert!(with_hook.contains("litemiyu shellhook"), "{with_hook}");
        let out = home.run(&["shellhook", verb, "--shell", "zsh"], Input::Null);
        let left = std::fs::read_to_string(&zshrc).expect("读得到");
        // 说的话里带着沙箱的路径，每一份沙箱不一样：换掉再比。
        let said = out.stdout.replace(&home.home.display().to_string(), "<家>");
        (out.code, said, out.stderr.is_empty(), left)
    };
    let uninstalled = outcome("uninstall");
    let removed = outcome("remove");
    assert_eq!(removed.0, Some(0), "{removed:?}");
    assert!(
        !removed.3.contains("litemiyu shellhook"),
        "那一段移除了：{}",
        removed.3
    );
    assert!(
        removed.3.contains("# 自己的设置 😀"),
        "别的行原样留着：{}",
        removed.3
    );
    assert_eq!(removed, uninstalled, "两个写法结果一样");
    // 帮助页里写着这个写法；认不得的照旧报错。
    let home = Home::new(Some(&server.base_url));
    let help = home.run(&["shellhook", "--help"], Input::Null);
    assert!(help.stdout.contains("remove"), "{help:?}");
    let wrong = home.run(&["shellhook", "erase"], Input::Null);
    assert_ne!(wrong.code, Some(0), "{wrong:?}");
}

#[test]
fn closing_the_terminal_while_a_picker_is_open_ends_the_session_process() {
    // 选择框开着（在等按键）的时候终端窗口关了：拿着会话的进程收场退出。2026-11-23 实测到它卡住不退：终端挂断以后读它
    // 每次都当场读到 0 个字节，读按键的线程在 crossterm 的循环里一直转、占满一个核，主线程收尾时叫它停，等不到回音。
    let server = serve(vec![]);
    let home = Home::new(None);
    home.write_config(&two_models(&server.base_url));
    let runtime = Runtime::new("hangup");
    let token = terminal("hangup");
    let pty = native_pty_system()
        .openpty(PtySize {
            rows: 30,
            cols: 100,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("开得了伪终端");
    let script = format!(
        "printf '%s' /model | \"$PROGRAM\" shellhook say --shell bash --shell-pid $$ --terminal {token}"
    );
    let mut command = CommandBuilder::new("/bin/sh");
    command.args(["-c", &script]);
    command.env_clear();
    command.cwd(&home.work);
    for (key, value) in [
        ("SHELL", "/bin/sh"),
        ("PATH", "/usr/bin:/bin"),
        ("LANG", "zh_CN.UTF-8"),
        ("TERM", "xterm-256color"),
        ("LITEMIYU_TEST_KEY", "sk-test"),
        ("LITEMIYU_CATALOG_UPDATE", "false"),
        ("PROGRAM", env!("CARGO_BIN_EXE_litemiyu")),
    ] {
        command.env(key, value);
    }
    command.env("LITEMIYU_HOME", &home.data);
    command.env("HOME", &home.home);
    command.env("XDG_RUNTIME_DIR", &runtime.0);
    let child = pty.slave.spawn_command(command).expect("起得来");
    drop(pty.slave);
    // 不读它印的（选择框那几行远装不满伪终端的缓冲）：这样关掉主端就是整个终端关了，没有别的线程还拿着它。
    let worker = format!("shellhook worker --shell-pid {} --terminal {token}", {
        child.process_id().expect("有进程号")
    });
    until("拿着会话的进程起来了", || {
        !processes_with(&worker).is_empty()
    });
    // 等它画出选择框、睡在等按键上。
    std::thread::sleep(Duration::from_millis(1500));
    assert!(!processes_with(&worker).is_empty(), "选择框开着，它在等");
    drop(pty.master);
    until("终端关了，拿着会话的进程退出", || {
        processes_with(&worker).is_empty()
    });
    wait_child_in_pty(child);
}

#[test]
fn what_dead_shells_left_behind_is_swept_and_what_live_ones_have_is_kept() {
    // shell 退出了的终端留下的记录、套接字文件（拿着会话的进程崩了、被强行结束时来不及删），下一次说话时顺手清掉；
    // 还开着的 shell 的不碰，运行时目录里别的程序的文件也不碰。
    let server = serve(vec![stream(says(&["答了"]))]);
    let home = Home::new(Some(&server.base_url));
    let runtime = Runtime::new("sweep");
    // 一个已经退出的进程的号、一个还在的（测试进程自己）。
    let mut finished = std::process::Command::new("true").spawn().expect("起得来");
    let dead = finished.id();
    finished.wait().expect("等得到");
    let live = std::process::id();
    let records = crate::support::paths::Paths::under(&home.data)
        .state
        .join("shellhook");
    std::fs::create_dir_all(&records).expect("建得了目录");
    let record = |pid: u32| records.join(format!("{pid}-777"));
    let socket = |pid: u32| runtime.0.join(format!("litemiyu-shellhook-{pid}-777.sock"));
    let other = runtime.0.join("someone-else.sock");
    for path in [
        record(dead),
        record(live),
        socket(dead),
        socket(live),
        other.clone(),
    ] {
        std::fs::write(path, "").expect("写得进");
    }
    let runtime_dir = runtime.0.to_string_lossy().into_owned();
    let said = say_with(
        &home,
        &home.work,
        (30, 100),
        ("说一句", &terminal("sweep"), None),
        (&[], &[("XDG_RUNTIME_DIR", &runtime_dir)]),
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert!(!record(dead).exists(), "退出了的 shell 的记录清掉了");
    assert!(!socket(dead).exists(), "退出了的 shell 的套接字文件清掉了");
    assert!(record(live).exists(), "还在的 shell 的记录不碰");
    assert!(socket(live).exists(), "还在的 shell 的套接字文件不碰");
    assert!(other.exists(), "别的程序的文件不碰");
}

#[test]
fn the_sessions_picker_switches_this_terminal_to_the_picked_session() {
    // `/sessions` 在提示符下面弹出会话列表；选了另一个会话，这个终端接着说的话就在它里面。
    let server = serve(vec![
        stream(says(&["甲的回答"])),
        stream(says(&["乙的回答"])),
        stream(says(&["第三句的回答"])),
    ]);
    let home = Home::new(None);
    home.write_config(&two_models(&server.base_url));
    let (one, two) = (terminal("pick-a"), terminal("pick-b"));
    let said = say(&home, &home.work, ("甲的话", &one, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let said = say(&home, &home.work, ("乙的话", &two, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let said = say(
        &home,
        &home.work,
        ("/sessions", &two, None),
        &[],
        |keys, shown| {
            until("框开了，两个会话都在", || {
                let shown = shown();
                shown.contains('╰') && shown.contains("甲的话") && shown.contains("乙的话")
            });
            // 选中的是这个终端自己的会话：往下一个是另一个终端的，回车切过去。
            keys.write_all(b"\x1b[B\r").expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let lines = said.lines(120);
    assert!(
        !lines.iter().any(|line| line.contains('╭')),
        "选完以后框不留在屏幕上：{lines:#?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("已切换会话：") && line.contains("甲的话")),
        "留一行结果：{lines:#?}"
    );
    let said = say(&home, &home.work, ("第三句", &two, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let talks = server.talks();
    assert_eq!(talks.len(), 3);
    assert!(
        talks[2].contains("甲的回答") && !talks[2].contains("乙的回答"),
        "第三句在选中的那个会话里：{}",
        talks[2]
    );
    assert_eq!(home.sessions().len(), 2, "没有另开会话");
}

#[test]
fn the_effort_and_preset_pickers_work_in_the_shell() {
    let server = serve(vec![stream(says(&["答了"]))]);
    let home = Home::new(None);
    home.write_config(&two_models(&server.base_url));
    let token = terminal("pick-c");
    let said = say(&home, &home.work, ("说一句", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    // 在 `/preset`、`/effort` 的框里按 `keys`（框画出来以后），交回说完的样子。
    let pick = |command: &str, pressed: &'static [u8]| {
        say(
            &home,
            &home.work,
            (command, &token, None),
            &[],
            move |keys, shown| {
                until("框开了，里面的东西到齐了", || {
                    let shown = shown();
                    shown.contains('╰')
                        && (shown.contains("全部功能") || shown.contains("没有可选"))
                });
                keys.write_all(pressed).expect("敲得进");
                keys.flush().expect("敲得进");
            },
        )
    };
    let clean = |said: &Said, what: &str| {
        assert_eq!(said.code, Some(0), "{what}：{:?}", said.shown);
        let lines = said.lines(120);
        assert!(
            !lines.iter().any(|line| line.contains('╭')),
            "{what}：框不留在屏幕上：{lines:#?}"
        );
        lines
    };

    // `/effort`：这个模型没有可选的思考程度，框里说明；`Esc` 关掉。
    let said = pick("/effort", b"\x1b");
    assert!(
        said.shown.contains("没有可选的思考程度"),
        "{:?}",
        said.shown
    );
    clean(&said, "/effort");

    // `/preset`：`e`（编辑）、`a`（新建）在全屏里开配置界面，shell 里没有那个界面：关框、说明去哪里做。2026-11-23 实测到
    // 原来照全屏办：配置界面在看不见的地方开着，屏幕上什么都不变，接着按的键都进了它。空格（看详情）也是开配置界面里只看的
    // 那个窗（2026-11-30 帮手一百零五续：原来照全屏办，同样卡住），同样关框、说明去哪里看。
    for (pressed, told) in [
        (b"a" as &'static [u8], "编辑和新建预设要在配置界面里进行"),
        (b"\x1b[Be", "编辑和新建预设要在配置界面里进行"),
        (b"\x1b[B ", "查看预设的详情要在配置界面里进行"),
    ] {
        let said = pick("/preset", pressed);
        let lines = clean(&said, "/preset 里按编辑、新建、看详情");
        // 框下边的提示只写 shell 里办得了的键（坑 C6）。
        assert!(
            said.shown.contains("d 删除")
                && !said.shown.contains("e 编辑")
                && !said.shown.contains("a 新建")
                && !said.shown.contains("空格 详情"),
            "{:?}",
            said.shown
        );
        assert!(
            lines
                .iter()
                .any(|line| line.contains(told) && line.contains("/config")),
            "说明去哪里做：{lines:#?}"
        );
    }

    // `/preset` 里 `s`：这个会话说过话，当场换到选中的预设（2026-11-30；原来是用它开新会话），留一行结果。
    let said = pick("/preset", b"\x1b[Bs");
    let lines = clean(&said, "/preset 里按 s");
    assert!(
        lines
            .iter()
            .any(|line| line.contains("已切换") && line.contains("无功能")),
        "{lines:#?}"
    );
    assert_eq!(server.talks().len(), 1, "这几条命令都不发请求");
}

#[test]
fn resizing_the_terminal_in_the_middle_of_an_answer_keeps_it_going() {
    // 回答到一半拖窗口（变窄、变矮，再变宽）：照新的宽度接着画，不崩、回答印得全。排好的行数跟着宽度变，已经印进滚动
    // 历史的行数是照原来的宽度数的；0 列 0 行的终端崩过一次（`a_terminal_that_reports_no_size_still_gets_the_answer`），
    // 这里看大小在中途变的时候。
    let long =
        "这是一段比较长的话，用来在窄的终端里折成好几行，看看改了大小以后还画不画得对。".repeat(3);
    let first = format!("前半截。{long}\n\n第二段在这里。{long}\n\n");
    let server = serve(vec![slow(&first, "后半截到了。")]);
    let home = Home::new(Some(&server.base_url));
    let said = say_probed(
        &home,
        &home.work,
        (30, 100),
        ("说慢一点", &terminal("resize"), None),
        (&[], &[]),
        b"",
        |_keys, shown, resize, _| {
            until("前半截印出来了", || shown().contains("第二段在这里"));
            resize(12, 40);
            std::thread::sleep(Duration::from_millis(300));
            resize(8, 20);
            std::thread::sleep(Duration::from_millis(300));
            resize(30, 120);
        },
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert!(said.shown.contains("后半截到了"), "{:?}", said.shown);
    assert!(said.shown.contains('▣'), "收尾那一行印了：{:?}", said.shown);
    assert_eq!(server.talks().len(), 1);
}
