//! 树怎么排（TR-1）：两层、三层、五层以上；正在看孙辈时父辈的兄弟还在；报完了的父亲下面有在跑的孩子；连线的「弟弟」记号。
//! 收放（TR-2）：只展开主会话到正在看的那一个这一路，别的收着、写「（+N）」。

use std::time::Instant;

use crate::core::{ChildEnd, JobStart};
use crate::jobs::Jobs;

fn start(job: &str, title: &str) -> JobStart {
    JobStart {
        call_id: format!("call_{job}"),
        job: job.into(),
        agent: true,
        title: title.into(),
        session: Some(format!("s-{job}")),
        fork: false,
        at: None,
    }
}

fn end(job: &str) -> ChildEnd {
    ChildEnd {
        job: job.into(),
        session: format!("s-{job}"),
        reason: "done".into(),
        text: String::new(),
        at: None,
    }
}

/// 一行写成「层数 名字 线」：线是各层的 `│`／空格接 `├`／`└`（第 1 层没有）；收着的（TR-2）后面接「+N」。
fn rows(jobs: &Jobs, viewing: Option<&str>) -> Vec<String> {
    jobs.tree(viewing)
        .iter()
        .map(|b| {
            let mut line: String = b
                .guides
                .iter()
                .map(|g| if *g { '│' } else { ' ' })
                .collect();
            if b.depth > 1 {
                line.push(if b.last { '└' } else { '├' });
            }
            let fold = match b.folded {
                0 => String::new(),
                n => format!(" +{n}"),
            };
            format!("{} {} {line}{fold}", b.depth, b.job.title)
        })
        .collect()
}

/// 主会话派「团建队长😀」「另一个」；队长派「调研场地」「订餐」；调研场地派「查交通」。
fn family() -> Jobs {
    let now = Instant::now();
    let mut jobs = Jobs::default();
    jobs.start(&start("j1", "团建队长😀"), "团建队长😀".into(), now);
    jobs.start(&start("j2", "另一个"), "另一个".into(), now);
    jobs.start_nested("s-j1", &start("j1.1", "调研场地"), now);
    jobs.start_nested("s-j1", &start("j1.2", "订餐"), now);
    jobs.start_nested("s-j1.1", &start("j1.1.1", "查交通"), now);
    jobs
}

#[test]
fn three_levels_hang_under_their_parents_with_guides() {
    let jobs = family();
    // 正在看查交通：主会话到它这一路都展开（TR-2）。
    assert_eq!(
        rows(&jobs, Some("s-j1.1.1")),
        [
            "1 团建队长😀 ",
            "2 调研场地 ├",
            "3 查交通 │└",
            "2 订餐 └",
            "1 另一个 ",
        ]
    );
    let listed: Vec<&str> = jobs
        .listed(Some("s-j1.1.1"))
        .iter()
        .map(|j| j.id.as_str())
        .collect();
    assert_eq!(
        listed,
        ["j1", "j1.1", "j1.1.1", "j1.2", "j2"],
        "压平的一列同树的先后"
    );
}

/// TR-2（2026-12-06 项目主人：「是切到有（+N）的那个会话才会显示树啊」）：停在主会话只有一层，收着的写它直接派的在跑的有几个；
/// 切进队长，它的孩子列在底下，孩子里有孩子的照旧收着；切进孙辈，一路都展开；切回主会话收回去。
#[test]
fn only_the_path_to_the_viewed_session_is_open() {
    let jobs = family();
    assert_eq!(
        rows(&jobs, None),
        ["1 团建队长😀  +2", "1 另一个 "],
        "停在主会话：只数直接派的（调研场地、订餐），不数孙辈查交通"
    );
    assert_eq!(
        rows(&jobs, Some("s-j1")),
        ["1 团建队长😀 ", "2 调研场地 ├ +1", "2 订餐 └", "1 另一个 ",],
        "切进队长：它的孩子列着，调研场地收着"
    );
    assert_eq!(
        rows(&jobs, Some("s-j2")),
        ["1 团建队长😀  +2", "1 另一个 "],
        "切进旁支：队长那一支收着"
    );
    assert_eq!(
        rows(&jobs, Some("s-j1.1")),
        [
            "1 团建队长😀 ",
            "2 调研场地 ├",
            "3 查交通 │└",
            "2 订餐 └",
            "1 另一个 ",
        ],
        "切进调研场地：它的孩子展开"
    );
    assert_eq!(rows(&jobs, None).len(), 2, "切回主会话：收回去");
}

#[test]
fn two_levels_and_background_commands_of_children_are_not_listed() {
    let now = Instant::now();
    let mut jobs = Jobs::default();
    jobs.start(&start("j1", "队长"), "队长".into(), now);
    jobs.start_nested("s-j1", &start("j1.1", "孩子"), now);
    let mut command = start("j1.2", "sleep 9");
    command.agent = false;
    command.session = None;
    jobs.start_nested("s-j1", &command, now);
    // 同一个编号又来一次不重记。
    jobs.start_nested("s-j1", &start("j1.1", "孩子"), now);
    assert_eq!(rows(&jobs, Some("s-j1")), ["1 队长 ", "2 孩子 └"]);
    assert_eq!(rows(&jobs, None), ["1 队长  +1"], "后台命令不数进（+N）");
}

#[test]
fn viewing_a_grandchild_keeps_the_whole_tree_and_its_ended_elders() {
    let mut jobs = family();
    let now = Instant::now();
    // 调研场地派的查交通报完了，调研场地自己也报完了：正在看查交通，这条路上的都留着；订餐、另一个照旧在。
    jobs.report_nested(&end("j1.1.1"), now);
    jobs.report_nested(&end("j1.1"), now);
    assert_eq!(
        rows(&jobs, Some("s-j1.1.1")),
        [
            "1 团建队长😀 ",
            "2 调研场地 ├",
            "3 查交通 │└",
            "2 订餐 └",
            "1 另一个 ",
        ]
    );
    // 不看它了：报完了的那两个不再列、不再数。
    assert_eq!(rows(&jobs, None), ["1 团建队长😀  +1", "1 另一个 "]);
}

#[test]
fn an_ended_parent_with_a_running_child_stays() {
    // 调研场地报完了（下面那时没有在跑的），后来被留言叫醒又派了一个：它下面有在跑的，这一路都留着；收着时也数上它。
    let now = Instant::now();
    let mut jobs = Jobs::default();
    jobs.start(&start("j1", "团建队长😀"), "团建队长😀".into(), now);
    jobs.start_nested("s-j1", &start("j1.1", "调研场地"), now);
    jobs.report_nested(&end("j1.1"), now);
    jobs.report(&end("j1"), now);
    jobs.start_nested("s-j1.1", &start("j1.1.1", "查交通"), now);
    assert_eq!(
        rows(&jobs, Some("s-j1.1.1")),
        ["1 团建队长😀 ", "2 调研场地 └", "3 查交通  └"],
        "下面还有在跑的，这一路都留着"
    );
    assert_eq!(
        rows(&jobs, None),
        ["1 团建队长😀  +1"],
        "收着时也看得出下面还有"
    );
}

#[test]
fn six_levels_deep_are_all_listed() {
    let now = Instant::now();
    let mut jobs = Jobs::default();
    jobs.start(&start("j1", "第1层"), "第1层".into(), now);
    let mut parent = "j1".to_owned();
    for depth in 2..=6 {
        let id = format!("{parent}.1");
        jobs.start_nested(
            &format!("s-{parent}"),
            &start(&id, &format!("第{depth}层")),
            now,
        );
        // 每一层再多一个弟弟，往下的各行在它那一列画 `│`。
        if depth < 6 {
            let other = format!("{parent}.2");
            jobs.start_nested(
                &format!("s-{parent}"),
                &start(&other, &format!("弟{depth}")),
                now,
            );
        }
        parent = id;
    }
    let got = rows(&jobs, Some("s-j1.1.1.1.1.1"));
    assert_eq!(
        got,
        [
            "1 第1层 ",
            "2 第2层 ├",
            "3 第3层 │├",
            "4 第4层 ││├",
            "5 第5层 │││├",
            "6 第6层 ││││└",
            "5 弟5 │││└",
            "4 弟4 ││└",
            "3 弟3 │└",
            "2 弟2 └",
        ]
    );
}

/// 停掉一个中间的（它报回来的是「已停止」）：下面几层停的那一下不再一个个报上来，跟着一起结束，不留着假装在跑。
#[test]
fn stopping_a_middle_agent_ends_everything_below_it() {
    let mut jobs = family();
    let now = Instant::now();
    let mut stopped = end("j1.1");
    stopped.reason = "stopped".into();
    jobs.report_nested(&stopped, now);
    assert_eq!(
        rows(&jobs, Some("s-j1")),
        ["1 团建队长😀 ", "2 订餐 └", "1 另一个 "],
        "调研场地和它下面的查交通都不列了"
    );
    let mut top = end("j1");
    top.reason = "stopped".into();
    jobs.report(&top, now);
    assert_eq!(
        rows(&jobs, None),
        ["1 另一个 "],
        "停掉第一层：下面的都跟着结束"
    );
}

/// 报完了又被留言叫醒的（引擎不再交一次「派出去了」，任务表说它又在跑了，SA-1a）：树里那一行回来，再报完时再结束；主会话直接派的、
/// 孙辈都一样。被停掉的不算回来。
#[test]
fn a_reported_agent_woken_again_comes_back_until_it_reports_again() {
    // 正在看调研场地（j1.1）：队长、调研场地这一路展开。
    let view = Some("s-j1.1");
    let mut jobs = family();
    let now = Instant::now();
    jobs.report_nested(&end("j1.2"), now);
    jobs.report(&end("j2"), now);
    assert_eq!(
        rows(&jobs, view),
        ["1 团建队长😀 ", "2 调研场地 └", "3 查交通  └"]
    );
    assert_eq!(rows(&jobs, None), ["1 团建队长😀  +1"], "报完的不再数");
    jobs.running("s-j1.2", true, now);
    jobs.running("s-j2", true, now);
    assert_eq!(
        rows(&jobs, view),
        [
            "1 团建队长😀 ",
            "2 调研场地 ├",
            "3 查交通 │└",
            "2 订餐 └",
            "1 另一个 ",
        ],
        "叫醒了：两层的都回来"
    );
    assert_eq!(
        rows(&jobs, None),
        ["1 团建队长😀  +2", "1 另一个 "],
        "叫醒的再数上"
    );
    jobs.report_nested(&end("j1.2"), now);
    jobs.report(&end("j2"), now);
    assert_eq!(rows(&jobs, view).len(), 3, "再报完：再结束");
    let mut stopped = end("j1.1.1");
    stopped.reason = "stopped".into();
    jobs.report_nested(&stopped, now);
    jobs.running("s-j1.1.1", true, now);
    assert_eq!(
        rows(&jobs, view),
        ["1 团建队长😀 ", "2 调研场地 └"],
        "被停掉的不算回来"
    );
}
