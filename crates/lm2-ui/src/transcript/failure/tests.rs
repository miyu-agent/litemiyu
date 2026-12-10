//! 出错那一句带上还要等多久（核心 3-5 四补的 `retry_after_ms`）。

use super::{RetryAfter, reason, retry_line, wait};
use crate::config::Config;
use crate::core::CallError;

fn error(class: &str, message: &str, status: Option<u16>, retry: Option<u64>) -> CallError {
    CallError {
        class: class.into(),
        message: message.into(),
        status,
        retry_after_ms: retry,
    }
}

#[test]
fn how_long_reads_in_seconds_minutes_hours_or_days() {
    let texts = Config::builtin().unwrap().text().clone();
    let words = &texts.retry_after;
    assert_eq!(wait(1_500, words), "2 秒", "不到 1 分钟写秒，向上取整");
    assert_eq!(wait(59_000, words), "59 秒");
    assert_eq!(wait(61_000, words), "2 分钟", "分钟向上取整");
    assert_eq!(wait(598_000, words), "10 分钟");
    assert_eq!(wait(3_600_000, words), "1 小时");
    assert_eq!(wait(47_137_000, words), "13 小时", "小时四舍五入");
    assert_eq!(wait(90_000_000, words), "1 天");
    let english = RetryAfter {
        seconds: ["{n} second".into(), "{n} seconds".into()],
        hours: ["{n} hour".into(), "{n} hours".into()],
        ..RetryAfter::clone(words)
    };
    assert_eq!(wait(1_000, &english), "1 second");
    assert_eq!(wait(3_600_000, &english), "1 hour", "一个用单数");
    assert_eq!(wait(47_137_000, &english), "13 hours");
}

#[test]
fn a_known_wait_goes_into_the_sentence_and_without_it_nothing_changes() {
    // 2026-10-22 项目主人交给核心的：Zen 免费档 429，retry-after 约 13 小时。
    let texts = Config::builtin().unwrap().text().clone();
    let zen = "HTTP 429: Free usage limit reached.";
    assert_eq!(
        reason(&error("auth", zen, Some(429), Some(47_137_000)), &texts),
        format!("请求受限或额度不足，约 13 小时后恢复：{zen}")
    );
    assert_eq!(
        reason(&error("auth", zen, Some(429), None), &texts),
        format!("请求受限或额度不足，请稍后重试：{zen}"),
        "没有这一格的照原来那句"
    );
    let cooling = "all candidates cooling: a1/m rate_limited until 2026-10-22T09:41:00Z";
    assert_eq!(
        reason(&error("cooling", cooling, None, Some(598_000)), &texts),
        "模型都在冷却，约 10 分钟后恢复",
        "内核自己的分类照旧不接英文原话"
    );
    assert_eq!(
        reason(&error("cooling", cooling, None, None), &texts),
        "模型都在冷却"
    );
}

#[test]
fn running_out_of_quota_has_its_own_words() {
    // 核心 Q-4中：额度、余额用完单独一类（以前归在 auth）。
    let texts = Config::builtin().unwrap().text().clone();
    assert_eq!(reason(&error("quota", "", None, None), &texts), "额度用完");
    assert_eq!(
        reason(
            &error("quota", "insufficient_quota", Some(402), None),
            &texts
        ),
        "额度已用完：insufficient_quota",
        "有状态码、原话的照旧接原话"
    );
}

#[test]
fn a_retry_line_says_the_reason_in_words() {
    // 发请求那一层的原话照 `why` 换成句子（LM-39）。U-3 去掉了「模型没有响应」那一类（原来这里测它的人话和 `ask` 收尾的分类名）。
    let texts = Config::builtin().unwrap().text().clone();
    assert_eq!(
        retry_line(2, 5, "retryable", "connection reset", &texts),
        "重试 2/5：连接被对方重置",
        "系统错误的说法照 `why` 换成句子（LM-39）"
    );
}

/// 自动压缩暂停着、明知放不下的那一轮（2026-11-30 帮手一百零五续）：全屏、shell 集成照这一类只写人话，不接英文的原话。
#[test]
fn a_request_that_cannot_fit_while_paused_reads_in_chinese() {
    let texts = Config::builtin().unwrap().text().clone();
    let raw =
        "the request would not fit: 30120 tokens used + 1024 reserved for output > window 21700";
    assert_eq!(
        reason(&error("compaction_paused", raw, None, None), &texts),
        "自动压缩已暂停"
    );
    // 原话本身照表换成中文（`litemiyu ask` 接在分类后面的那一截）。
    assert_eq!(
        crate::human::why::table("zh").say(raw),
        "请求超出上下文窗口：已用 30120 token，加上为回复保留的 1024 token，超过了窗口的 21700 token"
    );
    assert_eq!(crate::human::why::table("en").say(raw), raw, "英文照原话");
}

/// 会话选着模型分级的一档、那一档没填模型（MP-1）：只写换成的那一句（哪一档、到哪里填），不只说「没有可用的模型」。
#[test]
fn a_tier_without_a_model_says_which_tier_and_where_to_set_it() {
    let texts = Config::builtin().unwrap().text().clone();
    let raw = "no model is set for the lite tier";
    assert_eq!(
        reason(&error("no_model", raw, None, None), &texts),
        "@轻量 未设置模型：请换一个模型，或者在配置的「供应商和模型」→「模型分级」里给它设一个"
    );
    assert_eq!(
        crate::human::why::table("en").say(raw),
        "No model is set for @lite: switch to another model, or set one in the settings under Providers & models → Model tiers"
    );
}
