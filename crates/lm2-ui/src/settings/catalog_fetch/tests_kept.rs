//! 配置界面连着看好几家没配的（2026-12-01 帮手一百一十八，设计第五节甲）：进页那一趟取到的正文留着，从里面在后台抽每一家，
//! 只 GET 一次；手里没有正文的（进页时缓存是新的、没去取）头一回要时补取一次，以后照样从留着的抽。关着 `update`、测试造的不许连网
//! 的不取，列不出（不来回取）。

use std::sync::atomic::Ordering;

use super::tests::{Scratch, config, fetched, serve, settings};
use crate::settings::Settings;

const TRIMMED: &str = include_str!("../../../../lm2/tests/pty/support/models-dev-trimmed.json");

/// 要几家没配的的模型：先记下等着抽，照节拍收完再要一次。
#[optimize(size)]
fn models_of(settings: &mut Settings, vendors: &[&str]) -> Vec<usize> {
    let catalog = settings.catalog().expect("读得了目录");
    for vendor in vendors {
        catalog.models(vendor);
    }
    settings.poll_catalog();
    fetched(settings);
    let catalog = settings.catalog().expect("读得了目录");
    vendors.iter().map(|v| catalog.models(v).len()).collect()
}

#[test]
#[optimize(size)]
fn looking_at_several_unconfigured_providers_downloads_once() {
    let scratch = Scratch::new("kept");
    let paths = scratch.paths();
    let (url, count) = serve(TRIMMED);
    config(&paths, &url, true);
    let mut settings = settings(&paths);
    settings.show_models();
    fetched(&mut settings);
    assert_eq!(count.load(Ordering::SeqCst), 1, "进页取了一次");
    let got = models_of(&mut settings, &["aihubmix", "opencode", "deepinfra"]);
    assert!(got.iter().all(|n| *n > 0), "{got:?}");
    let got = models_of(&mut settings, &["above"]);
    assert!(got[0] > 0, "{got:?}");
    assert_eq!(
        count.load(Ordering::SeqCst),
        1,
        "都从留着的正文里抽，没再取"
    );
    assert!(
        !paths
            .model_cache()
            .join(lm2_core::catalog::block_file("aihubmix"))
            .exists(),
        "没配的不落盘"
    );
}

#[test]
#[optimize(size)]
fn without_a_kept_body_the_first_look_fetches_once_and_keeps_it() {
    let scratch = Scratch::new("kept-later");
    let paths = scratch.paths();
    let (url, count) = serve(TRIMMED);
    config(&paths, &url, true);
    // 缓存是新的：进页不取，手里没有正文。
    crate::settings::put_catalog(&paths);
    let mut settings = settings(&paths);
    settings.show_models();
    assert!(!settings.fetching_catalog());
    assert_eq!(count.load(Ordering::SeqCst), 0);
    let got = models_of(&mut settings, &["aihubmix"]);
    assert!(got[0] > 0, "{got:?}");
    assert_eq!(count.load(Ordering::SeqCst), 1, "补取了一次");
    let got = models_of(&mut settings, &["opencode", "deepseek"]);
    assert!(got.iter().all(|n| *n > 0), "{got:?}");
    assert_eq!(count.load(Ordering::SeqCst), 1, "以后从留着的抽");
}

#[test]
#[optimize(size)]
fn settings_that_may_not_fetch_list_nothing_and_do_not_retry() {
    let scratch = Scratch::new("kept-off");
    let paths = scratch.paths();
    let (url, count) = serve(TRIMMED);
    config(&paths, &url, false);
    crate::settings::put_catalog(&paths);
    let mut settings = settings(&paths);
    settings.show_models();
    let got = models_of(&mut settings, &["aihubmix"]);
    assert_eq!(got, [0]);
    assert_eq!(count.load(Ordering::SeqCst), 0, "关着 update 不取");
    // 测试造的、留着一份正文的：照样从里面抽（不连网）。
    let mut quiet = Settings::at(paths.clone(), "zh", crate::settings::Outcome::Back).unwrap();
    crate::settings::keep_catalog(&quiet);
    quiet.show_models();
    let got = models_of(&mut quiet, &["aihubmix"]);
    assert!(got[0] > 0, "{got:?}");
    assert_eq!(count.load(Ordering::SeqCst), 0);
}
