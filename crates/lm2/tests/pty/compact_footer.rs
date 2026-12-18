//! 手动 `/compact` 和底栏用量那一格：压好了当场换成压完的数（原来停在压缩以前的数，要等下一句话的回答报了用量才变）；
//! 压着的时候底栏照平常的样子画，不接转圈和「正在压缩上下文」，正文里压缩那一行照旧。数据在临时目录，模型是本机的假服务器。

use lm2_testkit::{Piece, Reply};

use crate::ask_compact::{compacting_config, costing};
use crate::cli::{Served, serve, stream};
use crate::replies::says;
use crate::support::{Options, Session};

/// 窗口 200k、有价格（每百万输入 2、输出 8）、不提前在后台压。
fn config(server: &Served) -> String {
    compacting_config(
        &server.base_url,
        "window = 200000\nprice = { input = 2.0, output = 8.0 }",
        "prepare = false",
    )
}

/// 起界面，说一句长的（压缩才有能替代的），等它答完、底栏写上 `90k/200k`；再打 `/compact`。
fn compact(server: &Served, lang: &'static str) -> Session {
    let options = Options {
        env: vec![("LANG", lang)],
        ..Options::default()
    };
    let session = Session::launch_with(Some(&config(server)), &[], &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text("记住紫色🙂");
    session.paste(&"长句 x ".repeat(12_000));
    session.press_enter();
    session.wait_for("90k/200k(", "第一句答完、底栏写上用量");
    session.type_text("/compact");
    session.press_enter();
    session
}

/// 底栏用量那一格所在的那一行（只有它写 `/200k(`）。
fn footer(screen: &str) -> Option<String> {
    screen
        .lines()
        .find(|line| line.contains("/200k("))
        .map(str::to_owned)
}

#[test]
fn after_a_manual_compact_the_footer_shows_the_compacted_size_at_once() {
    // 第一句报输入 90000；摘要请求报输入 30000（照辅助请求算进累计和花费）。
    let server = serve(vec![
        stream(costing(says(&["记下了。"]), 90_000)),
        stream(costing(says(&["摘要：要记住紫色。"]), 30_000)),
    ]);
    let session = compact(&server, "zh_CN.UTF-8");
    let screen = session.wait_for("上下文已压缩：", "压好了那一行");
    let after = screen
        .lines()
        .find_map(|line| line.split("上下文已压缩：").nth(1))
        .and_then(|rest| rest.split(" → ").nth(1))
        .and_then(|rest| rest.split(' ').next())
        .expect("压好了那一行写着压完多少")
        .to_owned();
    assert_ne!(after, "90k", "{screen}");
    // 不再按任何键：底栏的上下文当场是压完的数；累计、花费算上摘要请求那一次（90012 + 30012，$0.18 + $0.06）。
    let wanted = format!("{after}/200k(");
    session.wait_until("底栏换成压完的数", |s| {
        footer(&s.screen()).is_some_and(|f| f.contains(&wanted))
    });
    let line = footer(&session.screen()).expect("有底栏");
    assert!(!line.contains("90k/200k("), "{line}");
    assert!(line.contains("Σ120k("), "累计算上摘要请求：{line}");
    assert!(line.contains("$0.24"), "花费算上摘要请求：{line}");
    assert_eq!(server.requests().len(), 2, "压完没有再请求模型");
}

/// 压着（摘要请求停住不回）的时候看几眼底栏：只有数，没有转圈的字、没有「正在压缩上下文」；正文里那一行还在。
fn footer_while_compacting(lang: &'static str, body: &str, footer_words: &str) {
    let server = serve(vec![
        stream(costing(says(&["记下了。"]), 90_000)),
        Reply::stream(vec![Piece::Stall]),
    ]);
    let session = compact(&server, lang);
    session.wait_for(body, "正文里正在压缩那一行");
    for _ in 0..6 {
        let screen = session.screen();
        let line = footer(&screen).expect("有底栏");
        assert!(line.contains("90k/200k("), "压着的时候照旧写数：{line}");
        assert!(!line.contains(footer_words), "{lang}：{line}");
        assert!(
            !line.chars().any(|c| ('\u{2800}'..='\u{28ff}').contains(&c)),
            "{lang} 底栏没有转圈：{line}"
        );
        assert!(screen.contains(body), "{lang} 正文那一行还在：\n{screen}");
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

#[test]
fn while_compacting_the_footer_has_no_spinner_or_words() {
    footer_while_compacting("zh_CN.UTF-8", "正在压缩上下文", "正在压缩上下文");
    footer_while_compacting("C.UTF-8", "Compacting the context", "Compacting context");
}
