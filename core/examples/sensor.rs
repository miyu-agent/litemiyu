//! 加一件自己的工具：AI 要知道电脑有多热的时候，程序替它读温度传感器。
//!
//! ```sh
//! DEEPSEEK_API_KEY=… cargo run -p yujian --example sensor
//! ```
//!
//! 另外写了 `YUJIAN_URL` 的，请求发到那个地址去。

use yujian::{Agent, Call, Update};

fn read_sensor(call: Call) {
    // 参数是 AI 写的，先解析成数字，才能放进路径。
    let Ok(zone) = call.arg("zone").unwrap_or("0".into()).parse::<u32>() else {
        return call.fail("`zone` must be a whole number, from 0");
    };
    match std::fs::read_to_string(format!("/sys/class/thermal/thermal_zone{zone}/temp")) {
        Ok(text) => call.reply(format!("{} millidegrees Celsius", text.trim())),
        Err(why) => call.fail(format!("cannot read sensor {zone}: {why}")),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let schema = r#"{"type":"object","properties":{"zone":{"type":"integer","description":"Which sensor, from 0."}}}"#;
    let mut config = String::from("models.chat = \"deepseek/deepseek-flash\"\n");
    if let Ok(url) = std::env::var("YUJIAN_URL") {
        config += &format!("providers.deepseek.base_url = \"{url}\"\n");
    }
    let mut agent = Agent::new()
        .config(&config)
        .secret("deepseek", std::env::var("DEEPSEEK_API_KEY")?)
        .tool("read_sensor", "Read a temperature sensor of this computer.", schema, read_sensor)
        .open()?;
    let chat = agent.session(".")?;
    agent.ask(chat, "这台电脑现在有多热？")?;
    agent.run(&mut |_, update| match update {
        Update::AgentMessageChunk { text } => print!("{text}"),
        Update::TurnEnd { error: Some(why), .. } => eprintln!("{why}"),
        _ => {}
    });
    Ok(())
}
