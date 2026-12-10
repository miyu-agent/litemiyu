//! 放套接字的地方路径太长（SK-1，2026-12-07）：运行时目录、数据目录下的那一处地址都超过上限（Linux 107、macOS 103 字节）时，
//! 原来这个终端一声不出地「不留」，提示符等后台任务结束才回来；现在退到 `/tmp/litemiyu-<uid>/`（测试用 `LITEMIYU_TEST_TMP`
//! 换成自己的目录，不碰机器上真的那一处）照常留下来。`/tmp` 那一处也用不了（有人事先放了链接）的，明白说一句，每个终端只说
//! 一次。

use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

use super::real::{Kind, PROMPT, Real};
use super::stay::Runtime;
use crate::cli::{Home, processes_with, serve, stream, until};
use crate::replies::{calls, says};

/// 测试自己的「/tmp」：在真的 `/tmp` 下面、名字短（第三处的地址放得下）。放下时删。
struct ShortTmp(PathBuf);

impl ShortTmp {
    fn new(name: &str) -> ShortTmp {
        let dir = PathBuf::from("/tmp").join(format!("lmsk-{}-{name}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir(&dir).expect("建得了目录");
        ShortTmp(dir)
    }
}

impl Drop for ShortTmp {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// 一套前两处都太长的目录：运行时目录名字拖长，数据目录挪到一层很长的目录下面。
fn long_places(home: &mut Home, kind: Kind) -> Runtime {
    let runtime = Runtime::new(&format!("{}{}", &kind.name()[..1], "长".repeat(30)));
    // 配置写在数据目录里：整个挪过去。
    let deep = home.data.parent().expect("有上一层").join("d".repeat(90));
    std::fs::create_dir_all(&deep).expect("建得了目录");
    let data = deep.join("litemiyu");
    std::fs::rename(&home.data, &data).expect("挪得动");
    home.data = data;
    runtime
}

/// 一条后台命令（`marker` 是它本身）。
fn background(marker: &str) -> String {
    serde_json::json!({
        "command": format!("{marker}; true"),
        "description": "Wait",
        "run_in_background": true,
    })
    .to_string()
}

fn too_long_still_keeps_the_terminal(kind: Kind) {
    if !kind.here() {
        return;
    }
    let marker = match kind {
        Kind::Bash => "sleep 3217",
        Kind::Zsh => "sleep 3227",
        Kind::Fish => "sleep 3237",
    };
    let server = serve(vec![
        stream(calls("shell", &background(marker))),
        stream(says(&["放到后台了🙂"])),
    ]);
    let mut home = Home::new(Some(&server.base_url));
    let runtime = long_places(&mut home, kind);
    let tmp = ShortTmp::new(&kind.name()[..1]);
    let mut shell = Real::start_with(
        &home,
        &runtime,
        kind,
        "",
        &[("LITEMIYU_TEST_TMP", tmp.0.as_path())],
    );
    let from = shell.len();
    shell.typed("后台跑一下吧");
    shell.enter();
    until(
        "回答「放到后台了🙂」印出来、提示符当场回来（不等后台任务）",
        || {
            let after = shell.after(from);
            after
                .find("放到后台了🙂")
                .is_some_and(|at| after[at..].contains(PROMPT))
        },
    );
    let worker = format!("--shell-pid {} ", shell.pid);
    assert!(
        !processes_with(&worker).is_empty(),
        "{kind:?}：拿着会话的进程留着"
    );
    let uid = std::fs::metadata(&tmp.0).expect("在").uid();
    let folder = tmp.0.join(format!("litemiyu-{uid}"));
    let sockets: Vec<_> = std::fs::read_dir(&folder)
        .expect("第三处的目录建了")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        sockets
            .iter()
            .any(|name| name.starts_with("shellhook-") && name.len() == "shellhook-".len() + 16 + 5),
        "{kind:?}：套接字放在第三处，名字是固定长度的：{sockets:?}"
    );
    assert!(
        !shell.after(from).contains("LITEMIYU_HOME"),
        "{kind:?}：放得下的不提示：{:#?}",
        shell.screen()
    );
    for pid in processes_with(marker) {
        drop(
            std::process::Command::new("kill")
                .arg(pid.to_string())
                .stderr(std::process::Stdio::null())
                .status(),
        );
    }
    assert!(shell.alive(), "{kind:?}：shell 还在");
}

#[test]
fn bash_with_too_long_places_still_keeps_the_terminal() {
    too_long_still_keeps_the_terminal(Kind::Bash);
}

#[test]
fn zsh_with_too_long_places_still_keeps_the_terminal() {
    too_long_still_keeps_the_terminal(Kind::Zsh);
}

#[test]
fn fish_with_too_long_places_still_keeps_the_terminal() {
    too_long_still_keeps_the_terminal(Kind::Fish);
}

/// 三处都用不了（`/tmp` 那一处被人事先放了一个链接）：说一句为什么、后果、怎么办，每个终端只说一次；提示符照常回来。
#[test]
fn when_no_place_works_the_terminal_is_told_once() {
    let kind = Kind::Bash;
    if !kind.here() {
        return;
    }
    let server = serve(vec![
        stream(says(&["第一句的回答🙂"])),
        stream(says(&["第二句的回答🙂"])),
    ]);
    let mut home = Home::new(Some(&server.base_url));
    let runtime = long_places(&mut home, kind);
    let tmp = ShortTmp::new("t");
    let uid = std::fs::metadata(&tmp.0).expect("在").uid();
    let elsewhere = tmp.0.join("别处");
    std::fs::create_dir(&elsewhere).expect("建得了目录");
    std::os::unix::fs::symlink(&elsewhere, tmp.0.join(format!("litemiyu-{uid}"))).expect("链得了");
    let mut shell = Real::start_with(
        &home,
        &runtime,
        kind,
        "",
        &[("LITEMIYU_TEST_TMP", tmp.0.as_path())],
    );
    let from = shell.len();
    for (said, answer) in [("第一句", "第一句的回答🙂"), ("第二句", "第二句的回答🙂")]
    {
        let at = shell.len();
        shell.typed(said);
        shell.enter();
        until("回答印出来、提示符回来", || {
            let after = shell.after(at);
            after
                .find(answer)
                .is_some_and(|i| after[i..].contains(PROMPT))
        });
    }
    let all = shell.after(from);
    assert_eq!(
        all.matches("无法为这个终端保留会话进程").count(),
        1,
        "只说一次：{:#?}",
        shell.screen()
    );
    assert!(
        all.contains("是符号链接"),
        "说了为什么：{:#?}",
        shell.screen()
    );
    assert!(
        std::fs::read_dir(&elsewhere).expect("在").next().is_none(),
        "链接指着的目录里什么都没放"
    );
    assert!(shell.alive());
}
