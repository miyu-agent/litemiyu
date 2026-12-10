//! ACP 里模型用不上（key 取不到）：会话照开，`session/prompt` 照「没有可用的模型」回错，请求一次都不发（帮手四十五，
//! 2026-11-27；同发行版 2026.11.2：`-32603`、`data.class = "no_model"`）。

use serde_json::json;

use super::{Editor, prompt};
use crate::cli::{Home, serve, stream};
use crate::replies::says;

#[test]
fn a_key_that_cannot_be_read_ends_the_prompt_with_no_usable_model() {
    let server = serve(vec![stream(says(&["不该到这里"]))]);
    let home = Home::new(Some(&server.base_url));
    home.write_config(
        &crate::cli::config(&server.base_url).replace("LITEMIYU_TEST_KEY", "LM2_UNSET_KEY"),
    );
    let mut editor = Editor::start(&home);
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "hi"));
    let done = editor.answer(id);
    assert_eq!(
        done["error"],
        json!({"code": -32603, "data": {"class": "no_model"}, "message": "没有可用的模型：尚未配置模型"}),
        "{done}"
    );
    assert!(server.requests().is_empty(), "一次请求都不发");
    assert_eq!(editor.close(), Some(0));
}
