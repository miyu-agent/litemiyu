//! 配置里的 MCP 服务：阶段 3 接上了主干的 MCP 模块（`lm2_core::mcp`），这里只是给界面原来的路径留一个口子，换成主干的那几样
//! （配置的读法、写错了的几处、上次列到几件工具的缓存），不另写一份。

pub use lm2_core::mcp::{McpServer, Reach, configured, remembered_tools};
