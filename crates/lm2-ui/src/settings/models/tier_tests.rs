//! 模型分级（MP-1，照 Miyu 的「模型池」那一页）：「供应商和模型」的第三页是旗舰、普通、轻量三行，`Enter` 开选模型的窗、选了
//! 存进 `models.<档>`，`d` 当场清掉（不问）；默认模型页那两行按 `d` 照旧说没有可删的。默认对话模型写成一档的照样读得出。

use crate::term::event::KeyCode;

use super::{Scratch, open, press, text, typed, written};

const CONFIG: &str = "[providers.relay]\ndriver = \"openai-chat\"\nbase_url = \"http://127.0.0.1:9/v1\"\n\n\
                      [providers.relay.models.\"m-old\"]\nwindow = 64000\n\n\
                      [providers.relay.models.\"small\"]\nwindow = 32000\n\n[models]\nchat = \"@flagship\"\n";

#[test]
fn a_tier_is_filled_from_the_picker_and_cleared_with_d() {
    let scratch = Scratch::new("tiers");
    let paths = scratch.paths();
    std::fs::write(paths.config_file(), CONFIG).unwrap();
    let mut settings = open(paths.clone());
    // 默认对话写成了 `@flagship`：读得出。
    let models = settings.models.as_ref().expect("开着");
    assert_eq!(models.data.chat.as_deref(), Some("@flagship"));
    // 第三页，第三行是轻量。
    press(&mut settings, KeyCode::Char('.'));
    press(&mut settings, KeyCode::Char('.'));
    for _ in 0..2 {
        press(&mut settings, KeyCode::Char('j'));
    }
    press(&mut settings, KeyCode::Enter);
    press(&mut settings, KeyCode::Char('/'));
    typed(&mut settings, "small");
    press(&mut settings, KeyCode::Enter);
    press(&mut settings, KeyCode::Enter);
    assert_eq!(
        written(&paths).get("models.lite"),
        Some(&text("relay/small")),
        "选的存进那一档"
    );
    press(&mut settings, KeyCode::Char('d'));
    assert!(!written(&paths).contains_key("models.lite"), "d 清掉");
    assert_eq!(
        written(&paths).get("models.chat"),
        Some(&text("@flagship")),
        "别的不动"
    );
    // 回到默认模型页，默认对话那一行按 `d`：照旧说这一页没有可删的。
    press(&mut settings, KeyCode::Char(','));
    press(&mut settings, KeyCode::Char('d'));
    assert!(written(&paths).contains_key("models.chat"));
    let said = settings.status.as_ref().map(|(s, _)| s.as_str());
    assert_eq!(said, Some("此页没有可删除的项"));
}
