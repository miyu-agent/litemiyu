//! `litemiyu ask` 第二趟补的：`--file` 把路径接在话后面（同全屏 `Ctrl+V` 收的文件块）、编辑那一块
//! 印 `-`/`+`。`litemiyu compact` 那条随子命令删了（LM-3），带要求压缩挪到伪终端 `commands.rs` 查。

use crate::cli::{Home, Input, serve, stream};
use crate::replies::{calls, runs, says};

#[test]
fn file_paths_follow_the_message_and_missing_files_are_refused() {
    let server = serve(vec![stream(says(&["看了"])), stream(says(&["题"]))]);
    let home = Home::new(Some(&server.base_url));
    std::fs::write(home.work.join("a b.txt"), "x").expect("写得进");
    std::fs::write(home.work.join("c.txt"), "y").expect("写得进");
    let out = home.run(
        &["ask", "--file", "a b.txt", "--file", "c.txt", "看看这两个"],
        Input::Null,
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    let talk = server.talks().pop().expect("说了");
    let work = home.work.display().to_string();
    let wanted = format!("看看这两个 '{work}/a b.txt' {work}/c.txt");
    let wanted = serde_json::to_string(&wanted).expect("能写成 JSON");
    assert!(talk.contains(wanted.trim_matches('"')), "{talk}");

    let out = home.run(&["ask", "--file", "nope.txt", "看看"], Input::Null);
    assert_eq!(out.code, Some(1), "{out:?}");
    assert!(
        out.stderr.contains("文件不存在：nope.txt"),
        "{}",
        out.stderr
    );
    assert_eq!(server.talks().len(), 1, "不在的不开会话、不发");
}

/// CT-3a 删掉的那一条照 `apply_patch` 补回来（CT-5）：shell 里经命令改的文件照原来的编辑印「← 编辑 路径」，下面每一处删掉的
/// `-`、加上的 `+`，两处之间 `…`（补丁里的上下文行分开两处，不印）；印在那一条命令后面。
#[test]
fn an_edit_prints_the_removed_and_added_lines() {
    let patch = "*** Begin Patch\n*** Update File: notes.txt\n-一\n+甲\n+乙\n 二\n-三\n+丙\n*** End Patch\n";
    let server = serve(vec![
        stream(runs(
            "apply_patch",
            &serde_json::json!({ "patch": patch }).to_string(),
        )),
        stream(says(&["改好了"])),
        stream(says(&["题"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    std::fs::write(home.work.join("notes.txt"), "一\n二\n三\n").expect("写得进");
    let out = home.run(&["ask", "改一下"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(out.stdout.trim_end(), "改好了");
    assert!(
        out.stderr.contains("← 编辑 notes.txt\n")
            && out.stderr.contains("-一\n+甲\n+乙\n…\n-三\n+丙\n"),
        "{}",
        out.stderr
    );
    let command = out.stderr.find("tool apply_patch").expect("印了命令");
    let edit = out.stderr.find("← 编辑 notes.txt").expect("印了编辑");
    assert!(command < edit, "编辑印在命令后面：{}", out.stderr);
    let notes = std::fs::read_to_string(home.work.join("notes.txt")).expect("在");
    assert_eq!(notes, "甲\n乙\n二\n丙\n");
}

/// 一个补丁新建、删掉、改名：每个文件一步，标题后面写怎么动的（同全屏界面）；新建的整份是加上的。中文、表情结尾。
#[test]
fn a_patch_prints_new_deleted_and_renamed_files() {
    let patch = "*** Begin Patch\n*** Add File: 新.txt\n+第一行\n+结尾😀\n*** Delete File: gone.txt\n\
*** Update File: b.txt\n*** Move to: b2.txt\n-old\n+new\n*** End Patch\n";
    let server = serve(vec![
        stream(runs(
            "apply_patch",
            &serde_json::json!({ "patch": patch }).to_string(),
        )),
        stream(says(&["改好了"])),
        stream(says(&["题"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    std::fs::write(home.work.join("gone.txt"), "x\n").expect("写得进");
    std::fs::write(home.work.join("b.txt"), "old\n").expect("写得进");
    let out = home.run(&["ask", "改一下"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    for want in [
        "← 编辑 新.txt · 新文件\n+第一行\n+结尾😀\n",
        "← 编辑 gone.txt · 已删除\n",
        "← 编辑 b2.txt · 从 b.txt 改名\n-old\n+new\n",
    ] {
        assert!(out.stderr.contains(want), "有「{want}」：{}", out.stderr);
    }
    assert!(!home.work.join("gone.txt").exists() && home.work.join("b2.txt").exists());
}

#[test]
fn command_output_on_stderr_keeps_its_line_breaks() {
    // 命令输出印在标准错误上：几行之间是换行，不是 `�`（原来整段一起换掉控制字符，换行也换了；发行版也是这样，2026-11-26 改）。
    // 行里的控制字符照旧换成 `�`；标准输出上的回答、发给模型的结果不变。
    let server = serve(vec![
        stream(calls(
            "shell",
            r#"{"command":"printf 'a\\n\\033b\\nc\\n'","description":"Print"}"#,
        )),
        stream(says(&["印完了"])),
        stream(says(&["题"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let out = home.run(&["ask", "印三行"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(out.stdout, "印完了\n");
    assert!(
        out.stderr.contains("\na\n\u{fffd}b\nc\n"),
        "{:?}",
        out.stderr
    );
    let talks = server.talks();
    assert!(talks[1].contains(r"a\n\u001bb\nc\n"), "{}", talks[1]);
}
