//! 全屏里 `/sessions 名字`、`/preset 名字`（PK-3，2026-12-05 项目主人定：照 `shell.md` 写的做，同 PK-2）：只对上一个的不开框、
//! 直接办；对上多个、都对不上的开框（会话列表把这个词带进搜索，预设的框不能搜）；`/preset 名字` 同回车（切换并设为默认），会话
//! 中要先问的照样问；切会话时这一个正在跑一轮的，照在框里选的一样留在后台接着跑。数据在临时目录，模型是本机的假服务器。

use crate::replies::says;
use crate::support::paths::Paths;
use crate::support::{Session, served_by};

/// 照请求回：问「慢一点」的等两秒再回「慢的回答。」；别的回「回答。」（无功能的预设不带工具，照样回）。
fn answer(body: &str) -> String {
    if body.contains("慢一点") {
        std::thread::sleep(std::time::Duration::from_secs(2));
        return says(&["慢的回答。"]);
    }
    says(&["回答。"])
}

fn config(base_url: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\n\n[models]\nchat = \"fake/m1\"\n\n[tui]\nkeys = \"arrows\"\n"
    )
}

fn command(session: &Session, line: &str) {
    session.type_text(line);
    session.press_enter();
}

fn say(session: &Session, text: &str, reply: &str) {
    command(session, text);
    session.wait_done(reply, reply);
}

fn written(session: &Session) -> String {
    std::fs::read_to_string(Paths::under(session.data()).config_file()).unwrap_or_default()
}

/// 会话目录里标题是 `title` 的那个会话的编号（`meta.json`）。
fn id_of(session: &Session, title: &str) -> String {
    let dir = session.data().join("data/sessions");
    std::fs::read_dir(&dir)
        .expect("有会话目录")
        .filter_map(Result::ok)
        .find(|e| {
            std::fs::read_to_string(e.path().join("meta.json"))
                .is_ok_and(|m| m.contains(&format!("\"title\":\"{title}\"")))
        })
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .unwrap_or_else(|| panic!("没有标题是 {title} 的会话"))
}

/// 两个起了名的会话：「修打包脚本😀」（说过「第一个会话」）、「写周报」（说过「第二个会话」，现在开着的是它）。
fn two_sessions(session: &Session) {
    session.wait_for("❯", "输入框");
    say(session, "第一个会话", "回答。");
    command(session, "/rename 修打包脚本😀");
    session.wait_for("已改名", "改了名");
    command(session, "/new");
    say(session, "第二个会话", "回答。");
    command(session, "/rename 写周报");
    session.wait_until("改了名", |s| s.screen().contains("已改名：写周报"));
}

#[test]
fn a_session_title_or_id_head_switches_to_it_and_anything_else_opens_the_list() {
    let base_url = served_by(answer);
    let session = Session::launch(Some(&config(&base_url)), &[], &[]);
    two_sessions(&session);
    // 标题（中文带表情）只对上一个：不开框，直接切过去。
    command(&session, "/sessions 修打包脚本😀");
    session.wait_for("第一个会话", "切到了那个会话");
    assert!(!session.screen().contains("─ 会话"), "没开框");
    // 列表里写的短编号（带 `#`、大写也行）。
    let id = id_of(&session, "写周报");
    let short = id.replace('-', "");
    let short = &short[short.len() - 8..];
    command(&session, &format!("/sessions #{}", short.to_uppercase()));
    session.wait_for("第二个会话", "照编号切回来");
    // 对不上整个标题：开框，带着这个词搜。
    command(&session, "/sessions 修打包");
    session.wait_until("开框、带着词", |s| {
        let screen = s.screen();
        screen.contains("─ 会话") && screen.contains("修打包")
    });
    session.press(b"\x1b");
    session.wait_until("框关了", |s| !s.screen().contains("─ 会话"));
}

#[test]
fn switching_away_by_name_while_a_turn_runs_leaves_it_running_in_the_background() {
    let base_url = served_by(answer);
    let session = Session::launch(Some(&config(&base_url)), &[], &[]);
    two_sessions(&session);
    command(&session, "慢一点");
    session.wait_until("在跑", |s| s.screen().contains("慢一点"));
    command(&session, "/sessions 修打包脚本😀");
    session.wait_for("第一个会话", "切过去了");
    // 切回去：那一轮在后台答完了。
    command(&session, "/sessions 写周报");
    session.wait_for("慢的回答。", "那一轮在后台接着跑完了");
}

#[test]
fn a_preset_name_sets_the_default_and_switches_and_an_unknown_one_opens_the_list() {
    let base_url = served_by(answer);
    let session = Session::launch(Some(&config(&base_url)), &[], &[]);
    session.wait_for("❯", "输入框");
    // 还没说过话：同回车，设默认、下一个会话照它开。
    command(&session, "/preset 无功能");
    session.wait_for("已切换并设为默认：无功能", "同回车");
    assert!(!session.screen().contains("─ 预设"), "没开框");
    assert!(
        written(&session).contains("default = \"bare\""),
        "设成了默认"
    );
    // 对不上：开框（这个框不能搜，不带词）。
    command(&session, "/preset 没有这个😀");
    session.wait_for("─ 预设", "开框");
    session.press(b"\x1b");
    session.wait_until("框关了", |s| !s.screen().contains("─ 预设"));
    // 会话中要先问的照样问：这一步在单元测试里（`app/named.rs`，端到端测要有可压缩的内容，假服务器凑不出来）。
}
