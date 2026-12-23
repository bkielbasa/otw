//! LB_DIR, LB_ADDFILE, CB_DIR and the DlgDir* helpers against what
//! Windows Server 2025 gave `scripts/windows-oracle/lbdir1566.c` (run
//! 51292496995, x64; x86 and Server 2022 the same, #1566): every line of
//! `testdata/lbdir1566-windows.txt` is done again on the same folder
//! (C:\lbdir1566, X: mapped to it, a D: drive), by a 32-bit and a 64-bit
//! program, and must give what Windows gave.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::unicode_ctx;
use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::Sparse;

const DATA: &str = include_str!("../testdata/lbdir1566-windows.txt");
const ROOT: &str = "C:\\lbdir1566";

/// Round 3's texts, in the order the probe gives them to a sorted box.
const ORDER_TEXTS: [&str; 40] = [
    "a", "b", "Z", "[", "]", "_", "-", "~", "!", ".", "-b", "[a", "a]", "^", "{", "|", "}", "`", "@", "#", "$", "%", "&", "'", "(", "*", "+", ",", "/", ":", ";", "<", "=",
    ">", "?", "0", "9", "\\", "\u{e9}", "\u{c9}t",
];

/// Round 4's pairs: the first given first, then the second first.
const PAIRS: [(&str, &str); 20] = [
    ("[a]", "zz"),
    ("[a]", "0"),
    ("[a]", "9z"),
    ("[a]", "\u{e9}"),
    ("[a]", "\u{17c}"),
    ("[a]", "_"),
    ("[a]", "!"),
    ("[a]", "~"),
    ("[a]", "-b"),
    ("[", "a"),
    ("[a", "b"),
    ("[a]", "[b]"),
    ("[a]", "A"),
    ("[a]", "\u{391}"),
    ("[a]", "\u{4e00}"),
    ("[a]", "\u{aa}"),
    ("[a]", "\u{b2}"),
    ("[a]", " a"),
    ("x[", "b"),
    ("]", "a"),
];

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Word(String),
    Text(Vec<u16>),
}

/// A probe line's words and quoted texts (`\uXXXX` a UTF-16 unit, `\xXX`
/// an ANSI byte as its value); `key="..."` is the word `key=` and the text.
fn tokens(line: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' => {
                if !word.is_empty() {
                    out.push(Tok::Word(core::mem::take(&mut word)));
                }
            }
            '"' => {
                if !word.is_empty() {
                    out.push(Tok::Word(core::mem::take(&mut word)));
                }
                let mut text = Vec::new();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some('u') => text.push(u16::from_str_radix(&(0..4).filter_map(|_| chars.next()).collect::<String>(), 16).unwrap()),
                            Some('x') => text.push(u16::from_str_radix(&(0..2).filter_map(|_| chars.next()).collect::<String>(), 16).unwrap()),
                            Some(other) => text.push(other as u16),
                            None => {}
                        },
                        other => text.push(other as u16),
                    }
                }
                out.push(Tok::Text(text));
            }
            other => word.push(other),
        }
    }
    if !word.is_empty() {
        out.push(Tok::Word(word));
    }
    out
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn show(text: &[u16]) -> String {
    text.iter().map(|&u| if (0x20..0x7F).contains(&u) { (u as u8 as char).to_string() } else { format!("\\u{u:04x}") }).collect()
}

/// A program with the probe's folder on its drive C:, X: mapped to it and
/// an empty D:, as on the runner.
struct World {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
    _drives: Vec<crate::win32::crt::TestDir>,
}

const STRINGS: u32 = 0x6000_0000;
const OUT: u32 = 0x6100_0000;

impl World {
    fn new(x64: bool) -> Self {
        let drive = crate::win32::crt::TestDir::drive("lbdir1566");
        let d = crate::win32::crt::TestDir::new("lbdir1566-d");
        let root = drive.join("lbdir1566");
        let sub = root.join("SubDir");
        std::fs::create_dir_all(sub.join("A Very Long Directory Name For The Static Text")).unwrap();
        for dir in ["hiddendir", "dir.ext"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        for file in ["Plain.txt", "readonly.txt", "Hidden.txt", "system.txt", "NoArch.txt", "MiXeD.TxT", "A Long File Name.document", "caf\u{e9}.txt", "\u{17c}\u{f3}\u{142}w.dat", "b.dat", "noext"] {
            std::fs::write(root.join(file), b"x").unwrap();
        }
        std::fs::write(sub.join("inner.txt"), b"").unwrap();
        crate::win32::crt::TEST_DRIVES.with(|t| {
            let mut t = t.borrow_mut();
            t.clear();
            t.push((b'D', d.to_path_buf(), None));
            t.push((b'X', root.clone(), None));
        });
        let ctx = unicode_ctx();
        ctx.shared.borrow_mut().x64 = x64;
        let mut world = Self { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64, _drives: vec![drive, d] };
        for (name, attributes) in [("readonly.txt", 0x21), ("Hidden.txt", 0x22), ("system.txt", 0x24), ("NoArch.txt", 0x80), ("hiddendir", 0x12)] {
            let path = world.wide(0, &units(&format!("{ROOT}\\{name}")));
            world.call("KERNEL32.dll", "SetFileAttributesW", &[path, attributes]);
        }
        // (The probe's C:\ is hidden and system, as a drive's root is on
        // Windows: its [..] needs those flags.)
        let path = world.wide(0, &units("C:\\"));
        world.call("KERNEL32.dll", "SetFileAttributesW", &[path, 0x16]);
        world
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), self.x64);
        SystemCalls::call(&self.ctx, &mut self.m, dll, &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value
    }

    fn user(&mut self, name: &str, args: &[u32]) -> u32 {
        self.call("USER32.dll", name, args)
    }

    /// Text in slot `slot`: UTF-16, or (`wide` false) a byte a unit.
    fn text(&mut self, slot: u32, text: &[u16], wide: bool) -> u32 {
        let va = STRINGS + slot * 0x1000;
        let bytes: Vec<u8> = if wide { text.iter().chain(&[0]).flat_map(|u| u.to_le_bytes()).collect() } else { text.iter().map(|&u| u as u8).chain([0]).collect() };
        self.m.write_bytes(va, &bytes).unwrap();
        va
    }

    fn wide(&mut self, slot: u32, text: &[u16]) -> u32 {
        self.text(slot, text, true)
    }

    fn read(&mut self, va: u32, wide: bool) -> Vec<u16> {
        if wide {
            crate::win32::unicode::read_wstr(&mut self.m, va)
        } else {
            read_cstr(&mut self.m, va).into_iter().map(u16::from).collect()
        }
    }

    fn send(&mut self, wide: bool, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
        self.user(if wide { "SendMessageW" } else { "SendMessageA" }, &[hwnd, msg, wparam, lparam])
    }

    fn at_root(&mut self) {
        let path = self.wide(9, &units(ROOT));
        assert_eq!(self.call("KERNEL32.dll", "SetCurrentDirectoryW", &[path]), 1);
    }

    fn cwd(&mut self) -> Vec<u16> {
        self.call("KERNEL32.dll", "GetCurrentDirectoryW", &[260, OUT + 0x8000]);
        self.read(OUT + 0x8000, true)
    }

    fn error(&self) -> u32 {
        self.ctx.shared.borrow().last_error
    }

    fn clear_error(&mut self) {
        // (Through SetLastError: a 64-bit thread's is in its TEB too.)
        self.call("KERNEL32.dll", "SetLastError", &[0]);
        self.ctx.shared.borrow_mut().last_error = 0;
    }

    fn make(&mut self, wide: bool, class: &str, style: u32, width: u32, id: u32) -> u32 {
        let class = self.text(10, &units(class), wide);
        let title = self.text(11, &[], wide);
        self.user(if wide { "CreateWindowExW" } else { "CreateWindowExA" }, &[0, class, title, WS_CHILD | WS_VISIBLE | style, 0, 0, width, 300, 0x20, id, 0, 0])
    }

    fn make_box(&mut self, wide: bool, combo: bool, sorted: bool, id: u32) -> u32 {
        let style = 0x0020_0000 | if combo { 3 | if sorted { 0x100 } else { 0 } } else { 1 | if sorted { 2 } else { 0 } };
        self.make(wide, if combo { "COMBOBOX" } else { "LISTBOX" }, style, 300, id)
    }

    fn items(&mut self, hwnd: u32, wide: bool, combo: bool) -> Vec<Vec<u16>> {
        let n = self.send(wide, hwnd, if combo { 0x0146 } else { 0x018B }, 0, 0) as i32;
        (0..n.max(0) as u32)
            .map(|i| {
                self.m.write_bytes(OUT, &[0; 4]).unwrap();
                self.send(wide, hwnd, if combo { 0x0148 } else { 0x0189 }, i, OUT);
                self.read(OUT, wide)
            })
            .collect()
    }
}

/// The parts of a probe line after its words: `ret=`, `err=` and the
/// like by name, the item list's texts.
struct Expect {
    named: Vec<(String, Tok)>,
    items: Vec<Vec<u16>>,
}

impl Expect {
    fn of(toks: &[Tok]) -> Self {
        let mut named = Vec::new();
        let mut items = Vec::new();
        let mut i = 0;
        let mut in_items = false;
        while i < toks.len() {
            match &toks[i] {
                Tok::Word(w) if w.starts_with('[') && w.ends_with(']') => in_items = true,
                Tok::Word(w) if w.ends_with('=') => {
                    named.push((w.trim_end_matches('=').to_string(), toks[i + 1].clone()));
                    i += 1;
                }
                Tok::Word(w) if w.contains('=') => {
                    let (k, v) = w.split_once('=').unwrap();
                    named.push((k.to_string(), Tok::Word(v.to_string())));
                }
                Tok::Text(t) if in_items => items.push(t.clone()),
                _ => {}
            }
            i += 1;
        }
        Self { named, items }
    }

    fn num(&self, key: &str) -> i64 {
        match self.named.iter().find(|(k, _)| k == key).map(|(_, v)| v) {
            Some(Tok::Word(w)) => w.parse().unwrap(),
            other => panic!("{key}: {other:?}"),
        }
    }

    fn text(&self, key: &str) -> Vec<u16> {
        match self.named.iter().find(|(k, _)| k == key).map(|(_, v)| v) {
            Some(Tok::Text(t)) => t.clone(),
            other => panic!("{key}: {other:?}"),
        }
    }
}

fn word(toks: &[Tok], i: usize) -> &str {
    match &toks[i] {
        Tok::Word(w) => w,
        other => panic!("word {i}: {other:?}"),
    }
}

fn text_at(toks: &[Tok], i: usize) -> Vec<u16> {
    match &toks[i] {
        Tok::Text(t) => t.clone(),
        other => panic!("text {i}: {other:?}"),
    }
}

fn hex(w: &str) -> u32 {
    u32::from_str_radix(w, 16).unwrap()
}

fn shown(items: &[Vec<u16>]) -> String {
    items.iter().map(|t| format!("{:?}", show(t))).collect::<Vec<_>>().join(" ")
}

/// Do one probe line again; what differs from Windows.
fn replay(w: &mut World, line: &str, next: Option<&str>) -> Option<String> {
    let toks = tokens(line);
    let first = match toks.first() {
        Some(Tok::Word(first)) => first.as_str(),
        _ => return None,
    };
    let got: String;
    let want: String;
    match first {
        "find" => {
            // The probe's folder as FindFirstFileW lists it: the same
            // names and attributes (in OTW's order, `in_find_order`).
            let found = dir_list::find(&w.ctx, &mut w.m, &units(&format!("{ROOT}\\*"))).unwrap();
            let name = text_at(&toks, 2);
            let attributes = found.iter().find(|f| f.name == name).map(|f| f.attributes);
            want = word(&toks, 1).to_string();
            got = attributes.map_or("none".into(), |a| format!("{a:04x}"));
        }
        "lb" | "cb" | "add" => {
            let wide = word(&toks, 1) == "W";
            let style = word(&toks, 2);
            let (combo, add) = (first == "cb", first == "add");
            let attr = hex(word(&toks, 3));
            let path = text_at(&toks, 4);
            let expect = Expect::of(&toks[5..]);
            let hwnd = w.make_box(wide, combo, style.starts_with('s'), 100);
            w.at_root();
            if style.ends_with('+') {
                let existing = w.text(1, &units("existing"), wide);
                w.send(wide, hwnd, if combo { 0x0143 } else { 0x0180 }, 0, existing);
            }
            let va = w.text(2, &path, wide);
            w.clear_error();
            let ret = w.send(wide, hwnd, if add { 0x0196 } else if combo { 0x0145 } else { 0x018D }, if add { 0 } else { attr }, va) as i32;
            let err = w.error();
            let items = w.items(hwnd, wide, combo);
            w.user("DestroyWindow", &[hwnd]);
            if add && path.contains(&u16::from(b'*')) {
                // LB_ADDFILE of a pattern: the first name found (in OTW's
                // order), where it sorts or after the box's own item.
                let first = dir_list::find(&w.ctx, &mut w.m, &units(&format!("{ROOT}\\{}", String::from_utf16_lossy(&path)))).unwrap().remove(0).name;
                let first: Vec<u16> = if wide { first } else { crate::win32::unicode::fit_per_unit(&first).into_iter().map(u16::from).collect() };
                let at = items.iter().position(|i| *i == first);
                let placed = items.len() == 2 && items.contains(&units("existing")) && (style.starts_with('s') || at == Some(1));
                want = format!("ret={:?} err={} the first name found", at.map(|a| a as i32), expect.num("err"));
                got = if placed { format!("ret={:?} err={err} the first name found", Some(ret)) } else { format!("ret={ret} err={err} {}", shown(&items)) };
            } else {
                let want_items = if style.starts_with('u') { in_find_order(w, &expect.items, false) } else { expect.items.clone() };
                want = format!("ret={} err={} {}", expect.num("ret"), expect.num("err"), shown(&want_items));
                got = format!("ret={ret} err={err} {}", shown(&items));
            }
        }
        "held" => {
            let wide = word(&toks, 2) == "W";
            let hwnd = w.make_box(wide, false, true, 100);
            for held in ["zzz", "[aaa]", "[-a-]", "~"] {
                let va = w.wide(1, &units(held));
                w.send(true, hwnd, 0x0180, 0, va);
            }
            w.at_root();
            let (ret, expect) = if word(&toks, 1) == "lb" {
                let attr = hex(word(&toks, 4));
                let va = w.text(2, &text_at(&toks, 5), wide);
                (w.send(wide, hwnd, 0x018D, attr, va) as i32, Expect::of(&toks[6..]))
            } else {
                let va = w.text(2, &text_at(&toks, 4), wide);
                (w.send(wide, hwnd, 0x0196, 0, va) as i32, Expect::of(&toks[5..]))
            };
            let items = w.items(hwnd, wide, false);
            w.user("DestroyWindow", &[hwnd]);
            want = format!("ret={} {}", expect.num("ret"), shown(&expect.items));
            got = format!("ret={ret} {}", shown(&items));
        }
        "addstring" => {
            let wide = word(&toks, 1) == "W";
            let combo = word(&toks, 2) == "cb";
            let hwnd = w.make_box(wide, combo, true, 100);
            let mut rets = Vec::new();
            for text in ["zz", "[zz]", "abc", "[-a-]", "[aa]", "_x", "!y", "[x", "]q", "-b", "[..]", "Zebra", "[-z-]"] {
                let va = w.text(1, &units(text), wide);
                rets.push((w.send(wide, hwnd, if combo { 0x0143 } else { 0x0180 }, 0, va) as i32).to_string());
            }
            let items = w.items(hwnd, wide, combo);
            w.user("DestroyWindow", &[hwnd]);
            let expect = Expect::of(&toks);
            let want_rets: Vec<&str> = toks[3..].iter().take_while(|t| matches!(t, Tok::Word(w) if !w.starts_with('['))).map(|t| match t { Tok::Word(w) => w.as_str(), _ => "" }).collect();
            want = format!("{} {}", want_rets.join(" "), shown(&expect.items));
            got = format!("{} {}", rets.join(" "), shown(&items));
        }
        "dl" | "dlc" => {
            let combo = first == "dlc";
            let wide = word(&toks, 1) == "W";
            let style = word(&toks, 2);
            let box_id: u32 = word(&toks, 3).trim_start_matches("box=").parse().unwrap();
            let label = word(&toks, 4).trim_start_matches("static=");
            let narrow = label.ends_with('n');
            let static_id: u32 = label.trim_end_matches(['n', 'w']).parse().unwrap();
            let attr = hex(word(&toks, 5));
            let path = text_at(&toks, 6);
            let expect = Expect::of(&toks[7..]);
            let hwnd = w.make_box(wide, combo, style.starts_with('s'), if combo { 102 } else { 100 });
            let before = w.wide(3, &units("before"));
            let class = w.wide(4, &units("STATIC"));
            let st = w.user("CreateWindowExW", &[0, class, before, WS_CHILD | WS_VISIBLE, 0, 0, if narrow { 60 } else { 600 }, 20, 0x20, 101, 0, 0]);
            w.at_root();
            if style.ends_with('+') {
                let existing = w.wide(1, &units("existing"));
                w.send(true, hwnd, if combo { 0x0143 } else { 0x0180 }, 0, existing);
            }
            let spec = w.text(5, &path, wide);
            w.clear_error();
            let name = match (combo, wide) {
                (false, true) => "DlgDirListW",
                (false, false) => "DlgDirListA",
                (true, true) => "DlgDirListComboBoxW",
                (true, false) => "DlgDirListComboBoxA",
            };
            let ret = w.user(name, &[0x20, spec, box_id, static_id, attr]);
            let err = w.error();
            let spec_after = w.read(spec, wide);
            w.user("GetWindowTextW", &[st, OUT + 0x4000, 300]);
            let label_text = w.read(OUT + 0x4000, true);
            let cwd = w.cwd();
            let items = w.items(hwnd, wide, combo);
            w.user("DestroyWindow", &[st]);
            w.user("DestroyWindow", &[hwnd]);
            // (DDL_POSTMSGS: OTW lists at once what Windows lists once
            // the posted messages are done.)
            let want_items = match next {
                Some(next) if next.starts_with("  pumped") => Expect::of(&tokens(next)).items,
                _ => expect.items.clone(),
            };
            let want_items = if style.starts_with('u') { in_find_order(w, &want_items, true) } else { want_items };
            // (Server 2025 and 2022's x86 build keep the case of the
            // path given for a folder that is current already, 2022's
            // x64 build the old: the letters' case is not compared.)
            let cwd_want = expect.text("cwd");
            let cwd_got = if cased_alike(&cwd, &cwd_want) { cwd_want.clone() } else { cwd.clone() };
            // The last error is SetCurrentDirectory's or
            // ERROR_NO_WILDCARD_CHARACTERS when it fails, else what the
            // listing left: only the failures' are compared.
            let err_want = if expect.num("ret") == 0 { expect.num("err") as u32 } else { err };
            want = format!("ret={} err={err_want} spec={:?} static={:?} cwd={:?} {}", expect.num("ret"), show(&expect.text("spec")), show(&expect.text("static")), show(&cwd_want), shown(&want_items));
            got = format!("ret={ret} err={err} spec={:?} static={:?} cwd={:?} {}", show(&spec_after), show(&label_text), show(&cwd_got), shown(&items));
        }
        "sel" | "selc" => {
            let combo = first == "selc";
            let wide = word(&toks, 1) == "W";
            let attr = hex(word(&toks, 2));
            let path = text_at(&toks, 3);
            let item: i32 = word(&toks, 4).trim_start_matches("item=").parse().unwrap();
            let expect = Expect::of(&toks[5..]);
            let room = expect.num("room") as u32;
            let hwnd = w.make_box(wide, combo, false, if combo { 102 } else { 100 });
            w.at_root();
            let va = w.wide(2, &path);
            w.send(true, hwnd, if combo { 0x0145 } else { 0x018D }, attr, va);
            // (The item Windows selected, where OTW's order put it.)
            let item = match &toks[5] {
                Tok::Text(text) => w.items(hwnd, true, combo).iter().position(|i| i == text).map_or(-2, |p| p as i32),
                _ => item,
            };
            w.send(true, hwnd, if combo { 0x014E } else { 0x0186 }, item as u32, 0);
            let out = w.text(6, &units("untouched"), wide);
            w.clear_error();
            let name = match (combo, wide) {
                (false, true) => "DlgDirSelectExW",
                (false, false) => "DlgDirSelectExA",
                (true, true) => "DlgDirSelectComboBoxExW",
                (true, false) => "DlgDirSelectComboBoxExA",
            };
            let ret = w.user(name, &[0x20, out, room, if combo { 102 } else { 100 }]);
            let text = w.read(out, wide);
            let cwd = w.cwd();
            w.user("DestroyWindow", &[hwnd]);
            want = format!("ret={} out={:?} cwd={:?}", expect.num("ret"), show(&expect.text("out")), show(&expect.text("cwd")));
            got = format!("ret={ret} out={:?} cwd={:?}", show(&text), show(&cwd));
        }
        "static" => {
            // The static's text for the long folder: its form (fonts
            // differ): whole in 600 pixels, `c:\...` in 60 to 260, else
            // the root, `...` and the last folders, fitting.
            let width: u32 = word(&toks, 1).trim_start_matches("width=").parse().unwrap();
            if width < 60 {
                return None;
            }
            let class = w.wide(4, &units("STATIC"));
            let before = w.wide(3, &units("before"));
            let st = w.user("CreateWindowExW", &[0, class, before, WS_CHILD | WS_VISIBLE, 0, 0, width, 20, 0x20, 101, 0, 0]);
            w.at_root();
            let spec = w.wide(5, &units("subdir\\a very long directory name for the static text\\*.*"));
            w.user("DlgDirListW", &[0x20, spec, 0, 101, 0x10]);
            w.user("GetWindowTextW", &[st, OUT + 0x4000, 300]);
            let text = String::from_utf16_lossy(&w.read(OUT + 0x4000, true));
            w.user("DestroyWindow", &[st]);
            let full = "c:\\lbdir1566\\subdir\\a very long directory name for the static text";
            let want_text = String::from_utf16_lossy(&text_at(&toks, 3));
            let form_ok = match width {
                600 => text == full,
                60..=260 => text == "c:\\...",
                _ => text == "c:\\..." || (text.starts_with("c:\\...\\") && full.ends_with(&text[6..])),
            };
            want = format!("width {width}: {want_text:?} (its form)");
            got = if form_ok { want.clone() } else { format!("width {width}: {text:?}") };
        }
        "order" if word(&toks, 1) == "lb" => {
            // Round 3: a sorted box given texts led by each symbol.
            let hwnd = w.make_box(true, false, true, 100);
            for text in ORDER_TEXTS {
                let va = w.wide(1, &units(text));
                w.send(true, hwnd, 0x0180, 0, va);
            }
            let items = w.items(hwnd, true, false);
            w.user("DestroyWindow", &[hwnd]);
            want = shown(&Expect::of(&toks).items);
            got = shown(&items);
        }
        "pair" => {
            // Round 4: two texts, one way round and the other.
            let index = DATA.lines().filter(|l| l.starts_with("pair ")).position(|l| core::ptr::eq(l, line)).unwrap();
            let pair = PAIRS[index / 2];
            let (first, second) = if index % 2 == 0 { (pair.0, pair.1) } else { (pair.1, pair.0) };
            let hwnd = w.make_box(true, false, true, 100);
            let va = w.wide(1, &units(first));
            w.send(true, hwnd, 0x0180, 0, va);
            let va = w.wide(1, &units(second));
            let ret = w.send(true, hwnd, 0x0180, 0, va);
            let items = w.items(hwnd, true, false);
            w.user("DestroyWindow", &[hwnd]);
            want = format!("{} {}", word(&toks, 1), shown(&Expect::of(&toks).items));
            got = format!("{ret} {}", shown(&items));
        }
        "file" => {
            // The file calls the paths go through: FindFirstFileW's and
            // SetCurrentDirectoryW's errors, drive-relative paths (`X:`,
            // `C:`) in their drive's folder (#1586).
            let path = text_at(&toks, 1);
            let expect = Expect::of(&toks[2..]);
            w.at_root();
            let va = w.wide(2, &path);
            w.clear_error();
            let found = w.call("KERNEL32.dll", "FindFirstFileW", &[va, OUT + 0x8000]);
            let find_err = w.error();
            let found_name = if found != u32::MAX { w.read(OUT + 0x8000 + 44, true) } else { Vec::new() };
            if found != u32::MAX {
                w.call("KERNEL32.dll", "FindClose", &[found]);
            }
            if !line.contains("chdir=") {
                // `X:*.txt`: what FindFirstFileW finds first, alone (the
                // first in OTW's order, #1587).
                let first = dir_list::find(&w.ctx, &mut w.m, &units(&format!("{ROOT}\\*.txt"))).unwrap().remove(0).name;
                want = format!("{} {} {}", word(&toks, 2), word(&toks, 3), show(&first));
                got = format!("find={} err={find_err} {}", if found == u32::MAX { "fail" } else { "ok" }, show(&found_name));
                return (got != want).then(|| format!("{line}\n   want {want}\n    got {got}"));
            }
            w.clear_error();
            let changed = w.call("KERNEL32.dll", "SetCurrentDirectoryW", &[va]);
            let chdir_err = w.error();
            let cwd = w.cwd();
            w.at_root();
            let find = match &toks[2] {
                Tok::Word(f) => f.trim_start_matches("find=").to_string(),
                _ => String::new(),
            };
            let errs: Vec<i64> = toks.iter().filter_map(|t| match t { Tok::Word(w) if w.starts_with("err=") => w[4..].parse().ok(), _ => None }).collect();
            // (FindFirstFileW's last error only when it fails, and not of
            // `missing\`, ERROR_INVALID_PARAMETER on Windows.)
            let compare_find_err = path != units("missing\\") && found == u32::MAX;
            want = format!("find={find} err={} chdir={} err={} cwd={:?}", if compare_find_err { errs[0] } else { 0 }, expect.num("chdir"), errs[1], show(&expect.text("cwd")));
            got = format!(
                "find={} err={} chdir={changed} err={chdir_err} cwd={:?}",
                if found == u32::MAX { "fail" } else { "ok" },
                if compare_find_err { i64::from(find_err) } else { 0 },
                show(&cwd)
            );
        }
        _ => return None,
    }
    (got != want).then(|| format!("{line}\n   want {want}\n    got {got}"))
}

/// Windows listed the folder in NTFS's order, OTW lists its drive in its
/// own (by bytes, #1587): an unsorted list's items are compared in the order
/// OTW's FindFirstFileW gives, in Windows' groups: the box's own item
/// first, then (`passes`: DlgDirList's) the files, then the folders, then
/// the drives.
fn in_find_order(w: &mut World, items: &[Vec<u16>], passes: bool) -> Vec<Vec<u16>> {
    let mut listing: Vec<Vec<u16>> = Vec::new();
    for folder in [ROOT.to_string(), format!("{ROOT}\\SubDir")] {
        listing.extend(dir_list::find(&w.ctx, &mut w.m, &units(&format!("{folder}\\*"))).unwrap().into_iter().map(|f| f.name));
    }
    // (An ANSI list's names: their best fit.)
    let listing: Vec<(Vec<u16>, Vec<u16>)> = listing.into_iter().map(|n| (crate::win32::unicode::fit_per_unit(&n).into_iter().map(u16::from).collect(), n)).collect();
    let key = |text: &Vec<u16>| -> (u32, usize) {
        let bracketed = text.first() == Some(&u16::from(b'[')) && text.last() == Some(&u16::from(b']'));
        if bracketed && text.len() == 5 && text[1] == u16::from(b'-') {
            return (4, text[2] as usize);
        }
        let name = if bracketed { &text[1..text.len() - 1] } else { &text[..] };
        match listing.iter().position(|(a, n)| n == name || a == name) {
            None => (0, 0),
            Some(at) => (if passes && bracketed { 3 } else { 2 }, at),
        }
    };
    let mut sorted = items.to_vec();
    sorted.sort_by_key(key);
    sorted
}

fn cased_alike(a: &[u16], b: &[u16]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(&x, &y)| crate::win32::unicode::case_map(x, true) == crate::win32::unicode::case_map(y, true))
}

fn replay_all(x64: bool) {
    let mut w = World::new(x64);
    let lines: Vec<&str> = DATA.lines().collect();
    let mut wrong = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if let Some(diff) = replay(&mut w, line, lines.get(i + 1).copied()) {
            wrong.push(diff);
        }
    }
    assert!(wrong.is_empty(), "x64 {x64}: {} of {} lines differ from Windows:\n{}", wrong.len(), lines.len(), wrong.join("\n"));
}

#[test]
fn a_32_bit_programs_dir_lists_are_windows() {
    replay_all(false);
}

#[test]
fn a_64_bit_programs_dir_lists_are_windows() {
    replay_all(true);
}

/// A list box and a combo box that are never sent LB_DIR, LB_ADDFILE or
/// CB_DIR never look at the disk: their items are what they were given.
#[test]
fn boxes_without_the_dir_messages_keep_to_their_items() {
    let mut w = World::new(false);
    for combo in [false, true] {
        let hwnd = w.make_box(true, combo, true, 100);
        for text in ["b", "a"] {
            let va = w.wide(1, &units(text));
            w.send(true, hwnd, if combo { 0x0143 } else { 0x0180 }, 0, va);
        }
        assert_eq!(w.items(hwnd, true, combo), [units("a"), units("b")], "combo {combo}");
    }
}

#[test]
fn listed_names_follow_the_ddl_flags() {
    // (attributes, flags): read-only and archive list nothing more without
    // DDL_EXCLUSIVE; hidden, system and folders only when asked.
    for (attributes, mask, listed) in [
        (0x20, 0x0000, true),
        (0x21, 0x0000, true),
        (0x80, 0x0000, true),
        (0x22, 0x0000, false),
        (0x22, 0x0002, true),
        (0x12, 0x0010, false),
        (0x12, 0x0012, true),
        (0x16, 0x0016, true),
        (0x20, 0x8000, false),
        (0x21, 0x8001, true),
        (0x20, 0x8001, false),
        (0x21, 0x8020, true),
        (0x22, 0x8020, false),
        (0x10, 0x8010, true),
        (0x12, 0x8010, false),
    ] {
        assert_eq!(dir_list::listed(attributes, mask), listed, "{attributes:04x} {mask:04x}");
    }
}

#[test]
fn a_selected_item_is_a_path_as_windows_gives_it() {
    for (item, path, special) in [("[SubDir]", "SubDir\\", true), ("[..]", "..\\", true), ("[-c-]", "c:", true), ("Plain.txt", "Plain.txt", false), ("[x", "[x", false)] {
        assert_eq!(dlg_dir::selected_path(&units(item)), (units(path), special), "{item}");
    }
}

#[path = "dir_list_round5_tests.rs"]
mod round5;
