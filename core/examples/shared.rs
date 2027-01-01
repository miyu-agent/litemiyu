//! 用这台电脑上几个程序共用的配置问一句话，把回答写出来：
//!
//! ```sh
//! cargo run --example shared -- "用一句话介绍 epoll"
//! ```
//!
//! 供应商、密钥和模型在 `~/.config/yujian` 里填一次，写法见 `docs/库.md`。这里一样都不用写。

use std::io::{Write, stdout};
use yujian::{Agent, Update};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut agent = Agent::new().name("Shared").shared().open()?;
    for note in agent.notes() {
        eprintln!("ignored: {note}");
    }
    let (model, why) = agent.model();
    if let Some(why) = why {
        return Err(format!("cannot use the model \"{model}\": {why}").into());
    }

    let chat = agent.session(std::env::temp_dir())?;
    agent.ask(chat, &std::env::args().skip(1).collect::<Vec<_>>().join(" "))?;

    let mut failed = None;
    agent.run(&mut |_, update| match update {
        Update::AgentMessageChunk { text } => {
            let _ = stdout().write_all(text.as_bytes());
        }
        Update::TurnEnd { error, .. } => failed = error.map(str::to_owned),
        _ => {}
    });
    println!();
    failed.map_or(Ok(()), |why| Err(why.into()))
}
