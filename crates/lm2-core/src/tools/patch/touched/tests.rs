use super::{Mark, Touch, touched};

/// 新增、删除、改名、改都读得出来，每一块照先后排；中文、表情结尾、CRLF 的补丁同样。
#[test]
fn every_kind_of_file_change_is_read_in_order() {
    let patch = "*** Begin Patch\r\n*** Add File: 新/笔记.txt\r\n+第一行\r\n+结尾😀\r\n*** Delete File: old.txt\r\n\
*** Update File: a.rs\r\n*** Move to: b.rs\r\n@@ fn main\r\n 一\r\n-二\r\n+贰\r\n+贰半\r\n 三\r\n@@\r\n-四😀\r\n*** End Patch\r\n";
    let files = touched(patch).expect("读得懂");
    assert_eq!(files.len(), 3);
    assert_eq!(files[0].path, "新/笔记.txt");
    assert_eq!(files[0].what, Touch::Added(vec!["第一行", "结尾😀"]));
    assert_eq!(
        (files[1].path, &files[1].what),
        ("old.txt", &Touch::Deleted)
    );
    assert_eq!(files[2].path, "a.rs");
    let Touch::Updated { to, hunks } = &files[2].what else {
        panic!("{:?}", files[2]);
    };
    assert_eq!(*to, Some("b.rs"));
    assert_eq!(
        hunks[0],
        vec![
            (Mark::Keep, "一"),
            (Mark::Removed, "二"),
            (Mark::Added, "贰"),
            (Mark::Added, "贰半"),
            (Mark::Keep, "三"),
        ]
    );
    assert_eq!(hunks[1], vec![(Mark::Removed, "四😀")]);
    assert!(touched("not a patch").is_none());
}
