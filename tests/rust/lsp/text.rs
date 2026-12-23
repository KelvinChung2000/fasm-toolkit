use super::*;
use rstest::rstest;

fn change(start: (u32, u32), end: (u32, u32), text: &str) -> TextDocumentContentChangeEvent {
    TextDocumentContentChangeEvent {
        range: Some(ls_types::Range::new(
            Position::new(start.0, start.1),
            Position::new(end.0, end.1),
        )),
        range_length: None,
        text: text.to_owned(),
    }
}

#[rstest]
#[case::insert("ab\ncd\n", (1, 1), (1, 1), "X", "ab\ncXd\n")]
#[case::join_lines("ab\ncd\nef", (0, 2), (1, 0), "", "abcd\nef")]
#[case::split_line("ab\ncd\nef", (1, 1), (1, 1), "\r\n\n", "ab\nc\n\nd\nef")]
#[case::replace_lines("ab\ncd\nef\n", (0, 1), (2, 1), "1\n2\n3", "a1\n2\n3f\n")]
#[case::after_the_end("ab", (7, 9), (8, 0), "\nc", "ab\nc")]
#[case::after_a_wide_character("é😀x\ny", (0, 3), (0, 4), "z\n", "é😀z\n\ny")]
#[case::whole_line("ab\ncd\n", (0, 0), (1, 0), "", "cd\n")]
fn a_change_keeps_the_line_starts(
    #[case] old: &str,
    #[case] start: (u32, u32),
    #[case] end: (u32, u32),
    #[case] text: &str,
    #[case] new: &str,
) {
    let mut changed = Text::new(old.to_owned());
    let before = changed.clone();
    changed.apply(change(start, end, text), Encoding::Utf16);
    assert_eq!(changed.as_ref(), new);
    assert_eq!(changed.0.starts, Text::new(new.to_owned()).0.starts);
    assert_eq!(before.as_ref(), old);
}

#[rstest]
#[case::utf_16(Encoding::Utf16, 3)]
#[case::utf_8(Encoding::Utf8, 6)]
fn a_column_counts_in_the_encoding(#[case] encoding: Encoding, #[case] column: u32) {
    let text = Text::new("ab\né😀x\n".to_owned());
    let position = Position::new(1, column);
    assert_eq!(text.position(9, encoding), position);
    assert_eq!(text.byte(position, encoding), 9);
    assert_eq!(text.line(1), 3..10);
}

#[rstest]
#[case::same("abc", "abc", 3..3, 3..3)]
#[case::repeated("aaa", "aaaa", 3..3, 3..4)]
#[case::part_of_a_character("aéb", "aèb", 1..3, 1..3)]
#[case::last_byte_of_a_character("aéb", "aĩb", 1..3, 1..3)]
#[case::several_blocks(&"ab".repeat(9000), &format!("{}c{}", "ab".repeat(4000), "ab".repeat(5000)), 8000..8000, 8000..8001)]
fn a_difference_is_one_part(
    #[case] old: &str,
    #[case] new: &str,
    #[case] old_part: Range<usize>,
    #[case] new_part: Range<usize>,
) {
    let found = Difference::between(old, new);
    assert_eq!((&found.old, &found.new), (&old_part, &new_part));
    assert_eq!(found.to_old(new.len()), Some(old.len()));
    assert_eq!(found.to_new(old.len()), new.len());
    assert_eq!(found.to_old(0), Some(0));
}
