use super::*;
use crate::core::route::Image::{No, Refused, Unsure, Yes};
use crate::base::fsx::test_dir;

fn told(c: &Conf, model: &str, n: u64) -> String {
    learn(c, model, n);
    disk::wait();
    std::fs::read_to_string(path(c).unwrap()).unwrap_or_default()
}

fn window(c: &Conf, model: &str) -> u32 {
    known(c, model).0
}

/// 只记更小的，别的模型的原样留着；旧版写的读得出来；坏了的当没有。
#[test]
fn only_a_smaller_window_is_kept_and_the_others_stay_as_they_were() {
    let c = Conf::at(&test_dir("learned"));
    assert_eq!(window(&c, "p/甲😀"), 0);
    assert_eq!(told(&c, "p/甲😀", 40_000), r#"{"p/甲😀":{"window":{"value":40000}}}"#);
    assert_eq!(told(&c, "p/甲😀", 50_000), r#"{"p/甲😀":{"window":{"value":40000}}}"#);
    assert_eq!(told(&c, "p/甲😀", 30_000), r#"{"p/甲😀":{"window":{"value":30000}}}"#);
    let old = r#"{"old/m":{"window":{"value":8192,"at":"2026-10-01T03:25:54.000Z"}},"p/甲😀":{"window":{"value":30000}},"p/小😀":{"window":{"value":3999}},"p/引\"号":{"window":{"value":1200}}}"#;
    std::fs::write(path(&c).unwrap(), old).unwrap();
    assert_eq!(["old/m", "p/甲😀", "p/乙", "p/小😀"].map(|m| window(&c, m)), [8192, 30_000, 0, 0]);
    // 小得离谱的不记；以前记下的当没有，学到对的就盖掉。名字里要转义的，一个模型也只有一格。
    assert_eq!(told(&c, "p/引\"号", 3999), old);
    assert_eq!(told(&c, "p/引\"号", 9000), old.replace("1200", "9000"));
    for bad in ["", "不是 JSON😀", r#"{"p/甲😀":{"window":{"val"#, "[1]"] {
        std::fs::write(path(&c).unwrap(), bad).unwrap();
        assert_eq!(window(&c, "p/甲😀"), 0, "{bad}");
        assert_eq!(told(&c, "p/甲😀", 7000), r#"{"p/甲😀":{"window":{"value":7000}}}"#, "{bad}");
    }
}

/// 不收图的和窗口记在一起，互相不盖掉；只在记下时的那个地址上算数；密钥可能写在地址的问号后面，不记。配置、资料里写了的照写的。
#[test]
fn a_model_that_takes_no_images_is_kept_with_its_address() {
    let dir = test_dir("learned-blind");
    let set = |url: &str, more: &str| std::fs::write(dir.join("config.toml"), format!("models.chat = \"p/甲😀\"\n[providers.p]\nbase_url = \"{url}\"\n{more}")).unwrap();
    set("http://h/v1?key=秘密", "");
    let c = Conf::at(&dir);
    let sees = |m: &str| c.open(m, "").image.get();
    let now = || {
        disk::wait();
        std::fs::read_to_string(path(&c).unwrap()).unwrap_or_default()
    };
    // 哪里都没有写的当成看得了。
    assert_eq!(sees("p/甲😀"), Unsure);
    learn(&c, "p/甲😀", 40_000);
    blind(&c, &c.open("p/甲😀", ""));
    let both = r#"{"p/甲😀":{"window":{"value":40000},"inputs":{"value":["text"],"base_url":"http://h/v1"}}}"#;
    assert_eq!(now(), both);
    assert_eq!((sees("p/甲😀"), sees("p/乙")), (Refused, Unsure));
    assert_eq!(c.open("p/甲😀", "").window, 40_000);
    // 再记一样的不重写；学到更小的窗口，这一样还在。
    blind(&c, &c.open("p/甲😀", ""));
    assert_eq!(now(), both);
    learn(&c, "p/甲😀", 30_000);
    assert_eq!(now(), r#"{"p/甲😀":{"inputs":{"value":["text"],"base_url":"http://h/v1"},"window":{"value":30000}}}"#);
    // 换了地址就是另一家；换回来还算数。
    set("http://h2/v1", "");
    assert_eq!(sees("p/甲😀"), Unsure);
    set("http://h/v1", "");
    assert_eq!(sees("p/甲😀"), Refused);
    // 配置里写了的照配置。
    for (inputs, want) in [("[\"text\", \"image\"]", Yes), ("[\"text\"]", No)] {
        set("http://h/v1", &format!("models.\"甲😀\".inputs = {inputs}\n"));
        assert_eq!(sees("p/甲😀"), want);
    }
    // 后来取到了资料，写着看得了、看不了的照资料；还是不知道的照记下的。
    set("http://h/v1", "");
    std::fs::create_dir_all(dir.join("cache/models")).unwrap();
    for (marks, want) in [("i", Yes), ("", No), ("u", Refused), ("u?", Refused), ("mu", Refused)] {
        std::fs::write(c.models("p", ".tsv"), format!("甲😀\t\t\t0\t0\t{marks}\t?\n乙\n")).unwrap();
        assert_eq!(sees("p/甲😀"), want, "{marks}");
    }
    // 会话照新的配置、资料再找一遍的时候，试过的还算数，哪怕文件里还没有；换了地址的不算。
    set("http://h3/v1", "");
    let was = c.open("p/甲😀", "");
    was.image.set(Refused);
    assert_eq!(c.again(&was, "").image.get(), Refused);
    set("http://h4/v1", "");
    assert_eq!(c.again(&was, "").image.get(), Unsure);
    // 只有名字的、列表里没有的，都是不知道。
    assert_eq!((sees("p/乙"), sees("p/丙")), (Unsure, Unsure));
}

/// 应急模式什么都不往硬盘上写，以前记下的照用。配置里写了的在它前面，目录的在它后面。
#[test]
fn the_config_comes_first_and_the_catalog_last() {
    let dir = test_dir("learned-order");
    std::fs::write(dir.join("config.toml"), "models.chat = \"p/甲\"\n[providers.p]\nbase_url = \"http://h/v1\"\nmodels.乙.window = 100000\n").unwrap();
    std::fs::create_dir_all(dir.join("cache/models")).unwrap();
    let mut c = Conf::at(&dir);
    std::fs::write(c.models("p", ".tsv"), "甲\topenai-chat\t\t200000\t0\t\t\n乙\topenai-chat\t\t200000\t0\t\t\n").unwrap();
    let size = |c: &Conf, m: &str| c.open(m, "").window;
    assert_eq!([size(&c, "p/甲"), size(&c, "p/乙")], [200_000, 100_000]);
    c.rescue = true;
    assert_eq!(told(&c, "p/甲", 40_000), "");
    c.rescue = false;
    told(&c, "p/甲", 40_000);
    told(&c, "p/乙", 50_000);
    for rescue in [false, true] {
        c.rescue = rescue;
        assert_eq!([size(&c, "p/甲"), size(&c, "p/乙")], [40_000, 100_000]);
    }
}
