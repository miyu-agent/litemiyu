//! 门面的模型这一层（2026-12-04 帮手四十二，约定「核心经 ACP 补的几样（续）」第四节）：给一家手动加一个模型、改一个模型的
//! 输入类型、上下文窗口、最大输出、思考程度、温度，删手动加的。照设置页「供应商和模型」的模型编辑窗算：造同一个编辑窗
//! （[`forms::model`]），把应用给的值填进窗里的那几行，交给同一个 [`apply::apply`] 算要改的几项；删照「删除」那一下
//! （[`apply::deletes`]，只删 [`Model::custom`] 的，同终端的 `not_custom`）。
//!
//! 列表里每个模型这五项的「写了的、继承的、从哪来」也照编辑窗那一份数据取（[`Data`] 里的资料、[`from`] 的来源名）：继承的值是
//! 把配置里写了的这几项去掉以后照同一份规则重拼出来的（同终端里把一项清空、存了以后编辑窗暗着写的那个）。

use crate::compat::config::Value;
use crate::compat::config::key::fill;
use crate::compat::models::facts::{Facts, merged};
use crate::compat::providers::lists;
use crate::compat::settings::catalog::Catalog;
use crate::compat::settings::{Edit, Snapshot};
use crate::settings::models::apply;
use crate::settings::models::data::{Data, Model, from};
use crate::settings::models::forms::{self, Field, Form, Val};
use crate::settings::models::pick::Delete;

use super::edit::put_text;
use super::{Refused, Remote};

/// 编辑窗里能改的那五项在配置里的叶子名（`providers.<id>.models.<model>.<叶子>`）。
const LEAVES: [&str; 5] = ["inputs", "window", "max_output", "effort", "temperature"];

/// 一项：现在用的、写了的、不写时继承的、继承的从哪来（`catalog`、`provider`、`default`；推不出这一家的是 `None`）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Item<T> {
    pub value: Option<T>,
    pub own: Option<T>,
    pub inherited: Option<T>,
    pub source: Option<&'static str>,
}

/// 一个模型编辑窗里的那五项，和这个模型收不收温度（目录说不收的是假，终端这一行改不了）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Items {
    pub inputs: Item<Vec<String>>,
    pub window: Item<u64>,
    pub max_output: Item<u64>,
    pub effort: Item<String>,
    pub temperature: Item<f64>,
    pub takes_temperature: bool,
}

/// 改一个模型：外层 `None` 的不动，内层 `None` 的恢复成不写（照继承的）。数照编辑窗里打的字给（`128k`、`0.7`）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelChange {
    pub inputs: Option<Option<Vec<String>>>,
    pub window: Option<Option<String>>,
    pub max_output: Option<Option<String>>,
    pub effort: Option<Option<String>>,
    pub temperature: Option<Option<String>>,
}

impl Remote {
    /// 给 `provider` 加一个模型 `model`（同设置页选中一家按 `n`），`change` 里给了的几项一起写。配置里已经有这张表的（旧版加的、
    /// 没有 `added`，报得出列表的那一家不列）：同设置页（主线 MM-2），输入类型只在给了 `inputs` 时照给的写，没给的照留原来写的。
    ///
    /// # Errors
    ///
    /// 配置读不懂；没有这一家；名字空着、太长、有控制字符、这一家已经列着；值不收；写不进。
    pub fn add_model(
        &self,
        provider: &str,
        model: &str,
        change: &ModelChange,
    ) -> Result<(), Refused> {
        let snapshot = self.read()?;
        let (data, _) = self.data(&snapshot);
        if data.provider(provider).is_none() {
            return Err(Refused::new("provider", "unknown_provider", None));
        }
        let mut form = forms::model(&data, &snapshot.written, provider, None);
        put_text(&mut form, Field::Model, model);
        if change.inputs.is_some() {
            given(&mut form, Field::Inputs);
        }
        let extra = self.fill(&mut form, change, &snapshot, provider, model)?;
        self.save_model(&form, &data, &snapshot, extra)
    }

    /// 改 `provider` 的模型 `model` 给了的几项（同设置页模型编辑窗里改完按 `s`）。
    ///
    /// # Errors
    ///
    /// 配置读不懂；没有这一家、这一家没有列这个模型；值不收；写不进。
    pub fn update_model(
        &self,
        provider: &str,
        model: &str,
        change: &ModelChange,
    ) -> Result<(), Refused> {
        let snapshot = self.read()?;
        let (data, _) = self.data(&snapshot);
        self.listed_model(&data, provider, model)?;
        let mut form = forms::model(&data, &snapshot.written, provider, Some(model));
        let extra = self.fill(&mut form, change, &snapshot, provider, model)?;
        self.save_model(&form, &data, &snapshot, extra)
    }

    /// 删 `provider` 的模型 `model`（同设置页「删除」）：只删手动加的，配置里它那一张表全删掉；指着它的默认模型、模型分级一并清掉
    /// （DP-1），交回清掉了的配置键。
    ///
    /// # Errors
    ///
    /// 配置读不懂；没有这一家、这一家没有列这个模型；不是手动加的；写不进。
    pub fn remove_model(&self, provider: &str, model: &str) -> Result<Vec<String>, Refused> {
        let snapshot = self.read()?;
        let (data, _) = self.data(&snapshot);
        if !self.listed_model(&data, provider, model)?.custom() {
            let said = self.texts.models.status("not_custom");
            return Err(Refused::new("model", "not_custom", Some(said)));
        }
        let ask = Delete::Model(provider.to_string(), model.to_string());
        let deleted = apply::deletes(&ask, &snapshot.written);
        let cleared = super::edit::cleared_keys(&deleted);
        self.commit(&snapshot, deleted.edits, None, "model")?;
        Ok(cleared)
    }

    /// 这一家列着的模型 `model`；没有这一家、没有列它的不收。
    fn listed_model<'a>(
        &self,
        data: &'a Data,
        provider: &str,
        model: &str,
    ) -> Result<&'a Model, Refused> {
        if data.provider(provider).is_none() {
            return Err(Refused::new("provider", "unknown_provider", None));
        }
        data.model(&format!("{provider}/{model}"))
            .map(|(_, m)| m)
            .ok_or_else(|| Refused::new("model", "unknown_model", None))
    }

    /// 应用给的几项填进编辑窗（同人在窗里打字、勾选、换档）。窗里改不了的另交回要直接改的几项（不收温度的模型写着的温度给
    /// `null`：去掉）。
    fn fill(
        &self,
        form: &mut Form,
        change: &ModelChange,
        snapshot: &Snapshot,
        provider: &str,
        model: &str,
    ) -> Result<Vec<Edit>, Refused> {
        let names = &self.texts.models;
        if let Some(inputs) = &change.inputs {
            let wanted = inputs.as_deref().unwrap_or_default();
            for row in form.rows.iter_mut().filter(|r| r.field == Field::Inputs) {
                if let Val::Multi { options, on } = &mut row.val {
                    if wanted.iter().any(|w| !options.contains(w)) {
                        return Err(self.bad_value("inputs", names.field("inputs")));
                    }
                    let ticks: Vec<bool> = options.iter().map(|o| wanted.contains(o)).collect();
                    *on = ticks.iter().any(|b| *b).then_some(ticks);
                }
            }
        }
        for (field, given) in [
            (Field::Window, &change.window),
            (Field::MaxOutput, &change.max_output),
        ] {
            if let Some(text) = given {
                put_text(form, field, text.as_deref().unwrap_or_default());
            }
        }
        if let Some(effort) = &change.effort {
            let wanted = effort.as_deref().unwrap_or_default();
            for row in form.rows.iter_mut().filter(|r| r.field == Field::Effort) {
                if let Val::Choice { options, at } = &mut row.val {
                    *at = match wanted {
                        "" => None,
                        level => Some(
                            options
                                .iter()
                                .position(|o| !o.is_empty() && o == level)
                                .ok_or_else(|| self.bad_value("effort", names.field("effort")))?,
                        ),
                    };
                }
            }
        }
        let mut extra = Vec::new();
        if let Some(temperature) = &change.temperature {
            let fixed = form
                .rows
                .iter()
                .any(|r| r.field == Field::Temperature && matches!(r.val, Val::Fixed(_)));
            let key = fill(
                "providers.<id>.models.<model>.temperature",
                &[provider, model],
            );
            match (fixed, temperature) {
                (true, Some(_)) => {
                    let said = names.hint("no_temperature").unwrap_or_default().to_string();
                    return Err(Refused::new("temperature", "bad_value", Some(said)));
                }
                (true, None) if snapshot.written.contains_key(&key) => {
                    extra.push(Edit::Unset(key));
                }
                (true, None) => {}
                (false, text) => {
                    put_text(
                        form,
                        Field::Temperature,
                        text.as_deref().unwrap_or_default(),
                    );
                }
            }
        }
        Ok(extra)
    }

    /// 照编辑窗算要改的几项（同设置页按 `s`），加上 `extra`，写。一项都没动的不写。
    fn save_model(
        &self,
        form: &Form,
        data: &Data,
        snapshot: &Snapshot,
        extra: Vec<Edit>,
    ) -> Result<(), Refused> {
        let texts = &self.texts.models;
        let applied =
            apply::apply(form, data, &snapshot.written).map_err(|(code, name)| match code {
                "need_name" => Refused::new("model", "bad_value", Some(texts.error(code))),
                "taken" => Refused::new(
                    "model",
                    "id_taken",
                    Some(texts.error(code).replace("{name}", &name)),
                ),
                _ => Refused::new(field_of(&name), "bad_value", Some(texts.error(code))),
            })?;
        let mut edits = applied.edits;
        edits.extend(extra);
        if edits.is_empty() {
            return Ok(());
        }
        self.commit(snapshot, edits, None, "model")
    }

    /// 列表里每个模型的那五项：照 `data`（配置写了的压过目录的那一份）和去掉写了的那几项以后重拼的一份算，照 `供应商/模型`。
    pub(super) fn items(
        &self,
        snapshot: &Snapshot,
        data: &Data,
        catalog: Option<&Catalog>,
    ) -> Vec<(String, Items)> {
        let written = |p: &str, m: &str, leaf: &str| {
            snapshot.written.get(&fill(
                &format!("providers.<id>.models.<model>.{leaf}"),
                &[p, m],
            ))
        };
        let mut unset = Vec::new();
        for p in &data.providers {
            for m in &p.models {
                for leaf in LEAVES {
                    if written(&p.id, &m.name, leaf).is_some() {
                        unset.push(Edit::Unset(fill(
                            &format!("providers.<id>.models.<model>.{leaf}"),
                            &[&p.id, &m.name],
                        )));
                    }
                }
            }
        }
        // 不写那几项时的样子：同一份规则（[`Data::read`]）照去掉以后的配置重拼。去掉以后整张表空了的手动加的模型不再列，
        // 它继承的就是驱动的保守默认（只收文字、别的不知道）。
        let bare = match unset.is_empty() {
            true => None,
            false => self
                .service
                .preview(snapshot, &unset, &[])
                .ok()
                .map(|bare| Data::read(&bare, catalog, &lists::stored(self.paths()))),
        };
        let bare = bare.as_ref().unwrap_or(data);
        let mut out = Vec::new();
        for p in &data.providers {
            for m in &p.models {
                let base = bare.model(&m.reference).map(|(_, m)| m.facts.clone());
                let base = match base {
                    Some(facts) => facts,
                    None => m
                        .facts
                        .as_ref()
                        .map(|_| merged(&Default::default(), &p.id, &m.name, None)),
                };
                let own = |leaf: &str| written(&p.id, &m.name, leaf);
                out.push((
                    m.reference.clone(),
                    items(m.facts.as_ref(), base.as_ref(), &own),
                ));
            }
        }
        out
    }
}

/// 一个模型的那五项：`now` 是现在的资料，`base` 是不写时的，`own` 照叶子名取配置里写了的值。
fn items<'a>(
    now: Option<&Facts>,
    base: Option<&Facts>,
    own: &dyn Fn(&str) -> Option<&'a Value>,
) -> Items {
    let count = |value: Option<&Value>| match value {
        Some(Value::Int(n)) => u64::try_from(*n).ok(),
        _ => None,
    };
    let source = |pick: &dyn Fn(&Facts) -> &crate::compat::models::facts::Source| {
        base.map(|f| match from(pick(f)) {
            "config:system" => "own",
            other => other,
        })
    };
    let inputs_now = now.map_or_else(|| vec!["text".to_string()], |f| f.inputs.value.clone());
    Items {
        inputs: Item {
            value: Some(inputs_now),
            own: match own("inputs") {
                Some(Value::List(list)) => Some(list.iter().map(forms::plain).collect()),
                _ => None,
            },
            inherited: Some(
                base.map_or_else(|| vec!["text".to_string()], |f| f.inputs.value.clone()),
            ),
            source: source(&|f| &f.inputs.source),
        },
        window: Item {
            value: now.and_then(|f| f.window.value),
            own: count(own("window")),
            inherited: base.and_then(|f| f.window.value),
            source: source(&|f| &f.window.source),
        },
        max_output: Item {
            value: now.and_then(|f| f.max_output.value),
            own: count(own("max_output")),
            inherited: base.and_then(|f| f.max_output.value),
            source: source(&|f| &f.max_output.source),
        },
        effort: Item {
            value: now.and_then(|f| f.effort.value.clone()),
            own: match own("effort") {
                Some(Value::Text(text)) => Some(text.to_string()),
                _ => None,
            },
            inherited: base.and_then(|f| f.effort.value.clone()),
            source: source(&|f| &f.effort.source),
        },
        temperature: Item {
            value: now.and_then(|f| f.temperature.value),
            own: match own("temperature") {
                Some(Value::Float(n)) => Some(n.get()),
                #[allow(clippy::cast_precision_loss, reason = "温度是很小的数")]
                Some(Value::Int(n)) => Some(*n as f64),
                _ => None,
            },
            inherited: base.and_then(|f| f.temperature.value),
            source: source(&|f| &f.temperature.source),
        },
        takes_temperature: now.and_then(|f| f.takes_temperature.value) != Some(false),
    }
}

/// 应用给了这一项：算作窗里动过（[`Form::moved`]），照给的写，哪怕和开窗时一样。新加的窗开窗时输入类型只勾着文字，同名的表
/// 已经在的再加（主线 MM-2 只写动过的）给 `["text"]` 也要照写。开窗时的那一格换成填窗不会填出的「一项都没勾」。
fn given(form: &mut Form, field: Field) {
    for row in form.initial.iter_mut().filter(|r| r.field == field) {
        if let Val::Multi { options, on } = &mut row.val {
            *on = Some(vec![false; options.len()]);
        }
    }
}

/// 编辑窗里数写错了的那一项（`apply` 交回的叶子名）在约定里的字段名。
fn field_of(leaf: &str) -> &'static str {
    match leaf {
        "window" => "window",
        "max_output" => "maxOutput",
        "temperature" => "temperature",
        _ => "model",
    }
}
