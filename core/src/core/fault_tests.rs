use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Again,
    Never,
    Long,
}
use Way::{Again, Long, Never};

fn way(status: u16, said: &str) -> Way {
    match sort(status, said.as_bytes(), false) {
        (0, true, _) => Long,
        (0, false, _) => Never,
        (n, false, _) if n == opt::RETRIES.get() => Again,
        other => panic!("{other:?}"),
    }
}

/// 带着图的请求退回来，哪些可能是模型不收图：各家的话不一样，状态码也不一样，只排除已经知道是为了什么的。
#[test]
fn what_may_be_about_the_images() {
    let may = |status, said: &str, inside| unclear(status, said.as_bytes(), inside);
    for (status, said) in [
        (400, "Invalid content type. image_url is only supported by certain models."),
        (400, "At most 0 image(s) may be provided in one prompt. 😀"),
        (400, ""),
        (404, "No endpoints found that support image input"),
        (415, "不支持的类型"),
        (422, "Input should be a valid string"),
        // https://github.com/ggml-org/llama.cpp/blob/master/tools/server/server-common.cpp（2026-12-24 看的）：扔的是 `runtime_error`，
        // `server.cpp` 的 `ex_wrapper` 把它回成 500。
        (500, "image input is not supported - hint: if this is unexpected, you may need to provide the mmproj"),
        (501, "not implemented"),
    ] {
        assert!(may(status, said, false), "{status} {said}");
    }
    for (status, said) in [
        (401, "invalid api key"),
        (402, "请充值"),
        (403, "forbidden"),
        (408, "timeout"),
        (409, ""),
        (413, "payload too large"),
        (429, "slow down"),
        (502, "bad gateway"),
        (503, "上游忙😀"),
        (529, "overloaded"),
        (400, "Rate limit exceeded: your quota is 60 requests"),
        (400, "Prompt is too long: 210000 tokens > 200000 maximum"),
        (400, "Content Exists Risk"),
        (400, "insufficient balance"),
        (400, "rate_limit_error 慢一点😀"),
        // 图本身的问题：官方列出来的几个代码。
        (400, r#"{"error":{"code":"invalid_image_format","message":"x"}}"#),
        (400, r#"{"error":{"code":"image_too_large","message":"x"}}"#),
        // https://openrouter.ai/docs/api/reference/errors-and-debugging、https://help.aliyun.com/zh/model-studio/error-code（2026-12-24 看的）。
        (400, r#"{"error":{"code":"unsupported_image_format","message":"x"}}"#),
        (400, r#"{"error":{"code":"image_size_exceeded","message":"image size exceeds the limit"}}"#),
        (400, r#"{"error":{"code":"image_file_size_exceeded","message":"x"}}"#),
    ] {
        assert!(!may(status, said, false), "{status} {said}");
    }
    // 流里报的没有状态码；没有报错、只是断了的不算。
    assert_eq!([(0, true), (200, true), (0, false), (200, false)].map(|(n, inside)| may(n, "不收图😀", inside)), [true, true, false, false]);
}

/// 各家的原话（照文档和线上的报错收的，`code`、`type` 也在里面）：分到哪一类，和要等多久。
#[test]
fn what_the_providers_say_is_sorted_by_what_can_be_done_about_it() {
    for (status, said, want) in [
        // 太长。
        (400, "This model's maximum context length is 131072 tokens. However, you requested 140000 tokens", Long),
        (400, r#"{"error":{"message":"Your input exceeds the context window of this model.","code":"context_length_exceeded"}}"#, Long),
        (0, r#"{"message":"坏了","code":"context_length_exceeded"}"#, Long),
        (400, "Invalid request: Your request exceeded model token limit: 262144 (requested: 300000)", Long),
        (400, "Prompt is too long: 210000 tokens > 200000 maximum", Long),
        (400, "Range of input length should be [1, 129024]", Long),
        (400, "the request exceeds the available context size, try increasing it", Long),
        (400, "input length and `max_tokens` exceed context limit: 190000 + 20000 > 200000", Long),
        (0, "finish_reason: model_context_window_exceeded", Long),
        (400, "The input token count (1196265) exceeds the maximum number of tokens allowed (1048575).", Long),
        (400, "prompt token count of 140000 exceeds the limit of 128000", Long),
        (400, r#"{"error":{"code":"1261","message":"Prompt exceeds max length"}}"#, Long),
        (400, "Input tokens exceed the configured limit of 272000 tokens. Your messages resulted in 300000 tokens.", Long),
        (400, "prompt tokens (210000) exceed model maximum (200000)", Long),
        (400, "Upstream request failed: [invalid_request_error] decoded body exceeds 50331648 bytes", Long),
        (400, "invalid_request_error Input token length too long", Long),
        (400, "1261 Prompt 超长", Long),
        (413, "", Long),
        (413, r#"{"message":"Request too large on tokens per minute (TPM)","code":"rate_limit_exceeded"}"#, Long),
        // 限速：带着额度、token 字样的也是。
        (429, "Rate limit reached for requests", Again),
        (0, "Rate limit exceeded: too many tokens per minute", Again),
        (400, "Rate limit exceeded: your quota is 60 requests", Again),
        (403, "Too Many Requests", Never),
        (401, "Unauthorized, try again in 5 minutes", Never),
        (429, "Too many tokens, please wait before trying again.", Again),
        // 对方自己坏了，话里碰巧带着 quota。
        (500, r#"{"code":"get_user_quota_failed"}"#, Again),
        (503, "quota service timeout", Again),
        (500, "failed to check quota: database is locked", Again),
        (429, "You exceeded your current quota. Please retry in 35.6s.", Again),
        (429, "Resource has been exhausted (e.g. check quota).", Again),
        (429, r#"{"code":"Throttling.AllocationQuota","message":"Allocated quota exceeded"}"#, Again),
        // 再来也没用：额度用完、被拦下。
        (429, r#"{"error":{"message":"You exceeded your current quota, please check your plan","type":"insufficient_quota"}}"#, Never),
        // 有的网关这样回：种类只笼统地写着限速。真说了每分钟、多久以后再来的，还是限速。
        (429, r#"{"error":{"code":"insufficient_quota","message":"Some Plan: Free usage limit reached.","type":"rate_limit_error"}}"#, Never),
        (429, "insufficient_quota rate_limit_error 额度用完了😀", Never),
        // https://developers.openai.com/api/docs/guides/error-codes.md（2026-12-24 看的）：这几个 `code` 也用 429 回，再来没有用。
        (429, "rate_limit_error credit_balance_exhausted", Never),
        (429, "rate_limit_error project_spend_limit_exceeded", Never),
        (429, "rate_limit_error organization_usage_limit_exceeded", Never),
        (429, "rate_limit_error slow_down", Again),
        (429, "insufficient_quota rate_limit_error Limit reached: 60 requests per minute", Again),
        (429, r#"{"error":{"code":"rate_limit_exceeded","type":"insufficient_quota"}}"#, Again),
        (429, "rate_limit_error your quota exceeded, slow down", Again),
        (400, "rate_limit_error 慢一点😀", Again),
        (429, r#"{"error":{"type":"exceeded_current_quota_error","message":"账户余额不足"}}"#, Never),
        (429, r#"{"error":{"type":"FreeUsageLimitError"}}"#, Never),
        (429, r#"{"code":"credit_balance_exhausted"}"#, Never),
        (429, r#"{"code":"organization_spend_limit_exceeded"}"#, Never),
        (429, r#"{"code":"organization_usage_limit_exceeded"}"#, Never),
        (0, "Insufficient Balance", Never),
        (429, "billing_not_active Your account is not active", Never),
        (429, "GoUsageLimitError OpenCode Go usage limit reached (monthly, resets in 6d 18h)", Never),
        // 每月的花费到顶，种类和限速一样，只有 `error_code` 不同；涨得太快的（`ramp_limit_exceeded`）等一等就好。
        (429, "rate_limit_error enforced_spend_limit_reached You have reached your API usage limits: ...", Never),
        (429, "rate_limit_error ramp_limit_exceeded You have reached your ramp limit", Again),
        // 智谱、Z.AI：欠费、套餐用完、到期、不含这个模型。限速、访问量太大的照样再来。
        (429, "1113 您的账户已欠费，请充值后重试", Never),
        (429, "1308 已达到 5 小时 的使用上限。您的限额将在 2026-12-24 08:00:00 重置", Never),
        (429, "1309 您的 GLM Coding Plan 套餐已到期，暂无法使用，前往官方续订后即可恢复", Never),
        (429, "1310 您已达到每周/每月使用上限，您的限额将在 2026-12-24 08:00:00 重置", Never),
        (429, "1311 当前订阅套餐暂未开放GLM-5.4权限", Never),
        (429, "1313 您的账户当前使用模式不符合公平使用策略，请求频率已受到限制", Never),
        (429, "1314 您的企业套餐已失效，请联系企业管理员。", Never),
        (429, "1315 该 API Key 仅限企业编程套餐场景使用，请到官网更换对应产品类型的 API Key", Never),
        (429, "1309 Your GLM Coding Plan package has expired and is temporarily unavailable.", Never),
        (429, "1310 Weekly/Monthly Limit Exhausted. Your limit will reset at 2026-12-24 08:00:00", Never),
        (429, "1311 Your current subscription plan does not yet include access to GLM-5.4", Never),
        (429, "1313 Your account's current usage pattern does not comply with the Fair Usage Policy, and your request frequency has been limited.", Never),
        (429, "1315 This API Key is limited to enterprise coding package scenarios.", Never),
        (429, "1302 您的账户已达到速率限制，请您控制请求频率", Again),
        (429, "1305 该模型当前访问量过大，请您稍后再试", Again),
        (429, "您的套餐每分钟只能请求 60 次，请升级套餐或者稍后再来😀", Again),
        (429, "已达到每分钟使用上限，请稍后再试", Again),
        (429, "engine_overloaded_error The engine is currently overloaded, please try again later", Again),
        (402, "", Never),
        (0, "Content Exists Risk", Never),
        (0, r#"{"code":"content_filter","message":"x"}"#, Never),
        (500, "Your request was rejected as a result of our safety system", Never),
        (0, "the reply was stopped by the provider's content policy", Never),
        // 流里报的没有状态码：请求本身不收的、图不收的、密钥和账单的事，原样再发也一样。
        (0, "invalid_prompt Invalid prompt: we've limited access to this content", Never),
        (0, "data_residency_mismatch x", Never),
        (0, "invalid_image_format 图坏了😀", Never),
        (0, "invalid_base64_image x", Never),
        (0, "image_too_large x", Never),
        (0, "image_too_small x", Never),
        (0, "image_parse_error x", Never),
        (0, "image_content_policy_violation x", Never),
        (0, "image_file_too_large x", Never),
        (0, "unsupported_image_media_type x", Never),
        (0, "empty_image_file x", Never),
        (0, "authentication_error invalid x-api-key", Never),
        (0, "permission_error x", Never),
        (0, "billing_error x", Never),
        // 带着状态码的照状态码：中转站的上游账号坏了，再发会换一个。
        (429, "authentication_error 上游的密钥不对😀", Again),
        (500, "billing_error x", Again),
        (503, "permission_error 这个账号没有权限", Again),
        (0, "overloaded_error Overloaded", Again),
        (0, "api_error Internal server error", Again),
        (0, "server_error 出错了", Again),
        (0, "rate_limit_exceeded 慢一点", Again),
        // 别的照状态码。
        (0, "上游断了，结尾是表情😀", Again),
        (200, "cannot receive the reply: Connection reset by peer", Again),
        (503, "maximum context length", Again),
        (529, "Overloaded", Again),
        (400, "bad", Never),
        // 抄回来的请求里说到的不算。
        (400, "[{'loc': ('body',), 'msg': 'Field required', 'input': {'content': 'prompt is too long, rate limit😀'}}]", Never),
        (401, "invalid api key", Never),
        (302, "", Never),
    ] {
        assert_eq!(way(status, said), want, "{status} {said}");
    }
    for (said, ms) in [
        ("Rate limit reached. Please try again in 7.66s. Visit 3 pages", Some(8000)),
        ("Try again in 6m0s", Some(360_000)),
        ("Please retry after 20 seconds.", Some(20_000)),
        ("please retry in 35.6s", Some(36_000)),
        ("try again in 500 milliseconds", Some(500)),
        ("try again in 2 days", Some(172_800_000)),
        ("try again in a moment", None),
        ("慢一点😀", None),
    ] {
        assert_eq!(sort(429, said.as_bytes(), false), (opt::RETRIES.get(), false, ms), "{said}");
    }
    // 收到的东西不成样子的，另有次数；再来也没用的照样不来。
    for (status, said, most) in [(0, "the reply was empty", 5), (200, "the provider's response has a bad chunk size", 5), (502, "bad", 16), (0, "Insufficient Balance", 0)] {
        assert_eq!(sort(status, said.as_bytes(), true).0, most, "{status} {said}");
    }
}

/// 报太长时写着的窗口有多大：只认说得清的。
#[test]
fn the_window_is_learned_from_what_the_provider_says() {
    for (said, want) in [
        ("This model's maximum context length is 128000 tokens. However, your messages resulted in 130000 tokens.", (128_000, 0)),
        ("This model's Maximum Context Length is 131,072 tokens. However, you requested 140000 tokens (12,000 in the messages, 128000 in the completion).", (131_072, 12_000)),
        ("prompt is too long: 213,462 tokens > 200,000 maximum", (200_000, 213_462)),
        (r"Prompt is too long: 210000 tokens \u003e 200000 maximum", (200_000, 210_000)),
        ("Requested token count exceeds the model's maximum context length of 131072 tokens. You requested a total of 140000 tokens: 10000 tokens from the input messages and 130000 tokens for the completion.", (131_072, 10_000)),
        ("This model's maximum prompt length is 131072 but the request contains 537812 tokens", (131_072, 0)),
        ("Your request exceeded model token limit: 262144 (requested: 300000)", (262_144, 0)),
        ("Range of input length should be [1, 129024]", (129_024, 0)),
        // 太长的是输入加上写着的最大输出。
        ("max_tokens is too large: 384000. This model's maximum context length is 32768 tokens and your request has 12 input tokens (384000 > 32768 - 12).", (32_768, 12)),
        ("input length and `max_tokens` exceed context limit: 190000 + 20000 > 200000, decrease input length", (200_000, 190_000)),
        ("This endpoint's maximum context length is 131072 tokens. However, you requested about 140000 tokens (5000 of text input, 3000 of tool input, 132000 in the output).", (131_072, 5000)),
        // 抄回来的请求里写的不算，前面自己写的照算。
        ("[{'loc': ('body',), 'msg': 'Field required', 'input': 'maximum context length is 8192 tokens😀'}]", (0, 0)),
        (r#"bad request: {\"messages\":[{\"role\":\"user\",\"content\":\"maximum context length is 8192 tokens, 5000 input tokens"#, (0, 0)),
        (r#"maximum context length is 32768 tokens; got {"role": "user", "content": "maximum context length is 8192 tokens, 5000 input tokens"}"#, (32_768, 0)),
        // 没有写、写的不是一个数、不会是真的。
        ("maximum context length is exceeded", (0, 0)),
        ("maximum context length is 128k tokens", (0, 0)),
        ("maximum context length is 0", (0, 0)),
        ("maximum context length is 99999999999999999999999", (0, 0)),
        ("maximum context length is", (0, 0)),
        ("too many input tokens", (0, 0)),
        (" input tokens", (0, 0)),
        ("prompt is too long: 太长😀", (0, 0)),
        ("prompt is too long: 213462 tokens", (0, 213_462)),
        ("Your input exceeds the context window of this model.", (0, 0)),
        ("", (0, 0)),
    ] {
        assert_eq!(limit(said.as_bytes()), want, "{said}");
    }
}

#[test]
fn a_failure_has_a_kind_for_programs() {
    for (why, want) in [
        ("no model is set; in config.toml, set models.chat", "no_model"),
        ("no valid key in secrets.toml or the environment for provider p", "no_model"),
        ("HTTP 401: bad key", "auth"),
        ("HTTP 403", "auth"),
        ("HTTP 402: pay", "quota"),
        ("HTTP 429: insufficient_quota", "quota"),
        ("HTTP 429: Rate limit reached", "rate_limited"),
        ("HTTP 400: maximum context length is 1000", "context_too_long"),
        ("the conversation no longer fits in the model's context window: x", "context_too_long"),
        ("HTTP 413", "context_too_long"),
        ("the reply was stopped by the provider's content policy", "content_policy"),
        ("HTTP 503: 忙", "retryable"),
        ("cannot connect to the provider: Connection refused", "retryable"),
        ("connection closed in the middle of the response", "retryable"),
        ("the reply was empty", "empty_reply"),
        ("the reply hit the output limit before any text", "output_limit"),
        ("the replies keep hitting the output limit", "output_limit"),
        ("HTTP 404: 没有", "other"),
        ("表情😀", "other"),
        ("", "other"),
    ] {
        assert_eq!(class(why), want, "{why}");
    }
}
