//! Linux 环境的规格（AD-53）：读法、缓存、起法；起在假的 PRoot 上（一个把参数写进文件、`cd` 到 `-w` 那一处再 `exec` 后面的 shell
//! 的脚本）照真跑一遍：工作目录、环境、超时和停止整棵树、输出的截断、开着用不了时退回并说一句。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{FORCED, Mode, Spec, parse, read_at};

/// 测试用的目录（这个 crate 的规矩：放在 `target/lm2-test/` 下）。
fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/linux"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("建得了目录");
    dir
}

/// 假的 PRoot：参数一行一个写进 `$FAKE_LOG`（规格的 `env` 给的），`cd` 到 `-w` 后面那一处，`exec` 剩下的（shell 和它的参数）。
fn fake_proot(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("libproot.so");
    std::fs::write(
        &path,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$FAKE_LOG\"\nwhile [ $# -gt 0 ]; do\n  case $1 in\n    -w) cd \"$2\" || exit 9; shift 2; break ;;\n    *) shift ;;\n  esac\ndone\nexec \"$@\"\n",
    )
    .expect("写得进");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("改得了");
    path
}

fn spec_text(proot: &Path, log: &Path) -> String {
    format!(
        "on\nid\talpine\nname\tAlpine 3.25 中文😀 {{x}} `y`\nargv\t{}\t--kill-on-exit\t-r\t/root fs/=a==\nenv\tFAKE_LOG\t{}\nenv\tHOME\t/root\nenv\tPATH\t/usr/bin:/bin\nenv\tQUOTED\ta \"b\" 'c' =d\nwhat\tis\tthis\nshell\t/bin/sh\ninstall\tapk add\n",
        proot.display(),
        log.display()
    )
}

fn force(mode: Mode) {
    FORCED.with(|f| *f.borrow_mut() = Some(mode));
}

fn spec_of(dir: &Path) -> (Arc<Spec>, PathBuf) {
    let log = dir.join("args.txt");
    let text = spec_text(&fake_proot(dir), &log);
    let spec = parse(text.as_bytes(), "spec")
        .expect("读得懂")
        .expect("开着");
    (Arc::new(spec), log)
}

#[test]
fn a_full_spec_is_read_and_unknown_lines_are_skipped() {
    let dir = scratch("full");
    let (spec, log) = spec_of(&dir);
    assert_eq!(spec.id, "alpine");
    assert_eq!(
        spec.name, "Alpine 3.25 中文😀 x 'y'",
        "花括号去掉、反引号换掉"
    );
    assert_eq!(spec.argv[1..], ["--kill-on-exit", "-r", "/root fs/=a=="]);
    assert_eq!(spec.shell, "/bin/sh");
    assert_eq!(spec.install.as_deref(), Some("apk add"));
    assert_eq!(
        spec.env,
        [
            ("FAKE_LOG", log.display().to_string().as_str()),
            ("HOME", "/root"),
            ("PATH", "/usr/bin:/bin"),
            ("QUOTED", "a \"b\" 'c' =d")
        ]
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
    );
    assert_eq!(parse(b"off\nid\tx\n", "spec"), Ok(None));
}

#[test]
fn a_spec_that_is_not_understood_says_where() {
    let ok = "on\nid\ta\nname\tA\nargv\t/p\nshell\t/bin/sh\n";
    assert!(parse(ok.as_bytes(), "spec").expect("读得懂").is_some());
    let cases = [
        (
            "yes\n",
            "line 1 of spec is not understood (the first line must be on or off)",
        ),
        (
            "",
            "line 1 of spec is not understood (the first line must be on or off)",
        ),
        ("on\nid\ta\nname\tA\nargv\t/p\n", "spec has no shell line"),
        (
            "on\nname\tA\nargv\t/p\nshell\t/bin/sh\n",
            "spec has no id line",
        ),
        (
            "on\nid\ta\nargv\t/p\nshell\t/bin/sh\n",
            "spec has no name line",
        ),
        (
            "on\nid\ta\nname\tA\nshell\t/bin/sh\n",
            "spec has no argv line",
        ),
        (
            "on\nid\ta\nname\tA\nargv\tp\nshell\t/bin/sh\n",
            "line 4 of spec is not understood (the program is not an absolute path)",
        ),
        (
            "on\nid\ta\nname\tA\nargv\t/p\nshell\tsh\n",
            "the shell in spec is not an absolute path",
        ),
        (
            "on\nid\ta\r\n",
            "line 2 of spec is not understood (it has a carriage return or a NUL)",
        ),
        (
            "on\nid\ta\0\n",
            "line 2 of spec is not understood (it has a carriage return or a NUL)",
        ),
        (
            "on\nid\ta\nid\tb\n",
            "line 3 of spec is not understood (it appears twice)",
        ),
        (
            "on\nid\ta\tb\n",
            "line 2 of spec is not understood (it needs exactly one value)",
        ),
        (
            "on\nenv\tA=B\tc\n",
            "line 2 of spec is not understood (the name is empty or has =)",
        ),
        (
            "on\nenv\tA\n",
            "line 2 of spec is not understood (it needs a name and a value)",
        ),
        (
            "on\nargv\t/p\t\t-x\n",
            "line 2 of spec is not understood (an argument is empty)",
        ),
    ];
    for (text, why) in cases {
        assert_eq!(
            parse(text.as_bytes(), "spec"),
            Err(why.to_owned()),
            "{text:?}"
        );
    }
    assert_eq!(
        parse(b"on\nname\t\xff\n", "spec"),
        Err("spec is not UTF-8 text".to_owned())
    );
    let big = format!("on\n{}", "x".repeat(64 * 1024));
    assert_eq!(
        parse(big.as_bytes(), "spec"),
        Err("spec is larger than 64 KiB".to_owned())
    );
}

/// 文件改了下一次就照新的（换发行版、关开关不用重启）；没有文件照 Android；PRoot 不在、读不了的说清。
#[test]
fn the_spec_file_is_followed_as_it_changes() {
    let dir = scratch("changes");
    let file = dir.join("spec");
    let proot = fake_proot(&dir);
    assert_eq!(read_at(&file), Mode::Android, "没装");
    let on = format!(
        "on\nid\talpine\nname\tAlpine\nargv\t{}\nshell\t/bin/sh\n",
        proot.display()
    );
    std::fs::write(&file, &on).expect("写得进");
    let Mode::Linux(first) = read_at(&file) else {
        panic!("开着");
    };
    assert_eq!(first.name, "Alpine");
    let tmp = dir.join("spec.tmp");
    std::fs::write(&tmp, on.replace("Alpine", "Ubuntu 26.04 🐧")).expect("写得进");
    std::fs::rename(&tmp, &file).expect("改得了名");
    let Mode::Linux(second) = read_at(&file) else {
        panic!("开着");
    };
    assert_eq!(second.name, "Ubuntu 26.04 🐧", "换了发行版，下一次就照新的");
    std::fs::write(&file, "off\n").expect("写得进");
    assert_eq!(read_at(&file), Mode::Android, "关了");
    let gone = dir.join("不在 😀/libproot.so");
    std::fs::write(
        &file,
        on.replace(&proot.display().to_string(), &gone.display().to_string()),
    )
    .expect("写得进");
    assert_eq!(
        read_at(&file),
        Mode::Broken(format!("PRoot is not at {}", gone.display()))
    );
    std::fs::write(&file, "on\nbroken\n").expect("写得进");
    let Mode::Broken(why) = read_at(&file) else {
        panic!("读不懂");
    };
    assert!(why.contains("has no shell line"), "{why}");
    let Mode::Broken(why) = read_at(&dir) else {
        panic!("目录读不了");
    };
    assert!(
        why.starts_with("the file ") && why.contains("cannot be read"),
        "{why}"
    );
}

/// 经假的 PRoot 真跑：参数照规格接上 `-w <工作目录> /bin/sh -c <固定的一句>`；工作目录里有空格、引号、中文、表情照样进去；
/// 环境里只有规格的、核心另给的那几个，主程序的（`CARGO_*`）一个不带，命令看不到放它的变量，也没有 `LITEMIYU_LINUX_RUN`。
#[test]
fn a_command_runs_through_proot_with_only_the_spec_environment() {
    let dir = scratch("runs");
    let (spec, log) = spec_of(&dir);
    let cwd = dir.join("工作 '目录' \"😀\"");
    std::fs::create_dir_all(&cwd).expect("建得了");
    let cwd = cwd.canonicalize().expect("解得开");
    force(Mode::Linux(Arc::clone(&spec)));
    let ran = super::super::execute(
        "printf '%s|' \"$PWD\" \"$HOME\" \"$LITEMIYU_LINUX\" \"${LITEMIYU_LINUX_RUN-无}\" \"${LITEMIYU_COMMAND-无}\" \"$TERM\" \"$QUOTED\" 中文😀; env | cut -d= -f1 | sort | tr '\\n' ' '; exit 4",
        &cwd,
        Some(10_000),
        &|| false,
        None,
        None,
        crate::tools::Inner::default(),
    );
    let Ok(ran) = ran else { panic!("起不来") };
    assert_eq!(ran.status.and_then(|s| s.code()), Some(4));
    let out = ran.output.body();
    let (values, names) = out.split_at(out.rfind('|').expect("有分隔") + 1);
    assert_eq!(
        values,
        format!(
            "{}|/root|alpine|无|无|dumb|a \"b\" 'c' =d|中文😀|",
            cwd.display()
        )
    );
    assert!(!names.contains("CARGO"), "主程序的环境不带进去：{names}");
    for name in [
        "FAKE_LOG",
        "GIT_TERMINAL_PROMPT",
        "LITEMIYU_LINUX",
        "NO_COLOR",
        "PAGER",
        "PATH",
        "QUOTED",
    ] {
        assert!(names.split(' ').any(|n| n == name), "{name} 在：{names}");
    }
    let args = std::fs::read_to_string(&log).expect("假的 PRoot 记下了参数");
    let want = [
        "--kill-on-exit",
        "-r",
        "/root fs/=a==",
        "-w",
        &cwd.display().to_string(),
        "/bin/sh",
        "-c",
        super::super::program::RUN,
    ]
    .join("\n");
    assert_eq!(args, format!("{want}\n"));
}

/// 进程号 `pid` 还在不在（僵尸不算）。
fn alive(pid: &str) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        stat.rsplit_once(") ")
            .is_some_and(|(_, rest)| !rest.starts_with('Z'))
    })
}

/// 等 `pid` 没了（被杀以后收尸要一小会儿）。
fn gone(pid: &str) -> bool {
    let until = Instant::now() + Duration::from_secs(5);
    while alive(pid) {
        if Instant::now() > until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

/// 超时、停下：PRoot 带起来的整棵树（它起的 shell、shell 放到后台的 `sleep`）都杀干净。
#[test]
fn timeout_and_stop_kill_the_whole_tree_under_proot() {
    let dir = scratch("tree");
    let (spec, _) = spec_of(&dir);
    force(Mode::Linux(spec));
    let pids = dir.join("pids");
    let script = format!(
        "sleep 300 & echo $! > '{}'; sh -c 'sleep 300' & echo $! >> '{}'; wait",
        pids.display(),
        pids.display()
    );
    for stop_it in [false, true] {
        let _ = std::fs::remove_file(&pids);
        let started = Instant::now();
        let stop = move || stop_it && started.elapsed() > Duration::from_millis(600);
        let Ok(ran) = super::super::execute(
            &script,
            &dir,
            Some(800),
            &stop,
            None,
            None,
            crate::tools::Inner::default(),
        ) else {
            panic!("起不来")
        };
        assert_eq!((ran.timed_out, ran.stopped), (!stop_it, stop_it));
        let listed = std::fs::read_to_string(&pids).expect("记下了进程号");
        let listed: Vec<&str> = listed.split_whitespace().collect();
        assert_eq!(listed.len(), 2, "{listed:?}");
        for pid in listed {
            assert!(gone(pid), "{pid} 还在（停下：{stop_it}）");
        }
    }
}

/// 输出的截断同 Android 的 sh 里：只留开头和结尾，一共多少字节照实数。
#[test]
fn long_output_is_cut_the_same_way() {
    let dir = scratch("long");
    let (spec, _) = spec_of(&dir);
    let script = "i=0; while [ $i -lt 40000 ]; do echo \"第 $i 行 😀\"; i=$((i+1)); done";
    let Ok(plain) = super::super::execute(
        script,
        &dir,
        Some(60_000),
        &|| false,
        None,
        None,
        crate::tools::Inner::default(),
    ) else {
        panic!("起不来")
    };
    force(Mode::Linux(spec));
    let Ok(inside) = super::super::execute(
        script,
        &dir,
        Some(60_000),
        &|| false,
        None,
        None,
        crate::tools::Inner::default(),
    ) else {
        panic!("起不来")
    };
    assert!(inside.output.bytes > 2 * super::super::output::KEEP as u64);
    assert_eq!(inside.output.bytes, plain.output.bytes);
    assert_eq!(inside.output.body(), plain.output.body());
}

/// 开着但用不了：照旧在这台机器的 sh 里跑，输出最前面说一句原因；关着的、没装的什么都不加。
#[test]
fn a_broken_environment_falls_back_and_says_so() {
    let dir = scratch("broken");
    let args = r#"{"command":"echo 还在跑😀","description":"试一下"}"#;
    force(Mode::Broken("PRoot is not at /没有/libproot.so".to_owned()));
    let done = crate::tools::run("shell", args, &dir, &|| false);
    assert!(done.ok, "{}", done.output);
    assert_eq!(
        done.output,
        "Note: the Linux environment is switched on but cannot be used (PRoot is not at /没有/libproot.so), so this command ran in Android's own sh.\n还在跑😀\n"
    );
    force(Mode::Android);
    let done = crate::tools::run("shell", args, &dir, &|| false);
    assert_eq!(done.output, "还在跑😀\n");
}

/// 系统提示那一句、工具说明里的 shell 名字照这时在哪跑。
#[test]
fn the_prompt_names_the_distribution_shell_and_installer() {
    let dir = scratch("prompt");
    let (spec, _) = spec_of(&dir);
    let line = crate::prompt::android_line(&Mode::Linux(Arc::clone(&spec)));
    assert!(line.starts_with("This is Android, but the `shell` tool runs commands inside a Linux environment, Alpine 3.25 中文😀 x 'y', through PRoot: the shell is sh, commands run as root, and software can be installed with `apk add <package>`."), "{line}");
    let mut bare = (*spec).clone();
    bare.install = None;
    bare.shell = "/usr/bin/bash".into();
    let mode = Mode::Linux(Arc::new(bare));
    assert!(crate::prompt::android_line(&mode).contains("the shell is bash, commands run as root, and software can be installed with the distribution's package manager."));
    assert_eq!(super::shell_name(&mode), "bash");
    for other in [Mode::Android, Mode::Broken("x".into())] {
        assert!(
            crate::prompt::android_line(&other)
                .starts_with("This is Android: the `shell` tool runs the system `sh`")
        );
        assert_eq!(
            super::shell_name(&other),
            super::super::program::this().name()
        );
    }
}

/// 这一轮的模型、思考强度、会话日志的目录照样交给命令（`told`），在规格的环境之后、放命令的那一个之前设上。
#[test]
fn the_turn_variables_are_told_inside_too() {
    let dir = scratch("told");
    let (spec, _) = spec_of(&dir);
    let told = [("LITEMIYU_MODEL", "假/模型😀".to_owned())];
    let c = super::command(&spec, "true", &dir, &told);
    let envs: Vec<(String, Option<String>)> = c
        .get_envs()
        .map(|(k, v)| {
            let v = v.map(|v| v.to_string_lossy().into_owned());
            (k.to_string_lossy().into_owned(), v)
        })
        .collect();
    let has = |k: &str, v: &str| envs.iter().any(|(a, b)| a == k && b.as_deref() == Some(v));
    assert!(has("LITEMIYU_MODEL", "假/模型😀"), "{envs:?}");
    assert!(has("LITEMIYU_LINUX", "alpine"));
    assert!(has("TERM", "dumb"), "核心给的盖过规格里的");
    assert!(has("LITEMIYU_COMMAND", "true"));
    assert!(!envs.iter().any(|(k, _)| k == "LITEMIYU_LINUX_RUN"));
}
