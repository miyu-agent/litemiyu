//! 首次引导、配置界面里的粘贴（2026-11-28 用户：首次引导里密钥粘贴不进去）。四种办法各贴一次：终端括起来的粘贴、`Ctrl+V`、
//! `Alt+V`（程序自己读剪贴板，同对话的输入框）、不括起来的连发（不认括号粘贴的终端，字一个个按键地到；末尾带回车、不带回车
//! 各一次）。光标停在「密钥」那一格、还没按 `Enter` 编辑（选好一家以后就是这样）：贴进去、框里画成圆点，「测试连接」时假供应商
//! 收到的就是这个密钥（前后的空白、换行去掉）；Vim 按键模式下密钥里的 `j`、`k` 不挪光标，末尾的回车只把这一格写好、不落到
//! 别的格上。配置界面的
//! 编辑小窗、模型的表单各贴一次。
//!
//! 剪贴板是假的（`attach.rs` 的 [`Clipboard`]）：排在 `PATH` 最前面的 `wl-paste` 交固定的字，桌面真的剪贴板一律不问。

use crate::attach::Clipboard;
use crate::support::{Options, Session, served_listing};

/// 像密钥的一串：带 `j`、`k`（Vim 按键模式下是上下）。
const KEY: &str = "sk-h78jkPaste0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJ";

const DOWN: &[u8] = b"\x1b[B";
const ESC: &[u8] = b"\x1b";

/// 怎么贴。
#[derive(Clone, Copy, Debug)]
enum Way {
    /// 终端括起来的粘贴。
    Bracketed,
    /// `Ctrl+V`：程序读剪贴板。
    CtrlV,
    /// `Alt+V`：同上。
    AltV,
    /// 不括起来，一口气写进伪终端。
    Burst,
    /// 同上，末尾带一个回车。
    BurstEnter,
}

const WAYS: [Way; 5] = [
    Way::Bracketed,
    Way::CtrlV,
    Way::AltV,
    Way::Burst,
    Way::BurstEnter,
];

/// 照 `way` 贴 `text`（读剪贴板的两种：剪贴板里放的是 `text`，起程序时已经放好）。
fn paste(session: &Session, way: Way, text: &str) {
    match way {
        Way::Bracketed => session.paste(text),
        Way::CtrlV => session.press(b"\x16"),
        Way::AltV => session.press(b"\x1bv"),
        Way::Burst => session.type_text(text.trim_end_matches(['\r', '\n'])),
        Way::BurstEnter => session.type_text(&format!("{}\r", text.trim())),
    }
}

/// 剪贴板里放着 `text` 的选项（只有字）。
fn holding(name: &str, text: &str) -> (Clipboard, Options) {
    let clip = Clipboard::holding(
        name,
        "text/plain;charset=utf-8\ntext/plain\n",
        text.as_bytes(),
    );
    let options = clip.options();
    (clip, options)
}

/// 操作方式、图标两步回车过去，选「自定义…」，地址填 `base_url`，光标挪到「密钥」那一格（不编辑）。
fn to_the_key(session: &Session, base_url: &str) {
    for wait in ["你喜欢的操作方式", "你看到的是图标"] {
        session.wait_for(wait, "操作方式、图标两步回车过去");
        session.press_enter();
    }
    session.wait_for("更多供应商…", "接模型那一步");
    for _ in 0..40 {
        session.press(DOWN);
    }
    session.press_enter();
    session.wait_for("支持兼容接口", "自定义的表单");
    // ID、显示名称、地址、接口、密钥：往下两格是地址，再往下两格是密钥。
    session.type_text("jj");
    session.press_enter();
    session.paste(base_url);
    session.press_enter();
    session.wait_for(base_url, "填好的地址");
    session.type_text("jj");
    session.wait_until("光标在密钥那一格", |s| {
        s.screen()
            .lines()
            .any(|l| l.contains("❯ 密钥") && l.contains("Enter 编辑"))
    });
}

/// 屏幕上画密钥的那一行有几个圆点。
fn dots(session: &Session) -> usize {
    session
        .screen()
        .lines()
        .find(|l| l.contains("密钥"))
        .map_or(0, |l| l.matches('•').count())
}

#[test]
fn a_key_pasted_each_way_into_the_opening_reaches_the_provider() {
    for way in WAYS {
        let server = served_listing(r#"{"data":[{"id":"m-pasted"}]}"#, Vec::new());
        // 剪贴板里的前后带空白和换行（复制网页上的密钥常常这样）。
        let (_clip, options) = holding("opening-key", &format!("  {KEY} \n"));
        let session = Session::launch_with(None, &[], &[], &options);
        to_the_key(&session, &server.base_url);
        paste(&session, way, &format!("  {KEY} \n"));
        // 框里画满一行为止：贴进去了，看得出来。
        session.wait_until(&format!("{way:?}：密钥贴进去了"), |s| dots(s) >= 20);
        let editing = |s: &Session| s.screen().contains("Enter 完成");
        if matches!(way, Way::BurstEnter) {
            // 末尾的回车照旧是回车键：只把这一格写好（不落到别的格上）。
            session.wait_until("末尾的回车写好了这一格", |s| !editing(s));
        } else {
            session.wait_until(&format!("{way:?}：贴进去以后在编辑"), editing);
            session.press_enter();
            session.wait_until("写好了这一格", |s| !editing(s));
        }
        let screen = session.screen();
        assert!(
            screen.contains("‹ OpenAI 兼容 ›"),
            "{way:?}：接口没被改掉：\n{screen}"
        );
        assert!(!screen.contains(KEY), "{way:?}：屏幕上没有明文：\n{screen}");
        session.type_text("j");
        session.press_enter();
        session.wait_for("连接成功，找到 1 个模型", "试通了");
        let requests = server.requests();
        assert_eq!(
            requests[0].header("authorization"),
            Some(format!("Bearer {KEY}").as_str()),
            "{way:?}：发出去的是贴进去的密钥，前后的空白、换行去掉了"
        );
    }
}

/// 剪贴板里是空的：配置界面的状态行说一句，框里什么都不多。
#[test]
fn ctrl_v_with_an_empty_clipboard_says_so_in_the_opening() {
    let server = served_listing(r#"{"data":[{"id":"m"}]}"#, Vec::new());
    let (_clip, options) = holding("opening-empty", "");
    let session = Session::launch_with(None, &[], &[], &options);
    to_the_key(&session, &server.base_url);
    session.press(b"\x16");
    session.wait_for("剪贴板为空", "照原因说");
    assert_eq!(dots(&session), 0);
}

/// 不遮的格（显示名称）：`Ctrl+V` 贴进去的中文、表情原样，中间的换行换成空格；地址那一格折行的接回一整串。
#[test]
fn ctrl_v_into_the_name_and_the_address_keeps_wide_text() {
    let (_clip, options) = holding("opening-name", "名字😀中间\n结尾é\n");
    let session = Session::launch_with(None, &[], &[], &options);
    for wait in ["你喜欢的操作方式", "你看到的是图标"] {
        session.wait_for(wait, "两步回车过去");
        session.press_enter();
    }
    session.wait_for("更多供应商…", "接模型那一步");
    for _ in 0..40 {
        session.press(DOWN);
    }
    session.press_enter();
    session.wait_for("支持兼容接口", "自定义的表单");
    session.type_text("j");
    session.press(b"\x16");
    session.wait_for("名字😀中间 结尾é", "贴进了显示名称");
    session.press_enter();
    session.type_text("j");
    session.paste("http://127.0.0.1:9/\r\nv1 \n");
    session.wait_for("http://127.0.0.1:9/v1", "地址接回一整串");
}

/// 配置界面的编辑小窗：`Ctrl+V` 贴进去、存下；模型的表单（添加一家、填密钥）：`Alt+V` 贴进去，圆点数是去掉换行以后的字数。
#[test]
fn ctrl_v_in_the_edit_window_and_alt_v_in_the_models_form() {
    let server = served_listing(r#"{"data":[{"id":"m1"}]}"#, Vec::new());
    let (clip, options) = holding("settings-edit", "45m\n");
    let config = format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n[models]\nchat = \"fake/m1\"\n",
        server.base_url
    );
    // 后面「添加供应商」照目录列几家：先放好目录（同一个数据目录）。
    let options = Options {
        catalog: true,
        ..options
    };
    let session = Session::launch_with(Some(&config), &[], &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text("/config");
    session.press_enter();
    session.wait_for("Enter 进入", "主菜单");
    session.press_enter();
    session.wait_for("后台命令最长运行时间", "通用页");
    // 界面语言、默认预设、后台命令最长运行时间（「提示词」那一行 2026-11-29 挪到了「提示词」页）。
    session.type_text("jj");
    session.press_enter();
    session.wait_for("Enter 保存", "编辑的小窗");
    // `Ctrl+U` 清空，`Ctrl+V` 贴。
    session.press(b"\x15");
    session.press(b"\x16");
    session.wait_for("45m", "贴进了小窗");
    session.press_enter();
    let file = crate::support::paths::Paths::under(session.data()).config_file();
    session.wait_until("存下了", |_| {
        std::fs::read_to_string(&file).is_ok_and(|t| t.contains("45m"))
    });
    drop(clip);
    let deep = "sk-deep-h78-0123456789abcdef";
    let (_clip, options) = holding("settings-form", &format!("{deep}\n"));
    let again = session.another_with(&[], &options);
    again.wait_for("❯", "输入框");
    again.type_text("/config");
    again.press_enter();
    again.wait_for("Enter 进入", "主菜单");
    again.type_text("jj");
    again.press_enter();
    again.wait_for("a 添加供应商", "供应商和模型");
    again.type_text("a");
    again.wait_for("DeepSeek", "挑一家");
    again.type_text("jj");
    again.press_enter();
    again.wait_for("Enter 确认", "填密钥");
    again.press(b"\x1bv");
    again.wait_until("贴进了密钥", |s| {
        s.screen()
            .lines()
            .any(|l| l.matches('•').count() == deep.len())
    });
    // 不按 Enter（会去试真的地址）：Esc 不存。
    again.press(ESC);
}
