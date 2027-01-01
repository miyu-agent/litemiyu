//! 核心的配置项，一行一项（写法见 [`opts`]）。值是字的（`url`、`tool.shell` 这些）归 [`super::conf::Conf`]。

use crate::base::opt::{Kind::*, opts};

/// 一年：时长最长能设这么久。
pub const YEAR: u32 = 31_536_000;

opts! {
    "boot";
    CONTEXT = "context", 0, Num(0, 100_000_000); // 上下文窗口的大小（token）；0 是不知道
    VISION = "vision", 0, Flag; // 模型能不能看图

    // 前两项和最短多少秒写在工具说明里（见 [`super::prompt::told`]），改了请求的开头就变了。
    TIMEOUT_MS = "tool.timeout_ms", 120_000, Num(1000, 86_400_000);
    TIMEOUT_MAX_MS = "tool.timeout_max_ms", 600_000, Num(1000, 86_400_000);
    GUARD_AFTER_MS = "tool.guard_after_ms", 2000, Num(0, 86_400_000); // 前台的命令运行多久还没有结束，交给看门的
    WAKEUP_MIN_S = "tool.wakeup_min_s", 60, Num(1, 86_400);
    LOOP_IDLE_MIN = "tool.loop_idle_min", 25, Num(1, 1440); // 循环的一次做完，模型没有定下一次的，过多少分钟再来
    BLOCK = "tool.block_dangerous", 1, Flag; // AI 的命令里最危险的几种不运行，见 `tools/danger.rs`
    OUTPUT_CHARS = "tool.output_chars", 10_000, Num(1000, 1_000_000); // 命令的输出给模型看多少个字
    RECENT_KB = "tool.recent_kb", 4, Num(1, 64);
    VIEW_LINES = "tool.view_lines", 2000, Num(1, 1_000_000);
    VIEW_LINE_CHARS = "tool.view_line_chars", 2000, Num(10, 1_000_000);
    VIEW_KB = "tool.view_kb", 64, Num(1, 1024);
    IMAGE_MAX_MB = "tool.image_max_mb", 5, Num(1, 100);
    IMAGE_MAX_SIDE = "tool.image_max_side", 2000, Num(100, 100_000);

    // 后台命令：最长跑多久（0 是不限：一直运行的服务要用）、最多输出多少 MB、一个会话的加起来最多留多少 MB、回报里带输出的最后多少个字。
    MAX_RUNNING = "jobs.max_running", 7200, Time(YEAR);
    JOB_MAX_MB = "jobs.output_max_mb", 100, Num(1, 1_000_000);
    JOBS_MAX_MB = "jobs.total_max_mb", 500, Num(1, 1_000_000);
    REPORT_CHARS = "jobs.report_chars", 2000, Num(100, 100_000);

    // 会话之间的消息：一条最多多少个字、没有读的最多几条、转到第几手就停下（人说一句话从头算）、一个会话的套接字同时接几条连接。
    MESSAGE_CHARS = "message.max_chars", 100_000, Num(100, 10_000_000);
    MESSAGE_UNREAD = "message.unread", 50, Num(1, 10_000);
    MESSAGE_HOPS = "message.hops", 100, Num(1, 1_000_000);
    MESSAGE_WAKE = "message.wake", !cfg!(any(target_os = "android", phone)) as u32, Flag; // 给关着的会话发信时打开它，见 `session/mail.rs`；手机上应用随时会被结束
    CONNECTIONS = "tool.connections", 32, Num(1, 1000);

    AGENTS_DIR = "skills.agents_dir", 0, Flag; // 也用 `~/.agents/skills` 里的技能

    LEAVING_MS = "session.leaving_wait_ms", 3000, Num(0, 600_000); // 开着会话的程序正要退出，等它写完放开锁至多等多久

    // 子代理：同时至多几个在跑（0 是不限）、主会话下面至多几层、一轮至多请求几次（0 是不限）、报告至多多少个字。
    AGENTS = "agents.running", 4, Num(0, 1000);
    AGENT_DEPTH = "agents.depth", 4, Num(0, 100);
    AGENT_STEPS = "agents.steps", 800, Num(0, 1_000_000);
    AGENT_CHARS = "agents.report_chars", 30_000, Num(100, 10_000_000);

    // 回答说完以后（`finish_reason` 到了）再等结束标记多久。没说完的一直等，不归它管。
    SEND_KB = "request.send_kb", 64, Num(8, 65_536); // 发请求时一圈事件循环至多读多少日志和图片
    DONE_WAIT_MS = "request.done_wait_ms", 10_000, Num(100, 600_000);
    ERROR_BYTES = "request.error_bytes", 2048, Num(256, 65_536);
    RETRIES = "request.retries", 16, Num(0, 100); // 连不上、断了、对面忙：最多重试几次
    BAD_REPLY_RETRIES = "request.bad_reply_retries", 5, Num(0, 100); // 回答的格式不对、是空的：最多重试几次
    FULL_REPLIES = "request.full_replies", 3, Num(0, 100); // 回答写到了输出上限：一个回合里连着至多接着要几次
    RETRY_WAIT_MAX_S = "request.retry_wait_max_s", 60, Num(1, 3600); // 自己定的等待最长几秒
    RETRY_AFTER_MAX_S = "request.retry_after_max_s", 120, Num(0, 86_400); // 对面要求的等待最长几秒，超过就不重试
    KEEP_S = "request.keep_s", 60, Num(0, 3600); // 回答说完以后，连接留多少秒给下一次请求；0 是不留
    DNS_THREADS = "request.dns_threads", 8, Num(1, 64); // 同时解析域名的线程至多几条

    CATALOG_UPDATE = "models.catalog.update", 1, Flag; // 取不取模型目录；`models.catalog.url` 在 `core/models.rs` 里读
    REFRESH_S = "models.catalog.every", 86_400, Time(10 * YEAR); // 打开 `/model` 时，几秒以前取的模型资料要重新取

    LINE = "compaction.line", 80, Num(0, 100); // 上下文用到窗口的百分之几自动压缩；0 是不自动压
    SPARE_TOKENS = "compaction.spare_tokens", 4096, Num(0, 10_000_000); // 剩的不到这么多 token 就算装不下，停下来等摘要
    MARGIN_TOKENS = "compaction.margin_tokens", 13_000, Num(0, 10_000_000); // 请求里写了最大输出的，窗口剩下的少算这么多（至多窗口的 5%）：用了多少有一截是估的
    TRIES = "compaction.tries", 3, Num(1, 100); // 摘要连着几次没写成就不等了，只留清单
    LEAST = "compaction.least", 20, Num(0, 99); // 光换标题能省下不到百分之几的不压：前缀缓存白丢一次，要再发很多次请求才赚得回来；0 是不变短的才不压
    WORTH = "compaction.summary_least", 5, Num(0, 100); // 能换掉的不到窗口的百分之几，不请模型写摘要，只换标题：写一份要把整个历史再发一遍
    TAIL_TOKENS = "compaction.tail_tokens", 16_000, Num(0, 10_000_000); // 压缩时最近的多少 token 原样留着
    HISTORY = "compaction.history", 20, Num(0, 100); // 压出来的历史超过窗口的百分之几，请模型把最早的几轮合成一份摘要；0 是不合
    MERGE_TO = "compaction.merge_to", 10, Num(1, 100); // 合到窗口的百分之几
    SAID_TOKENS = "compaction.said_tokens", 4000, Num(100, 1_000_000); // 压缩以后，人说的一句话最多留多少 token，多的留头尾

    TITLE_CHARS = "tui.session_title_chars", 50, Num(1, 200);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::opt::{Back, against_docs, set};

    /// `docs/配置.md` 里工具、后台命令、请求、压缩的每一项都和表里一样；多出来的只有值是字的三项。
    #[test]
    fn every_item_is_in_the_docs_with_its_range_and_default() {
        let mine = |key: &str| ["tool.", "jobs.", "message.", "session.", "agents.", "request.", "compaction.", "models.", "skills."].iter().any(|p| key.starts_with(p)) || key == "tui.session_title_chars";
        assert_eq!(against_docs(&TABLE, mine, |_| unreachable!()), ["tool.shell", "tool.hidden_env", "tool.outside", "request.user_agent", "models.catalog.url"]);
    }

    /// 默认值都在自己的上下限里；两头写得进去。
    #[test]
    fn every_default_can_be_written() {
        let _back = Back;
        for (i, (name, &(kind, def))) in TABLE.names.lines().zip(TABLE.spec).enumerate() {
            let now = || crate::base::opt::load(&TABLE.now[i]);
            let (lo, hi) = match kind {
                Num(lo, hi) => (lo as u32, hi),
                Time(hi) => (0, hi),
                _ => continue,
            };
            for v in [lo, hi, def] {
                assert_eq!((set(&TABLE, name, &v.to_string()), now()), (Ok(i), v), "{name}");
                assert!(matches!(kind, Num(..)) || set(&TABLE, name, &crate::base::fmt::span_text(v)) == Ok(i) && now() == v, "{name}");
            }
        }
    }
}
