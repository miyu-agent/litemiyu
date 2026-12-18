//! 子代理再派的（孙辈，一层层往下）也列进父会话的列表（2026-12-06 帮手九十八，约定第十一节「孙辈」，`jobs = 2`；终端主线 TR-1
//! 把框下面的子代理列表照树画了，孙辈能看、能切、能停）：一个会话自己派的照 [`super::snapshot`] 拼成一层，它的每个子代理派的
//! 另拼一层，这里把几层摊成一份，每一项带 `parent`（派它的那个子代理的任务编号；会话自己派的是 `null`），应用照它挂成树。

use super::{Ending, Words, label, order};
use crate::json::Value;

/// 几层摊成一份。`levels` 的第一项是会话自己的那一层（上一级是 `None`），别的是某个子代理派的那一层（上一级是它的任务编号）；
/// 每一层都是 [`super::snapshot`] 拼好的整份列表（`running`、`jobs`、`omitted`）。`running` 照会话自己那一层（终端底栏、会话
/// 列表上的「在跑」只看自己的）；`jobs` 照编号的先后（`j2`、`j2.1`、`j2.1.1`、`j3`：孙辈接在它的上一级后面）；`omitted` 是
/// 各层没列的加起来。
///
/// 被停下的子代理（人停的、撤回时停的……）连同它派的一起停：它的任务表收摊时，在跑的子代理记 `aborted`、在跑的后台命令记
/// `restarted`（`lm2_core::jobs::Jobs::close`），照字都会写成「上次退出时已停止」；这里照它上一级结束的原因写（同主线 TR-1 终端
/// 的 `Jobs::end_below`，终端的树只记子代理，这里后台命令也一样），一层层往下传。
#[must_use]
pub fn tree(words: &Words, levels: Vec<(Option<String>, Value)>) -> Value {
    let mut levels = levels.into_iter();
    let Some((_, mut top)) = levels.next() else {
        return Value::Null;
    };
    let mut items: Vec<Value> = take_jobs(&mut top, None);
    let mut omitted = top["omitted"].as_u64().unwrap_or(0);
    for (parent, mut level) in levels {
        let Some(parent) = parent else {
            continue;
        };
        omitted += level["omitted"].as_u64().unwrap_or(0);
        let mut kids = take_jobs(&mut level, Some(&parent));
        let stopped = items
            .iter()
            .find(|j| j["job"] == parent.as_str())
            .and_then(|j| j["reason"].as_str())
            .filter(|r| !matches!(*r, "done" | "aborted"))
            .map(str::to_owned);
        if let Some(reason) = stopped {
            for kid in kids.iter_mut().filter(|k| cut(&k["reason"])) {
                inherit(words, kid, &reason);
            }
        }
        items.extend(kids);
    }
    items.sort_by(|a, b| {
        order(
            a["job"].as_str().unwrap_or_default(),
            b["job"].as_str().unwrap_or_default(),
        )
    });
    if let Some(map) = top.as_object_mut() {
        map.insert("jobs".into(), Value::Array(items));
        map.insert("omitted".into(), omitted.into());
    }
    top
}

/// 上一级被停时它的任务表收摊记下的原因：子代理 `aborted`、后台命令 `restarted`。
fn cut(reason: &Value) -> bool {
    matches!(reason.as_str(), Some("aborted" | "restarted"))
}

/// 照上一级结束的原因改写一项的 `reason`、`label`（子代理另有 `status`）；`state` 两种都是 `stopped`，不变。
fn inherit(words: &Words, item: &mut Value, reason: &str) {
    let took = item["tookMs"].as_u64().unwrap_or(0);
    let end = Ending {
        reason: reason.to_owned(),
        ..Ending::default()
    };
    let said = label(words, Some(&end), took);
    let agent = item["kind"] == "agent";
    if let Some(map) = item.as_object_mut() {
        map.insert("reason".into(), reason.into());
        if agent {
            let status = super::super::agents::ended_text(words, false, &said);
            map.insert("status".into(), status.into());
        }
        map.insert("label".into(), said.into());
    }
}

/// 一层的 `jobs` 拿出来，每一项写上 `parent`。
fn take_jobs(level: &mut Value, parent: Option<&str>) -> Vec<Value> {
    let Some(Value::Array(jobs)) = level.as_object_mut().and_then(|m| m.remove("jobs")) else {
        return Vec::new();
    };
    jobs.into_iter()
        .map(|mut item| {
            if let Some(map) = item.as_object_mut() {
                map.insert("parent".into(), parent.map_or(Value::Null, Into::into));
            }
            item
        })
        .collect()
}

/// 帮手九十八：子代理再派的（孙辈）摊进父会话的列表：两层带后台命令、五层（连主会话，DP-1 的上限），parent、次序、`running`
/// 只数自己那一层、各层没列的加起来。
#[cfg(test)]
mod tests {
    use super::super::Words;
    use crate::json::{Value, from_str};

    fn tree(levels: Vec<(Option<String>, Value)>) -> Value {
        super::tree(&Words::load("zh").expect("编进程序的字"), levels)
    }

    fn level(running_agents: u64, omitted: u64, jobs: &[(&str, &str, &str)]) -> Value {
        let items: Vec<String> = jobs
            .iter()
            .map(|(job, kind, state)| {
                // 第三格是结束的原因（`running` 是在跑）：`done` 的 state 是 done，别的是 stopped。
                let (state, reason) = match *state {
                    "running" => ("running", "null".to_owned()),
                    "done" => ("done", r#""done""#.to_owned()),
                    other => ("stopped", format!(r#""{other}""#)),
                };
                format!(
                    r#"{{"job":"{job}","kind":"{kind}","title":"名字🌳{job}","state":"{state}","reason":{reason},"tookMs":3000,"label":"（原来的）"}}"#
                )
            })
            .collect();
        let text = format!(
            r#"{{"running":{{"commands":0,"agents":{running_agents}}},"jobs":[{}],"omitted":{omitted}}}"#,
            items.join(",")
        );
        from_str(&text).expect("JSON")
    }

    fn order(out: &Value) -> Vec<&str> {
        (out["jobs"].as_array().expect("数组").iter())
            .map(|j| j["job"].as_str().unwrap_or_default())
            .collect()
    }

    fn find<'a>(out: &'a Value, job: &str) -> &'a Value {
        let jobs = out["jobs"].as_array().expect("数组");
        jobs.iter().find(|j| j["job"] == job).expect("有这一项")
    }

    /// 两层：会话自己派的一个子代理（j1）、一条后台命令（j2）；j1 又派了两个子代理、一条后台命令。
    #[test]
    fn two_levels_get_parents_in_job_order() {
        let top = level(
            1,
            0,
            &[("j1", "agent", "running"), ("j2", "command", "running")],
        );
        let kid = level(
            1,
            0,
            &[
                ("j1.1", "agent", "running"),
                ("j1.2", "agent", "done"),
                ("j1.3", "command", "running"),
            ],
        );
        let out = tree(vec![(None, top), (Some("j1".into()), kid)]);
        assert_eq!(
            order(&out),
            ["j1", "j1.1", "j1.2", "j1.3", "j2"],
            "孙辈接在上一级后面"
        );
        assert_eq!(find(&out, "j1")["parent"], Value::Null);
        assert_eq!(find(&out, "j2")["parent"], Value::Null);
        assert_eq!(find(&out, "j1.1")["parent"], "j1");
        assert_eq!(
            find(&out, "j1.3")["parent"],
            "j1",
            "孙辈的后台命令也列、也有上一级"
        );
        assert_eq!(out["running"]["agents"], 1, "running 只数会话自己的");
        assert_eq!(out["running"]["commands"], 0);
        assert_eq!(find(&out, "j1.1")["title"], "名字🌳j1.1", "别的格原样");
        assert!(find(&out, "j1").get("nested").is_none(), "不另加别的格");
    }

    /// 五层（主会话加四层子代理，DP-1）：一层层的上一级对；`j10` 排在 `j9.1.1.1` 后面（照每一段的数比）；各层没列的加起来；
    /// 会话只有自己那一层时原样（只多 parent）。
    #[test]
    fn five_levels_and_omitted_adds_up() {
        let out = tree(vec![
            (
                None,
                level(
                    1,
                    2,
                    &[("j9", "agent", "running"), ("j10", "command", "done")],
                ),
            ),
            (
                Some("j9".into()),
                level(1, 1, &[("j9.1", "agent", "running")]),
            ),
            (
                Some("j9.1".into()),
                level(1, 0, &[("j9.1.1", "agent", "running")]),
            ),
            (
                Some("j9.1.1".into()),
                level(1, 0, &[("j9.1.1.1", "agent", "running")]),
            ),
        ]);
        assert_eq!(order(&out), ["j9", "j9.1", "j9.1.1", "j9.1.1.1", "j10"]);
        assert_eq!(find(&out, "j9.1.1.1")["parent"], "j9.1.1");
        assert_eq!(find(&out, "j9.1.1")["parent"], "j9.1");
        assert_eq!(find(&out, "j9.1")["parent"], "j9");
        assert_eq!(out["omitted"], 3);
        let alone = tree(vec![(None, level(0, 0, &[("j1", "command", "done")]))]);
        assert_eq!(order(&alone), ["j1"]);
        assert_eq!(find(&alone, "j1")["parent"], Value::Null);
    }

    /// 停中间一层（j1.1 人停的）：下面几层的回报写的是 `aborted`（子代理）、`restarted`（后台命令，帮手一百零四：原来漏了，
    /// 写成「上次退出时已停止」），照上一级的原因写成「已停止」（同 TR-1 终端），一层层往下；上一级自己是 `aborted`（上次退出时
    /// 停的）的照原样；没被停的那一支不动。
    #[test]
    fn kids_of_a_stopped_agent_take_its_reason() {
        let out = tree(vec![
            (
                None,
                level(0, 0, &[("j1", "agent", "done"), ("j2", "agent", "aborted")]),
            ),
            (
                Some("j1".into()),
                level(
                    0,
                    0,
                    &[("j1.1", "agent", "stopped"), ("j1.2", "agent", "done")],
                ),
            ),
            (
                Some("j1.1".into()),
                level(
                    0,
                    0,
                    &[
                        ("j1.1.1", "agent", "aborted"),
                        ("j1.1.2", "command", "restarted"),
                    ],
                ),
            ),
            (
                Some("j1.1.1".into()),
                level(0, 0, &[("j1.1.1.1", "agent", "aborted")]),
            ),
            (
                Some("j2".into()),
                level(
                    0,
                    0,
                    &[
                        ("j2.1", "agent", "aborted"),
                        ("j2.2", "command", "restarted"),
                    ],
                ),
            ),
        ]);
        for job in ["j1.1.1", "j1.1.2", "j1.1.1.1"] {
            let item = find(&out, job);
            assert_eq!(item["reason"], "stopped", "{job}");
            assert_eq!(item["state"], "stopped", "{job}");
            assert_eq!(item["label"], "（已停止）", "{job}");
        }
        assert_eq!(find(&out, "j1.1.1")["status"], "已停止");
        assert!(
            find(&out, "j1.1.2").get("status").is_none(),
            "后台命令没有 status"
        );
        assert_eq!(
            find(&out, "j2.1")["reason"],
            "aborted",
            "上一级是上次退出时停的：照原样"
        );
        assert_eq!(find(&out, "j2.1")["label"], "（原来的）");
        assert_eq!(
            find(&out, "j2.2")["reason"],
            "restarted",
            "上一级是上次退出时停的：下面的后台命令也照原样"
        );
        assert_eq!(find(&out, "j1.2")["reason"], "done");
    }
}
