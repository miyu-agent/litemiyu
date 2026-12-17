//! 提问的抽屉整条走通：模型调 `ask_user`，抽屉弹出来，按数字作答，答的交回会话、模型下一次请求里看得到。高危命令 2026-11-28
//! 起直接拒、不开抽屉；以前问人、现在不拦的照常跑。以前还有对方 agent 要的确认（写理由的那一条），2026-12-05 去掉了（RM-1）。

use crate::replies::{calls, says};
use crate::support::{Session, served};

/// 在 `dir` 里跑 git（测试自己的仓库：`dir` 在测试的临时目录里，那里放着挡住往上找的 `.git` 文件，`support.rs`）。
fn git(dir: &std::path::Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_CEILING_DIRECTORIES", dir.parent().expect("有上一级"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("有 git");
    assert!(status.success(), "git {args:?}");
}

#[test]
fn a_git_reset_runs_without_a_drawer() {
    // U-4（2026-12-06 项目主人：「我们拦的只需要是究极毁灭性的」）：`git reset --hard` 不再拦（原来这一条断言直接拒、改动还在、
    // 模型拿到拒的那一句）。在测试自己的仓库里改一个文件，模型要 `git reset --hard`：不开抽屉、照常跑，改动被丢掉。
    let run = r#"{"command":"cd repo && git reset --hard","description":"Reset"}"#;
    let server = served(vec![calls("shell", run), says(&["重置好了。"])]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    let repo = session.work().join("repo");
    std::fs::create_dir(&repo).expect("建得了");
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("a.txt"), "第一版\n").expect("写得进");
    git(&repo, &["add", "a.txt"]);
    git(&repo, &["commit", "-q", "-m", "one"]);
    std::fs::write(repo.join("a.txt"), "改过的\n").expect("写得进");
    let mark = session.mark();
    session.type_text("重置一下");
    session.press_enter();
    session.wait_for("重置好了。", "跑完以后模型接着说");
    assert!(
        !session
            .frames_since(mark)
            .iter()
            .any(|frame| frame.contains("允许本次")),
        "没开确认的抽屉"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("a.txt")).expect("读得了"),
        "第一版\n",
        "跑了：改动丢掉了"
    );
    let received = server.received();
    let second = String::from_utf8_lossy(&received[1]);
    assert!(
        !second.contains("Not run"),
        "模型拿到的是跑的结果：{second}"
    );
}

#[test]
fn a_command_that_used_to_ask_runs_without_a_drawer() {
    // 删的目标运行时才知道（命令替换）：2026-11-28 以前问人，现在照常跑。删的是工作目录里自己建的一个目录。
    let run = r#"{"command":"rm -rf \"$(printf junk)\" && echo gone","description":"Clean"}"#;
    let server = served(vec![calls("shell", run), says(&["删好了。"])]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    std::fs::create_dir(session.work().join("junk")).expect("建得了");
    let mark = session.mark();
    session.type_text("清掉");
    session.press_enter();
    session.wait_for("删好了。", "跑完了模型接着说");
    assert!(
        !session
            .frames_since(mark)
            .iter()
            .any(|frame| frame.contains("允许本次")),
        "没开确认的抽屉"
    );
    assert!(!session.work().join("junk").exists(), "跑了");
    let received = server.received();
    let second = String::from_utf8_lossy(&received[1]);
    assert!(
        second.contains("gone") && !second.contains("Not run"),
        "{second}"
    );
}
