//! 简体中文。

pub const NO_TIER: &str = "% 未设置模型";
pub const LACK_MODEL: &str = "未设置模型";
pub const LACK_URL: &str = "未设置供应商 % 的接口地址";
pub const LACK_KEY: &str = "供应商 % 的密钥不存在或含有无效字符";
pub const BAD_VALUE: &str = "「%」的值无效";
pub const UNDONE_TURN: &str = "这一轮已经撤回";
pub const FAR_TURN: &str = "找不到这一轮，无法撤回";
pub const NO_JOB: &str = "任务已结束";
pub const WINDOW_RANGE: &str = "应为 0，或者 % 到 % 的整数";
pub const EVERY: &str = "每 %";
pub const AGENT_OVER: &str = "这个子代理已经停止，不能再和它说话";
pub const NOT_WAITING: &str = "这条消息已不在等待发送";
pub const NOT_RUNNING: &str = "此会话没有正在进行的一轮";
pub const CONFIG_STOPPED: &str = "配置程序意外停止，修改可能没有保存，请重试";
pub const OTHER_VERSION: &str = concat!("配置程序 ", own!(), "-config 的版本应为 %。如果刚刚更新过 ", title!(), "，请重新启动程序；否则请重新安装");
