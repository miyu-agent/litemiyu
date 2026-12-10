//! DP-1b（2026-12-10）：会话记着的那一家删掉了、默认对话模型也连带清掉了（一个默认模型都没有）时，全屏界面照样打开旧会话、
//! 读得到历史（原来开不了），说话照「没有可用的模型」结束这一轮，`/model` 换一个模型以后照常说。

use crate::cli::{Home, Input, serve, stream};
use crate::replies::says;
use crate::support::{Options, Session};

#[test]
fn an_old_session_opens_without_any_default_and_talks_after_model() {
    let server = serve(vec![
        stream(says(&["另一家答的🐚"])),
        stream(says(&["换了以后答的 ✅"])),
    ]);
    let home = Home::new(None);
    let fake = format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{0}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\n\n[tui]\nkeys = \"arrows\"\n",
        server.base_url
    );
    let both = format!(
        "{fake}\n[providers.other]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.other.models.\"m2\"]\n\n[models]\nchat = \"other/m2\"\n",
        server.base_url
    );
    home.write_config(&both);
    let out = home.run(&["ask", "第一句 🙂"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let id = home.sessions().remove(0);
    home.write_config(&fake);
    let screen = Session::spawn_at(
        (home.data.clone(), home.home.clone(), home.work.clone()),
        &["-s", &id],
        &Options::default(),
    );
    screen.wait_for("另一家答的🐚", "旧会话打开了，历史照样在");
    screen.wait_for(
        "原模型不可用：other/m2，也没有设置默认模型，请用 /model 换一个",
        "写一行为什么、到哪里换",
    );
    screen.type_text("接着说");
    screen.press_enter();
    screen.wait_for("没有可用的模型", "没换模型：照没有可用的模型结束这一轮");
    screen.type_text("/model");
    screen.press_enter();
    screen.wait_until("列出 m1", |s| s.screen().contains("m1"));
    screen.type_text("m1");
    screen.wait_until("筛成一个", |s| s.screen().contains("1 个"));
    screen.press_enter();
    screen.type_text("换了再说");
    screen.press_enter();
    screen.wait_for("换了以后答的 ✅", "换了模型照常说");
    let talks = server.talks();
    assert_eq!(talks.len(), 2, "{talks:?}");
    assert!(talks[1].contains(r#""model":"m1""#), "{}", talks[1]);
}
