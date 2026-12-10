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
fn a_question_opens_the_drawer_and_the_answer_reaches_the_model() {
    let asked = r#"{"questions":[{"question":"用哪种颜色？","header":"颜色","options":[{"label":"紫色"},{"label":"绿色"}]}]}"#;
    let server = served(vec![calls("ask_user", asked), says(&["好，用紫色。"])]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("挑个颜色");
    session.press_enter();
    let screen = session.wait_for("用哪种颜色？", "提问的抽屉");
    assert!(screen.contains("1. 紫色"), "选项列在抽屉里：\n{screen}");
    session.type_text("1");
    session.wait_for("好，用紫色。", "答了以后模型接着说");
    let received = server.received();
    let second = String::from_utf8_lossy(&received[1]);
    assert!(second.contains("紫色"), "答的交回给模型：{second}");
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

#[test]
fn a_multiple_question_is_handed_in_from_the_submit_row_after_writing_other() {
    // 2026-11-25 项目主人：在「其他」上回车写完、空格勾别的，回车又进了编辑；加一行「确定」，挪过去回车交。
    let asked = r#"{"questions":[{"question":"要哪几样？","multiSelect":true,"options":[{"label":"甲"},{"label":"乙"},{"label":"丙"}]}]}"#;
    let server = served(vec![calls("ask_user", asked), says(&["好，甲和丁。"])]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("挑几样");
    session.press_enter();
    session.wait_for("确定", "能多选的抽屉最后一行「确定」");
    session.type_text("4");
    session.type_text("丁");
    session.wait_for("丁", "写进「其他」");
    session.press_enter();
    session.wait_for("[✓] 丁", "写完勾上「其他」");
    session.type_text("1");
    session.wait_for("[✓] 甲", "勾上甲");
    for _ in 0..4 {
        session.press(b"\x1b[B");
    }
    session.wait_for("› 确定", "光标挪到「确定」");
    session.press_enter();
    session.wait_for("好，甲和丁。", "交了以后模型接着说");
    let received = server.received();
    let second = String::from_utf8_lossy(&received[1]);
    assert!(
        second.contains('甲') && second.contains('丁'),
        "勾的和写的都交回给模型：{second}"
    );
}

#[test]
fn other_is_written_on_two_lines_edited_in_the_middle_and_reaches_the_model_as_written() {
    // 2026-11-27 项目主人：「其他」写字时光标挪不了、换行看不出来。现在和输入框同一个编辑器。
    let asked = r#"{"questions":[{"question":"用哪种颜色？","header":"颜色","options":[{"label":"紫色"},{"label":"绿色"}]}]}"#;
    let server = served(vec![calls("ask_user", asked), says(&["好，照你写的。"])]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("挑个颜色");
    session.press_enter();
    session.wait_for("用哪种颜色？", "提问的抽屉");
    session.type_text("3");
    session.wait_for("Enter 保存", "进了「其他」的编辑");
    session.type_text("第一行");
    session.wait_for("第一行", "字写进去");
    // Alt+Enter 换行（报不出 Shift+Enter 的终端也行）。
    session.press(b"\x1b\r");
    session.type_text("第二行");
    let screen = session.wait_for("第二行", "第二行写进去");
    assert!(
        !screen.contains('↵'),
        "换行另起一行，不画成回车记号：\n{screen}"
    );
    // 回到第一行中间，把「一」改成「1」。
    session.press(b"\x1b[A");
    session.press(b"\x1b[D");
    session.press(b"\x7f");
    session.wait_for("第行", "删掉了光标前面那个字");
    session.type_text("1");
    session.wait_for("第1行", "插在光标处");
    session.press_enter();
    session.wait_for("好，照你写的。", "答了以后模型接着说");
    let received = server.received();
    let second = String::from_utf8_lossy(&received[1]);
    assert!(
        second.contains("第1行\\n第二行"),
        "改过的两行照原样交回给模型：{second}"
    );
}

#[test]
fn an_option_with_a_preview_shows_it_while_the_option_is_chosen() {
    // 旧版照工具说明（`preview`：选中那一项时照等宽字画）画在选项旁边；新主干原来读参数时不读它，抽屉里没有。
    let asked = r#"{"questions":[{"question":"用哪种布局？","options":[{"label":"网格","preview":"+--+--+\n|  |  |\n+--+--+"},{"label":"列表","preview":"- one\n- two"}]}]}"#;
    let server = served(vec![calls("ask_user", asked), says(&["好，用列表。"])]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("挑个布局");
    session.press_enter();
    let screen = session.wait_for("+--+--+", "选中的那一项的预览");
    assert!(
        screen.contains("预览"),
        "预览上面暗色写「预览」：\n{screen}"
    );
    assert!(!screen.contains("- two"), "没选中的不画：\n{screen}");
    session.press(b"\x1b[B");
    let screen = session.wait_for("- two", "换到第二项，预览跟着换");
    assert!(!screen.contains("+--+--+"), "{screen}");
    session.press_enter();
    session.wait_for("好，用列表。", "答了以后模型接着说");
    let received = server.received();
    let second = String::from_utf8_lossy(&received[1]);
    assert!(second.contains("列表"), "答的交回给模型：{second}");
}
