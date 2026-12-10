//! 外部编辑器（Miyu 蓝图「按键」`Ctrl+G`，第二趟三）：读按键的线程停下、让出终端给编辑器，退出了收回、整屏重画，接着读。
//! 编辑器换成替身：`$VISUAL` 是一句往文件里写字的 `printf`，不开窗口、不读终端。

use crate::support::{Options, Session, served};

#[test]
fn ctrl_g_hands_the_terminal_to_the_editor_and_reads_its_text_back() {
    let server = served(Vec::new());
    let options = Options {
        env: vec![("VISUAL", "printf 'written in the editor' >")],
        ..Options::default()
    };
    let session = Session::start_with(&server.base_url, &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text("draft");
    session.wait_for("❯ draft", "打的字");
    session.press(b"\x07");
    session.wait_for("❯ written in the editor", "编辑器写的字放回了输入框");
    // 读按键的接着读：再打的字照常进框。
    session.type_text("!");
    session.wait_for("❯ written in the editor!", "收回终端以后照常打字");
}

#[test]
fn the_prompt_row_opens_the_big_window_and_ctrl_g_hands_it_to_the_editor() {
    // 配置线留的（设计第五节第 15 条）：「提示词」那一行（2026-11-28 从通用页挪到了「提示词」页的「AI 提示词」那一组，主菜单
    // 第四页）。2026-11-30 起提示词只有一份：Enter 开写几行字的大窗，里面是现在生效的全文；窗里 `Ctrl+G` 交给外部编辑器（写长文
    // 的人要用，同 Miyu 的大编辑浮窗），编辑器写的放回窗里，`Esc` 写好才存进配置目录的 prompt.md。
    let server = served(Vec::new());
    let options = Options {
        env: vec![("VISUAL", "printf 'my own prompt' >")],
        ..Options::default()
    };
    let session = Session::start_with(&server.base_url, &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text("/config");
    session.press_enter();
    session.wait_for("Enter 进入", "主菜单");
    for _ in 0..3 {
        session.press(b"\x1b[B");
    }
    session.press_enter();
    session.wait_for("◉ 提示词", "提示词页");
    session.wait_for(
        "空（不添加任何内容）",
        "还没有 prompt.md：内置的那一份是空的，写着什么都不加",
    );
    // 进来就停在「提示词」那一行（这一页的第一项）。
    session.press_enter();
    session.wait_for("Ctrl+G 外部编辑器", "写几行字的大窗");
    session.press(b"\x07");
    session.wait_until("编辑器写的放回窗里", |s| {
        s.screen().contains("my own prompt") && s.screen().contains("Ctrl+G 外部编辑器")
    });
    let prompt = crate::support::paths::Paths::under(session.data())
        .config
        .join("prompt.md");
    assert!(!prompt.exists(), "窗里写好以前不存");
    session.press(b"\x1b");
    session.wait_for("提示词已保存", "Esc 写好以后状态行");
    session.wait_until("这一行写着现在生效的那一份", |s| {
        !s.screen().contains("Ctrl+G 外部编辑器")
            && s.screen().contains("提示词        my own prompt")
    });
    assert_eq!(
        std::fs::read_to_string(prompt).expect("写进去了"),
        "my own prompt"
    );
}
