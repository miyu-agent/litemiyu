//! `read` 读到的图交给 `models.vision` 转述（2026-11-27 帮手四十一，接帮手四十五的 `turn/sight.rs`）：工具结果里的图记在 `tool`
//! 那一条的 `images` 里，看不了图的模型下一次请求以前先转述它，工具结果里的图换成 `<image-description>` 包着的转述。期望照发行版
//! 2026.11.2 的请求写（帮手四十一的对照脚本 `probe_vision.py`：三个请求两边逐字节一样）。

use crate::cli::{Home, serve, stream};
use crate::replies::{calls, says};

/// 1×1 的 PNG。
const PIXEL: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x60, 0x60, 0x60,
    0x00, 0x00, 0x00, 0x05, 0x00, 0x01, 0x87, 0xa1, 0x4e, 0xd4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

#[test]
fn an_image_read_by_a_blind_model_is_described_by_the_vision_model() {
    // 转述的请求不带工具：假服务器当它是旁路的，回一句「题」，所以转述就是「题」。
    let server = serve(vec![
        stream(calls("read", r#"{"file_path":"img.png"}"#)),
        stream(says(&["看到了"])),
    ]);
    let home = Home::new(None);
    std::fs::write(home.work.join("img.png"), PIXEL).expect("写得进");
    home.write_config(&format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\ninputs = [\"text\"]\n\n[providers.fake.models.\"eye\"]\ninputs = [\"text\", \"image\"]\n\n\
         [models]\nchat = \"fake/m1\"\nvision = \"fake/eye\"\n",
        server.base_url
    ));
    let out = home.run(&["ask", "--yes", "看看这张图"], crate::cli::Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let eyes: Vec<String> = server
        .requests()
        .into_iter()
        .filter(|b| b.contains(r#""model":"eye""#))
        .collect();
    assert_eq!(eyes.len(), 1, "转述一次：{eyes:?}");
    assert!(
        eyes[0].contains("看看这张图") && eyes[0].contains("data:image/png;base64,"),
        "{}",
        eyes[0]
    );
    let talks = server.talks();
    assert_eq!(talks.len(), 2, "{talks:?}");
    assert!(
        talks[1].contains(
            r#"{"role":"tool","tool_call_id":"call_1","content":"<image-description>\n题\n</image-description>\n"}"#
        ),
        "{}",
        talks[1]
    );
    assert!(!talks[1].contains("cannot view images"), "{}", talks[1]);
}
