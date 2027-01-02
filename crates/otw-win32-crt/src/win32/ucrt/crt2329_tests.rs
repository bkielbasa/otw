//! What programs read of the C runtimes themselves (#2329) against
//! Windows' answers to `cxx2327.c` (testdata/crt2329-windows-x64.txt and
//! -x86): MSVCRT's locale objects, `_Gettnames`, `__pioinfo`, the
//! arguments' wildcards and the runtime's own environment.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{msvcrt, msvcrt64, ApiContext, GuestMemory, GuestMemoryAt};

const X64: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/crt2329-windows-x64.txt");
const X86: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/crt2329-windows-x86.txt");

/// Windows' answer `key`: the 32-bit build's where it differs.
fn answer(m: &Sparse, key: &str) -> &'static str {
    let prefix = format!("{key}: ");
    let find = |text: &'static str| text.lines().find_map(|line| line.strip_prefix(prefix.as_str()));
    let own = if m.ptr_size() == 4 { find(X86) } else { None };
    own.or_else(|| find(X64)).unwrap_or_else(|| panic!("no line {key}"))
}

/// The number after `word` in an answer (decimal, or hexadecimal with 0x).
fn number(answer: &str, word: &str) -> u32 {
    let rest = &answer[answer.find(word).unwrap_or_else(|| panic!("no {word} in {answer}")) + word.len()..];
    let token = rest.trim_start().split([' ', ',', ';']).next().unwrap();
    match token.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16).unwrap(),
        None => token.parse().unwrap_or_else(|_| panic!("{token} in {answer}")),
    }
}

/// A call of MSVCRT's, as a program of the memory's width makes it.
fn crt(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    if m.ptr_size() == 8 {
        return msvcrt64::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap();
    }
    let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
    u64::from(msvcrt::call(ctx, m, &ImportName::ByName(name.into()), &narrow).unwrap_or_else(|| panic!("{name}")).value)
}

fn ucrt(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    super::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap()
}

fn text(m: &mut Sparse, at: u64) -> String {
    String::from_utf8_lossy(&super::cstr(m, at)).into_owned()
}

fn errno(ctx: &ApiContext, m: &mut Sparse) -> u32 {
    let at = super::errno_block(ctx, m);
    m.read_u32(at).unwrap()
}

fn clear_errno(ctx: &ApiContext, m: &mut Sparse) {
    let at = super::errno_block(ctx, m);
    m.write_u32(at, 0).unwrap();
}

#[test]
fn the_functions_64_bit_programs_lacked_are_there() {
    let (ctx, mut m) = x64();
    // strtok keeps its place between calls.
    m.write_bytes(0x3000, b"a,b;;c\0").unwrap();
    m.write_bytes(0x3100, b",;\0").unwrap();
    let mut tokens = Vec::new();
    let mut from = 0x3000;
    loop {
        let token = crt(&ctx, &mut m, "strtok", &[from, 0x3100]);
        if token == 0 {
            break;
        }
        tokens.push(text(&mut m, token));
        from = 0;
    }
    assert_eq!(tokens, ["a", "b", "c"]);
    // The first character that is one of the set's, by bytes; a lead
    // byte and its trail byte are one character.
    ucrt(&ctx, &mut m, "_setmbcp", &[932]);
    m.write_bytes(0x3200, b"a\x81\x62\x62c\0").unwrap();
    m.write_bytes(0x3300, b"bc\0").unwrap();
    assert_eq!(crt(&ctx, &mut m, "_mbscspn", &[0x3200, 0x3300]), 3, "the b after the two-byte character");
    assert_eq!(crt(&ctx, &mut m, "_mbspbrk", &[0x3200, 0x3300]), 0x3203);
    m.write_bytes(0x3300, b"z\0").unwrap();
    assert_eq!(crt(&ctx, &mut m, "_mbscspn", &[0x3200, 0x3300]), 5);
    assert_eq!(crt(&ctx, &mut m, "_mbspbrk", &[0x3200, 0x3300]), 0);
}

#[test]
fn gettnames_gives_windows_block() {
    for (ctx, mut m) in [x86(), x64()] {
        let p = m.ptr_size();
        let block = crt(&ctx, &mut m, "_Gettnames", &[]);
        assert_ne!(block, 0);
        let size = number(answer(&m, "tnames msvcrt.dll _Gettnames"), "a block of");
        assert_eq!(super::locinfo::tnames_bytes(&ctx, &mut m, 0, "C", 1).len() as u32, size);
        for index in 0..43u64 {
            let (name, place) = answer(&m, &format!("tnames msvcrt.dll _Gettnames [{index}]")).rsplit_once(" at ").unwrap();
            let at = m.read_ptr_at(block + index * u64::from(p)).unwrap();
            assert_eq!(format!("\"{}\"", text(&mut m, at)), name, "{index}");
            assert_eq!(at - block, place.parse::<u64>().unwrap(), "{name}");
        }
        let after = block + 43 * u64::from(p);
        let numbers: Vec<u32> = (0..3).map(|k| m.read_u32((after + 4 * k) as u32).unwrap()).collect();
        assert_eq!(numbers, [0x409, 1, 1]);
        // The pointers after them are set, and each call's block is new.
        assert_ne!(m.read_ptr_at(after + if p == 8 { 16 } else { 12 }), Some(0));
        assert_eq!(answer(&m, "tnames msvcrt.dll _Gettnames again"), "another block");
        assert_ne!(crt(&ctx, &mut m, "_Gettnames", &[]), block);
    }
}

/// What the probe printed of a locale object, in its words.
fn described(ctx: &ApiContext, m: &mut Sparse, object: u64) -> (String, String, String) {
    let p = m.ptr_size();
    let sizes = answer(m, "locale msvcrt.dll sizes");
    let (cur_max, lconv, pctype, time) = (number(sizes, "mb_cur_max at"), number(sizes, "lconv at"), number(sizes, "pctype at"), number(sizes, "lc_time_curr at"));
    let info = m.read_ptr_at(object).unwrap() as u32;
    let multibyte = m.read_ptr_at(object + u64::from(p)).unwrap() as u32;
    assert!(info != 0 && multibyte != 0);
    let u32_at = |m: &mut Sparse, at: u32| m.read_u32(at).unwrap();
    let whole = format!(
        "refcount {} codepage {} collate {} clike {} mb_cur_max {}",
        u32_at(m, info),
        u32_at(m, info + 4),
        u32_at(m, info + 8),
        u32_at(m, info + cur_max - 4),
        u32_at(m, info + cur_max)
    );
    // Category 1: its handle, its id, its name and its name's count.
    let entry = info + 72 + 4 * p;
    let id = m.read_bytes(info + 36 + 6, 6).unwrap();
    let id: Vec<u16> = id.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let name = m.read_ptr(entry).unwrap();
    let show = |value: u32| if value < 10 { value.to_string() } else { format!("{value:#x}") };
    let category = format!(
        "handle {} id {} {} {} locale \"{}\" wide {} refcount {} wrefcount {}",
        show(u32_at(m, info + 12 + 4)),
        show(u32::from(id[0])),
        show(u32::from(id[1])),
        id[2],
        text(m, name),
        if m.read_ptr(entry + p) == Some(0) { "NULL" } else { "set" },
        if m.read_ptr(entry + 2 * p) == Some(0) { "NULL" } else { "set" },
        if m.read_ptr(entry + 3 * p) == Some(0) { "NULL" } else { "set" },
    );
    // The lconv, the table and the names are there to read.
    let conv = m.read_ptr(info + lconv).unwrap();
    let decimal = m.read_ptr_at(conv).unwrap();
    assert_eq!(text(m, decimal), ".");
    let table = m.read_ptr(info + pctype).unwrap() as u32;
    let own = m.read_ptr(info + pctype - p).unwrap() as u32;
    let shared = ucrt(ctx, m, "__pctype_func", &[]) as u32;
    let entries = |m: &mut Sparse, at: u32| [u32::from(b'A'), u32::from(b' ')].map(|c| m.read_bytes(at + 2 * c, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap());
    let ctype = if own == 0 {
        assert_eq!(table, shared);
        "ctype1 NULL, pctype -1 entries after it, __pctype_func's".to_string()
    } else {
        assert_ne!(table, shared);
        let [a, space] = entries(m, table);
        format!("ctype1 set, pctype {} entries after it, another; ['A'] {a:#x} [' '] {space:#x} [-1] {}", (table - own) / 2, m.read_bytes(table - 2, 1).unwrap()[0])
    };
    let names = m.read_ptr(info + time).unwrap();
    let first = m.read_ptr_at(names).unwrap();
    assert_ne!(first, 0);
    (whole, category, ctype)
}

#[test]
fn msvcrts_locale_objects_point_at_windows_structures() {
    for (ctx, mut m) in [x86(), x64()] {
        let p = m.ptr_size();
        let sizes = answer(&m, "locale msvcrt.dll sizes");
        let (lconv, time) = (number(sizes, "lconv at"), number(sizes, "lc_time_curr at"));
        assert_eq!(time + p, number(sizes, "locinfo"));
        // The current locale: every object shares one locinfo.
        let current = crt(&ctx, &mut m, "_get_current_locale", &[]);
        let (whole, category, ctype) = described(&ctx, &mut m, current);
        assert_eq!(whole, answer(&m, "locale msvcrt.dll current"));
        assert_eq!(category, answer(&m, "locale msvcrt.dll current category 1"));
        assert!(answer(&m, "locale msvcrt.dll current ctype").starts_with(&ctype));
        let info = m.read_ptr_at(current).unwrap() as u32;
        let conv = ucrt(&ctx, &mut m, "localeconv", &[]);
        assert_eq!(m.read_ptr(info + lconv), Some(conv), "localeconv's");
        for slot in 0..3 {
            assert_eq!(m.read_ptr(info + lconv - (3 - slot) * p), Some(0), "no counts of the lconv's parts");
        }
        let (lower, upper) = (m.read_ptr(info + lconv + 4 * p).unwrap() as u32, m.read_ptr(info + lconv + 5 * p).unwrap() as u32);
        let maps = format!(
            "lower['A'] {:#x} lower[0xC0] {:#x} upper['a'] {:#x} upper[0xE0] {:#x}",
            m.read_bytes(lower + 0x41, 1).unwrap()[0],
            m.read_bytes(lower + 0xC0, 1).unwrap()[0],
            m.read_bytes(upper + 0x61, 1).unwrap()[0],
            m.read_bytes(upper + 0xE0, 1).unwrap()[0]
        );
        assert_eq!(maps, answer(&m, "locale msvcrt.dll current maps"));
        let multibyte = m.read_ptr_at(current + u64::from(p)).unwrap() as u32;
        let wanted = answer(&m, "locale msvcrt.dll current mbcinfo");
        assert_eq!(m.read_u32(multibyte), Some(number(wanted, "refcount")));
        assert_eq!(m.read_u32(multibyte + 4), Some(super::mbcs::current(&ctx)), "the process's multibyte code page");
        assert_eq!(u32::from(m.read_bytes(multibyte + 285 + 0x41, 1).unwrap()[0]), number(wanted, "case['A']"));
        let again = crt(&ctx, &mut m, "_get_current_locale", &[]);
        assert_ne!(again, current);
        assert_eq!(m.read_ptr_at(again), Some(u64::from(info)));
        assert_eq!(m.read_u32(info), Some(number(answer(&m, "locale msvcrt.dll current again"), "refcount")));
        crt(&ctx, &mut m, "_free_locale", &[again]);
        assert_eq!(m.read_u32(info), Some(number(answer(&m, "locale msvcrt.dll after _free_locale"), "refcount")));

        // Created ones have their own.
        for (name, key) in [("C", "C"), ("English", "English"), ("Japanese_Japan.932", "Japanese")] {
            m.write_bytes(0x3000, &[name.as_bytes(), &[0]].concat()).unwrap();
            let made = crt(&ctx, &mut m, "_create_locale", &[0, 0x3000]);
            assert_ne!(made, 0, "{name}");
            assert_ne!(m.read_ptr_at(made), Some(u64::from(info)));
            let (whole, category, ctype) = described(&ctx, &mut m, made);
            assert_eq!(whole, answer(&m, &format!("locale msvcrt.dll created {key}")), "{name}");
            assert_eq!(category, answer(&m, &format!("locale msvcrt.dll created {key} category 1")), "{name}");
            let wanted = answer(&m, &format!("locale msvcrt.dll created {key} ctype"));
            assert!(wanted.starts_with(&ctype), "{name}: {ctype} for {wanted}");
            let own = m.read_ptr_at(made).unwrap() as u32;
            let counts = if key == "C" { "intl NULL num NULL mon NULL ctype1 NULL" } else { "intl set num set mon set ctype1 set" };
            assert_eq!(answer(&m, &format!("locale msvcrt.dll created {key} refcounts")), counts);
            for slot in 0..3 {
                assert_eq!(m.read_ptr(own + lconv - (3 - slot) * p) != Some(0), key != "C", "{name}");
            }
            assert_eq!(m.read_ptr(own + lconv) != Some(conv), key != "C", "an lconv of its own");
            let multibyte = m.read_ptr_at(made + u64::from(p)).unwrap() as u32;
            let wanted = answer(&m, &format!("locale msvcrt.dll created {key} mbcinfo"));
            let ulinfo = m.read_bytes(multibyte + 16, 6).unwrap();
            let ulinfo: Vec<String> = ulinfo.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).map(|v| if v == 0 { "0".into() } else { format!("{v:#x}") }).collect();
            let got = format!(
                "refcount {} codepage {} ismbcodepage {} lcid {} ulinfo {} 0 0 0 type[0x81+1] {} case['A'] {:#x}",
                m.read_u32(multibyte).unwrap(),
                m.read_u32(multibyte + 4).unwrap(),
                m.read_u32(multibyte + 8).unwrap(),
                match m.read_u32(multibyte + 12).unwrap() {
                    0 => "0".to_string(),
                    lcid => format!("{lcid:#x}"),
                },
                ulinfo.join(" "),
                match m.read_bytes(multibyte + 28 + 0x82, 1).unwrap()[0] {
                    0 => "0".to_string(),
                    bits => format!("{bits:#x}"),
                },
                m.read_bytes(multibyte + 285 + 0x41, 1).unwrap()[0]
            );
            assert_eq!(got, wanted, "{name}");
            if key == "English" {
                let (lower, upper) = (m.read_ptr(own + lconv + 4 * p).unwrap() as u32, m.read_ptr(own + lconv + 5 * p).unwrap() as u32);
                let maps = format!(
                    "lower['A'] {:#x} lower[0xC0] {:#x} upper['a'] {:#x} upper[0xE0] {:#x}",
                    m.read_bytes(lower + 0x41, 1).unwrap()[0],
                    m.read_bytes(lower + 0xC0, 1).unwrap()[0],
                    m.read_bytes(upper + 0x61, 1).unwrap()[0],
                    m.read_bytes(upper + 0xE0, 1).unwrap()[0]
                );
                assert_eq!(maps, answer(&m, "locale msvcrt.dll created English maps"));
                let names = m.read_ptr(own + time).unwrap();
                let first_at = m.read_ptr_at(names).unwrap();
                let format_at = m.read_ptr_at(names + 42 * u64::from(p)).unwrap();
                assert_eq!(text(&mut m, first_at), "Sun");
                assert_eq!(answer(&m, "locale msvcrt.dll created English time"), format!("\"Sun\" \"Sunday\" \"{}\"", text(&mut m, format_at)));
            }
            if key == "Japanese" {
                let names = m.read_ptr(own + time).unwrap();
                let first_at = m.read_ptr_at(names).unwrap();
                let full_at = m.read_ptr_at(names + 7 * u64::from(p)).unwrap();
                let format_at = m.read_ptr_at(names + 42 * u64::from(p)).unwrap();
                assert_eq!(super::cstr(&mut m, first_at), b"\x93\xfa");
                assert_eq!(super::cstr(&mut m, full_at), b"\x93\xfa\x97j\x93\xfa");
                assert_eq!(text(&mut m, format_at), "H:mm:ss");
            }
            crt(&ctx, &mut m, "_free_locale", &[made]);
        }
    }
}

/// A drive C: with the files the probe's child was given, and the
/// contexts of both widths on it.
fn on_drive(name: &str) -> ([(ApiContext, Sparse); 2], ::std::path::PathBuf) {
    let root = crate::win32::crt::TestDir::drive(&format!("crt2329-{name}")).kept();
    let folder = root.join("d");
    ::std::fs::create_dir_all(folder.join("sub")).unwrap();
    for file in ["a", "b.txt", "c d", "test", "Zed"] {
        ::std::fs::write(folder.join(file), b"x").unwrap();
    }
    ([x86(), x64()], root)
}

#[test]
fn arguments_with_wildcards_expand_as_on_windows() {
    let ([narrow, wide], _root) = on_drive("wild");
    // The child's arguments as the probe gave them (<D> its folder; the
    // sixth was in quotes).
    let typed = |m: &Sparse| -> Vec<String> {
        (2..15).map(|k| answer(m, &format!("wildchild msvcrt.dll plain [{k}]")).replace("<D>", "C:\\d")).collect()
    };
    for (ctx, mut m) in [narrow, wide] {
        let p = u64::from(m.ptr_size());
        let args = typed(&m);
        let line: Vec<String> = args.iter().enumerate().map(|(k, arg)| if k == 4 { format!("\"{arg}\"") } else { arg.clone() }).collect();
        ctx.shared.borrow_mut().command_line = format!("C:\\child.exe wildchild {}", line.join(" "));
        m.write_bytes(0x3000, b"C:\\d\0").unwrap();
        assert_eq!(ucrt(&ctx, &mut m, "_chdir", &[0x3000]), 0);
        let read = |ctx: &ApiContext, m: &mut Sparse| -> Vec<String> {
            let count = ucrt(ctx, m, "__p___argc", &[]);
            let count = m.read_u32(count as u32).unwrap();
            let list = ucrt(ctx, m, "__p___argv", &[]);
            let list = m.read_ptr_at(list).unwrap();
            let places: Vec<u64> = (0..u64::from(count)).map(|k| m.read_ptr_at(list + k * p).unwrap()).collect();
            let all: Vec<String> = places.into_iter().map(|at| text(m, at)).collect();
            assert_eq!(m.read_ptr_at(list + u64::from(count) * p), Some(0));
            all
        };
        // As typed.
        assert_eq!(ucrt(&ctx, &mut m, "_configure_narrow_argv", &[1]), 0);
        assert_eq!(read(&ctx, &mut m)[2..], args[..]);
        assert_eq!(read(&ctx, &mut m).len() as u32, number(answer(&m, "wildchild msvcrt.dll plain __getmainargs"), "argc"));
        // Expanded.
        assert_eq!(ucrt(&ctx, &mut m, "_configure_narrow_argv", &[2]), 0);
        let count = number(answer(&m, "wildchild msvcrt.dll expanded __getmainargs"), "argc");
        assert_eq!(count, number(answer(&m, "wildchild ucrtbase.dll expanded _configure_narrow_argv"), "argc"));
        let wanted: Vec<String> = (2..count).map(|k| answer(&m, &format!("wildchild msvcrt.dll expanded [{k}]")).replace("<D>", "C:\\d")).collect();
        assert_eq!(read(&ctx, &mut m)[2..], wanted[..], "{}-bit", p * 8);
        // And as typed again.
        ucrt(&ctx, &mut m, "_configure_narrow_argv", &[1]);
        assert_eq!(read(&ctx, &mut m)[2..], args[..]);
    }
}

#[test]
fn the_runtime_keeps_its_own_environment() {
    for (ctx, mut m) in [x86(), x64()] {
        let p = u64::from(m.ptr_size());
        let key = |what: &str| format!("environment msvcrt.dll {what}");
        let put_text = |m: &mut Sparse, at: u64, text: &str| m.write_bytes_at(at, &[text.as_bytes(), &[0]].concat()).unwrap();
        let count = |m: &mut Sparse, list: u64| (0..4096u64).take_while(|k| m.read_ptr_at(list + k * p).is_some_and(|at| at != 0)).count();
        let getenv = |ctx: &ApiContext, m: &mut Sparse, name: &str| {
            put_text(m, 0x3000, name);
            match ucrt(ctx, m, "getenv", &[0x3000]) {
                0 => "NULL".to_string(),
                at => text(m, at),
            }
        };
        let putenv = |ctx: &ApiContext, m: &mut Sparse, text: &str| {
            put_text(m, 0x3100, text);
            ucrt(ctx, m, "_putenv", &[0x3100]) as u32 as i32
        };
        // At first: a narrow list, no wide one.
        let narrow = ucrt(&ctx, &mut m, "__p__environ", &[]);
        let wide = ucrt(&ctx, &mut m, "__p__wenviron", &[]);
        let first = m.read_ptr_at(narrow).unwrap();
        assert!(first != 0 && m.read_ptr_at(wide) == Some(0));
        assert!(answer(&m, &key("at first")).starts_with("_environ a list, _wenviron NULL"));
        let before = count(&mut m, first);
        // A new variable: a longer list, the value in its string.
        assert_eq!(putenv(&ctx, &mut m, "otw_cat=dog"), 0);
        let list = m.read_ptr_at(narrow).unwrap();
        assert_ne!(list, first, "the first list stays `__initenv`'s");
        assert_eq!(count(&mut m, list), before + 1);
        put_text(&mut m, 0x3000, "otw_cat");
        let value = ucrt(&ctx, &mut m, "getenv", &[0x3000]);
        let entries: Vec<u64> = (0..=before as u64).map(|k| m.read_ptr_at(list + k * p).unwrap()).collect();
        assert!(entries.iter().any(|&entry| text(&mut m, entry) == "otw_cat=dog" && value == entry + 8), "in the list's string");
        assert_eq!(answer(&m, &key("_putenv(\"otw_cat=dog\")")), "0; getenv \"dog\" in the list's string; the list grew by 1; __initenv another list");
        assert_eq!(crate::win32::env::get_for_crt(&ctx, "otw_cat").as_deref(), Some("dog"), "the system sees it");
        assert_eq!(getenv(&ctx, &mut m, "OTW_CAT"), answer(&m, &key("getenv in capitals")));
        assert_eq!(putenv(&ctx, &mut m, "otw_cat=bird"), 0);
        let list = m.read_ptr_at(narrow).unwrap();
        assert_eq!(count(&mut m, list), before + 1);
        // What the system is told changes nothing here.
        crate::win32::env::set(&ctx, "otw_cat", Some("fish"));
        crate::win32::env::set(&ctx, "otw_new", Some("1"));
        assert_eq!(format!("getenv \"{}\"", getenv(&ctx, &mut m, "otw_cat")), answer(&m, &key("after SetEnvironmentVariable(\"otw_cat\", \"fish\")")));
        assert_eq!(format!("getenv {}", getenv(&ctx, &mut m, "otw_new")), answer(&m, &key("a variable the system got")));

        // getenv_s(&length, buffer, size, name).
        let get_s = |m: &mut Sparse, length: u64, buffer: u64, size: u64, name: Option<&str>| {
            m.write_bytes_at(0x3200, &99u64.to_le_bytes()).unwrap();
            m.write_bytes_at(0x3300, &[b'x'; 64]).unwrap();
            if let Some(name) = name {
                put_text(m, 0x3000, name);
            }
            clear_errno(&ctx, m);
            let result = ucrt(&ctx, m, "getenv_s", &[length, buffer, size, if name.is_some() { 0x3000 } else { 0 }]);
            let length = m.read_ptr_at(0x3200).unwrap();
            (result, length, m.read_bytes_at(0x3300, 1).unwrap()[0])
        };
        let (result, length, _) = get_s(&mut m, 0x3200, 0x3300, 64, Some("otw_new"));
        assert_eq!(format!("{result} length {length} \"{}\"", text(&mut m, 0x3300)), answer(&m, &key("getenv_s of it")));
        let (result, length, _) = get_s(&mut m, 0x3200, 0x3300, 64, Some("otw_cat"));
        assert_eq!(format!("{result} length {length} \"{}\"", text(&mut m, 0x3300)), answer(&m, &key("getenv_s")));
        let (result, length, byte) = get_s(&mut m, 0x3200, 0x3300, 2, Some("otw_cat"));
        assert_eq!(format!("{result} length {length} first byte {byte} handler 0 errno {}", errno(&ctx, &mut m)), answer(&m, &key("getenv_s, a buffer of 2")));
        let (result, length, _) = get_s(&mut m, 0x3200, 0, 0, Some("otw_cat"));
        assert_eq!(format!("{result} length {length}"), answer(&m, &key("getenv_s, no buffer")));
        let (result, length, byte) = get_s(&mut m, 0x3200, 0x3300, 64, Some("otw_none"));
        assert_eq!(format!("{result} length {length} first byte {byte}"), answer(&m, &key("getenv_s, no such variable")));
        let (result, ..) = get_s(&mut m, 0, 0x3300, 64, Some("otw_cat"));
        assert_eq!(format!("{result} handler 0 errno {}", errno(&ctx, &mut m)), answer(&m, &key("getenv_s, no length")));
        let (result, length, _) = get_s(&mut m, 0x3200, 0x3300, 64, None);
        assert_eq!(format!("{result} length {length} handler 0"), answer(&m, &key("getenv_s, no name")));

        // Taken out; and what `_putenv` refuses.
        let result = putenv(&ctx, &mut m, "otw_cat=");
        let list = m.read_ptr_at(narrow).unwrap();
        let system = crate::win32::env::get_for_crt(&ctx, "otw_cat").map_or(0, |v| v.len());
        let got = format!("{result}; getenv {}; the list grew by {}; the system sees it: {system}", getenv(&ctx, &mut m, "otw_cat"), count(&mut m, list) - before);
        assert_eq!(got, answer(&m, &key("_putenv(\"otw_cat=\")")));
        assert_eq!(putenv(&ctx, &mut m, "otw_cat=").to_string(), answer(&m, &key("_putenv(\"otw_cat=\") again")));
        clear_errno(&ctx, &mut m);
        let refused: Vec<i32> = ["=", "=dog", "otw_cat", ""].iter().map(|text| putenv(&ctx, &mut m, text)).collect();
        let null = ucrt(&ctx, &mut m, "_putenv", &[0]) as u32 as i32;
        let got = format!("{} (\"=dog\"): {} (\"otw_cat\"): {} (\"\"): {} (NULL): {null} handler 0 errno {}", refused[0], refused[1], refused[2], refused[3], errno(&ctx, &mut m));
        assert_eq!(got, answer(&m, &key("_putenv(\"=\")")));

        // _putenv_s(name, value).
        for (name, value) in [(None, Some("dog")), (Some(""), Some("dog")), (Some("="), Some("dog")), (Some("otw_cat"), None), (Some("otw=cat"), Some("dog")), (Some("otw_cat"), Some("dog")), (Some("otw_cat"), Some(""))] {
            for (at, text) in [(0x3400, name), (0x3500, value)] {
                put_text(&mut m, at, text.unwrap_or(""));
            }
            clear_errno(&ctx, &mut m);
            let result = ucrt(&ctx, &mut m, "_putenv_s", &[if name.is_some() { 0x3400 } else { 0 }, if value.is_some() { 0x3500 } else { 0 }]);
            let got = format!("{result} handler 0 errno {}; otw_cat {}", errno(&ctx, &mut m), getenv(&ctx, &mut m, "otw_cat"));
            assert_eq!(got, answer(&m, &key(&format!("_putenv_s({}, {})", name.unwrap_or("NULL"), value.unwrap_or("NULL")))));
        }

        // The wide list: made by the first wide call, of the narrow one.
        assert_eq!(putenv(&ctx, &mut m, "otw_cat=dog"), 0);
        assert_eq!(m.read_ptr_at(wide), Some(0));
        assert_eq!(answer(&m, &key("before a wide call")), "_wenviron NULL");
        let units = |text: &str| -> Vec<u8> { text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() };
        m.write_bytes_at(0x3600, &units("otw_cat")).unwrap();
        let value = ucrt(&ctx, &mut m, "_wgetenv", &[0x3600]);
        let value = String::from_utf16_lossy(&super::wstr(&mut m, value));
        let wide = ucrt(&ctx, &mut m, "__p__wenviron", &[]);
        let made = if m.read_ptr_at(wide) == Some(0) { "NULL" } else { "a list" };
        assert_eq!(format!("{value}; _wenviron {made}"), answer(&m, &key("_wgetenv")));
        // Each sees what the other put.
        m.write_bytes_at(0x3700, &units("otw_cat=1")).unwrap();
        let result = ucrt(&ctx, &mut m, "_wputenv", &[0x3700]);
        assert_eq!(format!("{result}; getenv {}; _wenviron a list", getenv(&ctx, &mut m, "otw_cat")), answer(&m, &key("_wputenv")));
        assert_eq!(putenv(&ctx, &mut m, "otw_cat=2"), 0);
        let value = ucrt(&ctx, &mut m, "_wgetenv", &[0x3600]);
        assert_eq!(String::from_utf16_lossy(&super::wstr(&mut m, value)), answer(&m, &key("_putenv then _wgetenv")));
    }
}

#[test]
fn pioinfo_shows_the_descriptors_as_msvcrt_has_them() {
    let (both, _root) = on_drive("ioinfo");
    for (ctx, mut m) in both {
        let p = m.ptr_size();
        let size: u32 = answer(&m, "ioinfo msvcrt.dll an entry").split(' ').next().unwrap().parse().unwrap();
        let table = msvcrt::variable(&ctx, &mut m, "__pioinfo").unwrap();
        // The first block is there, the second not.
        assert_eq!(answer(&m, "ioinfo msvcrt.dll two files"), "3 4; blocks: [0] set [1] NULL");
        let block = m.read_ptr(table).unwrap() as u32;
        assert!(block != 0 && m.read_ptr(table + p) == Some(0));
        m.write_bytes(0x3000, b"C:\\d\\b.txt\0").unwrap();
        for (what, flags) in [("text", 0x4101u64), ("binary", 0x8101), ("append", 0x8109), ("read only binary", 0x8000), ("wide text", 0x10101), ("no inherit", 0x8181)] {
            let fd = crt(&ctx, &mut m, "_open", &[0x3000, flags, 0x180]) as u32;
            assert_eq!(fd, 3, "{what}");
            let entry = block + fd * size;
            assert_eq!(entry - block, number(answer(&m, "ioinfo msvcrt.dll an entry"), "file 3's is"));
            let handle = crt(&ctx, &mut m, "_get_osfhandle", &[u64::from(fd)]);
            assert_eq!(m.read_ptr(entry).map(|h| h as u32), Some(handle as u32), "{what}");
            let bytes = m.read_bytes(entry + p, 2).unwrap();
            let lock: Vec<String> = m.read_bytes(entry + size - 16, 16).unwrap().iter().map(|b| format!("{b:02x}")).collect();
            // (The flags are each mode's; the lock's end is the width's,
            // which the 32-bit build's "text" line has.)
            let (flags, _) = answer(&m, &format!("ioinfo msvcrt.dll {what}")).split_once("; after the lock: ").unwrap();
            let (_, end) = answer(&m, "ioinfo msvcrt.dll text").split_once("; after the lock: ").unwrap();
            assert_eq!(format!("flags {:#x} pipe byte {:#x}", bytes[0], bytes[1]), flags, "{what}, {}-bit", p * 8);
            assert_eq!(lock.join(" "), end, "{what}, {}-bit", p * 8);
            assert_eq!(crt(&ctx, &mut m, "_close", &[u64::from(fd)]), 0);
            let got = format!("handle {:#x} flags {}", m.read_ptr(entry).unwrap() as u32, m.read_bytes(entry + p, 1).unwrap()[0]);
            assert_eq!(got, answer(&m, &format!("ioinfo msvcrt.dll {what} closed")));
        }
        // No handle makes no descriptor.
        for (what, handle) in [("INVALID_HANDLE_VALUE", u64::MAX), ("0", 0)] {
            clear_errno(&ctx, &mut m);
            let fd = crt(&ctx, &mut m, "_open_osfhandle", &[handle, 0]) as u32 as i32;
            assert_eq!(format!("{fd} errno {}", errno(&ctx, &mut m)), answer(&m, &format!("ioinfo msvcrt.dll _open_osfhandle({what})")));
        }
        // The standard three are open, as text.
        for fd in 0..3 {
            let flags = m.read_bytes(block + fd * size + p, 2).unwrap();
            assert_eq!((flags[0] & 0x81, flags[1]), (0x81, 0x0A), "{fd}");
        }
        let bad = msvcrt::variable(&ctx, &mut m, "__badioinfo").unwrap();
        let got = format!("handle {:#x} flags {:#x}", m.read_ptr(bad).unwrap() as u32, m.read_bytes(bad + p, 1).unwrap()[0]);
        let wanted = X64.lines().find_map(|line| line.strip_prefix("ioinfo msvcrt.dll __badioinfo: handle ")).unwrap();
        assert_eq!(got, format!("handle {wanted}"));
        // The UCRT has no such table.
        assert_eq!(answer(&m, "ioinfo ucrtbase.dll __pioinfo"), "absent");
    }
}
