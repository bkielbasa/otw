//! The table against what Windows did (#1537): `testdata/xmsg1537-windows.txt`
//! is what scripts/windows-oracle/xmsg1537.c printed on Windows Server 2022
//! (run 51262073333) with a 64-bit sender and child, the stack's leftovers
//! in the child's dumps as "~"; `xmsg1537-x64-x86-windows.txt` and
//! `xmsg1537-x86-x64-windows.txt` its structure messages between a 64-bit
//! and a 32-bit process. The probe's sender fills a block with 0x1111nnnn
//! (dword n), the child's window prints the first 16 dwords it got and
//! overwrites those that are still the sender's with 0x5a5a00nn, the
//! sender prints its block after the call.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const ORACLE: &str = include_str!("../testdata/xmsg1537-windows.txt");
const X64_TO_X86: &str = include_str!("../testdata/xmsg1537-x64-x86-windows.txt");
const X86_TO_X64: &str = include_str!("../testdata/xmsg1537-x86-x64-windows.txt");

/// The probe's message names.
const NAMES: [(&str, u32); 58] = [
    ("WM_SETTEXT", WM_SETTEXT),
    ("LB_ADDSTRING", LB_ADDSTRING),
    ("LB_INSERTSTRING", LB_INSERTSTRING),
    ("LB_FINDSTRING", LB_FINDSTRING),
    ("LB_FINDSTRINGEXACT", LB_FINDSTRINGEXACT),
    ("LB_SELECTSTRING", LB_SELECTSTRING),
    ("LB_DIR", LB_DIR),
    ("LB_ADDFILE", LB_ADDFILE),
    ("CB_ADDSTRING", CB_ADDSTRING),
    ("CB_INSERTSTRING", CB_INSERTSTRING),
    ("CB_FINDSTRING", CB_FINDSTRING),
    ("CB_FINDSTRINGEXACT", CB_FINDSTRINGEXACT),
    ("CB_SELECTSTRING", CB_SELECTSTRING),
    ("CB_DIR", CB_DIR),
    ("EM_REPLACESEL", EM_REPLACESEL),
    ("EM_SETCUEBANNER", 0x1501),
    ("WM_SETTINGCHANGE", WM_SETTINGCHANGE),
    ("WM_GETTEXT", WM_GETTEXT),
    ("WM_GETTEXTLENGTH", WM_GETTEXTLENGTH),
    ("LB_GETTEXT", LB_GETTEXT),
    ("LB_GETTEXTLEN", LB_GETTEXTLEN),
    ("CB_GETLBTEXT", CB_GETLBTEXT),
    ("CB_GETLBTEXTLEN", CB_GETLBTEXTLEN),
    ("EM_GETLINE", EM_GETLINE),
    ("WM_ASKCBFORMATNAME", WM_ASKCBFORMATNAME),
    ("LB_GETITEMRECT", LB_GETITEMRECT),
    ("LB_GETSELITEMS", LB_GETSELITEMS),
    ("LB_SETTABSTOPS", LB_SETTABSTOPS),
    ("CB_GETDROPPEDCONTROLRECT", CB_GETDROPPEDCONTROLRECT),
    ("EM_GETRECT", EM_GETRECT),
    ("EM_SETRECT", EM_SETRECT),
    ("EM_SETRECTNP", EM_SETRECTNP),
    ("EM_SETTABSTOPS", EM_SETTABSTOPS),
    ("SBM_GETSCROLLINFO", SBM_GETSCROLLINFO),
    ("SBM_SETSCROLLINFO", SBM_SETSCROLLINFO),
    ("WM_GETMINMAXINFO", WM_GETMINMAXINFO),
    ("WM_WINDOWPOSCHANGING", WM_WINDOWPOSCHANGING),
    ("WM_WINDOWPOSCHANGED", WM_WINDOWPOSCHANGED),
    ("WM_NCCALCSIZE", WM_NCCALCSIZE),
    ("WM_STYLECHANGING", WM_STYLECHANGING),
    ("WM_STYLECHANGED", WM_STYLECHANGED),
    ("WM_HELP", WM_HELP),
    ("WM_COPYDATA", WM_COPYDATA),
    ("WM_MDICREATE", WM_MDICREATE),
    ("WM_CREATE", WM_CREATE),
    ("WM_NCCREATE", WM_NCCREATE),
    ("WM_DRAWITEM", WM_DRAWITEM),
    ("WM_MEASUREITEM", WM_MEASUREITEM),
    ("WM_COMPAREITEM", WM_COMPAREITEM),
    ("WM_DELETEITEM", WM_DELETEITEM),
    ("EM_GETSEL", EM_GETSEL),
    ("SBM_GETRANGE", SBM_GETRANGE),
    ("WM_DROPFILES", WM_DROPFILES),
    ("WM_PAINT", WM_PAINT),
    ("WM_ERASEBKGND", WM_ERASEBKGND),
    ("LVM_GETITEMTEXTW", 0x1073),
    ("TVM_GETITEMW", 0x113E),
    ("TB_GETBUTTON", 0x0417),
];

fn number(name: &str) -> u32 {
    NAMES.iter().find(|n| n.0 == name).unwrap_or_else(|| panic!("{name}")).1
}

/// The plain windows' part of the main output.
fn plain() -> Vec<&'static str> {
    ORACLE.lines().skip_while(|l| !l.starts_with("-- plain windows (pw")).skip(1).take_while(|l| !l.starts_with("-- plain windows:")).collect()
}

/// A word `key=value` of `line`.
fn word<'a>(line: &'a str, key: &str) -> &'a str {
    line.split_whitespace().find_map(|w| w.strip_prefix(key).and_then(|w| w.strip_prefix('='))).unwrap_or_else(|| panic!("{key} in {line:?}"))
}

/// The dwords of a bracketed list after `key` ("~": the stack's).
fn dwords(line: &str, key: &str) -> Vec<Option<u32>> {
    let list = line.split(key).nth(1).and_then(|rest| rest.split(']').next()).unwrap_or_else(|| panic!("{key} in {line}"));
    list.split_whitespace().map(|w| u32::from_str_radix(w, 16).ok()).collect()
}

/// Each message the plain Unicode window was sent from the W function:
/// its number, the send line and the window's line about it (None: the
/// window got nothing).
fn sends_to_pw() -> Vec<(u32, &'static str, Option<&'static str>)> {
    let lines = plain();
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let Some(rest) = line.strip_prefix("send ") else { continue };
        let name = rest.split_whitespace().next().unwrap();
        if !rest.contains(" to pw by W ") {
            continue;
        }
        let got = (i > 0 && lines[i - 1].trim_start().starts_with(&format!("pw got {name} "))).then(|| lines[i - 1]);
        out.push((number(name), *line, got));
    }
    out
}

/// What Windows copies, message by message: what the plain window got is a
/// copy ("lp=other") for every message the table copies, and the sender's
/// pointer ("lp=same") or a value for the others; WM_CREATE, WM_NCCREATE
/// and WM_MDICREATE never reach it.
#[test]
fn the_table_copies_what_windows_copies_by_the_message_alone() {
    let sends = sends_to_pw();
    assert_eq!(sends.len(), 58, "every message once");
    for (message, send, got) in sends {
        let kind = carry(message);
        match got {
            None => {
                assert!(matches!(message, WM_CREATE | WM_NCCREATE | WM_MDICREATE), "{send}");
                continue;
            }
            Some(got) => {
                let copied = got.contains("lp=other");
                let expected = match kind {
                    Carry::Value => false,
                    // (Only lParam points somewhere here: WM_GETTEXTLENGTH,
                    // LB_GETTEXTLEN, CB_GETLBTEXTLEN have lp=0.)
                    _ => true,
                };
                assert_eq!(copied, expected, "{message:#x}: {got}");
                assert!(got.contains("lp=other") || got.contains("lp=same") || got.contains("lp=0"), "{got}");
            }
        }
    }
}

/// PostMessage to another process's window: refused (ERROR_MESSAGE_SYNC_ONLY)
/// for every message the table copies but LB_DIR and CB_DIR, and for the
/// lengths, the creation messages and WM_ERASEBKGND; taken for the others.
#[test]
fn posting_is_refused_where_windows_refuses_it() {
    let mut checked = 0;
    for line in plain().iter().filter(|l| l.starts_with("post ")) {
        let message = number(line.split_whitespace().nth(1).unwrap());
        let refused = (word(line, "r"), word(line, "err")) == ("0", "1159");
        assert!(refused || word(line, "r") == "1", "{line}");
        assert_eq!(sync_only(message), refused, "{line}");
        checked += 1;
    }
    assert_eq!(checked, 58);
    // (WM_NOTIFY is refused for itself, ERROR_ACCESS_DENIED, #1522.)
    assert!(!sync_only(0x8001) && !sync_only(WM_NOTIFY));
}

const BLOCK: u32 = 0x2_0000;
const BLOCK2: u32 = 0x2_1000;
const WBUF: u32 = 0x2_2000;
const AT: u32 = 0x5_0000;

/// The sender's block for `message` as the probe made it (`x64`: a 64-bit
/// sender), and wParam.
fn sender_block(message: u32, x64: bool, memory: &mut Sparse) -> (Vec<u32>, u32) {
    let mut d: Vec<u32> = (0..64).map(|i| 0x1111_0000 + i).collect();
    let mut wparam = 0;
    match message {
        LB_GETSELITEMS => wparam = 4,
        LB_SETTABSTOPS | EM_SETTABSTOPS => {
            wparam = 2;
            d[0] = 40;
            d[1] = 80;
        }
        EM_SETRECT | EM_SETRECTNP => d[..4].copy_from_slice(&[3, 4, 150, 90]),
        SBM_GETSCROLLINFO => d[..2].copy_from_slice(&[28, 0x17]),
        SBM_SETSCROLLINFO => {
            d[..6].copy_from_slice(&[28, 0x17, 0, 50, 10, 7]);
            wparam = 1;
        }
        WM_NCCALCSIZE => {
            wparam = 1;
            d[12] = BLOCK2;
            if x64 {
                d[13] = 0;
            }
        }
        WM_STYLECHANGING | WM_STYLECHANGED => wparam = 0xFFFF_FFF0,
        WM_HELP => d[0] = if x64 { 40 } else { 28 },
        EM_GETSEL | SBM_GETRANGE => wparam = WBUF,
        _ => {}
    }
    let bytes: Vec<u8> = d.iter().flat_map(|v| v.to_le_bytes()).collect();
    memory.write_bytes(BLOCK, &bytes).unwrap();
    let second: Vec<u8> = (0..64u32).flat_map(|i| (0x2222_0000 + i).to_le_bytes()).collect();
    memory.write_bytes(BLOCK2, &second).unwrap();
    memory.write_u32(WBUF, 0x3333_0000).unwrap();
    (d, wparam)
}

fn read_dwords(memory: &mut Sparse, at: u32, n: usize) -> Vec<Option<u32>> {
    (0..n as u32).map(|i| memory.read_u32(at + 4 * i)).collect()
}

/// One structure message replayed: the sender's block marshalled, laid
/// out in the receiver, what the receiver got compared with what the
/// probe's window printed (`got`), the window's overwriting done as the
/// probe's, what came back written into the sender and compared with the
/// probe's sender's block afterwards (`send`).
fn replay(message: u32, send: &str, got: Option<&str>, sender_x64: bool, receiver_x64: bool) {
    let mut sender = Sparse::new(if sender_x64 { 8 } else { 4 });
    let mut receiver = Sparse::new(if receiver_x64 { 8 } else { 4 });
    let (initial, wparam) = sender_block(message, sender_x64, &mut sender);
    let data = marshal(message, wparam, BLOCK, true, sender_x64, &mut |at, len| sender.read_bytes(at, len as usize)).expect("copied");
    let laid = lay_out(message, wparam, BLOCK, &data, AT, receiver_x64);
    receiver.write_bytes(AT, &laid.bytes).unwrap();
    let kind = carry(message);
    let out = matches!(kind, Carry::Struct(_, Way::Out) | Carry::Ints(Way::Out) | Carry::TwoOut);
    let size = laid.bytes.len() / 4;
    if let (Some(got), false) = (got, out) {
        let windows = dwords(got, "lp=other [");
        let otw = read_dwords(&mut receiver, AT, size.min(16));
        for (i, (w, o)) in windows.iter().zip(&otw).enumerate() {
            // (NCCALCSIZE's lppos: a pointer of the receiver's.)
            if kind == Carry::NcCalcSize && i >= 12 {
                continue;
            }
            if let Some(w) = w {
                assert_eq!(Some(*w), *o, "{message:#x} dword {i}: {got}");
            }
        }
    }
    // The probe's window: what is still the sender's becomes 0x5a5a00nn.
    match kind {
        Carry::TwoOut => {
            receiver.write_u32(laid.wparam, 0x5A5A_0001).unwrap();
            receiver.write_u32(laid.lparam, 0x5A5A_0002).unwrap();
        }
        _ => {
            let n = if kind == Carry::NcCalcSize { 12 } else { 16 };
            for i in 0..n.min(size) {
                if receiver.read_u32(AT + 4 * i as u32) == Some(initial[i]) {
                    receiver.write_u32(AT + 4 * i as u32, 0x5A5A_0000 + i as u32).unwrap();
                }
            }
            if kind == Carry::NcCalcSize {
                let pos = laid.bytes.len() as u32 - crate::win32::x64::WINDOWPOS.size(receiver_x64);
                for i in 0..10u32 {
                    if receiver.read_u32(AT + pos + 4 * i) == Some(0x2222_0000 + i) {
                        receiver.write_u32(AT + pos + 4 * i, 0x5A5A_0000 + i).unwrap();
                    }
                }
            }
        }
    }
    if let Some(back) = read_back(message, &laid, AT, true, receiver_x64, &mut receiver) {
        write_back(message, wparam, BLOCK, &back, sender_x64, &mut sender);
    } else {
        assert!(!copied_back(message));
    }
    let after = dwords(send, "after=[");
    let otw = read_dwords(&mut sender, BLOCK, 16);
    for (i, (w, o)) in after.iter().zip(&otw).enumerate() {
        // (NCCALCSIZE's lppos: the sender's own, left as it was.)
        if kind == Carry::NcCalcSize && (12..14).contains(&i) {
            continue;
        }
        if out {
            // The receiver's own buffer came back: whatever it held.
            let changed = |v: Option<u32>| v != Some(initial[i]);
            assert_eq!(changed(*w), changed(*o), "{message:#x} dword {i} came back: {send}");
        } else {
            assert_eq!(*w, *o, "{message:#x} dword {i} afterwards: {send}");
        }
    }
    if kind == Carry::TwoOut {
        let wbuf = u32::from_str_radix(word(send, "wbuf"), 16).unwrap();
        assert_eq!(sender.read_u32(WBUF), Some(wbuf), "{send}");
    }
    if kind == Carry::NcCalcSize {
        let pos = dwords(send, "pos=[");
        assert_eq!(read_dwords(&mut sender, BLOCK2, 3), pos, "{send}: the WINDOWPOS back");
    }
}

fn structure(message: u32) -> bool {
    matches!(carry(message), Carry::Struct(..) | Carry::Ints(_) | Carry::TwoOut | Carry::NcCalcSize)
}

/// Every structure, its INTs or its two DWORDs, between two 64-bit
/// processes: what the window got, and what the sender has afterwards.
#[test]
fn structures_go_in_and_come_back_as_on_windows() {
    let mut checked = 0;
    for (message, send, got) in sends_to_pw().into_iter().filter(|s| structure(s.0)) {
        replay(message, send, got, true, true);
        checked += 1;
    }
    assert_eq!(checked, 23);
}

/// Between a 64-bit and a 32-bit process, either way: each laid out for
/// the receiver, pointer-sized fields cut to their low half or widened (a
/// HELPINFO's cbSize the receiver's, 28 or 40, #1536), and back.
#[test]
fn structures_change_their_layout_between_32_and_64_bit_processes() {
    for (text, sender_x64) in [(X64_TO_X86, true), (X86_TO_X64, false)] {
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].starts_with(&format!("parent x64={} child x64={}", u8::from(sender_x64), u8::from(!sender_x64))));
        let mut checked = 0;
        for (i, line) in lines.iter().enumerate() {
            let Some(rest) = line.strip_prefix("send ") else { continue };
            let name = rest.split_whitespace().next().unwrap();
            let message = number(name);
            if !rest.contains(" to pw by W ") || !structure(message) {
                continue;
            }
            let got = lines[i - 1].trim_start().starts_with(&format!("pw got {name} ")).then(|| lines[i - 1]);
            replay(message, line, got, sender_x64, !sender_x64);
            checked += 1;
        }
        assert_eq!(checked, 23, "sender x64={sender_x64}");
    }
    // The HELPINFO a 64-bit window gets from a 32-bit sender, and back.
    let ours: Vec<u8> = [28u32, 1, 7, 0x1234, 0x99, 10, 20].iter().flat_map(|v| v.to_le_bytes()).collect();
    let wide = relayout(&HELPINFO, &ours, false, true);
    assert_eq!(wide.len(), 40);
    assert_eq!(u32::from_le_bytes(wide[..4].try_into().unwrap()), 40, "cbSize the receiver's");
    assert_eq!(u64::from_le_bytes(wide[16..24].try_into().unwrap()), 0x1234, "hItemHandle");
    assert_eq!(u64::from_le_bytes(wide[24..32].try_into().unwrap()), 0x99, "dwContextId");
    assert_eq!(relayout(&HELPINFO, &wide, true, false), ours);
}

/// The texts copied in, as the plain windows got them: the W sender's
/// Unicode text and the ANSI one's, with their ends, whatever the window
/// (OTW then converts for the window as for one of its own process).
#[test]
fn texts_are_copied_to_their_end_and_buffers_get_their_room() {
    let mut sender = Sparse::new(8);
    let wide: Vec<u8> = "Item\u{e9} 1537\0junk".encode_utf16().flat_map(u16::to_le_bytes).collect();
    sender.write_bytes(0x3_0000, &wide).unwrap();
    sender.write_bytes(0x3_1000, b"Item\xe9 1537\0junk").unwrap();
    sender.write_bytes(0x3_2000, &[0x14, 0, 0, 0]).unwrap();
    // (Nothing below 64K or above 256M: the probe's bad pointers.)
    let mut read = |at: u32, len: u32| if (0x1_0000..0x1000_0000).contains(&at) { sender.read_bytes(at, len as usize) } else { None };
    for (message, send, _) in sends_to_pw() {
        match carry(message) {
            Carry::Text | Carry::ListText => {
                assert_eq!(carried(message, 0, 0x3_0000, true, true, &mut read), Carried::Data(wide[..22].to_vec()), "{send}");
                assert_eq!(carried(message, 0, 0x3_1000, false, true, &mut read), Carried::Data(b"Item\xe9 1537\0".to_vec()), "{send}");
            }
            Carry::TextOut(room) => {
                let wparam = u32::from_str_radix(word(send, "wp"), 16).unwrap();
                let data = carried(message, wparam, 0x3_2000, true, true, &mut read);
                let want = match room {
                    // (The probe's 20 characters.)
                    Room::WParam => vec![0; 40],
                    // Its first WORD, 20, copied in.
                    Room::FirstWord => [vec![0x14, 0], vec![0; 38]].concat(),
                    // The receiver asks the window first.
                    Room::Asked(_) => Vec::new(),
                };
                assert_eq!(data, Carried::Data(want), "{send}");
            }
            _ => {}
        }
    }
    // A pointer that cannot be read: not sent; a list string goes empty
    // (an owner-drawn box without strings takes the value).
    assert_eq!(carried(WM_SETTEXT, 0, 0x1234_5678, false, true, &mut read), Carried::Unreadable);
    assert_eq!(marshal(LB_ADDSTRING, 0, 0x1234, true, true, &mut read), Some(Vec::new()));
    assert_eq!(carried(LB_GETITEMRECT, 0, 0x1234_5678, true, true, &mut read), Carried::Unreadable);
    // The common controls' structures pass as they are.
    for message in [0x1073, 0x113E, 0x0417, 0x1501] {
        assert_eq!(carried(message, 0, 0x3_0000, true, true, &mut read), Carried::Nothing);
    }
}

/// What comes back of a text: up to its end, the rest of the sender's
/// buffer left alone (out="Rply\u00e9 1537\0\u5a5a..." after 'Z's), or
/// all the room when it has no end.
#[test]
fn a_text_comes_back_up_to_its_end() {
    let mut receiver = Sparse::new(8);
    let laid = lay_out(WM_GETTEXT, 20, BLOCK, &[0; 40], AT, true);
    let reply: Vec<u8> = "Rply\u{e9} 1537\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    receiver.write_bytes(AT, &[0x41; 40]).unwrap();
    receiver.write_bytes(AT, &reply).unwrap();
    assert_eq!(read_back(WM_GETTEXT, &laid, AT, true, true, &mut receiver), Some(reply.clone()));
    let line = plain().into_iter().find(|l| l.starts_with("send WM_GETTEXT to pw by W")).unwrap();
    assert!(line.ends_with("out=\"Rply\\u00e9 1537\\0\\u5a5a\\u5a5a\\u5a5a\""), "{line}");
    // No end: all the room.
    let laid = lay_out(EM_GETLINE, 0, BLOCK, &[4, 0, 0, 0, 0, 0, 0, 0], AT, true);
    receiver.write_bytes(AT, b"a\0b\0c\0d\0").unwrap();
    assert_eq!(read_back(EM_GETLINE, &laid, AT, true, true, &mut receiver).unwrap().len(), 8);
}

/// Which boxes take a list string as a value: owner-drawn ones without
/// strings (the probe's `lbo` and `cbo` kept the sender's pointer and
/// 0x12345678 as item data), not one with LBS_HASSTRINGS, not a plain
/// window, not a combo box message to a list box.
#[test]
fn an_owner_drawn_box_without_strings_takes_the_value() {
    let dump: Vec<&str> = ORACLE.lines().skip_while(|l| !l.starts_with("  dump lbo ")).skip(1).take(6).collect();
    assert!(dump.iter().any(|l| l.ends_with("data=12345678")) && dump.iter().any(|l| l.ends_with("data=1234")), "{dump:?}");
    const LBS_OWNERDRAWFIXED: u32 = 0x10;
    const LBS_HASSTRINGS: u32 = 0x40;
    assert!(list_value(LB_ADDSTRING, "ListBox", false, LBS_OWNERDRAWFIXED));
    assert!(list_value(LB_FINDSTRINGEXACT, "listbox", false, 0x20));
    assert!(!list_value(LB_ADDSTRING, "ListBox", false, LBS_OWNERDRAWFIXED | LBS_HASSTRINGS));
    assert!(!list_value(LB_ADDSTRING, "ListBox", false, 0));
    assert!(!list_value(LB_ADDSTRING, "x1537w", false, LBS_OWNERDRAWFIXED));
    assert!(!list_value(LB_DIR, "ListBox", false, LBS_OWNERDRAWFIXED));
    assert!(list_value(CB_ADDSTRING, "ComboBox", false, 0x10 | 0x3));
    assert!(list_value(CB_SELECTSTRING, "WindowsForms10.COMBOBOX.app", true, 0x20));
    assert!(!list_value(CB_ADDSTRING, "ComboBox", false, 0x10 | 0x200));
    assert!(!list_value(CB_ADDSTRING, "ListBox", false, 0x10));
}
