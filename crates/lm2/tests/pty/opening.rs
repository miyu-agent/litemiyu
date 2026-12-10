//! 第一次运行的开头在伪终端里整条走通（配置 六：照 Miyu 引导的先后，操作方式 → 图标 → 模型 → AI 提示词 → … → 完成）：全新的
//! 数据目录起来先看到开头（自定义一家手填、完成那一屏回车直接进对话的那一条在 `settings.rs`）；中途 `Esc` 退出，再起来还在开头；
//! 配好以后再起直接是对话；`/config` 改一项回到对话。

use crate::replies::says;
use crate::support::{Session, served};

const DOWN: &[u8] = b"\x1b[B";
const ESC: &[u8] = b"\x1b";

/// 开头第一屏（操作方式）的标题。
const FIRST: &str = "你喜欢的操作方式";

/// 操作方式、图标两步都回车（Vim、图标），到接模型那一步。
fn to_model(session: &Session) {
    session.wait_for(FIRST, "操作方式那一步");
    session.press_enter();
    session.wait_for("你看到的是图标，还是方块或乱码？", "图标那一步");
    session.press_enter();
}

/// AI 提示词、用户身份、选择预设一路下一步，完成那一屏回车，进到对话。
fn through_prompt_and_done(session: &Session) {
    // AI 提示词那一步（2026-11-30）：不改，挪到「下一步」回车。
    session.wait_for("提示词是每次对话开头交给 AI", "AI 提示词那一步");
    session.press(DOWN);
    session.press_enter();
    // 用户身份那一步（2026-11-28）：三格都空着，挪到「跳过」回车。
    session.wait_for("跳过 →", "用户身份那一步");
    for _ in 0..3 {
        session.press(DOWN);
    }
    session.press_enter();
    // 选择预设那一步（2026-11-30）：使用默认预设（本来就是全部功能，什么都不写）。
    session.wait_for("预设决定 AI 可以使用的功能", "选择预设那一步");
    session.press_enter();
    session.wait_for("按 Enter 开始对话", "完成那一屏");
    session.press_enter();
    in_chat(session);
}

/// 等到对话界面：输入框下面写着工作目录（开头那几屏没有这一行；输入框里的小贴士会轮换，不拿它认）。
fn in_chat(session: &Session) {
    session.wait_for(&session.work_shown(), "对话界面输入框下面的工作目录");
}

#[test]
fn quitting_the_opening_comes_back_to_it_and_a_finished_one_goes_to_talking() {
    let session = Session::launch(None, &[], &[]);
    session.wait_for(FIRST, "开头第一屏");
    session.press(ESC);
    assert!(session.wait_exit(), "第一屏 Esc 退出程序");
    let again = session.another(&[]);
    again.wait_for(FIRST, "再起来还在开头");
    // 手写一份配置（像导入、手填以后中途退出）：记号还在，照样进开头，到接模型那一步停在「已配置」。
    let paths = crate::support::paths::Paths::under(session.data());
    std::fs::write(
        paths.config_file(),
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"http://127.0.0.1:9/v1\"\n\n[models]\nchat = \"fake/m1\"\n",
    )
    .expect("写得进");
    again.press(ESC);
    assert!(again.wait_exit());
    let third = session.another(&[]);
    to_model(&third);
    third.wait_for("已配置：fake/m1", "记号还在：开头接着走");
    third.press_enter();
    through_prompt_and_done(&third);
    third.type_text("/exit");
    third.press_enter();
    assert!(third.wait_exit(), "/exit 退出");
    assert!(
        crate::support::contains(&third.raw(), "正在退出".as_bytes()),
        "退出前屏幕上说一句在收尾（毛病二）"
    );
    let fourth = session.another(&[]);
    in_chat(&fourth);
    assert!(!fourth.screen().contains(FIRST), "{}", fourth.screen());
}

#[test]
fn slash_config_changes_the_light_mode_and_goes_back_to_the_chat() {
    let server = served(vec![says(&["好的"])]);
    let session = Session::start(&server.base_url, &[]);
    in_chat(&session);
    assert!(!session.screen().contains(FIRST), "配好了：直接是对话");
    session.type_text("/config");
    session.press_enter();
    session.wait_for("外观", "主菜单");
    session.shot("settings-menu");
    session.press_enter();
    session.wait_for("◉ 通用", "通用页");
    session.shot("settings-general");
    session.press(ESC);
    session.wait_for("q/Esc 返回", "回主菜单");
    session.press(DOWN);
    session.press_enter();
    session.wait_for("◉ 外观", "外观页");
    session.shot("settings-look");
    session.press_enter();
    session.wait_for("浅色", "明暗的选项");
    session.shot("settings-choose");
    session.press(DOWN);
    session.press_enter();
    session.wait_for("已保存", "存成了");
    let config =
        std::fs::read_to_string(crate::support::paths::Paths::under(session.data()).config_file())
            .expect("配置在");
    assert!(config.contains("theme_mode = \"dark\""), "{config}");
    session.press(ESC);
    session.wait_for("Enter 进入", "主菜单");
    session.press(ESC);
    in_chat(&session);
}
