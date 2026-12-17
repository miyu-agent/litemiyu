//! 在 shell 里 `cd` 了以后经命令改的文件（CT-9d）：内层调用的记录带着调用时的目录，时间线、侧边栏「文件修改」、`/files` 那一页
//! 照它写路径（会话的工作目录下面的写相对的），撤回那一轮时去掉的也是那个文件；重开会话照日志画得一样。

use crate::replies::{calls, says};
use crate::support::{Options, Session, served_by};

/// 侧边栏从第几列起（160 列宽、侧边栏 38 列）。
const SIDE: u16 = 160 - 38;

/// 先在子目录（中文、带空格）里放一份 CRLF 的 `旧.txt`，`cd` 进去再改：新建 `笔记.txt`、改 `旧.txt`、往上一层新建 `上一层.txt`。
/// 会话的工作目录里也有一份 `旧.txt`（内容不同），指错了的话差异、侧边栏都会落到它头上。
const CD_PATCH: &str = concat!(
    "mkdir -p 'sub/中文 目录' && printf '一\\r\\n二😀\\r\\n' > 'sub/中文 目录/旧.txt' && cd 'sub/中文 目录' && ",
    "\"$LITEMIYU_BIN\" tool apply_patch <<'EOF'\n",
    "*** Begin Patch\n",
    "*** Add File: 笔记.txt\n",
    "+你好😀\n",
    "*** Update File: 旧.txt\n",
    "@@\n",
    " 一\n",
    "-二😀\n",
    "+贰😀\n",
    "*** Add File: ../上一层.txt\n",
    "+上😀\n",
    "*** End Patch\n",
    "EOF",
);

fn answer(body: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let messages = v["messages"].as_array().cloned().unwrap_or_default();
    let tool = messages.last().is_some_and(|m| m["role"] == "tool");
    match tool {
        false => calls(
            "shell",
            &serde_json::json!({"command": CD_PATCH, "description": "Patch"}).to_string(),
        ),
        true => says(&["改好了。"]),
    }
}

fn config(url: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\n\n[models]\nchat = \"fake/m1\"\n\n[tui]\ntimeline_fold = false\n"
    )
}

/// 正文那一栏（侧边栏左边）。
fn body(session: &Session) -> String {
    session.columns(0, SIDE)
}

/// 侧边栏。
fn side(session: &Session) -> String {
    session.columns(SIDE, 38)
}

/// 时间线里三个文件的标题、侧边栏里三个文件的行都照子目录写。
fn placed(session: &Session) -> bool {
    let body = body(session);
    let side = side(session);
    body.contains("编辑 · sub/中文 目录/笔记.txt · 新文件")
        && body.contains("编辑 · sub/中文 目录/旧.txt · +1 -1")
        && body.contains("编辑 · sub/上一层.txt · 新文件")
        && side.contains("笔记.txt sub/中文 目录/")
        && side.contains("旧.txt sub/中文 目录/")
        && side.contains("上一层.txt sub/")
}

#[test]
fn a_patch_after_cd_points_at_the_files_in_that_directory() {
    let options = Options {
        rows: Some(60),
        ..Options::default()
    };
    let session = Session::launch_with(
        Some(&config(&served_by(answer))),
        &[("旧.txt", "顶上的\n")],
        &[],
        &options,
    );
    session.wait_for("❯", "输入框");
    session.type_text("到子目录改文件");
    session.press_enter();
    session.wait_done("改好了。", "改完");
    let work = session.work();
    assert_eq!(
        std::fs::read(work.join("sub/中文 目录/旧.txt")).expect("在"),
        "一\r\n贰😀\r\n".as_bytes(),
        "改的是子目录里的那一份"
    );
    assert_eq!(
        std::fs::read_to_string(work.join("旧.txt")).expect("在"),
        "顶上的\n"
    );
    session.wait_until("时间线、侧边栏照子目录写路径", placed);
    let screen = body(&session);
    assert!(
        !screen.contains("编辑 · 旧.txt") && !screen.contains("编辑 · 笔记.txt"),
        "不照会话目录写：\n{screen}"
    );
    session.shot("inner-cwd-live");
    // `/files`：选中的头一个文件照子目录写，差异是补丁里的那一份。
    session.type_text("/files");
    session.press_enter();
    let page = session.wait_for("sub/中文 目录/笔记.txt  +1 -0", "开了那一页");
    assert!(page.contains("+ 你好😀"), "{page}");
    session.press(b"j");
    let page = session.wait_for("sub/中文 目录/旧.txt  +1 -1", "换到旧.txt");
    assert!(
        page.contains("- 二😀") && page.contains("+ 贰😀") && !page.contains("顶上的"),
        "{page}"
    );
    session.press(b"q");
    session.wait_for("❯", "回到会话");
    session.type_text("/exit");
    session.wait_for("/exit", "打的字");
    session.press_enter();
    assert!(session.wait_exit(), "退出码 0");
    // 重开：照日志里记的目录画得一样。
    let again = session.another_with(&["-c"], &options);
    again.wait_for("改好了。", "补发了");
    again.wait_until("重开以后一样", placed);
    again.shot("inner-cwd-reopened");
    // 撤回这一轮：侧边栏里去掉的是子目录里的那几个文件。
    again.type_text("/undo");
    again.wait_for("/undo", "打的字");
    again.press_enter();
    again.wait_until("撤回以后侧边栏不列那几个文件", |s| {
        let side = side(s);
        !side.contains("笔记.txt") && !side.contains("旧.txt") && !side.contains("上一层.txt")
    });
}
