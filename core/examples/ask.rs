//! 问一句话，把回答写出来：
//!
//! ```sh
//! DEEPSEEK_API_KEY=… cargo run -p yujian --example ask -- "用一句话介绍 epoll"
//! ```
//!
//! 什么都不留在硬盘上，模型没有工具可用。另外写了 `YUJIAN_URL` 的，请求发到那个地址去。

use std::env;
use std::io::{Write, stdout};
use yujian::{Agent, Update};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut config = String::from("models.chat = \"deepseek/deepseek-flash\"\n");
    if let Ok(url) = env::var("YUJIAN_URL") {
        config += &format!("providers.deepseek.base_url = \"{url}\"\n");
    }
    let mut agent = Agent::new()
        .name("Ask")
        .config(&config)
        .secret("deepseek", env::var("DEEPSEEK_API_KEY")?)
        .system("Answer in one short paragraph.")
        .open()?;

    let chat = agent.session(env::temp_dir())?;
    agent.ask(chat, &env::args().skip(1).collect::<Vec<_>>().join(" "))?;

    let mut failed = None;
    agent.run(&mut |_, update| match update {
        Update::AgentMessageChunk { text } => {
            let _ = stdout().write_all(text.as_bytes()).and_then(|()| stdout().flush());
        }
        Update::TurnEnd { error, .. } => failed = error.map(str::to_owned),
        _ => {}
    });
    println!();
    failed.map_or(Ok(()), |why| Err(why.into()))
}
