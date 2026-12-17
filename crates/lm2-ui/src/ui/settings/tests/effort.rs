//! 模型编辑窗里思考程度的「默认」（CT-9c）。

use crate::term::event::KeyCode;

use super::{Scratch, press, screen};
use crate::settings::{Outcome, Settings};

/// CT-9c：模型编辑窗里思考程度的空值那一项叫「默认」（英文 `Default`，原来「继承默认设置」），选它存下删掉配置里这个模型的
/// `effort`，别的字节不动（中文、表情、CRLF 的注释都留着）。
#[test]
fn the_effort_default_is_called_default_and_saving_it_removes_the_level() {
    let config = "# 我的配置😀\r\n[providers.fake]\nbase_url = \"http://127.0.0.1:9/v1\"\nkey = { secret = \"fake\" }\n\n\
                  [providers.fake.models.\"m1\"]\nreasoning = [\"low\", \"high\"]\neffort = \"high\"\nname = \"一号🙂\"\n\n\
                  [models]\nchat = \"fake/m1\"\n";
    for (language, word) in [("zh", "默认"), ("en", "Default")] {
        let scratch = Scratch::new(&format!("effort-default-{language}"));
        let paths = scratch.paths();
        std::fs::write(paths.config_file(), config).unwrap();
        let mut settings = Settings::at(paths.clone(), language, Outcome::Back).unwrap();
        settings.show_models();
        // 挪到模型那一栏，开模型的编辑窗；第一格是能收的输入，往下三格是思考程度。
        press(&mut settings, KeyCode::Char('l'));
        press(&mut settings, KeyCode::Enter);
        for _ in 0..3 {
            press(&mut settings, KeyCode::Down);
        }
        let (text, _) = screen(&settings);
        assert!(text.contains("‹ high ›"), "停在思考程度上：\n{text}");
        press(&mut settings, KeyCode::Left);
        press(&mut settings, KeyCode::Left);
        let (text, _) = screen(&settings);
        assert!(
            text.contains(&format!("‹ {word} ›")),
            "{language}：\n{text}"
        );
        assert!(
            !text.contains("继承默认设置") && !text.contains("Inherit default"),
            "{text}"
        );
        press(&mut settings, KeyCode::Char('s'));
        // 写盘在写线程里：等排着的写完再读。
        settings.flush_writes();
        let saved = std::fs::read_to_string(paths.config_file()).unwrap();
        assert_eq!(
            saved,
            config.replace("effort = \"high\"\n", ""),
            "只删了那一行"
        );
    }
}
