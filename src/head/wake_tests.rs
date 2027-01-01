use super::*;

/// 不是测试：[`super::super::tool`] 的 `open` 在测试程序里起的后台那一份；编号是最后一个参数。
#[test]
fn as_the_background() {
    if env::var("YUJIAN_TEST_WAKE").is_empty() {
        return;
    }
    if let Some(id) = std::env::args().next_back() {
        run(&id);
    }
}
