//! 文件工具碰文件的那一层（2026-11-27 帮手三十九，原来测 `read`、`write`、`edit`）：这几条在那一步以前的源码上都是红的（FIFO 那几条
//! 是卡住、等到点算红），期望的字照旧程序（litemiyu `basesystem/{read,write,edit}.rs`、`session/guard.rs`）写。CT-3b 删了这三件，
//! 读的那几处改经 `view`（同一份读法），只测写、改的几处跟着删了。
//!
//! FIFO、链接都只在测试自己的临时目录里造（[`crate::fs::tests::Scratch`]）。

use crate::mpsc;
use std::fs;
use std::path::Path;
use std::time::Duration;

use crate::fs::tests::Scratch;
use crate::tools::run;

/// 在另一条线程里跑一件工具，最多等 5 秒：卡住了的（原来读、写没人接的 FIFO）算红，不把整个测试卡死。
fn run_briefly(name: &'static str, args: String, cwd: &Path) -> (bool, String) {
    let (tx, rx) = mpsc::channel();
    let cwd = cwd.to_path_buf();
    std::thread::Builder::new()
        .spawn(move || {
            let done = run(name, &args, &cwd, &|| false);
            let _ = tx.send((done.ok, done.output));
        })
        .unwrap();
    rx.recv_timeout(Duration::from_secs(5))
        .unwrap_or_else(|_| panic!("{name} 5 秒还没回来（卡在打开上）"))
}

fn fifo(at: &Path) {
    let made = std::process::Command::new("mkfifo")
        .arg(at)
        .status()
        .unwrap();
    assert!(made.success());
}

#[test]
fn a_fifo_is_not_read() {
    let s = Scratch::new("tools-fifo");
    fifo(&s.0.join("in"));
    let (ok, output) = run_briefly("view", r#"{"file_path":"in"}"#.into(), &s.0);
    assert!(!ok);
    assert_eq!(output, "\"in\" is not a regular file or a directory.\n");
}

/// `~` 开头的是家目录（同旧程序 `fs::tilde`）：原来照字面在工作目录下建了一个叫 `~` 的目录。
#[test]
fn a_tilde_is_the_home_directory() {
    let s = Scratch::new("tools-tilde");
    let (work, home) = (s.0.join("work"), s.0.join("home"));
    fs::create_dir_all(&work).unwrap();
    fs::create_dir_all(&home).unwrap();
    let place = super::place_in(&work, Some(home.clone()), "~/notes.txt")
        .unwrap_or_else(|d| panic!("{}", d.output));
    assert_eq!(place.real, home.join("notes.txt"));
    assert_eq!(place.path, home.join("notes.txt"));
}

/// 自己的数据目录（OP-1，2026-12-17 项目主人：「可以碰啊，为什么不能碰。允许。」）：配置、会话记录、缓存（连自带技能写出来的
/// 那一处）、记忆（全局的、这个项目的、别的项目的）都照普通文件交回真实的位置，读、写一样（原来读、写都拒，预设关了记忆的连记忆
/// 也拒；记忆的开关在这一层不再有），经过链接进去的也一样；指向不存在处的链接照旧说不清在哪。
#[test]
fn the_own_data_reads_and_writes_like_any_file() {
    let s = Scratch::new("tools-own");
    let work = s.0.join("work");
    fs::create_dir_all(&work).unwrap();
    let paths = crate::setup::Paths::under(&s.0.join("data"));
    fs::create_dir_all(&paths.config).unwrap();
    fs::write(paths.config.join("secrets.toml"), "k = 1\n").unwrap();
    std::os::unix::fs::symlink(&paths.config, work.join("conf")).unwrap();
    let secrets = paths.config.join("secrets.toml");
    let (_, mine) = crate::project::memory_folder(&paths.data, &work);
    let (_, theirs) = crate::project::memory_folder(&paths.data, &s.0.join("别的项目😀"));
    let mut given: Vec<String> = vec!["conf/secrets.toml".into()];
    for at in [
        secrets.clone(),
        paths.data.join("sessions/x/log.jsonl"),
        paths.data.join("memory/偏好😀.md"),
        paths.data.join("memory"),
        mine.join("MEMORY.md"),
        theirs.join("MEMORY.md"),
        paths.cache.join("skills/skill-creator/SKILL.md"),
        paths.cache.join("models/models-dev.json"),
        paths.state.clone(),
    ] {
        given.push(at.to_string_lossy().into_owned());
    }
    for given in &given {
        let place = super::place_in(&work, None, given)
            .unwrap_or_else(|d| panic!("{given} 被拒了：{}", d.output));
        assert!(place.real.starts_with(&s.0), "{given}：{:?}", place.real);
    }
    let through = super::place_in(&work, None, "conf/secrets.toml")
        .unwrap_or_else(|d| panic!("{}", d.output));
    assert_eq!(through.real, secrets);
    std::os::unix::fs::symlink(s.0.join("nowhere"), work.join("dangling")).unwrap();
    let refused = super::place_in(&work, None, "dangling/x")
        .err()
        .expect("指向不存在处的链接说不清在哪");
    assert_eq!(
        refused.output,
        "Can't tell where \"dangling/x\" points: a link on the path points nowhere.\n"
    );
}

/// `apply_patch` 删链接时的那一处（[`super::link_place`]）：落在自己的数据目录里的链接照样删得了。
#[test]
fn a_link_inside_the_own_data_can_be_deleted() {
    let s = Scratch::new("tools-own-link");
    let work = s.0.join("work");
    fs::create_dir_all(&work).unwrap();
    let paths = crate::setup::Paths::under(&s.0.join("data"));
    fs::create_dir_all(&paths.config).unwrap();
    let link = paths.config.join("link😀");
    std::os::unix::fs::symlink("elsewhere", &link).unwrap();
    let at = super::link_place_in(&work, None, &link.to_string_lossy())
        .unwrap_or_else(|d| panic!("被拒了：{}", d.output));
    assert_eq!(at, Some(link));
}

/// 这个进程自己的环境变量（OP-1 起不再拦：原来 `/proc/self/environ` 这几种写法都拒，`shell` 里 `cat /proc/$PPID/environ` 本来就
/// 读得到，那一道不是安全边界）：照普通文件交回真实的位置。
#[cfg(target_os = "linux")]
#[test]
fn our_own_environment_is_a_file_like_any_other() {
    let s = Scratch::new("tools-environ");
    let work = s.0.join("工作区😀");
    fs::create_dir_all(&work).unwrap();
    std::os::unix::fs::symlink("/proc/self/environ", work.join("环境")).unwrap();
    for given in ["/proc/self/environ", "/proc/thread-self/environ", "环境"] {
        let place = super::place_in(&work, None, given)
            .unwrap_or_else(|d| panic!("{given} 被拒了：{}", d.output));
        assert!(place.real.ends_with("environ"), "{given}：{:?}", place.real);
    }
}
