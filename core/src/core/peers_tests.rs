use super::*;

#[test]
fn only_the_end_of_an_id_is_enough_to_name_a_session() {
    const ID: &str = "0198c9a0-0000-7000-8000-00aabbccddee";
    for (to, want) in [(ID, true), ("bbccddee", true), ("aabbccddee", true), ("8000-00aabbccddee", false), ("bccddee", false), ("BBCCDDEE", false), ("", false), ("甲乙丙丁", false), ("0198c9a0", false)] {
        assert_eq!(fits(ID, to), want, "{to}");
    }
    assert!(!fits("", "") && !fits("", "bbccddee"), "外面的没有自己的会话");
    // 末尾一样的多写几位，还一样就写整个。
    let near = |other: &str| short(ID, &[ID, other].map(|id| Meta { id: id.into(), ..Meta::default() })).to_owned();
    assert_eq!(near("0198c9a0-0000-7000-8000-00aabbccddef"), "bbccddee");
    assert_eq!(near("0198c9a0-0000-7000-8000-0011bbccddee"), "00aabbccddee");
    assert_eq!(near("0198c9a0-0000-7000-8001-00aabbccddee"), ID);
    assert_eq!(short("outside", &[]), "outside");
}

#[test]
fn what_outside_programs_may_use_is_written_in_words() {
    let read = |v: &str| {
        let mut out = None;
        outside(v, &mut out).map(|()| out.unwrap()).ok()
    };
    let has = |v: &str, name: &str| !preset::denied(!read(v).unwrap(), name);
    assert!(has("sessions send_message", "sessions") && has("sessions send_message", "send_message") && has("  send_message\t", "send_message"));
    assert!(!has("send_message", "sessions") && !has("", "sessions"));
    for bad in ["session", "sessions,send_message", "shell", "发消息", "sessions 发消息"] {
        assert_eq!(read(bad), None, "{bad}");
    }
    // 没有写的时候：两件都能用，都是写得出来的。
    assert_eq!((read("send_message sessions"), OUTSIDE & !OPEN), (Some(OUTSIDE), 0));
}
