//! 给不给 `view`（CT-7c）：模型能收图片的、配了用得上的转述模型的给，说明固定是「View a file.」（CT-9h）；都没有的请求里没有
//! `view`、命令也调不了；模型目录声明了 PDF 但 `view` 还交不回 PDF 的不算。同一个连接里不变。

use std::path::{Path, PathBuf};

use crate::setup::{Model, Paths};
use crate::turn::Conn;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/view"
    ))
    .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// 收 `inputs` 的模型；`vision` 是配置里 `[models] vision` 点的模型（配置里有一家 `fake`，`eye` 收图片）。
fn conn(root: &Path, inputs: &[&str], vision: Option<&str>) -> Conn {
    let paths = Paths::under(root);
    if let Some(vision) = vision {
        std::fs::create_dir_all(&paths.config).expect("建得了");
        std::fs::write(
            paths.config_file(),
            format!(
                "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"http://127.0.0.1:9\"\n\n\
                 [providers.fake.models.\"m1\"]\ninputs = [\"text\"]\n\n\
                 [providers.fake.models.\"eye\"]\ninputs = [\"text\", \"image\"]\n\n\
                 [models]\nchat = \"fake/m1\"\nvision = \"{vision}\"\n"
            ),
        )
        .expect("写得进");
    }
    let model = Model {
        provider: "p".into(),
        name: "m".into(),
        base_url: "http://127.0.0.1:9".into(),
        inputs: Some(inputs.iter().map(|&i| i.to_owned()).collect()),
        ..Model::default()
    };
    Conn::new(&paths, &model).expect("备得好")
}

/// 请求里 `view` 那一项的说明；没有 `view` 的是 `None`。
fn view_said(c: &Conn) -> Option<String> {
    let (_, tools) = c.ends_for_tests();
    let mut said = None;
    lm2_json::raw::elements(tools.as_bytes(), &mut |raw| {
        let text = std::str::from_utf8(raw).unwrap_or_default();
        if crate::presets::name_of(text) == Some("view") {
            let at = text.find("\"description\":\"").expect("有说明") + 15;
            said = Some(text[at..at + text[at..].find('"').expect("有结尾")].to_owned());
        }
        Ok(())
    })
    .expect("读得懂");
    said
}

#[test]
fn a_model_that_takes_images_views_images() {
    let c = conn(&scratch("image"), &["text", "image"], None);
    assert_eq!(view_said(&c).as_deref(), Some("View a file."));
    // CT-9b 起原生工具不做成命令（`tool view` 回「没有这件命令」）。
    assert!(c.offered("view") && !crate::turn::inner::allows(&c, "view"));
}

#[test]
fn an_image_model_with_a_describer_says_it_once() {
    let c = conn(&scratch("both"), &["text", "image"], Some("fake/eye"));
    assert_eq!(view_said(&c).as_deref(), Some("View a file."));
}

#[test]
fn a_text_model_with_a_describer_views_images() {
    let c = conn(&scratch("described"), &["text"], Some("fake/eye"));
    assert_eq!(view_said(&c).as_deref(), Some("View a file."));
}

/// 只收文字、没配转述的：请求里没有 `view`，命令也调不了；别的两件照旧。
#[test]
fn a_text_model_without_a_describer_gets_no_view() {
    let c = conn(&scratch("text"), &["text"], None);
    assert_eq!(view_said(&c), None);
    assert!(!c.offered("view") && !crate::turn::inner::allows(&c, "view"));
    assert!(c.offered("shell") && c.offered("schedule_wakeup"));
    // 配了的转述模型配置里没有那一家（用不上）的同样没有。
    let gone = conn(&scratch("gone"), &["text"], Some("nowhere/eye"));
    assert_eq!(view_said(&gone), None);
}

/// 模型目录声明了 PDF、音频、视频，`view` 还没实现的不列。
#[test]
fn declared_but_unimplemented_kinds_are_not_listed() {
    let c = conn(
        &scratch("pdf"),
        &["text", "image", "pdf", "audio", "video"],
        None,
    );
    assert_eq!(view_said(&c).as_deref(), Some("View a file."));
    let only_pdf = conn(&scratch("pdf-only"), &["text", "pdf"], None);
    assert_eq!(view_said(&only_pdf), None);
}

/// 同一个连接里说明不来回变：换思考强度、压输出上限、重拼开头以后请求的工具说明逐字节一样；配置在连接开好以后改了也照旧
/// （下一次重备连接时才照新的写）。
#[test]
fn the_description_holds_within_a_connection() {
    let root = scratch("stable");
    let mut c = conn(&root, &["text"], Some("fake/eye"));
    let (_, before) = c.ends_for_tests();
    std::fs::remove_file(Paths::under(&root).config_file()).expect("删得了");
    c.set_effort(Some("high".into()));
    c.set_cap(Some(100));
    c.set_cap(None);
    c.refresh_mcp();
    let (_, after) = c.ends_for_tests();
    assert_eq!(before, after);
    assert!(before.contains("\"description\":\"View a file.\""));
}
