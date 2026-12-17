//! 子代理正在流的时候切进它（CT-9e，2026-12-14 项目主人报「子代理会话的 timeline 渲染完全异常：顺序颠倒，切进去还会完全刷新之前
//! 已经输出出来的思考内容」）：切进去的那一刻它正在想，这一段思考照「思考中」画在它前面那几步的下面，已经到了的字都在；接着到
//! 的字接在这一段里；切出来再切进去还是这一段、字一个不少也不重复；想完了才写「已思考」。
//!
//! 原来切进去只照日志画，正在流的那一次请求还没落盘，它的开头一条都没交：已经到了的字不见了，接着到的字照块编号接进了日志里
//! 上一次请求的那一段思考（已经想完的，标题写「已思考」），画在后来那一步（工具调用）的上面。
//!
//! 假模型的子会话第二次请求先流半段思考、放一个 `at1` 文件，等测试放 `go1` 再流后半段，等 `go2` 再说完：测试照屏幕和文件走，
//! 不靠睡几毫秒碰运气（等文件数着最多 30 秒）。

use crate::replies::spawns;
use crate::support::{Options, Session, Stream, served_by_streams};

/// 子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";

/// 请求体里环境那一行写的工作目录（`cwd="…"`，在 JSON 的字里引号是转义的）。
fn cwd(body: &str) -> std::path::PathBuf {
    let start = body.find("cwd=\\\"").expect("请求里写了工作目录") + 6;
    let len = body[start..].find("\\\"").expect("工作目录有结尾");
    std::path::PathBuf::from(&body[start..start + len])
}

fn event(delta: serde_json::Value, finish: Option<&str>) -> Stream {
    let one =
        serde_json::json!({"choices": [{"index": 0, "delta": delta, "finish_reason": finish}]});
    Stream::Send(format!("data: {one}\n\n"))
}

fn thinks(text: &str) -> Stream {
    event(serde_json::json!({"reasoning_content": text}), None)
}

fn done() -> Stream {
    Stream::Send("data: [DONE]\n\n".into())
}

/// 主会话在后台派一个子代理；子会话第一次请求想一句、跑一条命令，第二次请求分三截流（中间等测试放的文件）。
fn answer(body: &str) -> Vec<Stream> {
    let tool = body.contains(r#""role":"tool""#);
    if body.contains(CHILD) {
        let work = cwd(body);
        if !tool {
            let call = serde_json::json!({"role": "assistant", "tool_calls": [{"index": 0, "id": "call_c1", "type": "function",
                "function": {"name": "shell", "arguments": r#"{"command":"echo 写好了","description":"写 SVG"}"#}}]});
            return vec![
                thinks("第一步想好了。"),
                event(call, None),
                event(serde_json::json!({}), Some("tool_calls")),
                done(),
            ];
        }
        return vec![
            thinks("前半段思考😀\n"),
            Stream::Touch(work.join("at1")),
            Stream::Until(work.join("go1")),
            thinks("后半段思考🎉\n"),
            Stream::Until(work.join("go2")),
            event(serde_json::json!({"content": "子代理画好了😀"}), None),
            Stream::Until(work.join("go3")),
            event(serde_json::json!({}), Some("stop")),
            done(),
        ];
    }
    let reply = match (tool, body.contains("<subagent-report")) {
        (_, true) => crate::replies::says(&["看到回报了。"]),
        (true, false) => crate::replies::says(&["派出去了。"]),
        (false, false) => spawns(r#"{"description":"画它","prompt":"画一只鹈鹕。"}"#),
    };
    vec![Stream::Send(reply)]
}

/// 一种语言里要找的字：子代理那一行、输入框上边框、主会话那一行、在想、想完。
struct Words {
    lang: &'static str,
    row: &'static str,
    tag: &'static str,
    main: &'static str,
    thinking: &'static str,
    thought: &'static str,
    shots: &'static str,
}

const ZH: Words = Words {
    lang: "zh_CN.UTF-8",
    row: "○ 画它",
    tag: "子代理 · 画它",
    main: "○ 主会话",
    thinking: "思考中",
    thought: "已思考",
    shots: "child-live-zh",
};

const EN: Words = Words {
    lang: "en_US.UTF-8",
    row: "○ 画它",
    tag: "Subagent · 画它",
    main: "○ Main session",
    thinking: "Thinking",
    thought: "Thought",
    shots: "child-live-en",
};

/// 屏幕上头一次出现 `text` 的行号。
fn row(screen: &str, text: &str) -> Option<usize> {
    screen.lines().position(|l| l.contains(text))
}

/// 正在流的这一段思考：前半段（和给了的后半段）都在、各只一份，画在第一步那条命令下面，它的标题（字上面最近的那一行
/// 标题）写的是 `label`。
fn check_live(screen: &str, words: &Words, later: bool, label: &str) {
    let first = row(screen, "前半段思考😀")
        .unwrap_or_else(|| panic!("切进去以前已经到了的思考在：\n{screen}"));
    assert_eq!(
        screen.matches("前半段思考😀").count(),
        1,
        "前半段只画一份：\n{screen}"
    );
    if later {
        assert_eq!(
            screen.matches("后半段思考🎉").count(),
            1,
            "后半段只画一份：\n{screen}"
        );
        let second = row(screen, "后半段思考🎉").expect("后半段在");
        assert!(second > first, "后半段接在前半段后面：\n{screen}");
    }
    let step = row(screen, "写 SVG").unwrap_or_else(|| panic!("第一步那条命令在：\n{screen}"));
    assert!(
        first > step,
        "正在想的这一段画在前面那一步下面（不是接进上一段思考）：\n{screen}"
    );
    let title =
        title_above(screen, first, words).unwrap_or_else(|| panic!("这一段思考有标题：\n{screen}"));
    assert!(
        title.contains(label),
        "这一段的标题写「{label}」：{title}\n{screen}"
    );
}

/// 第 `first` 行上面最近的那一行思考的标题。
fn title_above<'a>(screen: &'a str, first: usize, words: &Words) -> Option<&'a str> {
    let lines: Vec<&str> = screen.lines().take(first).collect();
    lines
        .into_iter()
        .rev()
        .find(|l| l.contains(words.thinking) || l.contains(words.thought))
}

fn wait_file(path: &std::path::Path, what: &str) {
    let mut left = 600;
    while !path.exists() && left > 0 {
        std::thread::sleep(std::time::Duration::from_millis(50));
        left -= 1;
    }
    assert!(path.exists(), "{what}");
}

fn enter(session: &Session, words: &Words) {
    let at = session
        .row_of(0, words.row)
        .expect("状态行里它那一行在屏幕上");
    session.click(10, at);
    session.wait_for(words.tag, "切进去了：输入框上边框写它的名字");
}

fn mid_thought(words: &Words) {
    let base_url = served_by_streams(answer);
    let options = Options {
        env: vec![("LANG", words.lang)],
        ..Options::default()
    };
    let session = Session::start_with(&base_url, &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text("派个子代理画画");
    session.press_enter();
    session.wait_for(words.row, "子代理状态行里它在跑");
    wait_file(&session.work().join("at1"), "子会话的第二次请求流到一半");
    // 切进去以前它已经想了一会儿：这一段的读秒从它真开始想的时候算，不从切进去的这一刻算（只断言下限，不靠时机）。
    std::thread::sleep(std::time::Duration::from_millis(1500));
    enter(&session, words);
    let screen = session.wait_for("前半段思考😀", "切进去以前已经到了的思考");
    check_live(&screen, words, false, words.thinking);
    let first = row(&screen, "前半段思考😀").expect("在");
    let title = title_above(&screen, first, words).expect("有标题");
    let seconds: f64 = title
        .split('·')
        .nth(1)
        .and_then(|t| t.trim().strip_suffix('s'))
        .and_then(|t| t.parse().ok())
        .unwrap_or_else(|| panic!("标题里有读秒：{title}"));
    assert!(seconds >= 1.5, "读秒从它开始想的时候算：{title}");
    session.shot(&format!("{}-1-entered", words.shots));
    std::fs::write(session.work().join("go1"), "").expect("写得进");
    let screen = session.wait_for("后半段思考🎉", "切进去以后接着到的思考");
    check_live(&screen, words, true, words.thinking);
    session.shot(&format!("{}-2-streaming", words.shots));
    // 切出来再切进去：还是这一段，字一个不少也不重复。
    let at = session.row_of(0, words.main).expect("状态行里主会话那一行");
    session.click(10, at);
    session.wait_for("派出去了。", "回到主会话");
    enter(&session, words);
    let screen = session.wait_for("后半段思考🎉", "再切进去，正在想的这一段照旧在");
    check_live(&screen, words, true, words.thinking);
    session.shot(&format!("{}-3-again", words.shots));
    std::fs::write(session.work().join("go2"), "").expect("写得进");
    // 开始说了：这一段收进折起来的那一行（「写 SVG · 2 段思考」），说的话在它下面；正在想的那一段没有另外留一份。
    let screen = session.wait_for("子代理画好了😀", "它想完说的话");
    assert!(
        !screen.contains("前半段思考😀") && !screen.contains("后半段思考🎉"),
        "想完的思考收进折起来的那一行：\n{screen}"
    );
    let folded = row(&screen, "写 SVG").unwrap_or_else(|| panic!("折起来的那一行在：\n{screen}"));
    let said = row(&screen, "子代理画好了😀").expect("说的话在");
    assert!(said > folded, "说的话在折起来的那一行下面：\n{screen}");
    session.shot(&format!("{}-4-done", words.shots));
    std::fs::write(session.work().join("go3"), "").expect("写得进");
    session.wait_for("▣", "它这一轮做完了");
}

#[test]
fn entering_a_subagent_mid_thought_shows_that_thought_live_below_its_earlier_steps() {
    mid_thought(&ZH);
}

#[test]
fn entering_a_subagent_mid_thought_in_english() {
    mid_thought(&EN);
}
