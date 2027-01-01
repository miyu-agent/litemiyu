//! 代替 `common.rs`：手机上没有别的程序，也就没有共用的配置。

use std::path::PathBuf;

use super::conf::{self, Conf};
use crate::base::opt::Bad;

pub const ENV: u8 = u8::MAX;
pub const MORE: u8 = ENV - 1;

pub fn secrets(c: &Conf, _: &str, _: &str) -> Option<String> {
    c.file("secrets.toml")
}

pub fn apart(_: &str, _: &str) -> bool {
    false
}

pub fn bare(_: &str, _: &str) -> bool {
    false
}

pub fn parted(_: &str, _: &str) -> bool {
    false
}

pub fn lent(_: &str, _: &str, _: &str) -> Vec<(String, String)> {
    Vec::new()
}

impl Conf {
    pub fn lent(&self, _: &str) -> Vec<(String, String)> {
        Vec::new()
    }

    pub(super) fn shelf(&self, _: usize) -> Option<PathBuf> {
        None
    }

    pub(super) fn common(&self) -> bool {
        false
    }

    pub fn join(&self, own: &str, _: &mut Vec<(PathBuf, Bad)>) -> String {
        own.into()
    }

    pub(super) fn learn(&mut self, _: fn(&Conf, &str, &mut Vec<(PathBuf, Bad)>) -> String, own: &str, _: conf::Other) -> String {
        own.into()
    }
}
