//! The names a template's window finds in its CREATESTRUCT, against
//! Windows' answers to `gui2261b.c`'s `dlgname` part
//! (testdata/gui2261b-windows.txt).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{template_name, template_names};
use crate::win32::gui2261b_lines::{windows, Sparse};
use crate::win32::GuestMemory;

const AT: u32 = 0x2_0000;

/// The bytes at a name up to its terminator, as the probe prints them
/// (an ordinal's: the mark, its two bytes and what follows).
fn shown(bytes: &[u8]) -> String {
    let end = if bytes[0] == 0xFF { 4 } else { bytes.iter().position(|&b| b == 0).unwrap() + 1 };
    let hex: Vec<String> = bytes[..end].iter().map(|b| format!("{b:02x}")).collect();
    format!("lpszName bytes {}", hex.join(" "))
}

#[test]
fn a_templates_window_is_named_by_its_title_an_ordinal_or_an_empty_string() {
    const CASE: &str = "dlgname A dialog, A class procedure static id";
    // The title an ordinal (0x1234: an icon's static), text, and none.
    for (id, title, ordinal) in [(100, &b"#4660"[..], Some(0x1234)), (102, &b"Hello"[..], None), (103, &b""[..], None)] {
        let names = template_names(title, ordinal, "Static");
        let name = &names.bytes[names.name as usize..];
        assert_eq!(shown(name), windows(&format!("{CASE} {id} WM_NCCREATE")), "id {id}");
        assert_eq!(&names.bytes[names.class as usize..], b"Static\0");
    }
}

#[test]
fn a_name_of_otws_is_told_from_a_programs() {
    let mut m = Sparse::new(4);
    let text = template_names(b"Hello", None, "Button");
    let _ = m.write_bytes(AT, &text.bytes);
    assert_eq!(template_name(&mut m, u64::from(AT + text.name)), Some(None));
    let ordinal = template_names(b"#7", Some(7), "Static");
    let _ = m.write_bytes(AT + 0x100, &ordinal.bytes);
    assert_eq!(template_name(&mut m, u64::from(AT + 0x100 + ordinal.name)), Some(Some(7)));
    // A program's own name, the same bytes: not OTW's; nor NULL or an atom.
    let _ = m.write_bytes(AT + 0x200, b"01234567\xFF\x07\0\0");
    assert_eq!(template_name(&mut m, u64::from(AT + 0x208)), None);
    assert_eq!(template_name(&mut m, 0), None);
    assert_eq!(template_name(&mut m, 0xC001), None);
}

/// A template's ordinal title is kept as the template has it, and the
/// control's text stays what it was ("#4660": the static loads its icon
/// by it).
#[test]
fn a_templates_ordinal_title_is_kept() {
    use crate::win32::edit_fonts::title_ordinal;
    assert_eq!(title_ordinal(&[0xFFFF, 0x1234]), Some(0x1234));
    assert_eq!(title_ordinal(&"Hello".encode_utf16().collect::<Vec<u16>>()), None);
    assert_eq!(title_ordinal(&[]), None);
}
