//! 子代理状态行照树画（TR-1，2026-12-06 项目主人：「当我切换到一个有子代理的子代理会话，应该以 tree 形式显示子代理的子代理，
//! 如果我切换进子代理的子代理，那么我就无法再看到父级的其他同级会话」）：主会话派「团建队长」，队长再派「订餐😀」
//! （等工作目录里的 `go` 文件，最多等 60 秒，测试中途失败也自己退出）。停在主会话时队长收着、写「（+1）」（TR-2）；切进队长，
//! 孙辈那一行在队长下面、点得进去；切回主会话收回去；切进孙辈以后父辈、父辈的兄弟都还在；在它那一行按 `x` 停得掉（引擎照
//! 派它的那一张表停）。数据目录、家目录都在临时目录里，模型是本机的假服务器。

use crate::replies::{calls, runs, says, spawns};
use crate::support::{Session, served_by};

/// 子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";

/// 队长的交代：孙辈的请求里没有它。
const LEADER: &str = "Plan the team outing.";

fn reply(body: &str) -> String {
    let tool = body.contains(r#""role":"tool""#);
    let report = body.contains("<subagent-report");
    if body.contains(CHILD) && !body.contains(LEADER) {
        return if tool {
            says(&["订好了。"])
        } else {
            calls(
                "shell",
                r#"{"command":"sh -c 'i=0; until [ -e go ] || [ $i -ge 1200 ]; do sleep 0.05; i=$((i+1)); done'","description":"Wait for go"}"#,
            )
        };
    }
    if body.contains(CHILD) {
        return if report {
            says(&["队长收到回报。"])
        } else if tool {
            says(&["队长派出去了。"])
        } else {
            spawns(r#"{"description":"订餐😀","prompt":"Order food."}"#)
        };
    }
    if report {
        says(&["主会话看到回报。"])
    } else if tool {
        says(&["主会话派出去了。"])
    } else {
        spawns(&format!(
            r#"{{"description":"团建队长","prompt":"{LEADER}"}}"#
        ))
    }
}

#[test]
fn a_grandchild_hangs_under_its_parent_and_can_be_entered_and_stopped() {
    let base_url = served_by(reply);
    let session = Session::start(&base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("派个队长");
    session.press_enter();
    // 停在主会话（TR-2）：只有一层，队长收着、写它直接派的在跑的有一个。
    session.wait_for("○ 团建队长（+1）", "队长收着、写（+1）");
    assert!(
        !session.screen().contains("└ ○ 订餐😀"),
        "收着的孙辈不占行：\n{}",
        session.screen()
    );
    // 点队长那一行：切进它，它派的列在底下。
    let leader = session.row_of(0, "○ 团建队长（+1）").expect("队长那一行");
    session.click(12, leader);
    session.wait_for("子代理 · 团建队长", "切进了队长");
    session.wait_for("└ ○ 订餐😀", "孙辈列在队长下面");
    let screen = session.screen();
    assert!(
        !screen.contains("（+"),
        "这一路展开了，不写（+N）：\n{screen}"
    );
    let leader = session.row_of(0, "● 团建队长").expect("队长那一行");
    let kid = session.row_of(0, "└ ○ 订餐😀").expect("孙辈那一行");
    assert_eq!(kid, leader + 1, "孙辈紧挨在队长下面");
    session.shot("tree");
    // 点主会话那一行回去：收回去。
    let main = session.row_of(0, "○ 主会话").expect("主会话那一行");
    session.click(12, main);
    session.wait_for("○ 团建队长（+1）", "切回主会话：收回去");
    // 再切进队长，点孙辈那一行。
    let leader = session.row_of(0, "○ 团建队长（+1）").expect("队长那一行");
    session.click(12, leader);
    session.wait_for("└ ○ 订餐😀", "又展开了");
    let kid = session.row_of(0, "└ ○ 订餐😀").expect("孙辈那一行");
    // 点孙辈那一行：切进它的会话；父辈都还在。
    session.click(12, kid);
    session.wait_for("子代理 · 订餐😀", "切进了孙辈");
    session.wait_for("└ ● 订餐😀", "正在看的是它：实心圆");
    let screen = session.screen();
    assert!(
        screen.contains("○ 主会话") && screen.contains("○ 团建队长"),
        "主会话、队长都还在：\n{screen}"
    );
    session.wait_for("Wait for go", "它正在跑的那一步");
    // 键盘：输入框空着按 ↓ 进状态行（主会话那一行），再 ↓ 两下到孙辈，按 x 停掉它。
    session.press(b"\x1b[B");
    session.wait_for("❯ ○ 主会话", "焦点到了主会话那一行");
    session.press(b"\x1b[B");
    session.wait_for("❯ ○ 团建队长", "焦点到了队长（这一路展开着，不写（+N））");
    session.press(b"\x1b[B");
    session.wait_for("❯ └ ● 订餐😀", "焦点到了孙辈");
    session.press(b"x");
    session.wait_until(
        "孙辈停掉了（正在看它，留着写怎么结束的）",
        |s| {
            s.screen()
                .lines()
                .any(|l| l.contains("● 订餐😀") && l.contains("已停止"))
        },
    );
    let screen = session.screen();
    assert!(
        !screen.contains("任务已结束"),
        "没有被当成不认得的任务：\n{screen}"
    );
}

/// 第二条用的：队长派「小跑😀」，它头一次当场做完报回来；队长收到回报以后给它留言（`send_message`），它又跑起来，这一回等 `go`；
/// 队长收到第二次回报说一句。
const AGAIN: &str = "[[AGAIN]]";

fn woken(body: &str) -> String {
    let tool = body.contains(r#""role":"tool""#);
    let reports = body.matches("<subagent-report").count();
    if body.contains(CHILD) && !body.contains(LEADER) {
        // 小跑：头一次当场说完；被留言叫醒的那一轮跑一条等 `go` 的命令。
        return match (
            body.contains(AGAIN),
            body.matches(r#""role":"tool""#).count(),
        ) {
            (false, _) => says(&["第一次做完。"]),
            (true, 0) => calls(
                "shell",
                r#"{"command":"sh -c 'i=0; until [ -e go ] || [ $i -ge 1200 ]; do sleep 0.05; i=$((i+1)); done'","description":"Wait for go"}"#,
            ),
            (true, _) => says(&["第二次做完。"]),
        };
    }
    if body.contains(CHILD) {
        return match reports {
            0 if tool => says(&["队长派出去了。"]),
            // 队长在前台派（CT-3）：后台跑的 `tool agent` 要是赶在队长说完以后才连上通道，队长会先报上去（假模型当场答，这个
            // 先后不定）。前台派的没有那条后台命令占编号，小跑是 `j2.1`。
            0 => calls(
                "shell",
                &crate::replies::agent_front(
                    r#"{"description":"小跑😀","prompt":"Run once."}"#,
                    "Send a runner",
                ),
            ),
            1 if !body.contains(AGAIN) => runs(
                "send_message",
                &format!(r#"{{"to":"j2.1","message":"{AGAIN} 再做一次。"}}"#),
            ),
            1 => says(&["队长等第二次。"]),
            _ => says(&["队长收到第二次。"]),
        };
    }
    if body.contains("<subagent-report") {
        says(&["主会话看到回报。"])
    } else if tool {
        says(&["主会话派出去了。"])
    } else {
        spawns(&format!(
            r#"{{"description":"团建队长","prompt":"{LEADER}"}}"#
        ))
    }
}

/// 报完了又被留言叫醒的孙辈（引擎叫醒时不再交一次「派出去了」，推「一轮开了」）：它又跑起来时树里那一行回来，再报完时再消失。
#[test]
fn a_grandchild_woken_by_a_message_comes_back_in_the_tree() {
    let base_url = served_by(woken);
    let session = Session::start(&base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("派个队长");
    session.press_enter();
    // 切进队长（TR-2：停在主会话时孙辈收着），孙辈列在它底下。
    session.wait_for("○ 团建队长", "队长在跑");
    let leader = session.row_of(0, "○ 团建队长").expect("队长那一行");
    session.click(12, leader);
    session.wait_for("子代理 · 团建队长", "切进了队长");
    // 头一次它当场做完，那一行可能一闪而过；认的是第二轮正在跑的那一步（等 `go` 的命令）。
    session.wait_until(
        "被留言叫醒、又跑起来：孙辈那一行回来了",
        |s| {
            s.screen()
                .lines()
                .any(|l| l.contains("└ ○ 小跑😀") && l.contains("until [ -e go ]"))
        },
    );
    std::fs::write(session.work().join("go"), "").expect("写得进");
    session.wait_until("再报完：那一行又没了", |s| {
        !s.screen().contains("小跑😀")
    });
}
