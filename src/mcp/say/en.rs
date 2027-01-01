//! 英文。

pub const NONE: &str = "No MCP servers in config.toml";
pub const LOCAL: &str = "runs on this machine, needs no login";
pub const HERE: &str = "runs on this machine";
pub const HOLDS: &str = "% tool|% tools";
pub const UNREAD: &str = "tools not listed yet";
pub const TOKEN: &str = "uses the token in config.toml";
pub const IN: &str = "logged in";
pub const OUT: &str = "not logged in";
pub const EXPIRED: &str = "login expired";
pub const OFF: &str = "turned off";
pub const BAD: &str = "error in config.toml, line %: %";
pub const HOW: &str = concat!("If a server needs a login, run ", own!(), " mcp login <name>");

pub const NO_SUCH: &str = concat!("No such MCP server: %. Run ", own!(), " mcp to list them");
pub const IS_LOCAL: &str = "% runs on this machine and needs no login";
pub const HAS_TOKEN: &str = "% uses the token set as bearer in config.toml. To log in instead, remove bearer first";
pub const PLAIN: &str = "The URL of % does not use https, so logging in is not safe";
pub const WRONG: &str = "Cannot use %, error in config.toml, line %: %";

pub const ASKING: &str = "Asking % how to log in";
pub const WIDER: &str = "This login is valid for all services on %";
pub const OPEN: &str = "Login server: %\nOpening the browser. If it does not open, visit this URL:\n\n%";
pub const PASTE: &str = "If the browser is on another computer, it cannot open the last page after you log in. Copy the full URL from its address bar, paste it here and press Enter.";
pub const NOT_THIS: &str = "This URL does not belong to this login; paste it again";
pub const DONE: &str = "Logged in to %";
pub const FAILED: &str = "Cannot log in to %: %";

pub const PAGE_DONE: &str = "Logged in to %. You can close this page.";
pub const PAGE_FAILED: &str = "The login was not completed. See the terminal for the reason.";
pub const PAGE_OTHER: &str = "This page does not belong to the current login to %.";

pub const NO_LOGIN: &str = "the server offers no login";
pub const NO_ABOUT: &str = "cannot read the login information of the server: %";
pub const BAD_RESOURCE: &str = "the login information of the server is for another URL, %";
pub const UNSAFE: &str = "URLs used to log in must start with https://, the server gave %";
pub const NO_SERVER: &str = "cannot read the information of login server %: %";
pub const OTHER_ISSUER: &str = "the information of login server % is for another login server, %";
pub const LACKS: &str = "the information of the login server lacks %";
pub const NO_PKCE: &str = "the login server does not support the required protection (PKCE S256)";
pub const NO_CLIENT: &str = concat!("the login server requires registration in advance. Register ", title!(), " on its website, then set client_id in [mcp.%] in config.toml");
pub const NO_SECRET: &str = "the key named by client_secret does not exist";
pub const NOT_REGISTERED: &str = "the login server refused the registration: %";
pub const NEW_ISSUER: &str = concat!("the login server changed from % to %, so client_id may no longer fit. If this is expected, run ", own!(), " mcp logout %, then log in again");
pub const BAD_ISS: &str = "the answer did not come from login server %";
pub const DENIED: &str = "the login server answered %";
pub const NO_CODE: &str = "the login server returned no authorization code";
pub const BAD_REPLY: &str = "the reply of the login server is not valid";
pub const MOVED: &str = ", it redirects to %";
pub const NO_PORT: &str = "cannot receive the result on this machine: %";
pub const NO_RANDOM: &str = "the system cannot generate random numbers";
pub const NO_TLS: &str = concat!("this build of ", title!(), " has no https support, so it cannot log in");
pub const NOT_SAVED: &str = "cannot write %: %";
pub const NOT_READ: &str = "cannot read %: %";
pub const BROKEN: &str = "the content of % is not valid; correct the file, or delete it and log in to all MCP servers again";

pub const LEFT: &str = "Logged out of %, its tokens were deleted from this machine";
pub const NOT_IN: &str = "Not logged in to %";
pub const NOT_TOLD: &str = "Cannot tell the login server; the tokens may stay valid there until they expire: %";

pub const USE: &str = "Usage:";
pub const USE_LIST: &str = concat!("  ", own!(), " mcp                   List MCP servers and whether you are logged in");
pub const USE_LOGIN: &str = concat!("  ", own!(), " mcp login <name>      Log in to an MCP server in the browser");
pub const USE_LOGOUT: &str = concat!("  ", own!(), " mcp logout <name>     Log out and delete the tokens on this machine");
