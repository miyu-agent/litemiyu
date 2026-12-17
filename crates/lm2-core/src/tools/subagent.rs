//! `subagent`（阶段 3 P1，照 litemiyu `02f0b081` 的 `basesystem/subagent.rs`）：派一个子代理去做一件事。参数 `description`（短标题）、
//! `prompt`（整段交代）、`fork`、`model`（模型分级的哪一档，MP-1：没写的用父会话的模型；fork 的照父会话，不看它；那一档没填模型的
//! 照 `agent/no-tier-model.txt` 失败）；交给会话那一头派（[`crate::agents::Spawn`]），交回编号就返回，不等它做完。回报由子会话自己送来。
//! 别的参数不认，也不报错（旧会话里冻着的 `pool` 这些照不写办）。fork 出来的再 fork 照 `agent/no-fork.txt` 拒。

use super::common::{Kind, Want, serde_error, want};
use super::{Args, Done, Port, bad_args, failed, fill, line, ok, said};

pub(super) fn run(args: &Args, port: Option<&Port<'_>>) -> Result<Done, Done> {
    // 照旧程序 `basesystem/subagent.rs` 的 `Args` 读（serde）：读不过的那一句带位置（2026-11-28 帮手四十九，同 `common::Typed`）。
    const WANTS: [Want; 4] = [
        want("description", Kind::Str, true),
        want("prompt", Kind::Str, true),
        want("fork", Kind::Bool, false),
        want("model", Kind::Variant(&crate::setup::TIERS), false),
    ];
    if let Some(why) = serde_error("subagent", &args.raw, &WANTS) {
        return Err(bad_args(&why));
    }
    let description = args.need("description")?;
    let prompt = args.need("prompt")?;
    let not_started = || {
        failed(
            line(text!("agent/not-started.txt")),
            said("agent/not-started", &[]),
        )
    };
    let Some((port, agents)) = port.and_then(|p| p.agents.map(|a| (p, a))) else {
        return Err(not_started());
    };
    let fork = args.flag("fork");
    if fork && agents.forked() {
        return Err(failed(
            line(text!("agent/no-fork.txt")),
            said("agent/no-fork", &[]),
        ));
    }
    // 取值读的时候核对过了：只会是三档之一。
    let model = args
        .str("model")
        .and_then(|m| crate::setup::TIERS.iter().copied().find(|t| *t == m));
    let order = crate::agents::Order {
        description,
        prompt,
        fork,
        model,
        effort: port.effort,
    };
    let spawned = agents.spawn(&order, port.call).map_err(|e| match e {
        crate::agents::NotSpawned::Unset(tier, filled) => failed(
            {
                // 接着一句能用哪几档（CT-5d）；一档都没填的说不写 `model`。
                let mut text = fill(text!("agent/no-tier-model.txt"), &[("tier", tier)])
                    .trim_end()
                    .to_owned();
                text.push(' ');
                text.push_str(&match filled.is_empty() {
                    true => text!("agent/no-tier-set.txt").trim_end().to_owned(),
                    false => fill(
                        text!("agent/tiers-set.txt"),
                        &[("tiers", &filled.join(", "))],
                    )
                    .trim_end()
                    .to_owned(),
                });
                line(text)
            },
            said(unset_key(tier), &[]),
        ),
        crate::agents::NotSpawned::Failed => not_started(),
    })?;
    let job = spawned.job;
    // 给人看的那一句另记子会话、是不是 fork（界面照它记「派出去了一个子代理」，重开会话时照日志补发）。
    let mut fields = vec![
        ("job", job.clone()),
        ("title", description.to_owned()),
        ("session", spawned.session),
    ];
    if fork {
        fields.push(("fork", "true".to_owned()));
    }
    Ok(ok(
        started(&job, description),
        said("agent/started", &fields),
    ))
}

/// 那一档没填模型时给人看的那一句的编号（`resources/tui/human/basesystem/`）：一档一句，界面照语言写那一档的名字。
fn unset_key(tier: &str) -> &'static str {
    match tier {
        "flagship" => "agent/no-tier-model/flagship",
        "normal" => "agent/no-tier-model/normal",
        _ => "agent/no-tier-model/lite",
    }
}

/// 派出去时交给模型的那一句（`agent/started.txt` 填上编号 `job`、标题 `title`，末尾一个换行）。经命令派的，命令印的也就是
/// 它（后台跑的这样一条命令结束不叫醒，CT-9j，`jobs/spawned.rs`）。
pub(crate) fn started(job: &str, title: &str) -> String {
    line(fill(
        text!("agent/started.txt"),
        &[("job", job), ("title", title)],
    ))
}
