//! 施工 PH-1：配置里手写的头拼进模型（[`super::resolve`]）。

use super::{Paths, resolve};

/// 施工 PH-1：手写的头拼进模型，引用取好；引用的密钥取不到的这一家用不上（原话同 Miyu）；写错了的整个不收、这一家照用。
#[test]
fn written_headers_are_resolved_into_the_model() {
    let paths = Paths::under(std::path::Path::new("/nonexistent/lm2-headers"));
    let config = |headers: &str| {
        crate::toml::parse(&format!(
            "[providers.p]\nbase_url = \"http://127.0.0.1:9/v1\"\nheaders = [{headers}]\n[models]\nchat = \"p/a\"\n"
        ))
        .expect("写法对")
    };
    let good = resolve(
        &paths,
        &config("\"X-Model: {model}\", \"X-Plain: 1\""),
        "p/a",
    )
    .expect("拼得出");
    assert!(good.unusable.is_none());
    let names: Vec<&str> = good.headers.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(names, ["X-Model", "X-Plain"]);
    let missing = resolve(&paths, &config("\"X-Token: {secret:nope}\""), "p/a").expect("照开");
    assert_eq!(
        missing.unusable.as_deref(),
        Some(r#"provider "p" header "X-Token" has no usable {secret:nope}"#)
    );
    let wrong = resolve(
        &paths,
        &config("\"Host: x\", \"X-Token: {secret:nope}\""),
        "p/a",
    )
    .expect("照开");
    assert!(
        wrong.unusable.is_none() && wrong.headers.is_empty(),
        "写错了的整个不收"
    );
}
