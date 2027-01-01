//! English.

pub const NO_TIER: &str = "No model is set for %";
pub const LACK_MODEL: &str = "No model is set";
pub const LACK_URL: &str = "No base URL is set for provider %";
pub const LACK_KEY: &str = "Provider % has no key, or the key has characters that cannot be sent";
pub const BAD_VALUE: &str = "Invalid value for \"%\"";
pub const UNDONE_TURN: &str = "This turn has already been undone";
pub const FAR_TURN: &str = "This turn was not found and cannot be undone";
pub const NO_JOB: &str = "The task has already ended";
pub const WINDOW_RANGE: &str = "Must be 0 or an integer from % to %";
pub const EVERY: &str = "Every %";
pub const AGENT_OVER: &str = "This subagent has stopped and can no longer be talked to";
pub const NOT_WAITING: &str = "This message is no longer waiting to be sent";
pub const NOT_RUNNING: &str = "This session has no turn running";
pub const CONFIG_STOPPED: &str = "The configuration program stopped unexpectedly; the change may not be saved, so try again";
pub const OTHER_VERSION: &str = concat!(own!(), "-config must be version %; restart the program if ", title!(), " was just updated, otherwise reinstall it");
