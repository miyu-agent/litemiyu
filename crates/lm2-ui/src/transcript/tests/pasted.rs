//! 读回的你说的话里收成块的粘贴（`chips.rs` 的 `pasted_back`）。

use super::apply;
use crate::core::Push;
use crate::transcript::Transcript;

/// 收成块以后正文只剩块上的字：留着的容量照收好的字要，不照原文要（帮手一百四十一，P1：600 kB 的粘贴收成一行以后原来还留着
/// 600 kB 的空容量，跟着这一句一直留着）。块里的原文照旧整段留在块上，中文、表情结尾的也一字不差。
#[test]
fn a_pasted_back_block_keeps_only_the_room_its_label_needs() {
    let pasted: String = (0..3000)
        .map(|i| format!("{i:06} 粘贴的一行字 😀\n"))
        .collect();
    let head = "看看这一大段：";
    let tail = "最后一句🇨🇳";
    let said = format!("{head}{pasted}{tail}");
    let label = "[已粘贴 3000 行]";
    let (from, to) = (head.len(), head.len() + pasted.len());
    let mut t = Transcript::default();
    apply(
        &mut t,
        vec![
            Push::Said { seq: 1, text: said },
            Push::Pasted {
                seq: 1,
                blocks: vec![(from, to, label.to_owned())],
            },
        ],
    );
    let entry = t.entries.last().expect("那一句在正文里");
    let shown = format!("{head}{label}{tail}");
    assert_eq!(entry.text, shown);
    assert!(
        entry.text.capacity() < shown.len() + 64,
        "容量 {} 照收好的字要",
        entry.text.capacity()
    );
    assert!(
        entry
            .pasted
            .iter()
            .any(|chip| &*chip.full == pasted.as_str()),
        "块上留着整段原文"
    );
}
