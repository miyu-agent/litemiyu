//! 「准备……」的那几步（帮手四十）：编号怎么起、说完了怎么对上、没成正式一步的怎么收掉；字照终端时间线的那一份。

use super::{Prep, Words, prepared, preparing};
use crate::json::Value;

fn lm(update: &Value) -> &Value {
    &update["_meta"]["litemiyu"]
}

#[test]
fn preparing_reads_the_timeline_words() {
    let zh = Words::load("zh").expect("编进程序的字");
    assert_eq!(preparing(&zh, "写入"), "准备写入");
    assert_eq!(
        preparing(&zh, "Run 测试😀"),
        "准备 Run 测试😀",
        "中文紧挨着英文的补空格（同终端 spaced）"
    );
    assert_eq!(preparing(&zh, "笔记📝"), "准备笔记📝");
    let en = Words::load("en").expect("编进程序的字");
    assert_eq!(preparing(&en, "Write"), "Preparing Write");
}

/// 平常的一次：准备两次调用，说完对上模型的编号，跑的时候照准备时的编号报（头一次带 `preparing: false`），跑完的照它找。
#[test]
fn a_prepared_call_keeps_its_id_through_the_step() {
    let mut prep = Prep::default();
    assert!(prep.request().is_empty());
    let (a, first) = prep.call(7, (0, "write"), ("准备写入".to_owned(), "edit"));
    assert_eq!(a, "7/~1.0");
    assert_eq!(first["sessionUpdate"], "tool_call");
    assert_eq!(first["status"], "pending");
    assert_eq!(first["title"], "准备写入");
    assert_eq!(first["name"], "write");
    assert_eq!(first["kind"], "edit");
    assert_eq!(lm(&first)["preparing"], true);
    let (b, _) = prep.call(7, (1, "shell"), ("准备执行命令".to_owned(), "execute"));
    assert_eq!(b, "7/~1.1");
    let gone = prep.replied(&["7/call_写😀".to_owned(), "7/call_2".to_owned()]);
    assert!(gone.is_empty());
    assert_eq!(prep.take("7/call_写😀".to_owned()), (a.clone(), true));
    assert_eq!(
        prep.alias("7/call_写😀".to_owned()),
        a,
        "跑完、问人的照它找"
    );
    assert_eq!(
        prep.take("7/call_写😀".to_owned()),
        (a, false),
        "同一步再交一次不再算头一次（以前对方 agent 问过确认时会这样，RM-1 以后不会再有；同主线留着 `Wire::told` 那一层）"
    );
    assert_eq!(
        prep.take("7/没准备过".to_owned()),
        ("7/没准备过".to_owned(), false),
        "没准备过的照原样"
    );
    let gone = prep.settle();
    assert_eq!(gone.len(), 1, "说完了却没跑的那一步（{b}）收掉：{gone:?}");
    assert_eq!(gone[0]["toolCallId"], b.as_str());
    assert_eq!(gone[0]["sessionUpdate"], "tool_call_update");
    assert_eq!(gone[0]["status"], "failed");
    assert_eq!(lm(&gone[0])["preparing"], false);
    assert_eq!(lm(&gone[0])["discarded"], true);
    assert!(prep.settle().is_empty(), "收过的不再收");
}

/// 经命令调的工具（内层调用，编号是外层调用的编号接 `.i<n>`）：外层是准备过的，内层的前半段换成外层准备时的编号（应用看到的那张卡片），
/// 后半段照旧；一步里两条并行的命令各对各的；外层没准备过的照原样；内层不算准备过的一步（不带 `preparing: false`）（AD-108）。
#[test]
fn an_inner_call_carries_the_id_its_outer_card_was_shown_with() {
    let mut prep = Prep::default();
    assert!(prep.request().is_empty());
    let (a, _) = prep.call(3, (0, "shell"), ("准备执行命令".to_owned(), "execute"));
    let (b, _) = prep.call(3, (1, "shell"), ("准备执行命令".to_owned(), "execute"));
    assert!(
        prep.replied(&["3/call_改😀".to_owned(), "3/call_2".to_owned()])
            .is_empty()
    );
    assert_eq!(prep.take("3/call_改😀".to_owned()), (a.clone(), true));
    assert_eq!(prep.take("3/call_2".to_owned()), (b.clone(), true));
    assert_eq!(
        prep.take("3/call_2.i1".to_owned()),
        (format!("{b}.i1"), false),
        "第二条命令里调的挂在第二张外层卡片下面"
    );
    assert_eq!(
        prep.take("3/call_改😀.i2".to_owned()),
        (format!("{a}.i2"), false),
        "第一条命令里调的挂在第一张外层卡片下面"
    );
    assert_eq!(
        prep.alias("3/call_2.i1".to_owned()),
        format!("{b}.i1"),
        "跑完的照它找"
    );
    assert_eq!(prep.alias("3/call_改😀.i2".to_owned()), format!("{a}.i2"));
    assert_eq!(
        prep.take("3/没准备过.i3".to_owned()),
        ("3/没准备过.i3".to_owned(), false),
        "外层没准备过的照原样"
    );
    assert_eq!(
        prep.alias("3/call_2.ix".to_owned()),
        "3/call_2.ix",
        "不是内层编号的（`.i` 后面不是数字）照原样"
    );
    assert!(prep.settle().is_empty(), "内层不进准备的账");
}

/// 出错要重试：准备到一半的收掉，重试那一次再准备的编号不和扔掉的重。
#[test]
fn a_retry_drops_the_half_written_call_and_numbers_afresh() {
    let mut prep = Prep::default();
    prep.request();
    let (old, _) = prep.call(3, (0, "write"), ("准备写入".to_owned(), "edit"));
    let gone = prep.settle();
    assert_eq!(gone.len(), 1);
    assert_eq!(gone[0]["toolCallId"], old.as_str());
    assert!(prep.request().is_empty());
    let (new, _) = prep.call(3, (0, "write"), ("准备写入".to_owned(), "edit"));
    assert_ne!(old, new);
    assert_eq!(new, "3/~2.0");
}

/// 回答被截掉了一段（模型编的下一轮），准备了的那一次调用不在回答里：说完时就收掉。
#[test]
fn a_call_cut_from_the_reply_is_discarded_when_it_is_replied() {
    let mut prep = Prep::default();
    prep.request();
    prep.call(5, (0, "read"), ("准备读取".to_owned(), "read"));
    let (cut, _) = prep.call(5, (1, "edit"), ("准备编辑".to_owned(), "edit"));
    let gone = prep.replied(&["5/c1".to_owned()]);
    assert_eq!(gone.len(), 1);
    assert_eq!(gone[0]["toolCallId"], cut.as_str());
    assert!(prep.take("5/c1".to_owned()).1);
    assert!(prep.request().is_empty(), "跑过的不收");
}

#[test]
fn the_real_step_says_it_is_no_longer_preparing() {
    let mut update = crate::json::from_str::<Value>(
        r#"{"sessionUpdate":"tool_call_update","title":"写入 笔记😀.md"}"#,
    )
    .expect("JSON");
    prepared(&mut update);
    assert_eq!(lm(&update)["preparing"], false);
    assert_eq!(update["title"], "写入 笔记😀.md");
}

/// 叫醒的那一轮的回报写成终端正文末尾那一行（`app/jobs.rs`、`app/peers.rs` 的模板）：后台命令做完、失败、被信号结束、停下，子代理
/// 交回、停下、留言，监视的一批行。
#[test]
fn a_waking_report_reads_like_the_line_in_the_transcript() {
    use super::cause;
    use lm2_core::jobs::What;
    let zh = Words::load("zh").expect("编进程序的字");
    let ended = |reason, exit, signal| What::Ended {
        reason,
        exit,
        signal,
        ms: Some(3_013),
    };
    let one = cause(
        &zh,
        (9, "j1", &ended("exited", Some(0), None)),
        Some(("睡三秒😴", 0)),
    );
    assert_eq!(
        (one.seq, one.kind, one.job.as_str(), one.title.as_str()),
        (9, "command", "j1", "睡三秒😴")
    );
    assert_eq!(one.line, "后台命令完成 · 睡三秒😴 · 3s");
    let json = one.json();
    assert_eq!(json["line"], "后台命令完成 · 睡三秒😴 · 3s");
    assert_eq!(json["kind"], "command");
    let failed = cause(
        &zh,
        (9, "j1", &ended("exited", Some(2), None)),
        Some(("编译🔨", 0)),
    );
    assert_eq!(failed.line, "后台命令失败 · 编译🔨 · 退出码 2");
    let killed = cause(
        &zh,
        (9, "j1", &ended("exited", None, Some(9))),
        Some(("编译🔨", 0)),
    );
    assert_eq!(killed.line, "后台命令失败 · 编译🔨 · 信号 9");
    let stopped = cause(&zh, (9, "j1", &ended("timed_out", None, None)), None);
    assert_eq!(
        (stopped.title.as_str(), stopped.line.as_str()),
        ("", "后台命令已停止 · j1 · 超时已停止"),
        "表里没有标题的写任务编号"
    );
    let lines = "第一行\n第二行😀";
    let long = cause(
        &zh,
        (9, "j1", &ended("exited", Some(0), None)),
        Some((lines, 0)),
    );
    assert_eq!(
        long.line,
        format!("后台命令完成 · 第一行 {} · 3s", crate::sheet::ellipsis())
    );
    let agent = What::Agent {
        reason: "done",
        text: "报告📄".to_owned(),
        session: "s".to_owned(),
    };
    let done = cause(&zh, (12, "j2", &agent), Some(("查资料🔍", 65_000)));
    assert_eq!(
        (done.kind, done.line.as_str()),
        ("agent", "后台任务完成 · 查资料🔍 · 1m 05s")
    );
    let message = What::Message {
        text: "你好👋".to_owned(),
        session: "s".to_owned(),
    };
    let said = cause(&zh, (13, "j2", &message), Some(("查资料🔍", 0)));
    assert_eq!(
        (said.kind, said.line.as_str()),
        ("message", "从子代理 j2 收到消息")
    );
    let watched = What::Lines {
        text: "ok\n".to_owned(),
        lines: 3,
    };
    let batch = cause(&zh, (14, "j3", &watched), Some(("看日志👀", 0)));
    assert_eq!(
        (batch.kind, batch.line.as_str()),
        ("lines", "监视 · 看日志👀 · 3 行")
    );
    let en = Words::load("en").expect("编进程序的字");
    let english = cause(
        &en,
        (9, "j1", &ended("exited", Some(0), None)),
        Some(("nap", 0)),
    );
    assert!(english.line.contains("nap"), "{}", english.line);
}

/// 重试的进度（终端运行状态行的「重试 3/8：…」）：要重试时报 `waiting`（带状态码、等多久、终端那一句），模型又出字报一次 `resumed`，
/// 之后再没出字就结束的报 `gave_up`；没重试过的什么都不报。
#[test]
fn retry_progress_follows_the_status_line() {
    use super::Retrying;
    use lm2_core::turn::Failure;
    let zh = Words::load("zh").expect("编进程序的字");
    let mut retrying = Retrying::default();
    assert!(retrying.spoke().is_none(), "没重试过的出字不报");
    assert!(retrying.end().is_none());
    let limited = Failure {
        class: "rate_limited",
        detail: "HTTP 429: 慢一点😵 rate limited".to_owned(),
        wait_ms: Some(1_000),
    };
    let waiting = retrying.retry(&zh, (1, 8), &limited, 1_000);
    assert_eq!(waiting["state"], "waiting");
    assert_eq!(waiting["attempt"], 1);
    assert_eq!(waiting["limit"], 8);
    assert_eq!(waiting["waitMs"], 1_000);
    assert_eq!(waiting["class"], "rate_limited");
    assert_eq!(waiting["status"], 429);
    assert_eq!(waiting["line"], "重试 1/8：HTTP 429: 慢一点😵 rate limited");
    let resumed = retrying.spoke().expect("又出字了");
    assert_eq!(resumed["state"], "resumed");
    assert!(retrying.spoke().is_none(), "只报一次");
    assert!(retrying.end().is_none(), "恢复了的不算放弃");
    let away = Failure {
        class: "retryable",
        detail: "连接被拒绝".to_owned(),
        wait_ms: None,
    };
    let second = retrying.retry(&zh, (2, 8), &away, 2_000);
    assert!(second["status"].is_null(), "不是 HTTP 的错没有状态码");
    assert!(
        second["line"]
            .as_str()
            .is_some_and(|l| l.starts_with("重试 2/8："))
    );
    let gave_up = retrying.end().expect("重试了又没出字就结束");
    assert_eq!(gave_up["state"], "gave_up");
}

/// 核心给人看的一句提示（`Event::Notice`）：照语言写成终端弹的那一句，字段原样放进去（中文、表情）。
#[test]
fn a_core_notice_reads_like_the_terminal_toast() {
    let said = lm2_core::tools::Said {
        key: "core/mcp/tools-cut",
        fields: vec![
            ("server", "浏览器🌐".to_owned()),
            ("tools", "1000".to_owned()),
            ("kib", "64".to_owned()),
            ("mib", "4".to_owned()),
        ],
        one: false,
    };
    let zh = super::notice("zh", &said).expect("字表里有");
    assert_eq!(
        zh,
        "MCP 服务 浏览器🌐 的工具超过上限，超出的部分没有提供给 AI（每个服务最多 1000 个工具，每个工具最多 64 KiB，所有服务合计最多 4 MiB）"
    );
    assert!(
        super::notice("en", &said).is_some_and(|en| en.contains("浏览器🌐") && en.contains("MCP"))
    );
}
