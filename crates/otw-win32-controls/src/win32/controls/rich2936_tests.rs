//! What a rich edit control does with the line ends of a text it is given
//! whole, and with plain text streamed as RTF (#2936), replayed from
//! windows-oracle `riched2936.c` (run 52639741139; Server 2025 and 2022,
//! x64 and x86 gave the same lines). Inno Setup streams a setup's
//! information page as SF_RTF first and, when that fails, as SF_TEXT in
//! one piece (Components/RichEditViewer.pas).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::rich_edit::{refuses_rtf, rich_lines, streamed_text, RTF_REFUSED};

/// (the text sent, what an ANSI control keeps, what a wide one keeps).
const MEASURED: &[(&[u8], &[u8], &[u8])] = &[
    (b"A\nB", b"A\r\nB", b"A\r\nB"),
    (b"A\rB", b"A\r\nB", b"A\r\nB"),
    (b"A\r\nB", b"A\r\nB", b"A\r\nB"),
    (b"A\r\r\nB", b"A B", b"AB"),
    (b"A\n\nB", b"A\r\n\r\nB", b"A\r\n\r\nB"),
    (b"A\r\nB\r\nC", b"A\r\nB\r\nC", b"A\r\nB\r\nC"),
];

fn utf16(text: &[u8]) -> Vec<u8> {
    text.iter().flat_map(|&b| [b, 0]).collect()
}

#[test]
fn a_whole_text_keeps_its_line_ends_as_windows_keeps_them() {
    for &(sent, ansi, wide) in MEASURED {
        assert_eq!(rich_lines(sent, false), ansi, "an ANSI control, sent {sent:?}");
        assert_eq!(rich_lines(sent, true), wide, "a wide control, sent {sent:?}");
    }
}

#[test]
fn a_stream_of_sf_text_in_one_piece_keeps_them_the_same() {
    // SF_TEXT (ANSI bytes) into both widths, and SF_TEXT | SF_UNICODE
    // (UTF-16 bytes) into the wide one, as the oracle streamed them.
    for &(sent, ansi, wide) in MEASURED {
        assert_eq!(rich_lines(&streamed_text(1, sent.to_vec()), false), ansi, "SF_TEXT, sent {sent:?}");
        assert_eq!(rich_lines(&streamed_text(1, sent.to_vec()), true), wide, "SF_TEXT, wide, sent {sent:?}");
        assert_eq!(rich_lines(&streamed_text(0x11, utf16(sent)), true), wide, "SF_UNICODE, sent {sent:?}");
    }
}

#[test]
fn plain_text_given_as_rtf_is_refused_and_rtf_is_not() {
    // The oracle's SF_RTF of plain text (ANSI, and UTF-16 with a
    // byte-order mark) failed with -16 and inserted nothing.
    assert!(refuses_rtf(2, b"WINMERGE\nWinMerge is an Open Source tool"));
    let mut with_bom = vec![0xFF, 0xFE];
    with_bom.extend(utf16(b"A\nB"));
    assert!(refuses_rtf(2, &with_bom));
    assert_eq!(RTF_REFUSED as i32, -16);
    // Plain text as SF_TEXT, and RTF as SF_RTF, go in.
    assert!(!refuses_rtf(1, b"A\nB"));
    assert!(!refuses_rtf(2, b"{\\rtf1 A\\par}"));
}
