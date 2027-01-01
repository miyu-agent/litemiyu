//! 最下面一层：JSON、事件循环、数字和时间、配置项的表、文件的小工具、系统调用的薄包装。只依赖 libc 和 std。
pub mod disk;
pub mod door;
pub mod ev;
pub mod fmt;
pub mod fsx;
pub mod guard;
#[cfg(any(test, target_os = "macos", target_os = "android"))]
pub mod heap;
pub mod json;
pub mod keys;
#[cfg(target_os = "macos")]
pub mod mac;
#[cfg(target_os = "macos")]
pub mod names;
pub mod opt;
#[cfg(any(test, feature = "testing"))]
pub mod peek;
#[cfg(any(target_os = "macos", test))]
pub mod roots;
pub mod rpc;
pub mod split;
pub mod sys;
pub mod wait;
#[cfg(any(test, target_os = "macos", target_os = "linux", target_os = "android"))]
pub mod zone;
