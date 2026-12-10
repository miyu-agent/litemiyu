//! 停的原因、拒绝说明扣住放开、空回复、补调用的编号（旧程序 `openai_chat/decode.rs`、`refusal/tests.rs`、`call/settle.rs` 的规矩）。

use super::*;
use crate::openai::Call;

fn finished(finish: &str) -> Reply {
    Reply {
        text: "半截话 😀".into(),
        finish: finish.into(),
        ..Reply::default()
    }
}

fn class(driver: Driver, finish: &str) -> Option<(&'static str, String)> {
    ending(driver, &finished(finish)).map(|f| (f.class, f.detail))
}

#[test]
fn chat_finish_reasons_that_are_not_a_normal_end_are_errors() {
    for ok in ["", "stop", "tool_calls", "function_call", "length", "end"] {
        assert_eq!(class(Driver::Chat, ok), None, "{ok}");
    }
    assert_eq!(
        class(Driver::Chat, "content_filter"),
        Some(("content_policy", "finish_reason: content_filter".into()))
    );
    assert_eq!(
        class(Driver::Chat, "network_error"),
        Some(("retryable", "finish_reason: network_error".into()))
    );
    assert_eq!(
        class(Driver::Chat, "weird_reason"),
        Some(("other", "finish_reason: weird_reason".into()))
    );
    // 另两种接口的停的原因解码器自己认过了。
    assert_eq!(class(Driver::Anthropic, "weird_reason"), None);
    assert_eq!(class(Driver::Responses, "end_turn"), None);
}

#[test]
fn refusals_and_content_filters_of_the_other_two_are_content_policy() {
    assert_eq!(
        class(Driver::Anthropic, "error: stop_reason: refusal"),
        Some(("content_policy", "stop_reason: refusal".into()))
    );
    assert_eq!(
        class(Driver::Responses, "error: incomplete: content_filter"),
        Some(("content_policy", "incomplete: content_filter".into()))
    );
    assert_eq!(
        class(Driver::Anthropic, "error: stop_reason: pause_turn"),
        Some(("other", "stop_reason: pause_turn".into()))
    );
    assert_eq!(
        class(Driver::Responses, "error: incomplete: 别的原因"),
        Some(("other", "incomplete: 别的原因".into()))
    );
}

#[test]
fn a_reply_with_no_block_at_all_is_empty() {
    let mut r = Reply::default();
    assert_eq!(
        empty(&r).map(|f| (f.class, f.detail)),
        Some(("empty_reply", "回复里一个块都没有".into()))
    );
    r.finish = "length".into();
    assert!(empty(&r).is_none(), "写到上限的另算");
    for full in [
        Reply {
            text: "好".into(),
            ..Reply::default()
        },
        Reply {
            reasoning: "想一想".into(),
            ..Reply::default()
        },
        Reply {
            kept: br#"{"family":"anthropic","blocks":[{"redacted":"x"}]}"#.to_vec(),
            ..Reply::default()
        },
        Reply {
            calls: vec![Call::default()],
            ..Reply::default()
        },
    ] {
        assert!(empty(&full).is_none());
    }
}

#[test]
fn calls_without_an_id_get_one_of_their_own() {
    let mut r = Reply {
        calls: vec![
            Call {
                id: String::new(),
                name: "读".into(),
                arguments: "{}".into(),
            },
            Call {
                id: "call_给了的".into(),
                name: "写".into(),
                arguments: "{}".into(),
            },
            Call::default(),
        ],
        ..Reply::default()
    };
    number_calls(&mut r, 7);
    let ids: Vec<&str> = r.calls.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["call_8_1", "call_给了的", "call_8_3"]);
}

const SAID: &str = "The prompt could not be submitted. The prompt contains sensitive words that violate Google's [Generative AI Prohibited Use policy](https://policies.google.com/terms/generative-ai/use-policy). Try rephrasing the prompt.";

#[test]
fn both_the_opening_and_the_policy_link_are_needed() {
    assert!(is_refusal(SAID));
    assert!(is_refusal(&format!("\n  {SAID}")), "前面的空白不算");
    assert!(!is_refusal(
        "The prompt could not be submitted. Please try again later."
    ));
    assert!(!is_refusal(
        "See https://policies.google.com/terms/generative-ai/use-policy for details."
    ));
    assert!(!is_refusal(&format!("网关回的原话是：{SAID}")));
    assert!(!is_refusal(
        "the prompt could not be submitted. policies.google.com/terms/generative-ai/use-policy"
    ));
    let error = refused(&format!("  {SAID}\n"));
    assert_eq!(
        (error.class, error.detail.as_str()),
        ("content_policy", SAID)
    );
    let long = format!("{SAID}{}", "长".repeat(1000));
    assert_eq!(refused(&long).detail.chars().count(), 500);
}

/// 照先后交 `pieces`，交回交出去的字。
fn passed(hold: &mut Hold, pieces: &[Piece<'_>]) -> Vec<String> {
    let mut out = Vec::new();
    for p in pieces {
        let p = match p {
            Piece::Text(t) => Piece::Text(t),
            Piece::Reasoning(t) => Piece::Reasoning(t),
            Piece::Call { index, name } => Piece::Call {
                index: *index,
                name,
            },
            Piece::CallArgs { index, text } => Piece::CallArgs {
                index: *index,
                text,
            },
        };
        hold.pass(p, &mut |p| {
            if let Piece::Text(t) | Piece::Reasoning(t) = p {
                out.push(t.to_owned());
            }
        });
    }
    out
}

#[test]
fn a_refusal_as_the_first_piece_is_held_until_it_is_clear() {
    // 后面接着来了字：照原样交出去，只晚一段。
    let mut hold = Hold::new(Driver::Chat);
    assert_eq!(
        passed(
            &mut hold,
            &[Piece::Text(""), Piece::Text(SAID), Piece::Text("接着 😀")]
        ),
        ["", SAID, "接着 😀"]
    );
    assert!(hold.refused().is_none());
    // 扣着就出错了：整段丢掉。
    let mut hold = Hold::new(Driver::Chat);
    assert!(passed(&mut hold, &[Piece::Text(SAID)]).is_empty());
    assert_eq!(hold.refused().map(|f| f.class), Some("content_policy"));
    // 扣着正常说完：交出去。
    let mut hold = Hold::new(Driver::Chat);
    assert!(passed(&mut hold, &[Piece::Text(SAID)]).is_empty());
    let mut out = Vec::new();
    hold.release(&mut |p| {
        if let Piece::Text(t) = p {
            out.push(t.to_owned());
        }
    });
    assert_eq!(out, [SAID]);
    // 不是头一段、头一段是思考、别的接口：不扣。
    for (driver, first) in [
        (Driver::Chat, Piece::Text("先说一句")),
        (Driver::Chat, Piece::Reasoning("想一想")),
        (Driver::Anthropic, Piece::Text(SAID)),
    ] {
        let mut hold = Hold::new(driver);
        assert_eq!(passed(&mut hold, &[first, Piece::Text(SAID)]).len(), 2);
        assert!(hold.refused().is_none());
    }
}
