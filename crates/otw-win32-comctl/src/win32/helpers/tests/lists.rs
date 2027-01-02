//! The most recently used lists, as cc2263.c runs them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::crt::TestDir;

const HKEY_CURRENT_USER: u32 = 0x8000_0001;
const MINUS: u64 = u64::MAX;

fn registry(p: &mut Program, name: &str, args: &[u32]) -> u32 {
    let ctx = p.ctx.clone();
    api(&ctx, p, "ADVAPI32.dll", name, args)
}

/// `text` where OTW's own calls (32-bit pointers) reach it.
fn low(p: &mut Program, text: &str) -> u32 {
    let ctx = p.ctx.clone();
    let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let at = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32).unwrap();
    p.memory.write_bytes(at, &bytes).unwrap();
    at
}

fn open(p: &mut Program, key: &str) -> u32 {
    let (name, out) = (low(p, key), low(p, "    "));
    assert_eq!(registry(p, "RegCreateKeyExW", &[HKEY_CURRENT_USER, name, 0, 0, 0, 0x2_001F, 0, out, 0]), 0);
    p.memory.read_u32(out).unwrap()
}

/// The key's values as the probe prints them.
fn show_key(p: &mut Program, key: &str) {
    let handle = open(p, key);
    let (kind, size, data) = (low(p, "  "), low(p, "  "), low(p, &" ".repeat(100)));
    say!(p, "  key:");
    let letters = (b'a'..=b'~').map(|letter| char::from(letter).to_string());
    for name in letters.chain(["MRUList".to_owned()]) {
        let at = low(p, &name);
        p.memory.write_u32(size, 200).unwrap();
        if registry(p, "RegQueryValueExW", &[handle, at, 0, kind, data, size]) != 0 {
            continue;
        }
        let bytes = {
            let size = p.memory.read_u32(size).unwrap();
            p.memory.read_bytes(data, size as usize).unwrap()
        };
        if p.memory.read_u32(kind) == Some(1) {
            let units: Vec<u16> = bytes.chunks(2).map(|unit| u16::from_le_bytes([unit[0], unit[1]])).take_while(|&unit| unit != 0).collect();
            say!(p, " {name}='{}'({})", String::from_utf16_lossy(&units), bytes.len());
        } else {
            let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
            say!(p, " {name}=type3:{hex}");
        }
    }
    say!(p, "\n");
    registry(p, "RegCloseKey", &[handle]);
}

fn set_value(p: &mut Program, key: &str, name: &str, text: &str) {
    let (handle, name, data) = (open(p, key), low(p, name), low(p, text));
    assert_eq!(registry(p, "RegSetValueExW", &[handle, name, 0, 1, data, text.len() as u32 * 2 + 2]), 0);
    registry(p, "RegCloseKey", &[handle]);
}

/// An MRUINFO.
struct Info<'a> {
    room: u32,
    flags: u32,
    root: u32,
    key: Option<&'a str>,
    wide: bool,
    compare: u64,
}

impl Default for Info<'_> {
    fn default() -> Self {
        Info { room: 3, flags: 0, root: HKEY_CURRENT_USER, key: None, wide: true, compare: 0 }
    }
}

fn info(p: &mut Program, info: Info) -> u64 {
    let key = info.key.map_or(NULL, |key| p.put_text(key, info.wide));
    let compare = if info.compare == 0 { NULL } else { p.base + info.compare };
    let size = p.size();
    let at = p.put(&[0; 40]);
    // (Its size is not looked at.)
    p.memory.write_u32_at(at + 4, info.room).unwrap();
    p.memory.write_u32_at(at + 8, info.flags).unwrap();
    let pointers = if size == 8 { 16 } else { 12 };
    // (A predefined key is sign-extended in a 64-bit program.)
    let root = if size == 8 { i64::from(info.root as i32) as u64 } else { info.root.into() };
    for (i, value) in [root, key, compare].into_iter().enumerate() {
        p.memory.write_ptr_at(at + pointers + i as u64 * size, value).unwrap();
    }
    at
}

fn list(p: &mut Program, parts: Info) -> u64 {
    let info = info(p, parts);
    p.call(400, &[info])
}

fn add(p: &mut Program, list: u64, text: &str) -> i32 {
    let text = p.put_text(text, true);
    p.int(401, &[list, text])
}

fn add_bytes(p: &mut Program, list: u64, bytes: &[u8], count: usize) -> i32 {
    let at = p.put(bytes);
    p.int(167, &[list, at, count as u64])
}

fn show(p: &mut Program, list: u64) {
    let count = p.int(403, &[list, MINUS, NULL, 0]);
    say!(p, "  items {count}:");
    for i in 0..count as u64 {
        let buffer = p.put_text(&format!("?{}", "\0".repeat(40)), true);
        let length = p.int(403, &[list, i, buffer, 40]);
        let text = p.text_at(buffer, true);
        say!(p, " {length}'{text}'");
    }
    say!(p, "\n");
}

fn name_of(list: u64) -> &'static str {
    if list == 0 { "NULL" } else { "a list" }
}

fn mru(p: &mut Program) {
    let _drive = TestDir::drive("mru2263");
    let key = Some("Software\\r63\\list");
    let path = "Software\\r63\\list";
    let l = list(p, Info { key, ..Info::default() });
    say!(p, "CreateMRUListW: {}\n", name_of(l));
    for text in ["one", "two", "three", "ONE", "four", "two", ""] {
        let slot = add(p, l, text);
        say!(p, "AddMRUStringW '{text}': {slot}\n");
        show_key(p, path);
        show(p, l);
    }
    for text in ["FOUR", "none"] {
        let (slot, at) = (p.put_int(77), p.put_text(text, true));
        let found = p.int(402, &[l, at, slot]);
        let slot = p.int_at(slot);
        say!(p, "FindMRUStringW {text}: {found} slot {slot}\n");
    }
    let at = p.put_text("two", true);
    let found = p.int(402, &[l, at, NULL]);
    say!(p, "FindMRUStringW no slot: {found}\n");
    for (case, ordinal, wide, item, room) in [
        ("W 1 in 3", 403, true, 1, 3),
        ("W 9", 403, true, 9, 40),
        ("W -2", 403, true, -2i64, 40),
        ("A of a W list", 154, false, 1, 40),
        ("A 1 in 3", 154, false, 1, 3),
    ] {
        let buffer = p.put_text("#########", wide);
        let length = p.int(ordinal, &[l, item as u64, buffer, room]);
        let text = p.text_at(buffer, wide);
        say!(p, "EnumMRUList{case}: {length} '{text}'\n");
    }
    let count = p.int(403, &[l, 1, NULL, 0]);
    say!(p, "EnumMRUListW 1 to NULL: {count}\n");
    let slot = p.int(401, &[l, NULL]);
    say!(p, "AddMRUStringW NULL: {slot}\n");
    let deleted = p.int(156, &[l, 1]);
    say!(p, "DelMRUString 1: {deleted}\n");
    show_key(p, path);
    show(p, l);
    let deleted = p.int(156, &[l, 9]);
    say!(p, "DelMRUString 9: {deleted}\n");
    let slot = add(p, l, "after");
    say!(p, "AddMRUStringW after: {slot}\n");
    show_key(p, path);
    show(p, l);
    p.call(152, &[l]);
    let l = list(p, Info { key, ..Info::default() });
    say!(p, "again, ");
    show(p, l);
    p.call(152, &[l]);
    let l = list(p, Info { key, room: 2, ..Info::default() });
    say!(p, "again with room for 2, ");
    show(p, l);
    p.call(152, &[l]);
    p.call(152, &[NULL]);
    let (slot, count, deleted) = (add(p, NULL, "x"), p.int(403, &[NULL, MINUS, NULL, 0]), p.int(156, &[NULL, 0]));
    say!(p, "AddMRUStringW no list: {slot}\nEnumMRUListW no list: {count}\nDelMRUString no list: {deleted}\n");
    let l = list(p, Info { key, root: 0, ..Info::default() });
    say!(p, "CreateMRUListW no key: {}\n", name_of(l));
    let l = list(p, Info::default());
    say!(p, "CreateMRUListW no subkey: {}\n", name_of(l));
    let l = list(p, Info { key, room: 0, ..Info::default() });
    say!(p, "CreateMRUListW room 0: {}\n", name_of(l));
    p.call(152, &[l]);

    let path = "Software\\r63\\compare";
    let l = list(p, Info { key: Some(path), room: 30, flags: 2, compare: COMPARE_W, ..Info::default() });
    say!(p, "with a compare function, flags 2:\n");
    for text in ["one", "two", "three", "ONE"] {
        say!(p, "AddMRUStringW '{text}':");
        let slot = add(p, l, text);
        say!(p, " {slot}\n");
        show_key(p, path);
    }
    say!(p, "FindMRUStringW two:");
    let at = p.put_text("two", true);
    let found = p.int(402, &[l, at, NULL]);
    say!(p, " {found}\n");
    p.call(152, &[l]);
    let l = list(p, Info { key: Some(path), room: 30, ..Info::default() });
    let last = (0..28).map(|i| add(p, l, &format!("n{i}"))).last().unwrap();
    say!(p, "28 more, room 30: last {last}\n");
    let count = p.int(403, &[l, MINUS, NULL, 0]);
    assert_eq!(count, 29, "as many letters as MRUList has on Windows");
    p.call(152, &[l]);

    for (flags, compare) in [(1, COMPARE_BYTES), (3, 0)] {
        let path = format!("Software\\r63\\binary{flags}");
        let l = list(p, Info { key: Some(&path), flags, compare, ..Info::default() });
        say!(p, "binary, flags {flags}: {}\n", name_of(l));
        for (case, bytes) in [("1 2 3", &[1, 2, 3][..]), ("4 5", &[4, 5]), ("1 2 3 again", &[1, 2, 3])] {
            say!(p, "AddMRUData {case}:");
            let slot = add_bytes(p, l, bytes, bytes.len());
            say!(p, " {slot}\n");
            show_key(p, &path);
        }
        for (case, bytes) in [("4 5", [4, 5]), ("4 6", [4, 6])] {
            let (slot, at) = (p.put_int(77), p.put(&bytes));
            say!(p, "FindMRUData {case}:");
            let found = p.int(169, &[l, at, 2, slot]);
            let slot = p.int_at(slot);
            say!(p, " {found} slot {slot}\n");
        }
        for (case, room, shown) in [("0", 8, 4), ("0 in 2", 2, 3)] {
            let buffer = p.put(&[9; 8]);
            let copied = p.int(403, &[l, 0, buffer, room]);
            let bytes: Vec<String> = p.memory.read_bytes_at(buffer, shown).unwrap().iter().map(u8::to_string).collect();
            say!(p, "EnumMRUListW {case}: {copied} {}\n", bytes.join(" "));
        }
        p.call(152, &[l]);
        show_key(p, &path);
    }

    let path = "Software\\r63\\lazy";
    let ansi = info(p, Info { key: Some(path), wide: false, ..Info::default() });
    let l = p.call(151, &[ansi]);
    say!(p, "CreateMRUListA: {}\n", name_of(l));
    for text in ["alpha", "beta\u{e9}"] {
        let at = p.put_text(text, false);
        let slot = p.int(153, &[l, at]);
        say!(p, "AddMRUStringA: {slot}\n");
    }
    let (slot, at) = (p.put_int(77), p.put_text("ALPHA", false));
    let found = p.int(155, &[l, at, slot]);
    let slot = p.int_at(slot);
    say!(p, "FindMRUStringA ALPHA: {found} slot {slot}\n");
    let buffer = p.put_text("#########", true);
    assert_eq!(p.int(403, &[l, 0, buffer, 40]), 5);
    assert_eq!(p.text_at(buffer, true), "beta\u{e9}", "the W text of the A list's");
    p.call(152, &[l]);
    let (slot, at) = (p.put_int(77), p.put_text("alpha", false));
    let l = p.call(157, &[ansi, at, 6, slot]);
    let slot = p.int_at(slot);
    say!(p, "CreateMRUListLazyA alpha: {} slot {slot}\n", name_of(l));
    let at = p.put_text("gamma", false);
    let added = p.int(153, &[l, at]);
    say!(p, "AddMRUStringA gamma: {added}\n");
    p.call(152, &[l]);
    let slot = p.put_int(77);
    let wide = info(p, Info { key: Some(path), ..Info::default() });
    let l = p.call(404, &[wide, NULL, 0, slot]);
    let slot = p.int_at(slot);
    say!(p, "CreateMRUListLazyW no data: {} slot {slot}\n", name_of(l));
    p.call(152, &[l]);
}

fn more(p: &mut Program) {
    let _drive = TestDir::drive("mru2263more");
    for (i, order) in ["abc", "ca", "cab", "ba", "ab", "aab", "axb", "abz", "ABC", ""].into_iter().enumerate() {
        for room in 2..5 {
            let path = format!("Software\\r63\\read{i}{room}");
            for (name, text) in [("a", "one"), ("b", "two"), ("c", "three"), ("MRUList", order)] {
                set_value(p, &path, name, text);
            }
            let l = list(p, Info { key: Some(&path), room, ..Info::default() });
            say!(p, "read '{order}' with room for {room},");
            show(p, l);
            let slot = add(p, l, "new");
            say!(p, "  new: {slot}");
            show_key(p, &path);
            p.call(152, &[l]);
        }
    }
    let path = "Software\\r63\\kept";
    let l = list(p, Info { key: Some(path), flags: 2, ..Info::default() });
    add(p, l, "one");
    add(p, l, "two");
    let slot = add(p, l, "one");
    say!(p, "flags 2: again {slot}");
    show_key(p, path);
    for item in [0, -1i64] {
        let deleted = p.int(156, &[l, item as u64]);
        say!(p, "deleted {item}: {deleted}");
        show_key(p, path);
    }
    p.call(152, &[l]);
    say!(p, "freed");
    show_key(p, path);

    let path = "Software\\r63\\bytes";
    let l = list(p, Info { key: Some(path), flags: 1, ..Info::default() });
    for (case, bytes) in [("4 5", &[4, 5][..]), ("4 5 6", &[4, 5, 6])] {
        let slot = add_bytes(p, l, bytes, bytes.len());
        say!(p, "binary {case}: {slot}\n");
    }
    let slot = add_bytes(p, l, &[4], 1);
    say!(p, "binary 4: {slot}");
    show_key(p, path);
    let count = p.int(403, &[l, 0, NULL, 0]);
    say!(p, "binary count {count}\n");
    let slot = add_bytes(p, l, &[7], 0);
    say!(p, "binary of no bytes: {slot}");
    show_key(p, path);
    p.call(152, &[l]);
    let wide = info(p, Info { key: Some(path), flags: 1, ..Info::default() });
    for count in 0..4 {
        let (slot, at) = (p.put_int(77), p.put(&[4, 5, 6, 7]));
        let l = p.call(404, &[wide, at, count, slot]);
        let slot = p.int_at(slot);
        say!(p, "lazy binary of {count} bytes: slot {slot}\n");
        if count == 3 {
            let slot = add_bytes(p, l, &[4, 5, 6], 3);
            say!(p, "then added: {slot}");
            show_key(p, path);
        }
        p.call(152, &[l]);
    }

    let path = "Software\\r63\\ansi";
    let ansi = info(p, Info { key: Some(path), wide: false, compare: COMPARE_A, ..Info::default() });
    let l = p.call(151, &[ansi]);
    say!(p, "A compare:");
    for text in ["one", "two", "one"] {
        let at = p.put_text(text, false);
        let slot = p.int(153, &[l, at]);
        say!(p, " {slot}");
    }
    say!(p, "\n");
    let slot = add(p, l, "two");
    say!(p, "a W text in the A list: {slot}\n");
    p.call(152, &[l]);

    // 390: does it change the images there, and those added after?
    let gdi = |p: &mut Program, name: &str, args: &[u32]| {
        let ctx = p.ctx.clone();
        api(&ctx, p, "GDI32.dll", name, args)
    };
    let solid = |p: &mut Program, dc: u32, target: u32, colorref: u32| {
        let bmp = gdi(p, "CreateBitmap", &[16, 16, 1, 32, 0]);
        let brush = gdi(p, "CreateSolidBrush", &[colorref]);
        let rect = low(p, "        ");
        for (off, val) in [(0, 0u32), (4, 0), (8, 16), (12, 16)] {
            p.memory.write_u32(rect + off, val).unwrap();
        }
        gdi(p, "SelectObject", &[dc, bmp]);
        let ctx = p.ctx.clone();
        api(&ctx, p, "USER32.dll", "FillRect", &[dc, rect, brush]);
        gdi(p, "SelectObject", &[dc, target]);
        gdi(p, "DeleteObject", &[brush]);
        bmp
    };
    for depth in [8u64, 4] {
        let l = p.named("ImageList_Create", &[16, 16, depth, 2, 1]);
        let m = gdi(p, "CreateCompatibleDC", &[0]);
        let b = gdi(p, "CreateBitmap", &[16, 16, 1, 32, 0]);
        let old = gdi(p, "SelectObject", &[m, b]);
        for i in 0..2u32 {
            // RGB(200, 40 * i, 10)
            let x = solid(p, m, b, 200 | ((40 * i) << 8) | (10 << 16));
            p.named("ImageList_Add", &[l, u64::from(x), 0]);
            gdi(p, "DeleteObject", &[x]);
        }
        for (step, when) in [(0, "before"), (1, "after"), (2, "one added")] {
            p.named("ImageList_Draw", &[l, 0, u64::from(m), 0, 0, 0]);
            let p0 = gdi(p, "GetPixel", &[m, 3, 3]);
            p.named("ImageList_Draw", &[l, if step == 2 { 2 } else { 1 }, u64::from(m), 0, 0, 0]);
            let p1 = gdi(p, "GetPixel", &[m, 3, 3]);
            say!(p, "390 {depth} bits, {when}: {p0:06x} {p1:06x}\n");
            if step == 0 {
                let quads: Vec<u8> = (0..=255u8).flat_map(|k| [99, 255 - k, k, 0]).collect();
                let q = p.put(&quads);
                let r = p.int(390, &[l, 0, 256, q]);
                say!(p, "390 of 256: {r}\n");
            }
            if step == 1 {
                // RGB(100, 150, 99)
                let x = solid(p, m, b, 100 | (150 << 8) | (99 << 16));
                p.named("ImageList_Add", &[l, u64::from(x), 0]);
                gdi(p, "DeleteObject", &[x]);
            }
        }
        gdi(p, "SelectObject", &[m, old]);
        gdi(p, "DeleteObject", &[b]);
        gdi(p, "DeleteDC", &[m]);
        p.named("ImageList_Destroy", &[l]);
    }
}

#[test]
fn used_lists_answer_as_on_windows() {
    replay("mru", mru);
}

#[test]
fn a_used_list_reads_its_key_and_keeps_it_as_on_windows() {
    replay("more", more);
}
