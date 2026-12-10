//! 人用 `!` 跑的命令（U-1、U-2，2026-12-06 项目主人：「！运行命令应该有一块持续刷新的输出预览」「!运行命令有120s超时，这不合理」）：
//! 跑着的时候命令下面跟着刷新最近的输出（洗过：回车覆盖的只留最后一段、颜色转义去掉，中文和表情照常）；跑完以后照原来的样子；
//! 按两下 `Esc` 中断。命令等工作目录里的 `go` 文件（数着最多等 60 秒，测试中途失败也自己退出，不写 GNU 的 `timeout`）。
//! 不设时限的那一条要真跑过两分钟，平常不跑（`#[ignore]`），交之前在改前、改后各跑一遍。

use crate::replies::says;
use crate::support::{Session, served};

/// 先印几行（带颜色转义、回车覆盖的进度、没有换行的结尾），再等 `go`，最后印一行「完了」。印出来的字算出来才有（`$((…))`、
/// `printf` 的 `%s`），命令行里没有，屏幕上认得出是输出。
const WAITING: &str = "echo 第$((1+1))行😀; printf '\\033[31m%s\\033[0m\\n' 红色的字; printf '进度%s\\r进度%s' 11 22; i=0; until [ -e go ] || [ $i -ge 600 ]; do sleep 0.1; i=$((i+1)); done; echo 完$((7*6))了";

/// 输入框里打 `!` 和命令、回车。
fn run(session: &Session, command: &str) {
    session.wait_for("❯", "输入框");
    session.type_text("!");
    session.wait_for("输入要运行的命令", "跑命令的模式");
    session.type_text(command);
    session.press_enter();
}

#[test]
fn a_running_bang_shows_its_latest_output_and_then_the_result() {
    let server = served(vec![says(&["看到了。"])]);
    let session = Session::start(&server.base_url, &[]);
    run(&session, WAITING);
    session.wait_for(
        "进度22",
        "跑着的时候最近的输出跟着刷新（没有换行的那一截也画）",
    );
    let screen = session.screen();
    assert!(screen.contains("运行中"), "还在跑：\n{screen}");
    assert!(screen.contains("第2行😀"), "中文和表情照常：\n{screen}");
    assert!(screen.contains("红色的字"), "{screen}");
    let red = screen
        .lines()
        .find(|l| l.contains("红色的字") && !l.contains("printf"))
        .expect("输出里那一行");
    assert!(!red.contains("[31m"), "颜色转义去掉：{red}");
    assert!(
        !screen.contains("进度11"),
        "回车覆盖的只留最后一段：\n{screen}"
    );
    session.shot("bang-live");
    std::fs::write(session.work().join("go"), "").expect("写得进");
    let screen = session.wait_for("退出码 0", "跑完了那一行");
    assert!(
        screen.contains("完42了"),
        "跑完以后照原来的样子画整段输出：\n{screen}"
    );
    assert_eq!(
        screen.matches("第2行😀").count(),
        1,
        "跑着时的那几行换成了跑完的样子，不叠着：\n{screen}"
    );
    assert!(!screen.contains("运行中"), "{screen}");
    session.wait_for("看到了。", "模型看了结果接着说");
}

#[test]
fn a_running_bang_stops_on_two_escs() {
    let server = served(vec![says(&["看到了。"])]);
    let session = Session::start(&server.base_url, &[]);
    run(&session, WAITING);
    session.wait_for("进度22", "跑起来了");
    session.press(b"\x1b");
    session.wait_for("再按一次 Esc", "第一下只提示");
    session.press(b"\x1b");
    session.wait_for("已中断", "第二下中断了命令");
}

/// U-1：跑过两分钟也不被掐掉（原来 120 秒整组杀掉，写「超时（120s）」）。真跑 125 秒，平常不跑。
#[test]
#[ignore]
fn a_bang_runs_past_two_minutes() {
    let server = served(vec![says(&["看到了。"])]);
    let session = Session::start(&server.base_url, &[]);
    run(&session, "sleep 125; echo 两分钟以后😀");
    std::thread::sleep(std::time::Duration::from_secs(122));
    assert!(session.screen().contains("运行中"), "过了 120 秒还在跑");
    std::thread::sleep(std::time::Duration::from_secs(6));
    let screen = session.wait_for("退出码 0", "跑完了");
    assert!(screen.contains("两分钟以后😀"), "{screen}");
    assert!(!screen.contains("超时"), "{screen}");
}
