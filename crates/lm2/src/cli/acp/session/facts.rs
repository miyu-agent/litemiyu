//! 模型资料跟着模型目录走（2026-12-03 帮手二十七，只在 Android 上编）：开会话时配置要的资料缺了的在后台补取（只是旧了的不取，
//! 帮手二十八照项目主人 2026-12-01 定的改回），取回来以后会话下一轮开始照新目录重备连供应商要的（窗口、价格、看图、思考档位
//! 跟着换，同终端 `session/switch.rs` 的 `refresh_catalog`）。什么时候取、取哪些在 [`lm2_ui::remote::catalog`]（照终端的那一套，
//! 本机的单元测试守着）；这里是薄壳，由手机应用那边的走查守着。
//!
//! 目录取到以后开着的会话不等下一轮（2026-12-16 帮手一百五十八）：原来只在一轮开始时看目录换没换代，刚加了一家、目录还没取到时
//! 开的会话，取到以后打开换模型的面板也没有「思考程度」那一行（面板重取配置项是对现在的模型再换一次，回的还是旧的档位），要说过
//! 一句、或者新开一个会话才有。现在开会话时起的那一趟取成了当场叫醒会话线程（交一个 [`Job::Door`]，同通道叫醒它的那一下；
//! 会话线程办 `Door` 以前看一眼目录换没换代）照新目录重备、档位变了的发 `config_option_update`；换模型、换思考程度以前也先看一眼。

use std::sync::Arc;

use lm2_core::mpsc::WeakSender;
use lm2_core::setup::{Model, Paths};
use lm2_core::turn::Conn;
use lm2_ui::remote::catalog::TRIES;

use super::super::rpc::obj;
use super::{Job, Owner};

/// 连供应商要的是照哪一代目录、哪个模型备的：目录换了代照这个模型重备。`knock` 叫醒会话线程（不算数的发送端，`woke.rs` 的
/// `wake_on` 装上）：后台取成了目录交一个 [`Job::Door`]。
pub struct Held {
    stamp: Option<u64>,
    spec: Model,
    pub knock: Option<Arc<WeakSender<Job>>>,
}

impl Held {
    /// 照 `spec` 刚备好的（这时缓存里的那一代）。
    pub fn new(paths: &Paths, spec: &Model) -> Held {
        Held {
            stamp: lm2_core::catalog::generation(&paths.cache),
            spec: spec.clone(),
            knock: None,
        }
    }
}

impl Owner {
    /// 办 `job` 之前：开会话的（新建、载入、接上、再载入一次）照配置要的资料缺了的在后台补取，不等它（和 `providers/refresh`
    /// 共用一份「上次没取到」）；开一轮的（说话、斜杠命令、回报叫醒）先看目录换没换代。
    pub(super) fn before(&mut self, job: &Job) {
        match job {
            // 取一段、列你说的话（主线 PG-1）不碰模型资料。
            Job::Pages(..) => {}
            Job::Opened(..) | Job::Again(..) => {
                // 没有谁等它：取成了叫醒会话线程（`Door`），它照新目录重备。
                let knock = self.facts.knock.clone();
                let _ = TRIES.in_background_then(&self.paths, move || {
                    if let Some(knock) = knock {
                        let _ = knock.send(Job::Door);
                    }
                });
            }
            // 被叫醒（后台取成了目录、通道交进来一问）、换模型、换思考程度以前看一眼目录换没换代：面板打开时重取配置项（对现在的
            // 模型再换一次）回的是新的档位。
            Job::Door | Job::SetModel(..) | Job::SetEffort(..) => self.refresh_facts(),
            Job::Prompt(..) | Job::Slash(..) => {
                self.refresh_facts();
                // 开了新的一轮：以前的撤回恢复不了了（`looping.rs`；叫醒的一轮真开了才算，`woken.rs`）。
                self.loop_started();
            }
            Job::Woke(_) => self.refresh_facts(),
            Job::Rewoken | Job::Preset(..) | Job::Undo(..) | Job::Restore(_) | Job::Rename(..) => {}
        }
    }

    /// 换了模型（`session/set_config_option`）：以后照它重备。
    pub(super) fn chose(&mut self, spec: &Model) {
        self.facts = Held::new(&self.paths, spec);
    }

    /// 一轮开始：缓存里的模型目录和备 `conn` 时不一样了（后台取到了、加改供应商时补取了）的，照同一个模型重备一个换上（预设、
    /// 工具面、思考强度、MCP 服务照旧），用量的账照新的价格、窗口算；能选的思考程度变了的告诉编辑器（`config_option_update`）。
    /// 备不好的照旧用原来的。
    fn refresh_facts(&mut self) {
        let stamp = lm2_core::catalog::generation(&self.paths.cache);
        if stamp == self.facts.stamp {
            return;
        }
        self.facts.stamp = stamp;
        let Ok(mut conn) = Conn::new(&self.paths, &self.facts.spec) else {
            return;
        };
        let levels = self.conn.levels.clone();
        conn.succeed(&mut self.conn);
        self.conn = conn;
        self.repriced();
        if self.conn.levels != levels {
            let update = obj([
                ("sessionUpdate", "config_option_update".into()),
                ("configOptions", self.config_options()),
            ]);
            self.rpc().update(&self.id, update);
        }
    }
}

#[cfg(test)]
mod tests;
