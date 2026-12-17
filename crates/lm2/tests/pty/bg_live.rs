//! 主会话切回留在后台、正在想的会话（CT-9g）：切回去的那一刻它正在流一段思考，这一段的读秒从它真开始想的时候算，不从切回来
//! 的这一刻算；已经到了的字都在、只一份，画在它前面那一步的下面，接着到的字接在这一段里。
//!
//! 原来切回来补交还没落盘的那一次请求（BG-1）时不垫钟：这一段思考照补交的这一刻开始读秒，切回来以前已经想了多久都不算
//! （同 CT-9e 修好以前切进子会话的毛病）。
//!
//! 假模型第二次请求先流半段思考、放一个 `at1` 文件，等测试放 `go1` 再流后半段，等 `go2` 再说完：测试照屏幕和文件走，不靠睡
//! 几毫秒碰运气（等文件数着最多 30 秒）。

use crate::support::{Options, Session, Stream, served_by_streams};

/// 原会话那一句（会话列表里照它认）。
const ASK: &str = "BG_LIVE 画只鹈鹕";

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

/// 原会话第一次请求想一句、跑一条命令，第二次请求分三截流（中间等测试放的文件）；别的会话的请求说一句。
fn answer(body: &str) -> Vec<Stream> {
    if !body.contains("BG_LIVE") {
        return vec![Stream::Send(crate::replies::says(&["别的会话答复。"]))];
    }
    let work = cwd(body);
    if !body.contains(r#""role":"tool""#) {
        let call = serde_json::json!({"role": "assistant", "tool_calls": [{"index": 0, "id": "call_b1", "type": "function",
            "function": {"name": "shell", "arguments": r#"{"command":"echo 写好了","description":"写 SVG"}"#}}]});
        return vec![
            thinks("第一步想好了。"),
            event(call, None),
            event(serde_json::json!({}), Some("tool_calls")),
            done(),
        ];
    }
    vec![
        thinks("前半段思考😀\n"),
        Stream::Touch(work.join("at1")),
        Stream::Until(work.join("go1")),
        thinks("后半段思考🎉\n"),
        Stream::Until(work.join("go2")),
        event(serde_json::json!({"content": "鹈鹕画好了😀"}), None),
        Stream::Until(work.join("go3")),
        event(serde_json::json!({}), Some("stop")),
        done(),
    ]
}

/// 一种语言里要找的字：在想、想完。
struct Words {
    lang: &'static str,
    thinking: &'static str,
    thought: &'static str,
    shots: &'static str,
}

const ZH: Words = Words {
    lang: "zh_CN.UTF-8",
    thinking: "思考中",
    thought: "已思考",
    shots: "bg-live-zh",
};

const EN: Words = Words {
    lang: "en_US.UTF-8",
    thinking: "Thinking",
    thought: "Thought",
    shots: "bg-live-en",
};

/// 屏幕上头一次出现 `text` 的行号。
fn row(screen: &str, text: &str) -> Option<usize> {
    screen.lines().position(|l| l.contains(text))
}

/// 第 `first` 行上面最近的那一行思考的标题。
fn title_above<'a>(screen: &'a str, first: usize, words: &Words) -> Option<&'a str> {
    let lines: Vec<&str> = screen.lines().take(first).collect();
    lines
        .into_iter()
        .rev()
        .find(|l| l.contains(words.thinking) || l.contains(words.thought))
}

/// 正在流的这一段思考：前半段（和给了的后半段）都在、各只一份，画在第一步那条命令下面，标题写「思考中」；交回标题里的读秒。
fn check_live(screen: &str, words: &Words, later: bool) -> f64 {
    let first = row(screen, "前半段思考😀")
        .unwrap_or_else(|| panic!("切回来以前已经到了的思考在：\n{screen}"));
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
    assert!(first > step, "正在想的这一段画在前面那一步下面：\n{screen}");
    let title =
        title_above(screen, first, words).unwrap_or_else(|| panic!("这一段思考有标题：\n{screen}"));
    assert!(
        title.contains(words.thinking),
        "这一段的标题写「{}」：{title}\n{screen}",
        words.thinking
    );
    title
        .split('·')
        .nth(1)
        .and_then(|t| t.trim().strip_suffix('s'))
        .and_then(|t| t.parse().ok())
        .unwrap_or_else(|| panic!("标题里有读秒：{title}"))
}

fn wait_file(path: &std::path::Path, what: &str) {
    let mut left = 600;
    while !path.exists() && left > 0 {
        std::thread::sleep(std::time::Duration::from_millis(50));
        left -= 1;
    }
    assert!(path.exists(), "{what}");
}

fn back_mid_thought(words: &Words) {
    let base_url = served_by_streams(answer);
    let options = Options {
        env: vec![("LANG", words.lang)],
        ..Options::default()
    };
    let session = Session::start_with(&base_url, &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text(ASK);
    session.press_enter();
    wait_file(&session.work().join("at1"), "第二次请求流到一半");
    session.wait_for("前半段思考😀", "看着它流出来的前半段");
    // 切走：原会话留在后台接着想。
    session.type_text("/new");
    session.press_enter();
    session.wait_until("切到新会话", |s| !s.body().contains("前半段思考😀"));
    // 切回来以前它又想了一会儿：这一段的读秒从它真开始想的时候算（只断言下限，不靠时机）。
    std::thread::sleep(std::time::Duration::from_millis(1500));
    session.type_text("/sessions");
    session.press_enter();
    session.wait_for(ASK, "会话列表里见到原会话");
    session.press_enter();
    let screen = session.wait_for("前半段思考😀", "切回来以前已经到了的思考");
    let seconds = check_live(&screen, words, false);
    assert!(
        seconds >= 1.5,
        "读秒从它开始想的时候算，不从切回来的这一刻算：{seconds}\n{screen}"
    );
    session.shot(&format!("{}-1-back", words.shots));
    std::fs::write(session.work().join("go1"), "").expect("写得进");
    let screen = session.wait_for("后半段思考🎉", "切回来以后接着到的思考");
    let later = check_live(&screen, words, true);
    assert!(later >= seconds, "读秒接着走：{later} < {seconds}");
    session.shot(&format!("{}-2-streaming", words.shots));
    std::fs::write(session.work().join("go2"), "").expect("写得进");
    // 开始说了：这一段收进折起来的那一行，说的话在它下面。
    let screen = session.wait_for("鹈鹕画好了😀", "想完说的话");
    assert!(
        !screen.contains("前半段思考😀") && !screen.contains("后半段思考🎉"),
        "想完的思考收进折起来的那一行：\n{screen}"
    );
    let folded = row(&screen, "写 SVG").unwrap_or_else(|| panic!("折起来的那一行在：\n{screen}"));
    let said = row(&screen, "鹈鹕画好了😀").expect("说的话在");
    assert!(said > folded, "说的话在折起来的那一行下面：\n{screen}");
    session.shot(&format!("{}-3-done", words.shots));
    std::fs::write(session.work().join("go3"), "").expect("写得进");
    session.wait_for("▣", "这一轮做完了");
}

#[test]
fn switching_back_to_a_session_mid_thought_counts_from_when_it_started() {
    back_mid_thought(&ZH);
}

#[test]
fn switching_back_to_a_session_mid_thought_in_english() {
    back_mid_thought(&EN);
}
