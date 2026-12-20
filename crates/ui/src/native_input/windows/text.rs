//! An EDIT control counts UTF-16 units and stores line breaks as CRLF.
//! Schist counts UTF-8 bytes and stores a single LF per break.
use super::{from_native, to_native, TextChange};
use std::ops::Range;

pub(super) fn encode(text: &str, selection: &Range<usize>) -> (Vec<u16>, Range<usize>) {
    let mut wide = Vec::with_capacity(text.len());
    let mut range = to_native(text, selection);
    for (at, c) in text.char_indices() {
        if c == '\n' && wide.last() != Some(&13) {
            wide.push(13);
            range.start += usize::from(at < selection.start);
            range.end += usize::from(at < selection.end);
        }
        wide.extend_from_slice(c.encode_utf16(&mut [0; 2]));
    }
    (wide, range)
}

pub(super) fn decode(wide: &[u16], selection: Range<usize>) -> TextChange {
    let mut range = selection.clone();
    let mut units = Vec::with_capacity(wide.len());
    for (at, &unit) in wide.iter().enumerate() {
        if unit == 13 && wide.get(at + 1) == Some(&10) {
            range.start -= usize::from(at < selection.start);
            range.end -= usize::from(at < selection.end);
        } else {
            units.push(unit);
        }
    }
    from_native(String::from_utf16_lossy(&units), range)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_round_trips_across_newlines_and_surrogates() {
        let text = "A🪨\n温\nB";
        for start in (0..=text.len()).filter(|i| text.is_char_boundary(*i)) {
            for end in (start..=text.len()).filter(|i| text.is_char_boundary(*i)) {
                let (wide, sel) = encode(text, &(start..end));
                assert_eq!(String::from_utf16_lossy(&wide), "A🪨\r\n温\r\nB");
                let edit = decode(&wide, sel);
                assert_eq!(edit.text, text);
                assert_eq!(edit.selection, start..end);
            }
        }
    }

    #[test]
    fn an_existing_carriage_return_is_not_doubled() {
        let (wide, sel) = encode("A\r\nB", &(3..4));
        assert_eq!(String::from_utf16_lossy(&wide), "A\r\nB");
        assert_eq!(sel, 3..4);
        let edit = decode(&wide, sel);
        assert_eq!(edit.text, "A\nB");
        assert_eq!(edit.selection, 2..3);
    }
}
