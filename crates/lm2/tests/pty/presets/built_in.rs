// 自带的两个预设不能编辑、不能删（2026-11-30 项目主人：「尝试编辑 全部功能 和 无功能 这两个预设时应该提示：“无法编辑内置预设。”
// 而不是弹窗基于这俩预设新建」），`/preset` 和配置界面的预设页一样；空格看一个预设的详细内容（「/preset 缺少空格键预览详细
// 信息的功能」）：配置界面那个预设的窗，只看不改。`presets.rs` 末尾 `include!` 它。

#[test]
fn built_in_presets_cannot_be_edited_or_deleted_here_or_on_the_settings_page() {
    let server = served(vec![says(&["在。"]); 2]);
    let config = config(&server.base_url, TWO);
    let session = Session::launch(Some(&config), &[], &[]);
    session.wait_for("❯", "输入框");
    let before = written(&session);
    session.type_text("/preset");
    session.wait_for("选择、新建、编辑预设", "命令列表");
    session.press_enter();
    // 默认预设那一行选中时行首写 `●`，不写 `❯`：列表到了照记号认，光标停在全部功能。
    session.wait_for("全部功能  自带 · 默认 · 当前会话", "列表到了，停在全部功能");
    for row in ["全部功能", "无功能"] {
        if row == "无功能" {
            session.wait_for("❯ 无功能", "光标在它上面");
        }
        session.type_text("e");
        session.wait_for("无法编辑内置预设。", "提示一句");
        assert!(!session.screen().contains("● 配置"), "没开配置界面");
        assert!(!session.screen().contains("新建：名称"), "没弹基于它新建的窗");
        session.type_text("d");
        session.wait_for("无法删除内置预设。", "删也不许");
        session.press(b"\x1b[B");
    }
    session.shot("built-in-edit");
    assert_eq!(written(&session), before, "配置一个字没改");
    session.press(b"\x1b");
    session.wait_until("框关了", |s| !s.screen().contains("s 只切换"));
    // 配置界面的预设页：自带的上面按 `Enter` 一样。
    session.type_text("/config");
    session.wait_for("打开配置：供应商、模型", "命令列表");
    session.press_enter();
    session.wait_for("新建、编辑、删除", "主菜单里有预设页");
    session.wait_until("光标挪到预设页", |s| {
        if s.screen().lines().any(|line| line.contains("┃ 预设")) {
            return true;
        }
        s.press(b"\x1b[B");
        std::thread::sleep(std::time::Duration::from_millis(60));
        false
    });
    session.press_enter();
    session.wait_for("1/4", "列表，停在全部功能");
    session.press_enter();
    session.wait_for("无法编辑内置预设。", "配置界面也提示");
    assert!(!session.screen().contains("名称  "), "没开窗");
    session.shot("settings-built-in-edit");
}

#[test]
fn space_shows_a_preset_in_a_window_that_cannot_change_it() {
    let server = served(vec![says(&["在。"]); 2]);
    let config = config(&server.base_url, TWO);
    let session = Session::launch(Some(&config), &[], &[]);
    session.wait_for("❯", "输入框");
    let before = written(&session);
    session.type_text("/preset");
    session.wait_for("选择、新建、编辑预设", "命令列表");
    session.press_enter();
    session.wait_for("全部功能  自带 · 默认 · 当前会话", "列表到了");
    for _ in 0..2 {
        session.press(b"\x1b[B");
    }
    session.wait_for("❯ web", "光标挪到 web");
    // 空格：开它的窗，照编辑窗里的样子，只看。
    session.type_text(" ");
    let screen = session.wait_for("名称  web", "开了窗");
    assert!(screen.contains("内置工具  2/12"), "{screen}");
    assert!(screen.contains("空格/Esc 关闭"), "只看的按键提示：{screen}");
    assert!(!screen.contains("全开/全关"), "不写编辑窗的那几个键：{screen}");
    session.shot("preset-view");
    // 开关、全开全关、删都不办。
    session.press(b"\x1b[B");
    session.press(b"\t");
    session.press(b"\x01");
    session.type_text("d");
    session.wait_for("内置工具  2/12", "什么都没变");
    assert!(!session.screen().contains("删除「web」？"), "不问删除");
    assert_eq!(written(&session), before, "配置一个字没改");
    // 空格关窗，回到框，光标还在 web 上。
    session.type_text(" ");
    session.wait_for("❯ web", "回到框");
    assert!(!session.screen().contains("名称  web"), "窗关了");
    // 自带的也看得了：无功能的全关。`Esc` 也关。
    session.press(b"\x1b[A");
    session.wait_for("❯ 无功能", "光标挪到无功能");
    session.type_text(" ");
    let screen = session.wait_for("名称  无功能", "开了窗");
    assert!(
        screen.contains("内置工具  0/12")
            && screen.contains("注入环境信息  0/7")
            && screen.contains("记忆  0/1"),
        "{screen}"
    );
    session.shot("preset-view-bare");
    session.press(b"\x1b");
    session.wait_for("❯ 无功能", "回到框");
}
