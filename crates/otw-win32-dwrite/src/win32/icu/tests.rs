//! icuuc.dll's names, sizes and substitution bytes against Windows'
//! answers (`icu1875.c`, run 51530066778), in 64-bit and 32-bit
//! processes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::test_support::*;
use super::{arg_count, block, is_icu, Callback, Conv, ENCODINGS};
use super::{U_AMBIGUOUS_ALIAS_WARNING, U_BUFFER_OVERFLOW_ERROR, U_FILE_ACCESS_ERROR, U_INDEX_OUTOFBOUNDS_ERROR};
use crate::kernel::pe::ImportName;
use crate::win32::ApiContext;

/// The probe's "O" line of `name` (None: NULL), the alias count left
/// out (Windows' converters have more aliases than OTW lists).
fn open_line(ctx: &ApiContext, guest: &mut Guest, name: Option<&str>) -> String {
    let (cnv, code) = open(ctx, guest, name);
    let mut line = format!("O \"{}\" -> err={code} {}", name.unwrap_or("(null)"), if cnv != 0 { "open" } else { "NULL" });
    if cnv == 0 {
        return line;
    }
    let lookup = |guest: &mut Guest, standard: Option<&str>, of: u64| {
        set_err(guest, 0);
        let at = match standard {
            Some(standard) => {
                let standard = c_string(guest, NAME2, standard);
                icu(ctx, guest, "ucnv_getStandardName", &[of, standard, ERR])
            }
            None => icu(ctx, guest, "ucnv_getName", &[cnv, ERR]),
        };
        let code = err(guest);
        (at, format!("{}({code})", shown(string_at(guest, at))))
    };
    let (name_at, own) = lookup(guest, None, 0);
    let (_, mime) = lookup(guest, Some("MIME"), name_at);
    let (_, iana) = lookup(guest, Some("IANA"), name_at);
    let max = icu(ctx, guest, "ucnv_getMaxCharSize", &[cnv]);
    let min = icu(ctx, guest, "ucnv_getMinCharSize", &[cnv]);
    line += &format!(" name={own} mime={mime} iana={iana} max={max} min={min}");
    set_err(guest, 0);
    put(guest, OUT + 0x100, &[8]);
    icu(ctx, guest, "ucnv_getSubstChars", &[cnv, OUT, OUT + 0x100, ERR]);
    let code = err(guest);
    let len = get(guest, OUT + 0x100, 1)[0] as usize;
    let subst: Vec<i64> = if code != 0 { Vec::new() } else { get(guest, OUT, len).into_iter().map(i64::from).collect() };
    line += &format!(" subst({code})");
    line += &hex("", &subst, 1);
    line += " aliases=*";
    for index in 0..4 {
        set_err(guest, 0);
        let alias = icu(ctx, guest, "ucnv_getAlias", &[name_at, index, ERR]);
        line += &format!(" {}", shown(string_at(guest, alias)));
    }
    set_err(guest, 0);
    let of = name.map_or(0, |name| c_string(guest, NAME, name));
    let (_, mime) = lookup(guest, Some("MIME"), of);
    icu(ctx, guest, "ucnv_close", &[cnv]);
    line + &format!(" mime-of-alias={mime}")
}

/// Windows' "O" line with its alias count left out.
fn without_count(line: &str) -> String {
    match line.split_once(" aliases=") {
        Some((head, tail)) => format!("{head} aliases=*{}", &tail[tail.find(' ').unwrap_or(tail.len())..]),
        None => line.to_owned(),
    }
}

#[test]
fn the_names_open_the_converters_windows_opens_them_as() {
    for wide in [true, false] {
        let (ctx, mut guest) = process(wide);
        let mut checked = 0;
        for line in WINDOWS.lines().filter(|line| line.starts_with("O \"")) {
            let quoted = &line[3..line[3..].find('"').unwrap() + 3];
            let name = (quoted != "(null)").then_some(quoted);
            if NOT_OTWS.contains(&quoted) {
                assert_eq!(open(&ctx, &mut guest, name), (0, U_FILE_ACCESS_ERROR), "{quoted}: a converter OTW has not");
                continue;
            }
            assert_eq!(open_line(&ctx, &mut guest, name), without_count(line), "wide={wide}");
            checked += 1;
        }
        assert_eq!(checked, 52, "every name OTW has");
    }
}

#[test]
fn a_name_matches_whatever_its_case_punctuation_and_leading_zeros() {
    let (ctx, mut guest) = process(true);
    let mut checked = 0;
    for line in WINDOWS.lines().filter(|line| line.starts_with("N \"")) {
        let parts: Vec<&str> = line.split('"').collect();
        let (a, b, said) = (parts[1], parts[3], parts[4].trim_start_matches(" -> "));
        let names = [c_string(&mut guest, NAME, a), c_string(&mut guest, NAME2, b)];
        let order = icu(&ctx, &mut guest, "ucnv_compareNames", &names) as u32 as i32;
        let ours = if order < 0 { "<0" } else if order > 0 { ">0" } else { "0" };
        assert_eq!(ours, said, "{line}");
        checked += 1;
    }
    assert_eq!(checked, 14);
}

#[test]
fn the_default_is_the_ansi_code_pages_and_every_converter_is_listed() {
    let (ctx, mut guest) = process(true);
    let default = icu(&ctx, &mut guest, "ucnv_getDefaultName", &[]);
    let default = string_at(&mut guest, default).unwrap();
    assert!(WINDOWS.lines().any(|line| line.starts_with(&format!("default={default} "))));
    let count = icu(&ctx, &mut guest, "ucnv_countAvailable", &[]);
    assert_eq!(count as usize, ENCODINGS.len());
    for index in 0..count {
        let at = icu(&ctx, &mut guest, "ucnv_getAvailableName", &[index]);
        let name = string_at(&mut guest, at).unwrap();
        let (cnv, code) = open(&ctx, &mut guest, Some(&name));
        assert!(cnv != 0 && code == 0, "{name} opens");
        assert_eq!(at, icu(&ctx, &mut guest, "ucnv_getAvailableName", &[index]), "one string a name, kept");
    }
    // Past the end: NULL ("available 232 (null)").
    assert_eq!(icu(&ctx, &mut guest, "ucnv_getAvailableName", &[count]), 0);
    assert_eq!(icu(&ctx, &mut guest, "ucnv_getAvailableName", &[u64::MAX]), 0);
}

#[test]
fn standard_names_of_nothing_are_null_without_an_error() {
    let (ctx, mut guest) = process(true);
    let utf8 = c_string(&mut guest, NAME, "UTF-8");
    let cases = [
        ("A getStandardName(UTF-8, NULL) -> (null) err=0", utf8, 0),
        ("A getStandardName(bogus, MIME) -> (null) err=0", c_string(&mut guest, OUT, "bogus"), c_string(&mut guest, NAME2, "MIME")),
        ("A getStandardName(UTF-8, bogus) -> (null) err=0", utf8, c_string(&mut guest, OUT + 0x40, "bogus")),
    ];
    for (line, name, standard) in cases {
        set_err(&mut guest, 0);
        let at = icu(&ctx, &mut guest, "ucnv_getStandardName", &[name, standard, ERR]);
        assert!(measured(line), "{line}");
        assert_eq!((at, err(&mut guest)), (0, 0), "{line}");
    }
    // Qt keeps the pointer: the same string each time.
    let mime = c_string(&mut guest, NAME2, "MIME");
    let first = icu(&ctx, &mut guest, "ucnv_getStandardName", &[utf8, mime, ERR]);
    assert_eq!(string_at(&mut guest, first).as_deref(), Some("UTF-8"));
    assert_eq!(icu(&ctx, &mut guest, "ucnv_getStandardName", &[utf8, mime, ERR]), first);
}

#[test]
fn an_error_already_there_stops_each_function() {
    let (ctx, mut guest) = process(true);
    set_err(&mut guest, U_BUFFER_OVERFLOW_ERROR);
    let name = c_string(&mut guest, NAME, "UTF-8");
    assert_eq!(icu(&ctx, &mut guest, "ucnv_open", &[name, ERR]), 0);
    assert_eq!(err(&mut guest), U_BUFFER_OVERFLOW_ERROR, "left");
    // A NULL error pointer: nothing opened.
    assert_eq!(icu(&ctx, &mut guest, "ucnv_open", &[name, 0]), 0);
    // A warning is no error.
    set_err(&mut guest, U_AMBIGUOUS_ALIAS_WARNING);
    let cnv = icu(&ctx, &mut guest, "ucnv_open", &[name, ERR]);
    assert_ne!(cnv, 0);
    set_err(&mut guest, U_BUFFER_OVERFLOW_ERROR);
    assert_eq!(icu(&ctx, &mut guest, "ucnv_getName", &[cnv, ERR]), 0);
    // ucnv_close(NULL) does nothing ("A close(NULL) ok").
    assert!(measured("A close(NULL) ok"));
    assert_eq!(icu(&ctx, &mut guest, "ucnv_close", &[0]), 0);
}

#[test]
fn substitution_bytes_are_set_within_the_converters_sizes() {
    let (ctx, mut guest) = process(true);
    let (cnv, _) = open(&ctx, &mut guest, Some("windows-1252"));
    for (bytes, line) in [(&b"?"[..], "S set ? err=0"), (&b"ab"[..], "S set ab err=1")] {
        put(&mut guest, OUT, bytes);
        set_err(&mut guest, 0);
        icu(&ctx, &mut guest, "ucnv_setSubstChars", &[cnv, OUT, bytes.len() as u64, ERR]);
        assert_eq!(format!("S set {} err={}", String::from_utf8_lossy(bytes), err(&mut guest)), line);
        assert!(measured(line));
    }
    // "?" kept, "ab" refused.
    put(&mut guest, OUT + 0x100, &[8]);
    set_err(&mut guest, 0);
    icu(&ctx, &mut guest, "ucnv_getSubstChars", &[cnv, OUT, OUT + 0x100, ERR]);
    assert_eq!((get(&mut guest, OUT, 1), get(&mut guest, OUT + 0x100, 1)), (b"?".to_vec(), vec![1]));
    // Room for fewer bytes than there are: U_INDEX_OUTOFBOUNDS_ERROR.
    let (sjis, _) = open(&ctx, &mut guest, Some("Shift_JIS"));
    put(&mut guest, OUT + 0x100, &[1]);
    set_err(&mut guest, 0);
    icu(&ctx, &mut guest, "ucnv_getSubstChars", &[sjis, OUT, OUT + 0x100, ERR]);
    assert_eq!(err(&mut guest), U_INDEX_OUTOFBOUNDS_ERROR);
    // An int8_t length: a 32-bit caller's slot has only its low byte.
    put(&mut guest, OUT, b"?");
    set_err(&mut guest, 0);
    icu(&ctx, &mut guest, "ucnv_setSubstChars", &[cnv, OUT, 0xFFFF_FF01, ERR]);
    assert_eq!(err(&mut guest), 0);
}

#[test]
fn the_callbacks_are_the_substitute_ones_until_set_and_given_back_when_replaced() {
    for wide in [true, false] {
        let (ctx, mut guest) = process(wide);
        let (cnv, _) = open(&ctx, &mut guest, Some("UTF-8"));
        let substitute = u64::from(crate::win32::kernel32::dynamic_thunk(&ctx, "icuuc.dll", "UCNV_TO_U_CALLBACK_SUBSTITUTE").unwrap());
        let stop = u64::from(crate::win32::kernel32::dynamic_thunk(&ctx, "icuuc.dll", "UCNV_TO_U_CALLBACK_STOP").unwrap());
        set_ptr(&mut guest, OUT, 7);
        set_ptr(&mut guest, OUT + 8, 7);
        icu(&ctx, &mut guest, "ucnv_getToUCallBack", &[cnv, OUT, OUT + 8]);
        // Windows: a callback ("K UTF-8 default toU=other context=NULL"),
        // OTW's the export's own address.
        assert_eq!((ptr(&mut guest, OUT), ptr(&mut guest, OUT + 8)), (substitute, 0));
        set_err(&mut guest, 0);
        icu(&ctx, &mut guest, "ucnv_setToUCallBack", &[cnv, stop, 0x1234, OUT, OUT + 8, ERR]);
        assert_eq!((ptr(&mut guest, OUT), ptr(&mut guest, OUT + 8), err(&mut guest)), (substitute, 0, 0));
        assert_eq!(Conv(cnv).callback(&mut guest, block::TO_CALLBACK), (Callback::Stop, 0x1234), "the export known as itself");
        // NULL for the old ones ("K setToUCallBack(NULL olds) err=0").
        icu(&ctx, &mut guest, "ucnv_setToUCallBack", &[cnv, 0x40_1000, 0, 0, 0, ERR]);
        assert_eq!(err(&mut guest), 0);
        assert_eq!(Conv(cnv).callback(&mut guest, block::TO_CALLBACK), (Callback::Program(0x40_1000), 0));
        icu(&ctx, &mut guest, "ucnv_getToUCallBack", &[cnv, OUT, OUT + 8]);
        assert_eq!(ptr(&mut guest, OUT), 0x40_1000);
    }
}

#[test]
fn qts_imports_are_all_there() {
    // qBittorrent 5.3.1's 18 imports of icuuc.dll (#1875).
    for name in [
        "ucnv_open", "ucnv_close", "ucnv_reset", "ucnv_getName", "ucnv_getStandardName", "ucnv_getMaxCharSize", "ucnv_fromUnicode",
        "ucnv_toUnicode", "ucnv_setFromUCallBack", "ucnv_getFromUCallBack", "ucnv_setToUCallBack", "ucnv_getToUCallBack",
        "ucnv_fromUCountPending", "ucnv_toUCountPending", "ucnv_cbFromUWriteUChars", "ucnv_cbToUWriteUChars",
        "UCNV_FROM_U_CALLBACK_SUBSTITUTE", "UCNV_TO_U_CALLBACK_SUBSTITUTE",
    ] {
        assert!(arg_count(name).is_some(), "{name}");
        for dll in ["icuuc.dll", "ICUUC.DLL", "C:\\Windows\\System32\\icuuc.dll"] {
            assert!(crate::win32::dlls::registry::arg_count64(dll, &ImportName::ByName(name.into())).flatten().is_some(), "{dll}!{name}");
        }
    }
    assert!(!is_icu("icuuc72.dll") && !is_icu("icuin.dll"));
    // .NET takes ICU over NLS when icu.dll loads, and needs all of it.
    assert!(!is_icu("icu.dll"));
}
