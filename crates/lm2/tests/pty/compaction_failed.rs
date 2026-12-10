//! 全屏界面里到线自动压缩没成、这一轮出错（2026-11-30 帮手一百零五再续）：出错那一行写给人看的话，不把分类名 `compaction`
//! 原样写出来。照旧版（发行版 2026.11.2）同一种情形写的补。数据在临时目录，模型是本机的假服务器。

use std::path::PathBuf;

use lm2_testkit::Reply;

use crate::cli::{serve, stream};
use crate::replies::says;
use crate::support::{Options, Session};

/// 把回答报的输入用量换成 `input`。
fn costing(body: String, input: u64) -> String {
    body.replace(
        "\"prompt_tokens\":120",
        &format!("\"prompt_tokens\":{input}"),
    )
}

/// 第一句照常答，第二句到线压、摘要请求被拒：交回这一轮出错以后的屏幕。`program` 是 `None` 的照这一次编的。
fn failed_screen(program: Option<PathBuf>, lang: &'static str, said: &str) -> String {
    let refused = Reply::error(
        400,
        &[("Content-Type", "application/json")],
        r#"{"error":{"message":"summary refused by policy 不行🐚","type":"invalid_request_error"}}"#,
    );
    let server = serve(vec![stream(costing(says(&[said]), 700)), refused]);
    let config = format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 21700\n\n[models]\nchat = \"fake/m1\"\n\n[compaction]\nprepare = false\n",
        server.base_url
    );
    let options = Options {
        program,
        env: vec![("LANG", lang)],
        ..Options::default()
    };
    let session = Session::launch_with(Some(&config), &[], &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text("第一句🙂");
    session.press_enter();
    session.wait_for(said, "第一句的回答");
    session.type_text(&format!(
        "第二句：{}结尾😀",
        "中文 lorem ipsum 🙂 ".repeat(20)
    ));
    session.press_enter();
    session.wait_until("第二句压缩没成、这一轮出错收尾", |_| {
        server.requests().len() >= 2
    });
    std::thread::sleep(std::time::Duration::from_millis(2500));
    session.screen()
}

/// 屏幕上压缩失败那一行和出错那一行（去掉行首行尾的空白）。
fn failure_lines(screen: &str) -> Vec<String> {
    screen
        .lines()
        .map(|line| {
            line.split('│')
                .next()
                .unwrap_or_default()
                .trim()
                .to_string()
        })
        .filter(|line| {
            line.contains("压缩失败：")
                || line.starts_with("出错")
                || line.contains("Compaction failed")
                || line.starts_with("Error")
        })
        .collect()
}

#[test]
fn a_failed_automatic_compaction_says_why_in_the_fullscreen() {
    // 2026-11-30 实测：没有把分类名 `compaction` 原样写出来，和旧版（发行版 2026.11.2）逐字一样，代码不改，这一条钉住。
    let zh = failure_lines(&failed_screen(None, "zh_CN.UTF-8", "好。"));
    assert_eq!(
        zh,
        [
            "● · 压缩失败：HTTP 400: summary refused by policy 不行🐚",
            "出错：模型出错"
        ],
    );
    let en = failure_lines(&failed_screen(None, "C.UTF-8", "Fine."));
    assert_eq!(
        en,
        [
            "● · Compaction failed: HTTP 400: summary refused by policy 不行🐚",
            "Error: Model error"
        ],
    );
    // 设了 `LM2_OLD_PROGRAM`（旧版程序的路径）的，旧版同一种情形逐字一样。
    if let Some(old) = std::env::var_os("LM2_OLD_PROGRAM") {
        let old = PathBuf::from(old);
        assert_eq!(
            failure_lines(&failed_screen(Some(old.clone()), "zh_CN.UTF-8", "好。")),
            zh
        );
        assert_eq!(
            failure_lines(&failed_screen(Some(old), "C.UTF-8", "Fine.")),
            en
        );
    }
}
