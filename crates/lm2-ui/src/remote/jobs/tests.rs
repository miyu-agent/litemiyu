//! 后台任务的列表（帮手五十二）：照日志读出命令、退出码、时刻，照任务表认在不在跑；字照终端后台面板。

use lm2_core::jobs::Listed;
use lm2_core::record::read::{Call, JobNote, Kind, Record, Said};

use super::{ENDED, Live, Peek, Scan, Words, agent_output, command_output, snapshot};
use crate::json::Value;

mod inner;
mod pulse;

fn reply(calls: &[(&str, &str, &str)]) -> Record {
    Record {
        kind: Kind::Assistant,
        calls: (calls.iter())
            .map(|(id, name, args)| Call {
                id: (*id).into(),
                name: (*name).into(),
                args: (*args).into(),
            })
            .collect(),
        ..Record::default()
    }
}

fn result(call: &str, key: &str, fields: &[(&str, &str)], at: u64) -> Record {
    Record {
        kind: Kind::Tool,
        id: call.into(),
        at: Some(at),
        said: Some(Said {
            key: key.into(),
            one: false,
            fields: (fields.iter())
                .map(|(k, v)| ((*k).into(), (*v).into()))
                .collect(),
        }),
        ..Record::default()
    }
}

fn report(
    job: &str,
    report: &str,
    (exit, signal, ms): (Option<i64>, Option<i64>, Option<u64>),
    at: u64,
) -> Record {
    Record {
        kind: Kind::User,
        at: Some(at),
        job: Some(JobNote {
            job: job.into(),
            report: report.into(),
            exit,
            signal,
            ms,
            ..JobNote::default()
        }),
        ..Record::default()
    }
}

fn shell(command: &str, title: &str) -> String {
    let args = crate::json::Value::Object(
        [("command", command), ("description", title)]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), Value::from(v)))
            .collect(),
    );
    crate::json::to_string(&args).expect("JSON")
}

fn listed(job: &str, what: &'static str, ended: Option<&'static str>, took_ms: u64) -> Listed {
    Listed {
        job: job.into(),
        what,
        title: String::new(),
        ended,
        took_ms,
    }
}

fn take(words: &Words, scan: &Scan, listed: &[Listed], running: &[&str], now: u64) -> Value {
    let known = |job: &str| Some(running.contains(&job));
    let peek = |_: &str| {
        Some(Peek {
            reply: None,
            this_turn: true,
            working: true,
            doing: vec!["read".into()],
            ..Peek::default()
        })
    };
    let live = Live {
        listed,
        known: &known,
        peek: &peek,
        doing: &|_| None,
        talkable: &|_| false,
        now,
    };
    snapshot(words, scan, &live)
}

/// 一条在跑、一条退出 0、一条退出 2、一条被人停的：命令从调用参数读，退出码、时刻从回报读，在跑的用时照任务表；字照终端面板。
#[test]
fn commands_read_their_command_exit_and_times_from_the_log() {
    let zh = Words::load("zh").expect("编进程序的字");
    let mut scan = Scan::default();
    scan.feed(&reply(&[
        ("c1", "shell", &shell("sleep 30; echo 完成🎉", "睡三十秒😴")),
        ("c2", "shell", &shell("make 测试", "跑测试")),
        ("c3", "shell", &shell("ls", "列一下")),
    ]));
    scan.feed(&result("c1", "shell/background", &[("job", "j1")], 1_000));
    scan.feed(&result("c2", "shell/background", &[("job", "j2")], 1_100));
    scan.feed(&result("c3", "shell/moved", &[("job", "j3")], 1_200));
    scan.feed(&reply(&[("c4", "shell", &shell("tail -f 日志", "看日志"))]));
    scan.feed(&result("c4", "shell/background", &[("job", "j4")], 1_300));
    scan.feed(&report("j2", "exited", (Some(0), None, Some(3_000)), 4_100));
    scan.feed(&report("j3", "exited", (Some(2), None, Some(500)), 1_700));
    scan.feed(&report("j4", "stopped", (None, None, Some(900)), 2_200));
    assert!(scan.open.is_empty(), "出了结果的调用放掉");
    let now = 3_300;
    let out = take(
        &zh,
        &scan,
        &[listed("j1", "command", None, 2_300)],
        &["j1"],
        now,
    );
    assert_eq!(out["running"]["commands"], 1);
    assert_eq!(out["running"]["agents"], 0);
    assert_eq!(out["omitted"], 0);
    let jobs = out["jobs"].as_array().expect("数组");
    assert_eq!(jobs.len(), 4);
    let j1 = &jobs[0];
    assert_eq!(j1["job"], "j1");
    assert_eq!(j1["kind"], "command");
    assert_eq!(j1["title"], "睡三十秒😴");
    assert_eq!(j1["command"], "sleep 30; echo 完成🎉");
    assert_eq!(j1["state"], "running");
    assert_eq!(j1["reason"], Value::Null);
    assert_eq!(j1["startedAt"], 1_000);
    assert_eq!(j1["endedAt"], Value::Null);
    assert_eq!(j1["tookMs"], 2_300);
    assert_eq!(j1["label"], "（运行中 2s）");
    assert!(j1.get("session").is_none(), "命令不带子代理的几格");
    let j2 = &jobs[1];
    assert_eq!(
        (&j2["state"], &j2["exitCode"], &j2["tookMs"]),
        (&"done".into(), &0.into(), &3_000.into())
    );
    assert_eq!(
        (&j2["endedAt"], &j2["label"]),
        (&4_100.into(), &"（完成 3s）".into())
    );
    let j3 = &jobs[2];
    assert_eq!(
        (&j3["state"], &j3["exitCode"], &j3["label"]),
        (&"failed".into(), &2.into(), &"（失败 · 退出码 2）".into())
    );
    assert_eq!(j3["command"], "ls", "前台跑久了挪到后台的同样");
    let j4 = &jobs[3];
    assert_eq!(
        (&j4["state"], &j4["reason"], &j4["label"]),
        (&"stopped".into(), &"stopped".into(), &"（已停止）".into())
    );
    assert_eq!(j4["command"], "tail -f 日志");
    let en = Words::load("en").expect("编进程序的字");
    let out = take(
        &en,
        &scan,
        &[listed("j1", "command", None, 2_300)],
        &["j1"],
        now,
    );
    assert_ne!(out["jobs"][0]["label"], "（运行中 2s）", "照界面语言");
}

/// 信号杀掉的、超时、撤回时停的、上次退出时停的：状态和字照终端面板。
#[test]
fn every_ending_has_the_panel_words() {
    let zh = Words::load("zh").expect("编进程序的字");
    let mut scan = Scan::default();
    let cases = [
        (
            "j1",
            "exited",
            (None, Some(9), None),
            "failed",
            "（失败 · 信号 9）",
        ),
        (
            "j2",
            "timed_out",
            (None, None, None),
            "stopped",
            "（超时已停止）",
        ),
        (
            "j3",
            "undone",
            (None, None, None),
            "stopped",
            "（撤回时已停止）",
        ),
        (
            "j4",
            "aborted",
            (None, None, None),
            "stopped",
            "（上次退出时已停止）",
        ),
        (
            "j5",
            "too_large",
            (None, None, None),
            "stopped",
            "（输出太大已停止）",
        ),
    ];
    for (i, (job, reason, end, ..)) in cases.iter().enumerate() {
        let call = format!("c{i}");
        scan.feed(&reply(&[(&call, "shell", &shell("yes 🙂", "刷屏"))]));
        scan.feed(&result(&call, "shell/background", &[("job", job)], 100));
        scan.feed(&report(job, reason, *end, 200));
    }
    let out = take(&zh, &scan, &[], &[], 300);
    for (i, (job, _, _, state, label)) in cases.iter().enumerate() {
        let one = &out["jobs"][i];
        assert_eq!(one["job"], *job);
        assert_eq!(
            (&one["state"], &one["label"]),
            (&(*state).into(), &(*label).into()),
            "{job}"
        );
        assert_eq!(one["tookMs"], 100, "没记用时的照回报的时刻减派出的时刻");
    }
}

/// 派出去的那一步刚跑完、结果还没写进日志：照交来的记，命令照已经读到的调用；结果写进来以后不重复。表里有、日志里还没有的也列。
#[test]
fn a_job_shows_before_its_result_lands_and_once_after() {
    let zh = Words::load("zh").expect("编进程序的字");
    let mut scan = Scan::default();
    scan.feed(&reply(&[("c1", "shell", &shell("sleep 30", "睡一会儿💤"))]));
    let field = |name: &str| (name == "job").then(|| "j1".to_owned());
    scan.dispatched("c1", "shell/background", &field, 5_000);
    let out = take(
        &zh,
        &scan,
        &[listed("j1", "command", None, 10)],
        &["j1"],
        5_010,
    );
    assert_eq!(out["jobs"][0]["command"], "sleep 30");
    assert_eq!(out["jobs"][0]["title"], "睡一会儿💤");
    scan.feed(&result("c1", "shell/background", &[("job", "j1")], 5_002));
    assert_eq!(scan.seen().len(), 1);
    assert_eq!(scan.seen()[0].at, Some(5_000), "先交来的时刻不换");
    let mut only = listed("j2", "command", None, 40);
    only.title = "还没写进日志的📦".into();
    let out = take(
        &zh,
        &scan,
        &[listed("j1", "command", None, 20), only],
        &["j1", "j2"],
        5_020,
    );
    let j2 = &out["jobs"][1];
    assert_eq!(
        (&j2["job"], &j2["title"], &j2["command"]),
        (&"j2".into(), &"还没写进日志的📦".into(), &Value::Null)
    );
    assert_eq!(j2["startedAt"], 4_980);
    assert_eq!(out["running"]["commands"], 2);
}

/// 子代理：名字、子会话、fork 照派它那一步给人看的那一句；在跑的带它这一步在调的工具；报完了的 `done`；又被叫起来的照表算在跑。
#[test]
fn agents_carry_their_session_and_activity() {
    let zh = Words::load("zh").expect("编进程序的字");
    let mut scan = Scan::default();
    scan.feed(&reply(&[("a1", "agent", "{}"), ("a2", "agent", "{}")]));
    let fields: &[(&str, &str)] = &[("job", "j1"), ("title", "查测试🧪"), ("session", "s-1")];
    scan.feed(&result("a1", "agent/started", fields, 10));
    let fields: &[(&str, &str)] = &[
        ("job", "j2"),
        ("title", "分身"),
        ("session", "s-2"),
        ("fork", "1"),
    ];
    scan.feed(&result("a2", "agent/started", fields, 20));
    scan.feed(&report("j2", "done", (None, None, None), 4_020));
    let out = take(
        &zh,
        &scan,
        &[listed("j1", "agent", None, 990)],
        &["j1"],
        1_000,
    );
    assert_eq!(out["running"]["agents"], 1);
    assert_eq!(out["running"]["commands"], 0);
    let j1 = &out["jobs"][0];
    assert_eq!(
        (&j1["kind"], &j1["title"], &j1["session"], &j1["fork"]),
        (
            &"agent".into(),
            &"查测试🧪".into(),
            &"s-1".into(),
            &false.into()
        )
    );
    assert_eq!(j1["command"], Value::Null);
    assert_eq!(j1["activity"]["working"], true);
    assert_eq!(j1["activity"]["tools"][0], "read");
    let j2 = &out["jobs"][1];
    assert_eq!(
        (&j2["state"], &j2["fork"], &j2["label"]),
        (&"done".into(), &true.into(), &"（完成 4s）".into())
    );
    assert!(j2.get("activity").is_none(), "报完了的不带");
    // 第十五节：这一次运行里没见过它跑的，状态行那一列空着；报完了的写「完成」。
    assert_eq!((&j1["status"], &j2["status"]), (&"".into(), &"完成".into()));
    // 见过它跑的：activity 另带在做什么，状态行那一列照终端写。
    let known = |job: &str| Some(job == "j1");
    let peek = |_: &str| Some(Peek::default());
    let doing = |job: &str| {
        (job == "j1").then(|| {
            let extra =
                crate::remote::wire::obj([("doing", "replying".into()), ("tokens", 42.into())]);
            (extra, "回答中".to_owned())
        })
    };
    let listed = [listed("j1", "agent", None, 990)];
    let live = Live {
        listed: &listed,
        known: &known,
        peek: &peek,
        doing: &doing,
        talkable: &|s| !s.is_empty(),
        now: 1_000,
    };
    let out = snapshot(&zh, &scan, &live);
    let j1 = &out["jobs"][0];
    // 能不能往里说话照子会话编号问（帮手一百二十）。
    assert_eq!(j1["talkable"], j1["session"].is_string(), "{out}");
    assert_eq!(
        (&j1["status"], &j1["activity"]["doing"]),
        (&"回答中".into(), &"replying".into())
    );
    assert_eq!(
        (&j1["activity"]["tokens"], &j1["activity"]["working"]),
        (&42.into(), &false.into())
    );
    let out = take(&zh, &scan, &[], &["j1", "j2"], 5_000);
    assert_eq!(
        out["jobs"][1]["state"], "running",
        "父会话又发话叫起来的照表算在跑"
    );
}

/// 结束的最多列 [`ENDED`] 个（最近的），在跑的全列；编号照数的大小排（`j9` 在 `j10` 前面）。
#[test]
fn old_ended_jobs_are_counted_not_listed() {
    let zh = Words::load("zh").expect("编进程序的字");
    let mut scan = Scan::default();
    for n in 1..=ENDED + 6 {
        let (call, job) = (format!("c{n}"), format!("j{n}"));
        scan.feed(&reply(&[(&call, "shell", &shell("true", "第 n 条✅"))]));
        scan.feed(&result(
            &call,
            "shell/background",
            &[("job", &job)],
            n as u64,
        ));
        if n != 3 {
            scan.feed(&report(
                &job,
                "exited",
                (Some(0), None, Some(1)),
                n as u64 + 1,
            ));
        }
    }
    let out = take(&zh, &scan, &[], &["j3"], 1_000);
    let jobs = out["jobs"].as_array().expect("数组");
    assert_eq!(out["omitted"], 5);
    assert_eq!(jobs.len(), ENDED + 1);
    assert_eq!(jobs[0]["job"], "j3", "最早的那几个里在跑的照列");
    assert_eq!(jobs[1]["job"], "j7");
    assert_eq!(jobs[3]["job"], "j9");
    assert_eq!(jobs[4]["job"], "j10");
}

#[test]
fn outputs_have_the_panel_notes() {
    let zh = Words::load("zh").expect("编进程序的字");
    let out = command_output(
        &zh,
        ("j1", true),
        (Some("第 1 行🙂\n"), Some(14), false),
        1024,
    );
    assert_eq!(
        (&out["text"], &out["size"], &out["truncated"], &out["note"]),
        (
            &"第 1 行🙂\n".into(),
            &14.into(),
            &false.into(),
            &Value::Null
        )
    );
    let out = command_output(
        &zh,
        ("j1", false),
        (Some("尾巴"), Some(100_000), false),
        1024,
    );
    assert_eq!(out["truncated"], true, "前面还有没给的");
    let out = command_output(&zh, ("j1", false), (Some(""), Some(0), false), 1024);
    assert_eq!(out["note"], "没有输出");
    let out = command_output(&zh, ("j1", false), (Some("旧的"), Some(9), true), 1024);
    assert_eq!((&out["text"], &out["cleared"]), (&"".into(), &true.into()));
    assert_eq!(out["note"], "输出已清理：这个会话的后台输出总量超过了上限");
    let peek = Peek {
        reply: Some("查完了：3 个函数没有测试🧪".into()),
        this_turn: true,
        working: false,
        doing: Vec::new(),
        ..Peek::default()
    };
    let out = agent_output("j2", &peek, Some("s-2"), 1024);
    assert_eq!(
        (&out["kind"], &out["running"], &out["text"]),
        (
            &"agent".into(),
            &false.into(),
            &"查完了：3 个函数没有测试🧪".into()
        )
    );
    assert_eq!(
        (&out["thisTurn"], &out["session"], &out["truncated"]),
        (&true.into(), &"s-2".into(), &false.into())
    );
    let out = agent_output("j2", &peek, None, 9);
    assert_eq!(
        (&out["text"], &out["truncated"]),
        (&"查完了".into(), &true.into())
    );
}
