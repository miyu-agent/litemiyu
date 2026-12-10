//! Responses 回答收尾事件里的用量（从 `decode.rs` 挪出来：那一份到了 500 行，施工 PH-1）。

use lm2_json::Error;
use lm2_json::raw::fields;

use crate::drivers::anthropic::common;
use crate::openai::Reply;

/// 用量：`input_tokens` 含命中的（就是 [`crate::record::Usage::input`]），命中的是 `input_tokens_details.cached_tokens`；这一家
/// 不报写缓存。没有 `input_tokens` 的不算用量。
pub(super) fn used(v: &[u8], reply: &mut Reply) -> Result<(), Error> {
    let (mut input, mut cached, mut output) = (None, None, None);
    fields(v, &mut |k, v| {
        match k {
            "input_tokens" => input = common::number(v),
            "output_tokens" => output = common::number(v),
            "input_tokens_details" if v.starts_with(b"{") => fields(v, &mut |k, v| {
                if k == "cached_tokens" {
                    cached = common::number(v);
                }
                Ok(())
            })?,
            _ => {}
        }
        Ok(())
    })?;
    if let Some(input) = input {
        reply.usage.input = input;
        reply.usage.cache_read = cached.unwrap_or(0);
        reply.usage.cache_write = 0;
        reply.usage.output = output.unwrap_or(0);
    }
    Ok(())
}
