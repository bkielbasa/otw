//! Tests of MultiByteToWideChar and WideCharToMultiByte.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

/// #695: MultiByteToWideChar and WideCharToMultiByte of the ANSI code
/// page are Windows-1252's (the euro, Š), of 1250 and 1251 those code
/// pages'; OTW's symbols are no characters of them.
#[test]
fn multi_byte_conversions_are_the_code_pages() {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(&ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).expect(name).value
    };
    memory.write_bytes(0x1000, b"\x80\x8A\xB9\0").unwrap();
    for (code_page, expected) in [(0, "€Š¹"), (1252, "€Š¹"), (1250, "€Šą"), (1251, "ЂЉ№")] {
        assert_eq!(call(&mut memory, "MultiByteToWideChar", &[code_page, 0, 0x1000, u32::MAX, 0x2000, 16]), 4, "{code_page}");
        let units = read_wstr(&mut memory, 0x2000);
        assert_eq!(String::from_utf16_lossy(&units), expected, "{code_page}");
    }
    write_wide(&mut memory, 0x3000, &"€Šą▼".encode_utf16().collect::<Vec<_>>(), true);
    // (ą's best fit in 1252 is 'a', #707; ▼'s in 1250 is ˇ.)
    for (code_page, expected) in [(0u32, &b"\x80\x8Aa?\0"[..]), (1250, b"\x80\x8A\xB9\xA1\0")] {
        assert_eq!(call(&mut memory, "WideCharToMultiByte", &[code_page, 0, 0x3000, u32::MAX, 0x4000, 16, 0, 0]), 5, "{code_page}");
        assert_eq!(memory.read_bytes(0x4000, 5).unwrap(), expected, "{code_page}");
    }
}

/// #934: the double-byte code pages 932, 936, 949 and 950 in
/// MultiByteToWideChar, WideCharToMultiByte, GetCPInfo,
/// IsValidCodePage and IsDBCSLeadByteEx, as measured on Windows
/// Server 2025 (windows-oracle run 50482772179: oemfit.py's
/// cpNNN.txt, of which dbcs_tables.rs is made, and compose.py's "F
/// mb-kana-long", "mb-hangul", "mb-han", "mb-big5", "mb-lone-lead"
/// lines).
#[test]
fn multi_byte_conversions_of_the_double_byte_code_pages() {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| {
        let value = crate::win32::dispatch_with_memory(&ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).expect(name).value;
        (value, ctx.shared.borrow().last_error)
    };
    let to_wide = |memory: &mut crate::win32::nt6::testing::Sparse, cp: u32, flags: u32, bytes: &[u8]| -> Result<Vec<u16>, u32> {
        memory.write_bytes(0x1000, bytes).unwrap();
        match call(memory, "MultiByteToWideChar", &[cp, flags, 0x1000, bytes.len() as u32, 0x2000, 32]) {
            (0, error) => Err(error),
            (count, _) => Ok(memory.read_bytes(0x2000, count as usize * 2).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()),
        }
    };
    // "F mb-kana-long 932 0 : 0041 3042 304c 0042", "... 2 : 0041 3042
    // 304b ff9e 0042" (MB_COMPOSITE), "... 3 : !1004".
    assert_eq!(to_wide(&mut memory, 932, 0, b"A\x82\xa0\x82\xaaB"), Ok(vec![0x41, 0x3042, 0x304C, 0x42]));
    assert_eq!(to_wide(&mut memory, 932, 2, b"A\x82\xa0\x82\xaaB"), Ok(vec![0x41, 0x3042, 0x304B, 0xFF9E, 0x42]));
    assert_eq!(to_wide(&mut memory, 932, 3, b"A\x82\xa0"), Err(1004));
    assert_eq!(to_wide(&mut memory, 949, 0, b"\xb0\xa1\xb0\xa2"), Ok(vec![0xAC00, 0xAC01]));
    assert_eq!(to_wide(&mut memory, 936, 8, b"\xd6\xd0A"), Ok(vec![0x4E2D, 0x41]));
    assert_eq!(to_wide(&mut memory, 950, 0, b"\xa4\xa4A"), Ok(vec![0x4E2D, 0x41]));
    // "F mb-lone-lead 932 0 : 0041 30fb", "... a : !1113"; "P 82 41
    // 30fb !1113"; "M a0 f8f0 f8f0 !1113"; 936's default is '?'.
    assert_eq!(to_wide(&mut memory, 932, 0, b"A\x82"), Ok(vec![0x41, 0x30FB]));
    assert_eq!(to_wide(&mut memory, 932, 8, b"A\x82"), Err(1113));
    assert_eq!(to_wide(&mut memory, 932, 0, b"\x82AB"), Ok(vec![0x30FB, 0x42]));
    assert_eq!(to_wide(&mut memory, 932, 8, b"\x82AB"), Err(1113));
    assert_eq!(to_wide(&mut memory, 932, 0, b"\xa0\xb1"), Ok(vec![0xF8F0, 0xFF71]));
    assert_eq!(to_wide(&mut memory, 932, 8, b"\xa0"), Err(1113));
    assert_eq!(to_wide(&mut memory, 936, 0, b"\xd6 A"), Ok(vec![0x3F, 0x41]));
    // The other way: "W 3042 82a0 0 82a0 0", "W 00e9 65 0 3f 1" (a
    // best fit, not without WC_NO_BEST_FIT_CHARS), "W ac00 3f 1 3f 1".
    let mut to_bytes = |cp: u32, flags: u32, units: &[u16]| -> (Vec<u8>, u32) {
        write_wide(&mut memory, 0x3000, units, false);
        memory.write_bytes(0x5000, &[9, 9, 9, 9]).unwrap();
        let (count, _) = call(&mut memory, "WideCharToMultiByte", &[cp, flags, 0x3000, units.len() as u32, 0x4000, 32, 0, 0x5000]);
        (memory.read_bytes(0x4000, count as usize).unwrap(), memory.read_u32(0x5000).unwrap())
    };
    assert_eq!(to_bytes(932, 0, &[0x41, 0x3042, 0xFF71, 0x4E2D]), (b"A\x82\xa0\xb1\x92\x86".to_vec(), 0));
    assert_eq!(to_bytes(932, 0, &[0xE9, 0x3042]), (b"e\x82\xa0".to_vec(), 0));
    assert_eq!(to_bytes(932, WC_NO_BEST_FIT_CHARS, &[0xE9, 0x3042]), (b"?\x82\xa0".to_vec(), 1));
    assert_eq!(to_bytes(932, 0, &[0xAC00]), (b"?".to_vec(), 1));
    assert_eq!(to_bytes(949, 0, &[0xAC00, 0x41]), (b"\xb0\xa1A".to_vec(), 0));
    assert_eq!(to_bytes(936, 0, &[0x4E2D, 0xE9]), (b"\xd6\xd0\xa8\xa6".to_vec(), 0));
    assert_eq!(to_bytes(950, 0, &[0x4E2D]), (b"\xa4\xa4".to_vec(), 0));
    // WC_COMPOSITECHECK: か and the voiced mark are が ("F wc-ka-voiced
    // 932 200 : 82aa78 used=0").
    assert_eq!(to_bytes(932, WC_COMPOSITECHECK, &[0x304B, 0x3099, 0x78]), (b"\x82\xaax".to_vec(), 0));
    // GetCPInfo: "I 2 3f00 819fe0fc0000... 30fb", "I 2 3f00 81fe0000...".
    for (cp, info) in [(932u32, &[2u8, 0, 0, 0, b'?', 0, 0x81, 0x9F, 0xE0, 0xFC, 0, 0][..]), (936, &[2, 0, 0, 0, b'?', 0, 0x81, 0xFE, 0, 0, 0, 0]), (1252, &[1, 0, 0, 0, b'?', 0, 0, 0, 0, 0, 0, 0])] {
        assert_eq!(call(&mut memory, "GetCPInfo", &[cp, 0x6000]).0, 1);
        assert_eq!(memory.read_bytes(0x6000, 12).unwrap(), info, "{cp}");
    }
    for cp in [932, 936, 949, 950, 1250, 866] {
        assert_eq!(call(&mut memory, "IsValidCodePage", &[cp]).0, 1, "{cp}");
    }
    assert_eq!(call(&mut memory, "IsValidCodePage", &[933]).0, 0);
    for (cp, byte, lead) in [(932, 0x82, 1), (932, 0xA0, 0), (932, 0xE0, 1), (932, 0xFD, 0), (936, 0xFE, 1), (936, 0x80, 0), (1252, 0x82, 0), (0, 0x82, 0)] {
        assert_eq!(call(&mut memory, "IsDBCSLeadByteEx", &[cp, byte]).0, lead, "{cp} {byte:02x}");
    }
}

/// #707: a character the code page lacks is its best fit from
/// Microsoft's tables (bestfit1250/1251/1252.txt), as Windows gives
/// it: ą ż ł ć as a z l c and ∞ as 8 in 1252, ä é as a e in 1251
/// (Wine's test_string_conversion, run on Windows), the fullwidth
/// quotation mark as '"'; what has no best fit stays '?'.
#[test]
fn a_character_the_code_page_lacks_is_its_best_fit() {
    let fit = |code_page: u32, text: &str| wide_to_cp(code_page, &text.encode_utf16().collect::<Vec<_>>());
    assert_eq!(fit(1252, "Zażółć gęślą jaźń"), b"Zaz\xF3lc gesla jazn");
    assert_eq!(fit(1252, "∞ ＂x＂ 中"), b"8 \"x\" ?");
    assert_eq!(fit(1251, "äé р"), b"ae \xF0");
    assert_eq!(fit(1250, "Straße ¿"), b"Stra\xDFe ?");
    assert_eq!(fit(1252, "😀"), b"??", "each half of a surrogate pair");
    // The tables: by unit (binary search), only characters the code
    // page lacks.
    for code_page in [1250, 1251, 1252] {
        let table = best_fits(code_page);
        assert!(table.len() > 300, "{code_page}");
        assert!(table.windows(2).all(|pair| pair[0].0 < pair[1].0), "{code_page}: sorted");
        for &(unit, byte) in table {
            assert_eq!(cp_byte(code_page, unit), None, "{code_page}: U+{unit:04X} is the code page's own");
            assert_ne!(cp_unit(code_page, byte), unit);
        }
    }
    assert!(bestfit::COMPOSE.windows(2).all(|pair| (pair[0].0, pair[0].1) < (pair[1].0, pair[1].1)));
    assert_eq!(compose(u16::from(b'e'), 0x0301), Some(0x00E9));
    assert_eq!(compose(0x0438, 0x0306), Some(0x0439), "и and breve: й");
    assert_eq!(compose(u16::from(b'e'), u16::from(b'e')), None);
}

/// #707: WideCharToMultiByte's flags and default character, as
/// Microsoft documents them and Wine's tests (run on Windows) check.
#[test]
fn wide_char_to_multi_byte_takes_its_flags() {
    let convert = |code_page: u32, flags: u32, text: &str, default: Option<u8>| {
        wide_to_multibyte(code_page, flags, &text.encode_utf16().collect::<Vec<_>>(), default)
    };
    let got = |code_page: u32, flags: u32, text: &str| convert(code_page, flags, text, None).unwrap();
    // Best fit is no default character; WC_NO_BEST_FIT_CHARS makes it one.
    assert_eq!(got(1252, 0, "ą"), (b"a".to_vec(), false));
    assert_eq!(got(1252, WC_NO_BEST_FIT_CHARS, "ą"), (b"?".to_vec(), true));
    assert_eq!(got(1252, WC_NO_BEST_FIT_CHARS, "é€"), (b"\xE9\x80".to_vec(), false));
    assert_eq!(got(1252, 0, "Th\u{440}i"), (b"Th?i".to_vec(), true), "Russian р in 1252");
    assert_eq!(got(1251, 0, "\u{440}"), (b"\xF0".to_vec(), false));
    assert_eq!(got(1251, 0, "ä"), (b"a".to_vec(), false));
    assert_eq!(got(1252, 0, "?"), (b"?".to_vec(), false), "a '?' given is no default character");
    // A best fit to '?' (1250's ¿) is the default character.
    assert_eq!(got(1250, 0, "¿"), (b"?".to_vec(), true));
    assert_eq!(convert(1250, 0, "¿", Some(b'#')).unwrap(), (b"#".to_vec(), true));
    // lpDefaultChar.
    assert_eq!(convert(1252, 0, "a中b", Some(b'*')).unwrap(), (b"a*b".to_vec(), true));
    assert_eq!(convert(1252, WC_NO_BEST_FIT_CHARS, "ż", Some(b'_')).unwrap(), (b"_".to_vec(), true));
    // WC_COMPOSITECHECK: e and U+0301 as é; z and U+0307 as ż, 'z'
    // as its best fit.
    assert_eq!(got(1252, WC_COMPOSITECHECK, "e\u{301}"), (b"\xE9".to_vec(), false));
    assert_eq!(got(1252, 0, "e\u{301}"), (b"e\xB4".to_vec(), false), "U+0301's best fit (´), separately");
    assert_eq!(got(1252, WC_COMPOSITECHECK, "z\u{307}"), (b"z".to_vec(), false));
    assert_eq!(got(1250, WC_COMPOSITECHECK, "z\u{307}"), (b"\xBF".to_vec(), false));
    // Unknown flags.
    for flags in [0x100, 0x800, 1] {
        assert_eq!(convert(1252, flags, "a", None), Err(1004), "{flags:#x}");
        assert_eq!(convert(CP_UTF8, flags, "a", None), Err(1004), "{flags:#x}");
    }
    assert_eq!(got(CP_UTF8, 0, "ż€😀"), ("ż€😀".as_bytes().to_vec(), false));
    let lone = [u16::from(b'a'), 0xD800, u16::from(b'b')];
    assert_eq!(wide_to_multibyte(CP_UTF8, 0, &lone, None), Ok((b"a\xEF\xBF\xBDb".to_vec(), true)));
    assert_eq!(wide_to_multibyte(CP_UTF8, WC_ERR_INVALID_CHARS, &lone, None), Err(1113));
    assert_eq!(wide_to_multibyte(CP_UTF8, WC_ERR_INVALID_CHARS, &[0xD83D, 0xDE00], None), Ok(("😀".as_bytes().to_vec(), false)));
}

/// #823: WideCharToMultiByte's flags as WCTOMB.EXE measured them on
/// Windows Server 2025 (10.0.26100.34034, windows-oracle runs
/// 50305170450, 50307884638 and 50309333321; the four lines of the
/// first the same on Server 2022 20348, run 50303745427). Each case
/// is a line the program printed there: the bytes and
/// lpUsedDefaultChar, lpDefaultChar '#'.
#[test]
fn wide_char_to_multi_byte_composes_and_takes_flags_as_windows_does() {
    const CC: u32 = WC_COMPOSITECHECK;
    const NBF: u32 = WC_NO_BEST_FIT_CHARS;
    let convert = |code_page: u32, flags: u32, units: &[u16]| wide_to_multibyte(code_page, flags, units, Some(b'#'));
    let x = u16::from(b'x');
    // (name there, code page, the text, then for no flag more,
    // WC_SEPCHARS, WC_DISCARDNS and WC_DEFAULTCHAR: the result
    // without best fits and with them.)
    type Row = [(&'static [u8], bool); 4];
    let cases: [(&str, u32, &[u16], Row, Row); 11] = [
        // é: Windows-1252's own, whatever the flags.
        ("cc-eacute", 1252, &[0x65, 0x301, x], [(b"\xE9x", false); 4], [(b"\xE9x", false); 4]),
        // ż: composed, then 'z' by best fit or the default character;
        // WC_SEPCHARS and WC_DISCARDNS do not take it apart again.
        ("cc-zdot", 1252, &[0x7A, 0x307, x], [(b"#x", true); 4], [(b"zx", false); 4]),
        ("cc-zdot-437", 437, &[0x7A, 0x307, x], [(b"#x", true); 4], [(b"zx", false); 4]),
        // й: no best fit in 1252 either; 1251's own.
        ("cc-ibreve", 1252, &[0x438, 0x306, x], [(b"#x", true); 4], [(b"#x", true); 4]),
        ("cc-ibreve-1251", 1251, &[0x438, 0x306, x], [(b"\xE9x", false); 4], [(b"\xE9x", false); 4]),
        // q and an acute, which Unicode does not compose: the mark on
        // its own (´ by best fit), dropped, or one default character
        // for the two.
        (
            "cc-qacute",
            1252,
            &[0x71, 0x301, x],
            [(b"q#x", true), (b"q#x", true), (b"qx", false), (b"#x", true)],
            [(b"q\xB4x", false), (b"q\xB4x", false), (b"qx", false), (b"#x", true)],
        ),
        // e, an acute and a circumflex: é, the second mark left over.
        (
            "cc-two",
            1252,
            &[0x65, 0x301, 0x302, x],
            [(b"\xE9#x", true), (b"\xE9#x", true), (b"\xE9x", false), (b"#x", true)],
            [(b"\xE9^x", false), (b"\xE9^x", false), (b"\xE9x", false), (b"#x", true)],
        ),
        // a, a circumflex and an acute: â and the acute, though
        // Unicode has ấ for the three.
        (
            "cc-atwo",
            1252,
            &[0x61, 0x302, 0x301, x],
            [(b"\xE2#x", true), (b"\xE2#x", true), (b"\xE2x", false), (b"#x", true)],
            [(b"\xE2\xB4x", false), (b"\xE2\xB4x", false), (b"\xE2x", false), (b"#x", true)],
        ),
        // A mark with no letter, and two of them.
        (
            "cc-lone",
            1252,
            &[0x301, x],
            [(b"#x", true), (b"#x", true), (b"x", false), (b"#x", true)],
            [(b"\xB4x", false), (b"\xB4x", false), (b"x", false), (b"#x", true)],
        ),
        (
            "cc-twolone",
            1252,
            &[0x301, 0x302, x],
            [(b"##x", true), (b"##x", true), (b"x", false), (b"#x", true)],
            [(b"\xB4^x", false), (b"\xB4^x", false), (b"x", false), (b"#x", true)],
        ),
        // A digit and two acutes.
        (
            "cc-digit",
            1252,
            &[0x31, 0x301, 0x301, x],
            [(b"1##x", true), (b"1##x", true), (b"1x", false), (b"#x", true)],
            [(b"1\xB4\xB4x", false), (b"1\xB4\xB4x", false), (b"1x", false), (b"#x", true)],
        ),
    ];
    for (name, code_page, text, exact, fit) in cases {
        for (index, mode) in [0, WC_SEPCHARS, WC_DISCARDNS, WC_DEFAULTCHAR].into_iter().enumerate() {
            let (bytes, used) = exact[index];
            assert_eq!(convert(code_page, CC | NBF | mode, text), Ok((bytes.to_vec(), used)), "{name}-nobestfit, mode {mode:#x}");
            let (bytes, used) = fit[index];
            assert_eq!(convert(code_page, CC | mode, text), Ok((bytes.to_vec(), used)), "{name}, mode {mode:#x}");
        }
    }
    // 1252-composite-sepchars and -discardns (#823's first lines, '?'
    // the default character there), 1252-sep-discard.
    let z_dot = [0x7A, 0x307, x];
    assert_eq!(wide_to_multibyte(1252, CC | NBF | WC_SEPCHARS, &z_dot, None), Ok((b"?x".to_vec(), true)));
    assert_eq!(wide_to_multibyte(1252, CC | NBF | WC_DISCARDNS, &z_dot, None), Ok((b"?x".to_vec(), true)));
    assert_eq!(convert(1252, CC | WC_SEPCHARS | WC_DISCARDNS, &z_dot), Ok((b"zx".to_vec(), false)));
    // 1252-sepchars-alone, -discardns-alone, -defaultchar-alone: the
    // three need WC_COMPOSITECHECK (ERROR_INVALID_FLAGS).
    for flags in [WC_SEPCHARS, WC_DISCARDNS, WC_DEFAULTCHAR, WC_SEPCHARS | NBF] {
        assert_eq!(convert(1252, flags, &z_dot), Err(1004), "{flags:#x}");
    }
    // 1252-errinvalid, 437-, 1250-, acp-, oemcp-errinvalid,
    // 1252-errinvalid-nobestfit: WC_ERR_INVALID_CHARS is UTF-8's.
    for code_page in [1252, 437, 1250, 0, 1] {
        assert_eq!(convert(code_page, WC_ERR_INVALID_CHARS, &z_dot), Err(1004), "{code_page}");
    }
    assert_eq!(convert(1252, WC_ERR_INVALID_CHARS | NBF, &z_dot), Err(1004));
    // UTF-8 takes them all and composes nothing (utf8-nobestfit,
    // utf8-composite, -sepchars, -discardns, -defaultchar,
    // -composite-discardns, -errinvalid): e and U+0301 stay two.
    let e_acute = [0x65, 0x301];
    for flags in [0, NBF, CC, WC_SEPCHARS, WC_DISCARDNS, WC_DEFAULTCHAR, CC | WC_DISCARDNS, WC_ERR_INVALID_CHARS] {
        assert_eq!(wide_to_multibyte(CP_UTF8, flags, &e_acute, None), Ok((b"e\xCC\x81".to_vec(), false)), "{flags:#x}");
    }
    // utf8-badflag; utf8-nobestfit-lone (U+FFFD), -lone-err
    // (ERROR_NO_UNICODE_TRANSLATION); utf8-default: "used", '#' not.
    assert_eq!(wide_to_multibyte(CP_UTF8, 0x100, &e_acute, None), Err(1004));
    let lone = [u16::from(b'a'), 0xD800, u16::from(b'b')];
    assert_eq!(wide_to_multibyte(CP_UTF8, NBF, &lone, None), Ok((b"a\xEF\xBF\xBDb".to_vec(), true)));
    assert_eq!(wide_to_multibyte(CP_UTF8, NBF | WC_ERR_INVALID_CHARS, &lone, None), Err(1113));
    assert_eq!(convert(CP_UTF8, 0, &lone), Ok((b"a\xEF\xBF\xBDb".to_vec(), true)));
}

/// #707: WideCharToMultiByte through KERNEL32: lpUsedDefaultChar
/// written, lpDefaultChar read, too small a buffer
/// ERROR_INSUFFICIENT_BUFFER (what fits written, 0 returned), the
/// parameter errors.
#[test]
fn wide_char_to_multi_byte_reports_the_default_character() {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let call = |memory: &mut crate::win32::nt6::testing::Sparse, args: &[u32]| {
        ctx.shared.borrow_mut().last_error = 0;
        crate::win32::dispatch_with_memory(&ctx, memory, "KERNEL32.dll", &ImportName::ByName("WideCharToMultiByte".into()), args, 0).expect("WideCharToMultiByte").value
    };
    let error = || ctx.shared.borrow().last_error;
    write_wide(&mut memory, 0x1000, &"Thр ż".encode_utf16().collect::<Vec<_>>(), true);
    memory.write_bytes(0x3000, b"*").unwrap();
    // (code page, flags, source, units, destination, bytes, default, used)
    memory.write_u32(0x3100, 7).unwrap();
    assert_eq!(call(&mut memory, &[1252, 0, 0x1000, u32::MAX, 0x2000, 16, 0, 0x3100]), 6);
    assert_eq!(memory.read_bytes(0x2000, 6).unwrap(), b"Th? z\0");
    assert_eq!(memory.read_u32(0x3100), Some(1));
    assert_eq!(call(&mut memory, &[1252, WC_NO_BEST_FIT_CHARS, 0x1000, u32::MAX, 0x2000, 16, 0x3000, 0x3100]), 6);
    assert_eq!(memory.read_bytes(0x2000, 6).unwrap(), b"Th* *\0");
    // Only the best fit: no default character used.
    assert_eq!(call(&mut memory, &[1252, 0, 0x1000 + 8, u32::MAX, 0x2000, 16, 0, 0x3100]), 2);
    assert_eq!(memory.read_u32(0x3100), Some(0));
    // The size only.
    assert_eq!(call(&mut memory, &[1252, 0, 0x1000, u32::MAX, 0, 0, 0, 0]), 6);
    // Too small: what fits, 0 and ERROR_INSUFFICIENT_BUFFER.
    memory.write_bytes(0x2000, b"xxxxxx").unwrap();
    assert_eq!(call(&mut memory, &[1252, 0, 0x1000, u32::MAX, 0x2000, 2, 0, 0]), 0);
    assert_eq!(error(), 122);
    assert_eq!(memory.read_bytes(0x2000, 3).unwrap(), b"Thx");
    // UTF-8 cut between characters, not inside one.
    memory.write_bytes(0x2000, b"xxxxxx").unwrap();
    assert_eq!(call(&mut memory, &[CP_UTF8, 0, 0x1000, u32::MAX, 0x2000, 3, 0, 0]), 0);
    assert_eq!(error(), 122);
    assert_eq!(memory.read_bytes(0x2000, 4).unwrap(), b"Thxx");
    // A destination's size without one, or below 0.
    assert_eq!(call(&mut memory, &[1252, 0, 0x1000, u32::MAX, 0, 16, 0, 0]), 0);
    assert_eq!(error(), 87);
    assert_eq!(call(&mut memory, &[1252, 0, 0x1000, u32::MAX, 0x2000, u32::MAX, 0, 0]), 0);
    assert_eq!(error(), 87);
    // Bad flags.
    assert_eq!(call(&mut memory, &[1252, 0x100, 0x1000, u32::MAX, 0x2000, 16, 0, 0]), 0);
    assert_eq!(error(), 1004);
    // (WC_NO_BEST_FIT_CHARS is one UTF-8 takes, #823; a flag there
    // is not, and WC_ERR_INVALID_CHARS in a code page, leave
    // lpUsedDefaultChar as it was.)
    assert_eq!(call(&mut memory, &[CP_UTF8, WC_NO_BEST_FIT_CHARS, 0x1000, u32::MAX, 0x2000, 16, 0, 0]), 8);
    assert_eq!(call(&mut memory, &[CP_UTF8, 0x100, 0x1000, u32::MAX, 0x2000, 16, 0, 0]), 0);
    assert_eq!(error(), 1004);
    memory.write_u32(0x3100, 7).unwrap();
    assert_eq!(call(&mut memory, &[1252, WC_ERR_INVALID_CHARS, 0x1000, u32::MAX, 0x2000, 16, 0, 0x3100]), 0);
    assert_eq!((error(), memory.read_u32(0x3100)), (1004, Some(7)));
    // UTF-8 takes lpDefaultChar and lpUsedDefaultChar (Windows 10
    // 1709 and later).
    assert_eq!(call(&mut memory, &[CP_UTF8, 0, 0x1000, u32::MAX, 0x2000, 16, 0x3000, 0x3100]), 8);
    assert_eq!(memory.read_u32(0x3100), Some(0));
}
