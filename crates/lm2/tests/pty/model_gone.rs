//! 会话记着的模型那一家从配置里删了（2026-11-28 帮手九十二，C-103；同旧程序界面 `transcript/model.rs`）：重开时退回 `[models] chat`，
//! 写一行暗色的「原模型不可用，已切换为默认」，日志里记一条换模型，以后照它。

use crate::cli::{Home, Input, serve, stream};
use crate::replies::says;
use crate::support::{Options, Session};

#[test]
fn reopening_a_session_whose_model_is_gone_says_it_fell_back() {
    let server = serve(vec![
        stream(says(&["用另一家答的"])),
        stream(says(&["默认的答了 ✅"])),
    ]);
    let home = Home::new(None);
    let both = format!(
        "{}\n[providers.other]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.other.models.\"m2\"]\n",
        crate::cli::config(&server.base_url),
        server.base_url
    );
    home.write_config(&both);
    let out = home.run(&["ask", "--model", "other/m2", "第一句 🙂"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let id = home.sessions().remove(0);
    home.write_config(&crate::cli::config(&server.base_url));
    let screen = Session::spawn_at(
        (home.data.clone(), home.home.clone(), home.work.clone()),
        &["-s", &id],
        &Options::default(),
    );
    screen.wait_for("用另一家答的", "旧会话打开了");
    screen.wait_for(
        "原模型不可用，已切换为默认：other/m2 → fake/m1",
        "写了一行为什么退回默认",
    );
    screen.type_text("接着说");
    screen.press_enter();
    screen.wait_for("默认的答了 ✅", "照默认的模型答了");
    let talk = server.talks().pop().expect("说了");
    assert!(talk.contains(r#""model":"m1""#), "{talk}");
    let log = std::fs::read_to_string(
        home.data
            .join("data")
            .join("sessions")
            .join(&id)
            .join("log.jsonl"),
    )
    .expect("读得到");
    assert!(
        log.contains(r#"{"k":"model","model":"fake/m1""#),
        "记了一条换模型：{log}"
    );
}
