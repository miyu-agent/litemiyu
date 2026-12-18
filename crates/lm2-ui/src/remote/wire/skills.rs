//! 技能的列表和开关（`_litemiyu/skills/list`、`skills/set`，约定第二十一节）。

use super::{bad_value, obj};
use crate::json::Value;
use crate::remote::skills::Skill;
use crate::remote::{Refused, Remote};

fn skill(s: &Skill) -> Value {
    obj([
        ("name", s.name.as_str().into()),
        ("shown", s.shown.as_str().into()),
        ("summary", s.summary.as_str().into()),
        ("source", s.source.into()),
        ("on", s.on.into()),
    ])
}

/// `skills/list`：`{skills: [...], broken: [...]}`。
pub(super) fn list(remote: &Remote) -> Result<Value, Refused> {
    let listed = remote.skills()?;
    let skills: Vec<Value> = listed.skills.iter().map(skill).collect();
    let broken: Vec<Value> = listed.broken.into_iter().map(Value::from).collect();
    Ok(obj([("skills", skills.into()), ("broken", broken.into())]))
}

/// `skills/set`：`{name, on}`，回改完的那一个 `{skill}`。
pub(super) fn set(remote: &Remote, params: &Value) -> Result<Value, Refused> {
    let name = params["name"]
        .as_str()
        .filter(|n| !n.is_empty())
        .ok_or_else(|| bad_value("name"))?;
    let on = params["on"].as_bool().ok_or_else(|| bad_value("on"))?;
    let done = remote.set_skill(name, on)?;
    Ok(obj([("skill", skill(&done))]))
}
