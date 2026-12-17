//! 子代理的思考程度（CT-9i，2026-12-14 项目主人报：父会话用 `/effort` 按 `s` 设成 max 以后派的子代理，界面上没有思考程度）：
//! 同一个模型的子代理、fork 子代理跟父会话派出那一刻实际在用的那一档（会话里 `s` 设的、回车记成的配置默认）；点名了模型分级
//! 另一档、换了模型的，用那个模型在配置里的默认，没有就不带。子代理开起来时把它用的那一档记进它自己的日志（`k:"effort"`），
//! 切进去看它，底栏、`/status` 照实写；照编号重开它，照样写、照样发那一档，父会话后来换了也不跟着变。
//!
//! 两家假供应商各一个服务器：主会话用 `fake/m1`（四档），`lite` 填 `other/small`（两档）。几条测试同时跑、共用回法：每条用自己
//! 的记号（`[ea]` 这类），交代、回报都带着它。子代理的请求记下哪一种（普通、fork、换了模型的）、带的 `reasoning_effort`。

use crate::cli::Input;
use crate::support::{Session, served_by_streams};

mod fake;
pub(crate) use fake::*;

/// 父会话怎么定思考程度。
#[derive(Clone, Copy)]
enum Parent {
    /// `/effort` 选 max 按 `s`：只这个会话。
    Session,
    /// `/effort` 选 max 按回车：记成 `m1` 在配置里的默认。
    Default,
    /// 都没有。
    Neither,
}

/// `/effort` 里选第 `down` 行（第 0 行是「默认」），按 `key`。
pub(crate) fn pick_effort(session: &Session, down: usize, key: &[u8]) {
    session.type_text("/effort");
    session.press_enter();
    session.wait_for("max", "列出几档");
    for _ in 0..down {
        session.press(b"\x1b[B");
    }
    session.press(key);
    session.wait_until("窗关了", |s| !s.screen().contains("─ 思考程度"));
}

/// 底栏那一行：输入框下边框的下一行。
fn footer(screen: &str) -> String {
    let lines: Vec<&str> = screen.lines().collect();
    lines
        .iter()
        .rposition(|l| l.contains('╰'))
        .and_then(|at| lines.get(at + 1))
        .map_or_else(String::new, |l| (*l).to_owned())
}

/// 底栏写的思考程度：左边那一段（模型、供应商）后面隔着 ` · ` 的那一格（没有的是 `None`）。`provider` 是左边那一段里该有的
/// 字（供应商名；模型分级的一档写 `@轻量` 这样的名字、不写供应商）。
fn footer_effort(screen: &str, provider: &str) -> Option<String> {
    let line = footer(screen);
    let left = line.split("    ").map(str::trim).find(|p| !p.is_empty())?;
    assert!(left.contains(provider), "左边那一段是模型：{line}");
    left.split(" · ").nth(1).map(|e| e.trim().to_owned())
}

/// 子代理状态行里 `title` 那一行（空心圆、名字；正文里那一步的标题带着 ` · `，不算）。
fn agent_row(screen: &str, title: &str) -> Option<u16> {
    let at = screen.lines().position(|l| {
        let l = l.split('│').next().unwrap_or_default();
        l.contains('○') && l.contains(title) && !l.contains(" · ")
    })?;
    u16::try_from(at).ok()
}

/// 每一种的短标题、哪一家。
fn title_of(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "plain" => ("Plain", "fake"),
        "fork" => ("Forked", "fake"),
        _ => ("Lite", "@轻量"),
    }
}

/// 派 `kind` 那一种；它还在跑（等着文件）时切进去，看底栏、（普通的）`/status` 写的思考程度是 `want`，点状态行回主会话，放文件，
/// 等主会话看到它的回报。
fn send_and_look(session: &Session, tag: &str, kind: &str, want: Option<&str>) {
    let order = match kind {
        "plain" => "派普通",
        "fork" => "派分叉",
        _ => "派轻量",
    };
    session.type_text(&format!("{tag} {order}"));
    session.press_enter();
    session.wait_until("子会话的请求到了", |_| sent(tag, kind).is_some());
    let (title, provider) = title_of(kind);
    session.wait_until("子代理状态行里它在跑", |s| {
        agent_row(&s.screen(), title).is_some()
    });
    let row = agent_row(&session.screen(), title)
        .unwrap_or_else(|| panic!("状态行里有 {title}：\n{}", session.screen()));
    session.click(10, row);
    session.wait_for(
        &format!("子代理 · {title}"),
        "切进去了：输入框上边框写它的名字",
    );
    session.wait_for("收到消息", "它的正文");
    // 底栏写上它的模型以后再看（读完日志那一下整份换上来）；数着最多等 5 秒，没写上的照屏幕上的断言（红的时候看得到画面）。
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut screen = session.screen();
    while !footer(&screen).contains(&format!(" {provider}")) && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(50));
        screen = session.screen();
    }
    assert!(
        footer(&screen).contains(&format!(" {provider}")),
        "切进 {title}，底栏写它的模型：\n{screen}"
    );
    assert_eq!(
        footer_effort(&screen, provider).as_deref(),
        want,
        "切进 {title}，底栏照它实际用的那一档写：\n{screen}"
    );
    if kind == "plain" {
        session.type_text("/status");
        session.press_enter();
        let screen = session.wait_for("当前工作目录", "状态框开了");
        match want {
            Some(w) => {
                let line = format!("思考 {w}");
                assert!(screen.contains(&line), "/status 写 {line}：\n{screen}");
            }
            None => assert!(
                !screen.contains("思考 "),
                "/status 不写思考程度：\n{screen}"
            ),
        }
        session.press(b"\x1b");
        session.wait_until("状态框关了", |s| !s.screen().contains("当前工作目录"));
    }
    let main = agent_row(&session.screen(), "主会话")
        .unwrap_or_else(|| panic!("状态行里有主会话：\n{}", session.screen()));
    session.click(10, main);
    session.wait_until("回到主会话", |s| !s.screen().contains("子代理 · "));
    std::fs::write(session.work().join(gate(tag, kind)), "").expect("写得进");
    session.wait_until("主会话看到回报", |_| reported(tag, kind));
}

/// 起一个：`small` 的默认照 `small_default`，父会话照 `parent` 定那一档，再派三种，各自切进去看底栏写的是 `want`。
fn three(
    tag: &str,
    parent: Parent,
    small_default: Option<&str>,
    want: [Option<&str>; 3],
) -> Session {
    let (fake, other) = (served_by_streams(fake), served_by_streams(other));
    let session = Session::launch(Some(&config(&fake, &other, None, small_default)), &[], &[]);
    session.wait_for("❯", "输入框");
    match parent {
        Parent::Session => pick_effort(&session, 4, b"s"),
        Parent::Default => pick_effort(&session, 4, b"\r"),
        Parent::Neither => {}
    }
    for (kind, want) in ["plain", "fork", "lite"].into_iter().zip(want) {
        send_and_look(&session, tag, kind, want);
    }
    session
}

/// 数据目录里记号 `tag` 的 `kind` 那一种子会话的编号（照它日志里交代的那一句）。
pub(crate) fn child_id(data: &std::path::Path, tag: &str, kind: &str) -> String {
    let paths = crate::support::paths::Paths::under(data);
    let order = format!("{tag} {kind}：");
    std::fs::read_dir(paths.sessions())
        .expect("读得了会话目录")
        .flatten()
        .find(|e| {
            let meta = std::fs::read_to_string(e.path().join("meta.json")).unwrap_or_default();
            let log = std::fs::read_to_string(e.path().join("log.jsonl")).unwrap_or_default();
            meta.contains("\"parent\":")
                && log
                    .lines()
                    .find(|l| l.starts_with(r#"{"k":"user""#))
                    .is_some_and(|l| l.contains(&order))
        })
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .unwrap_or_else(|| panic!("有 {tag} {kind} 的子会话"))
}

/// 子会话 `id` 的日志里记的思考程度那几行。
pub(crate) fn effort_lines(data: &std::path::Path, id: &str) -> Vec<String> {
    let paths = crate::support::paths::Paths::under(data);
    std::fs::read_to_string(paths.sessions().join(id).join("log.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter(|l| l.starts_with(r#"{"k":"effort""#))
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_session_effort_goes_to_same_model_subagents_and_shows_in_them() {
    let tag = "[ea]";
    let session = three(
        tag,
        Parent::Session,
        Some("low"),
        [Some("max"), Some("max"), Some("low")],
    );
    assert_eq!(
        main_sent(tag),
        Some(Some("max".into())),
        "父会话自己照 max 发"
    );
    assert_eq!(
        sent(tag, "plain"),
        Some(Some("max".into())),
        "普通子代理跟父会话的 max"
    );
    assert_eq!(
        sent(tag, "fork"),
        Some(Some("max".into())),
        "fork 跟父会话的 max"
    );
    assert_eq!(
        sent(tag, "lite"),
        Some(Some("low".into())),
        "换了模型的照 small 的默认 low"
    );
    let plain = child_id(session.data(), tag, "plain");
    let lines = effort_lines(session.data(), &plain);
    assert!(
        lines.len() == 1 && lines[0].starts_with(r#"{"k":"effort","effort":"max","at":"#),
        "子会话的日志里记着它用的那一档（同 `/effort` 换了的那一行）：{lines:?}"
    );
    // 父会话后来换成 low：已经派出去的不跟着变。关掉主会话，照编号重开普通的那一个：底栏照旧写 max，接着说照 max 发。
    pick_effort(&session, 1, b"s");
    session.press(b"\x04");
    assert!(session.wait_exit(), "Ctrl+D 好好退出");
    let again = session.another(&["-s", &plain]);
    again.wait_for("收到消息", "重开了子会话");
    again.wait_until("底栏写上模型", |s| {
        footer(&s.screen()).contains(" fake")
    });
    let screen = again.screen();
    assert_eq!(
        footer_effort(&screen, "fake").as_deref(),
        Some("max"),
        "重开的子会话底栏照旧写 max：\n{screen}"
    );
    again.type_text(MORE);
    again.press_enter();
    again.wait_until("接着说的那一次请求到了", |_| {
        sent_after(tag, "plain").is_some()
    });
    assert_eq!(
        sent_after(tag, "plain"),
        Some(Some("max".into())),
        "重开以后照旧发 max"
    );
    again.press(b"\x04");
    assert!(again.wait_exit(), "Ctrl+D 好好退出");
    // `ask -s <子会话编号>` 接着说也照 max 发。
    let home = session.data().parent().expect("数据目录在临时目录里");
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_litemiyu"));
    command
        .args(["ask", "-s", &plain, &format!("{MORE} again")])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "zh_CN.UTF-8")
        .env("LITEMIYU_HOME", session.data())
        .env("HOME", home.join("home"))
        .env("LITEMIYU_TEST_KEY", "sk-test")
        .env("LITEMIYU_CATALOG_UPDATE", "false")
        .current_dir(session.work());
    let before = CHILDREN.lock().expect("锁得上").len();
    let out = crate::cli::run(&mut command, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let last = CHILDREN.lock().expect("锁得上")[before..].last().cloned();
    assert_eq!(
        last.map(|(_, _, e, _)| e),
        Some(Some("max".into())),
        "`ask -s` 接着说照 max 发"
    );
}

#[test]
fn a_default_set_with_enter_goes_to_same_model_subagents_and_shows_in_them() {
    let tag = "[eb]";
    let session = three(tag, Parent::Default, None, [Some("max"), Some("max"), None]);
    assert_eq!(
        main_sent(tag),
        Some(Some("max".into())),
        "父会话自己照 max 发"
    );
    assert_eq!(
        sent(tag, "plain"),
        Some(Some("max".into())),
        "普通子代理照 m1 的默认 max"
    );
    assert_eq!(
        sent(tag, "fork"),
        Some(Some("max".into())),
        "fork 照 m1 的默认 max"
    );
    assert_eq!(
        sent(tag, "lite"),
        Some(None),
        "换了模型的：small 没有默认，不带"
    );
    let lite = child_id(session.data(), tag, "lite");
    assert!(
        effort_lines(session.data(), &lite).is_empty(),
        "不带思考程度的子会话不记那一行"
    );
}

#[test]
fn without_any_effort_same_model_subagents_send_none_and_show_none() {
    let tag = "[ec]";
    three(tag, Parent::Neither, Some("low"), [None, None, Some("low")]);
    assert_eq!(main_sent(tag), Some(None), "父会话不带");
    assert_eq!(sent(tag, "plain"), Some(None), "普通子代理不带");
    assert_eq!(sent(tag, "fork"), Some(None), "fork 不带");
    assert_eq!(
        sent(tag, "lite"),
        Some(Some("low".into())),
        "换了模型的照 small 的默认 low"
    );
}

/// 全屏里 `s` 设了 max 的会话，`ask -c` 接着说：这一句照 max 发（照日志里最后一条还原，同全屏、ACP 重开），它派的普通子代理
/// 跟着 max。
#[test]
fn ask_goes_on_with_the_session_effort_and_its_subagent_follows_it() {
    let tag = "[ee]";
    let (fake, other) = (served_by_streams(fake), served_by_streams(other));
    let session = Session::launch(Some(&config(&fake, &other, None, None)), &[], &[]);
    session.wait_for("❯", "输入框");
    pick_effort(&session, 4, b"s");
    session.type_text(&format!("{tag} 你好"));
    session.press_enter();
    session.wait_for("好的。", "答完");
    session.press(b"\x04");
    assert!(session.wait_exit(), "Ctrl+D 好好退出");
    let home = session.data().parent().expect("数据目录在临时目录里");
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_litemiyu"));
    command
        .args(["ask", "-c", &format!("{tag} 派普通")])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "zh_CN.UTF-8")
        .env("LITEMIYU_HOME", session.data())
        .env("HOME", home.join("home"))
        .env("LITEMIYU_TEST_KEY", "sk-test")
        .env("LITEMIYU_CATALOG_UPDATE", "false")
        .current_dir(session.work());
    let out = crate::cli::run(&mut command, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(reported(tag, "plain"), "ask 等到了回报：{out:?}");
    assert_eq!(
        main_sent(tag),
        Some(Some("max".into())),
        "ask 接着说照会话的 max 发"
    );
    assert_eq!(
        sent(tag, "plain"),
        Some(Some("max".into())),
        "它派的普通子代理跟着 max"
    );
}
