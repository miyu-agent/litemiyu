//! 应急模式（`--rescue`，阶段 3 的 P14）在界面这一头（旧程序 `rescue.rs`、`rescue/start.rs`）：进全屏以前备好（[`start`]，读
//! 命令行、环境变量和配置在 `lm2_core::rescue`），备不好的照实说缺什么、怎么给，退出（退出码 2），不进一个什么都干不了的界面；
//! 给子程序去掉的那个环境变量的名字；「这个进程是不是应急模式」。界面上哪些不列在 `app/rescue.rs`。平常起来（不带 `--rescue`）
//! 不读这里的字。

use std::process::ExitCode;

use lm2_core::rescue::{self, NotReady, Prepared};
use lm2_core::setup::Paths;

use crate::config::{Config, RescueWords};

/// 应急模式的 key 放在这个环境变量里：起别的程序（编辑器、剪贴板、打开链接）时去掉，不传给它们。
pub const API_KEY: &str = rescue::API_KEY;

/// 这个进程是不是应急模式：崩了不记崩溃记录（`crash.rs`，崩的钩子里拿不到界面的状态）。
#[optimize(size)]
pub fn is_on() -> bool {
    rescue::on()
}

/// 备好的应急模式，连同它的字。
pub struct Started {
    pub prepared: Prepared,
    pub words: RescueWords,
}

/// 照命令行读好的 `args` 备好、进应急模式，交回备好的和字；备不好的说清，交回退出码。
///
/// # Errors
///
/// 退出码：缺东西、写得不对的 2；字读不懂的 1。
#[optimize(size)]
pub fn start(config: &Config, args: &rescue::Args) -> Result<Started, ExitCode> {
    let words = config.rescue_words().map_err(|error| {
        eprintln!("litemiyu: {error}");
        ExitCode::FAILURE
    })?;
    let paths =
        Paths::from_env().unwrap_or_else(|_| Paths::under(std::path::Path::new(rescue::NOWHERE)));
    match rescue::prepare(args, |name| std::env::var(name).ok(), &paths) {
        Ok((doc, prepared)) => {
            rescue::enter(doc, true);
            Ok(Started { prepared, words })
        }
        Err(NotReady::Missing(names, unreadable)) => {
            let missing = names.join(&words.missing_sep);
            eprintln!("{}", words.missing.replace("{missing}", &missing));
            if let Some(why) = unreadable {
                let why = crate::human::why::table(config.language.code()).say(&why);
                eprintln!("{}", words.missing_config.replace("{why}", &why));
            }
            eprintln!("\n{}", words.help.join("\n"));
            Err(ExitCode::from(2))
        }
        Err(NotReady::Bad(name)) => {
            eprintln!("{}", words.bad.replace("{name}", name));
            Err(ExitCode::from(2))
        }
    }
}
