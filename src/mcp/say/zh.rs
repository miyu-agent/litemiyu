//! 中文。

pub const NONE: &str = "config.toml 中没有 MCP 服务";
pub const LOCAL: &str = "在本机运行，不需要登录";
pub const HERE: &str = "在本机运行";
pub const HOLDS: &str = "% 个工具";
pub const UNREAD: &str = "尚未列出工具";
pub const TOKEN: &str = "使用 config.toml 中的令牌";
pub const IN: &str = "已登录";
pub const OUT: &str = "未登录";
pub const EXPIRED: &str = "登录已过期";
pub const OFF: &str = "已关闭";
pub const BAD: &str = "config.toml 第 % 行有误：%";
pub const HOW: &str = concat!("如果服务需要登录，请运行 ", own!(), " mcp login <名称>");

pub const NO_SUCH: &str = concat!("MCP 服务 % 不存在，运行 ", own!(), " mcp 可以查看全部服务");
pub const IS_LOCAL: &str = "% 在本机运行，不需要登录";
pub const HAS_TOKEN: &str = "% 使用 config.toml 中 bearer 指定的令牌。如果要改为登录，请先删除 bearer";
pub const PLAIN: &str = "% 的网址不使用 https，无法安全登录";
pub const WRONG: &str = "无法使用 %，config.toml 第 % 行有误：%";

pub const ASKING: &str = "正在查询 % 的登录方式";
pub const WIDER: &str = "此登录对 % 上的所有服务有效";
pub const OPEN: &str = "登录服务：%\n正在打开浏览器。如果浏览器没有打开，请访问下面的网址：\n\n%";
pub const PASTE: &str = "如果浏览器在另一台电脑上，登录后它会显示无法打开网页。请复制地址栏中的完整网址，粘贴到这里并按 Enter。";
pub const NOT_THIS: &str = "这个网址不属于本次登录，请重新粘贴";
pub const DONE: &str = "已登录 %";
pub const FAILED: &str = "无法登录 %：%";

pub const PAGE_DONE: &str = "已登录 %，可以关闭这个页面。";
pub const PAGE_FAILED: &str = "登录没有完成，请回到终端查看原因。";
pub const PAGE_OTHER: &str = "这个页面不属于 % 的本次登录。";

pub const NO_LOGIN: &str = "服务没有提供登录方式";
pub const NO_ABOUT: &str = "无法读取服务的登录说明：%";
pub const BAD_RESOURCE: &str = "服务的登录说明属于另一个网址 %";
pub const UNSAFE: &str = "登录使用的网址应以 https:// 开头，服务提供的是 %";
pub const NO_SERVER: &str = "无法读取登录服务 % 的说明：%";
pub const OTHER_ISSUER: &str = "登录服务 % 的说明属于另一个登录服务 %";
pub const LACKS: &str = "登录服务的说明中没有 %";
pub const NO_PKCE: &str = "登录服务不支持必需的安全验证（PKCE S256）";
pub const NO_CLIENT: &str = concat!("登录服务要求预先登记。请在登录服务的网站上登记 ", title!(), "，然后在 config.toml 的 [mcp.%] 中填写 client_id");
pub const NO_SECRET: &str = "client_secret 指定的密钥不存在";
pub const NOT_REGISTERED: &str = "登录服务拒绝了登记：%";
pub const NEW_ISSUER: &str = concat!("登录服务从 % 变成了 %，client_id 可能不再适用。确认无误后，请先运行 ", own!(), " mcp logout %，再重新登录");
pub const BAD_ISS: &str = "返回的结果不是来自登录服务 %";
pub const DENIED: &str = "登录服务返回 %";
pub const NO_CODE: &str = "登录服务没有返回授权码";
pub const BAD_REPLY: &str = "登录服务返回的内容无效";
pub const MOVED: &str = "，对方要求转到 %";
pub const NO_PORT: &str = "无法在本机接收登录结果：%";
pub const NO_RANDOM: &str = "系统无法生成随机数";
pub const NO_TLS: &str = concat!("这个版本的 ", title!(), " 不支持 https，无法登录");
pub const NOT_SAVED: &str = "无法写入 %：%";
pub const NOT_READ: &str = "无法读取 %：%";
pub const BROKEN: &str = "% 的内容无效，请修正这个文件，或者删除它并重新登录全部 MCP 服务";

pub const LEFT: &str = "已退出登录 %，本机保存的令牌已删除";
pub const NOT_IN: &str = "% 没有登录";
pub const NOT_TOLD: &str = "无法通知登录服务，令牌在它过期之前可能仍然有效：%";

pub const USE: &str = "用法：";
pub const USE_LIST: &str = concat!("  ", own!(), " mcp                   列出 MCP 服务和登录状态");
pub const USE_LOGIN: &str = concat!("  ", own!(), " mcp login <名称>      在浏览器中登录 MCP 服务");
pub const USE_LOGOUT: &str = concat!("  ", own!(), " mcp logout <名称>     退出登录，删除本机保存的令牌");
