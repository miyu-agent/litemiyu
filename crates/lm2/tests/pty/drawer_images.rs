//! 抽屉里的回答贴图（2026-11-28 项目主人：回答的时候要能贴图）：模型问一道题，人在「其他」里写字、`Ctrl+V` 贴一张截图，
//! 块写成 `[图片 1]`；交了以后模型收到的工具结果里那一道写「附在下面 1 张」，图跟在结果后面（OpenAI Chat 挪到紧跟着的一条
//! `user` 里）；正文里留下的那一块照字写着块上的字，`-c` 重开以后一样，再说一句图还在上文里。（原来还有两条：高危命令
//! 「不允许」的理由里贴的图交给模型，2026-11-28 起高危命令不问人，删了；对方 agent 要的确认的理由只收字，要人确认的那一套
//! 2026-12-05 去掉了（RM-1），也删了。）
//! 剪贴板是假的（`attach.rs` 的 [`Clipboard`]）。

use crate::support::base64::{self, Engine};

use crate::attach::{Clipboard, config, png, posted};
use crate::replies::{calls, says};
use crate::support::{Session, served};

#[test]
fn a_screenshot_pasted_into_an_answer_reaches_the_model_and_survives_reopening() {
    let shot = png(48);
    let encoded = base64::engine::general_purpose::STANDARD.encode(&shot);
    let clipboard = Clipboard::holding("drawer-answer", "image/png\n", &shot);
    let options = clipboard.options();
    let asked = r#"{"questions":[{"question":"哪里不对？"}]}"#;
    let server = served(vec![
        calls("ask_user", asked),
        says(&["看到了。"]),
        says(&["还在。"]),
    ]);
    let config = config("openai-chat", &server.base_url, true);
    let session = Session::launch_with(Some(&config), &[], &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text("问我");
    session.press_enter();
    session.wait_for("哪里不对？", "提问的抽屉");
    session.press_enter();
    session.wait_for("Enter 保存", "进了「其他」的编辑");
    session.type_text("看 ");
    session.press(&[0x16]);
    let screen = session.wait_for("看 [图片 1]", "Ctrl+V 把截图收进写字的地方");
    assert!(
        !screen.contains("无法粘贴") && !screen.contains("只能粘贴文字"),
        "{screen}"
    );
    session.shot("drawer-image-pasted");
    session.press_enter();
    session.wait_for("看到了。", "交了以后模型接着说");
    let sent = posted(&server);
    assert_eq!(sent.len(), 2);
    assert!(
        sent[1].contains(r#"\"哪里不对？\" = 看 [图片 1] (attached below: 1)"#),
        "那一道写着附了几张：{}",
        sent[1]
    );
    assert!(sent[1].contains(&encoded), "图跟着结果交给模型");
    assert!(
        sent[1].contains("Images and files returned by the tool calls above."),
        "OpenAI Chat：图挪到紧跟着的一条 user 里"
    );
    let screen = session.screen();
    assert!(
        screen.contains("看 [图片 1]"),
        "正文里留下的那一块：\n{screen}"
    );
    session.type_text("/exit");
    session.wait_for("/exit", "打了命令");
    session.press_enter();
    assert!(session.wait_exit(), "退出码 0");
    let again = session.another_with(&["-c"], &options);
    again.wait_for("看 [图片 1]", "重开以后答完的那一块照样写着");
    again.type_text("再看");
    again.wait_for("再看", "打的字");
    again.press_enter();
    again.wait_for("还在。", "第二轮回答了");
    let sent = posted(&server);
    assert!(
        sent[2].contains(&encoded) && sent[2].contains("(attached below: 1)"),
        "重开以后的请求里那张图还在上文里"
    );
}
