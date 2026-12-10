//! 文件工具认的别的写法（2026-11-27 帮手五十三）：`write` 写 `path`，`edit` 写别名、顶层写一处、写成字的布尔。工具跑以前规整成
//! 标准写法，界面也照规整过的参数画：那一步的标题有文件名和 `+N -N`，点开看得到差异，侧边栏「文件修改」的行数对。

use crate::replies::{calls, says};
use crate::support::{DONE, Session, served};

/// 侧边栏从第几列起（160 列宽、侧边栏 38 列）。
const SIDE: u16 = 160 - 38;

#[test]
fn edits_and_writes_in_other_shapes_show_their_diff_and_counts() {
    let server = served(vec![
        calls(
            "write",
            r#"{"path":"plan.md","content":"第一步\n第二步\n第三步\n"}"#,
        ),
        calls(
            "edit",
            r#"{"filePath":"plan.md","old_string":"第二步\n","new_string":"第二步：量一下\n再核对\n","replace_all":"false"}"#,
        ),
        says(&["改好了。"]),
    ]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("写个计划再改细");
    session.press_enter();
    session.wait_for("改好了。", "答完");
    session.wait_for(DONE, "这一轮结束");
    assert_eq!(
        std::fs::read_to_string(session.work().join("plan.md")).expect("写出来了"),
        "第一步\n第二步：量一下\n再核对\n第三步\n",
        "写成字的 false 还原了，文件真改了"
    );
    // 侧边栏：写入 3 行、编辑加 2 删 1。
    session.wait_until("侧边栏列出改过的文件", |s| {
        let side = s.columns(SIDE, 38);
        side.contains("文件修改") && side.contains("plan.md") && side.contains("+5 -1")
    });
    // 一轮的小结照两步合计（写入 +3、编辑 +2 -1）；点开：每一步的标题有文件名，编辑那一步有 `+2 -1`。
    session.wait_for("Made 2 edits +5 -1", "两步收起来了");
    let row = session.row_of(0, "Made 2 edits").expect("收起的那一行");
    session.click(10, row);
    let screen = session.wait_for("+2 -1", "编辑那一步的加减行数");
    let titled = |tool: &str| {
        screen
            .lines()
            .any(|l| l.contains(tool) && l.contains("plan.md"))
    };
    assert!(
        titled("写入") && titled("编辑"),
        "标题里有文件名：\n{screen}"
    );
    // 点开编辑那一步：看得到改了什么。
    let at = session.row_of(0, "+2 -1").expect("编辑那一步在屏幕上");
    session.click(10, at);
    let opened = session.wait_for("+ 再核对", "点开的差异");
    for want in ["- 第二步", "+ 第二步：量一下"] {
        assert!(opened.contains(want), "差异里有「{want}」：\n{opened}");
    }
}
