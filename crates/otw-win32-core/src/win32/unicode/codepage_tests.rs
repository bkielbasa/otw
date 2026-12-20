//! Tests of the code pages: Windows-1252, the input languages' and the OEM ones.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

#[test]
fn text_converts_through_windows_1252() {
    assert_eq!(wide_to_ansi(&"Grüße €".encode_utf16().collect::<Vec<_>>()), b"Gr\xfc\xdfe \x80");
    assert_eq!(ansi_to_wide(b"A\xe9"), vec![0x41, 0xE9]);
    // The ellipsis of NSIS's "Browse…" is Windows-1252's 0x85 (#695).
    let browse: Vec<u16> = "Browse\u{2026}".encode_utf16().collect();
    assert_eq!(wide_to_ansi(&browse), b"Browse\x85");
    assert_eq!(ansi_to_wide(&wide_to_ansi(&browse)), browse);
    assert_eq!(logfont_a_to_w(&logfont_w_to_a(&{
        let mut font = vec![0u8; 92];
        font[28] = b'T';
        font
    }))[28..30], [b'T', 0]);
}

/// #695: programs get Windows-1252 whole: every byte of 0x80-0x9F is
/// its character (the five it leaves undefined as the controls of the
/// same number, as MultiByteToWideChar gives them) and back, through
/// every conversion a program meets: `ansi_byte`, `cp_to_wide`,
/// `char_unit`, a WM_CHAR to an ANSI procedure (`ansi_char`) and the
/// text OTW holds (`wide_to_ansi`/`ansi_to_wide`).
#[test]
fn programs_get_windows_1252_whole() {
    let windows: [u16; 32] = [
        0x20AC, 0x0081, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x008D, 0x017D, 0x008F,
        0x0090, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x009D, 0x017E, 0x0178,
    ];
    for (index, &unit) in windows.iter().enumerate() {
        let byte = 0x80 + index as u8;
        assert_eq!(cp_unit(ACP, byte), unit, "{byte:#x}");
        assert_eq!(ansi_to_wide(&[byte]), [unit], "{byte:#x}");
        assert_eq!(char_unit(u32::from(byte)), unit, "{byte:#x}");
        assert_eq!(cp_byte(ACP, unit), Some(byte), "U+{unit:04X}");
        assert_eq!(ansi_byte(unit), byte, "U+{unit:04X}");
        assert_eq!(wide_to_ansi(&[unit]), [byte], "U+{unit:04X}");
        assert_eq!(ansi_char(u32::from(unit)), u32::from(byte), "U+{unit:04X}");
        assert_eq!(ansi_char(u32::from(byte)), u32::from(byte), "a byte stays");
    }
    assert_eq!(wide_to_cp(ACP, &"€ Šlep ‚quoted‘".encode_utf16().collect::<Vec<_>>()), b"\x80 \x8Alep \x82quoted\x91");
    // OTW's symbols are no program's: '?' or their best fit to one
    // (＋ as '+', #707), a control byte in the text OTW holds, which
    // comes back as the symbol.
    for (unit, byte) in SYMBOLS {
        assert!(SYMBOL_BYTES.contains(&byte) && byte < 0x20);
        assert_eq!(cp_byte(ACP, unit), None);
        let given = cp_fit_byte(ACP, unit).unwrap_or(b'?');
        assert!(given >= 0x20, "U+{unit:04X}");
        assert_eq!(ansi_char(u32::from(unit)), u32::from(given));
        assert_eq!(wide_to_cp(ACP, &[unit]), [given]);
        assert_eq!(wide_to_ansi(&[unit]), [byte]);
        assert_eq!(ansi_to_wide(&[byte]), [unit]);
        assert_eq!(cp_to_wide(ACP, &[byte]), [u16::from(byte)], "a program's control byte is itself");
    }
    assert_eq!(string_to_ansi("▼ ▲"), [0x0E, b' ', 0x0F]);
    assert_eq!(ansi_to_string(&string_to_ansi("Files ▼ ✕")), "Files ▼ ✕");
    // What a program is given (GetCommandLineA, the A file and
    // registry functions): best fits, '?' for the rest (#707).
    assert_eq!(string_to_cp("Zażółć 漢"), b"Zaz\xF3lc ?");
    assert_eq!(string_to_ansi("Zażółć 漢"), b"Za?\xF3?? ?", "the text OTW holds keeps '?'");
    // Text a file or structure keeps in the code page only when the
    // code page says all of it (#777): a symbol of OTW's is not said.
    assert_eq!(string_to_cp_exact("Café € naïve").as_deref(), Some(&b"Caf\xE9 \x80 na\xEFve"[..]));
    assert_eq!(string_to_cp_exact("Żółw"), None, "a best fit is not the text");
    assert_eq!(string_to_cp_exact("Files ▼"), None, "OTW's symbols are no program's");
    // A W caller's symbol says more than its ANSI form: the UTF-16
    // text goes along (`wide_arg`).
    assert!(says_more(&wide_to_ansi(&[0x25BC]), &[0x25BC]));
    assert!(!says_more(b"\x80", &[0x20AC]));
}

/// #696: Windows-1250 and 1251 as Windows has them, the code page of a
/// language and its character set (WM_INPUTLANGCHANGE's wParam).
#[test]
fn code_pages_of_input_languages() {
    let polish: Vec<u16> = "ążźęóńćłĄŻŹĘÓŃĆŁśŚ€".encode_utf16().collect();
    let bytes = wide_to_cp(1250, &polish);
    assert_eq!(bytes, b"\xB9\xBF\x9F\xEA\xF3\xF1\xE6\xB3\xA5\xAF\x8F\xCA\xD3\xD1\xC6\xA3\x9C\x8C\x80");
    assert_eq!(cp_to_wide(1250, &bytes), polish);
    let russian: Vec<u16> = "Привет, мир ё Ё №".encode_utf16().collect();
    let bytes = wide_to_cp(1251, &russian);
    assert_eq!(&bytes[..6], b"\xCF\xF0\xE8\xE2\xE5\xF2");
    assert_eq!(cp_to_wide(1251, &bytes), russian);
    assert_eq!(wide_to_cp(1252, &polish[..2]), b"az", "1252 has no ą, ż: their best fits (#707)");
    for code_page in [1250, 1251, 1252] {
        for byte in 0..=255u8 {
            assert_eq!(cp_byte(code_page, cp_unit(code_page, byte)), Some(byte), "{code_page}: {byte:#x}");
        }
        assert_eq!(code_page_of_charset(charset_of_code_page(code_page)), code_page);
    }
    assert_eq!(code_page_of_language(0x0415), 1250, "Polish");
    assert_eq!(code_page_of_language(0x0405), 1250, "Czech");
    assert_eq!(code_page_of_language(0x0419), 1251, "Russian");
    assert_eq!(code_page_of_language(0x0422), 1251, "Ukrainian");
    assert_eq!(code_page_of_language(0x0409), 1252);
    assert_eq!(code_page_of_language(0x0407), 1252, "German");
    assert_eq!((charset_of_code_page(1250), charset_of_code_page(1251), charset_of_code_page(1252)), (238, 204, 0));
    assert_eq!(named_code_page(0), ACP);
    assert_eq!(named_code_page(1250), 1250);
    assert_eq!(named_code_page(3), ACP, "CP_THREAD_ACP");
    assert_eq!(named_code_page(1361), ACP, "a code page OTW lacks");
}

/// #915: code page 1253 (Greek), as Windows Server 2025 converts it
/// (oemfit.py's cp1253.txt, windows-oracle run 50482772179, of which
/// dbcs_tables.rs's CP1253 and BEST_FIT_1253 are made): "M b3 00b3",
/// "M 80 20ac", "M e6 03b6", "M aa f8f9 f8f9 !1113".
#[test]
fn code_page_1253_as_windows_measured() {
    assert_eq!(named_code_page(1253), 1253);
    assert_eq!(cp_to_wide(1253, b"\xB3\x80\xE6A\xC1\xAA"), [0xB3, 0x20AC, 0x3B6, 0x41, 0x391, 0xF8F9]);
    for byte in 0..=255u8 {
        assert_eq!(cp_byte(1253, cp_unit(1253, byte)), Some(byte), "{byte:#x}");
        assert_eq!(cp_refuses(1253, byte), matches!(byte, 0xAA | 0xD2 | 0xFF), "{byte:#x}");
    }
    assert!(!cp_refuses(1252, 0xAA));
    // "W 03b6 e6 0 e6 0", "W 00e9 65 0 3f 1" (a best fit), "W 0416 3f 1
    // 3f 1" (none).
    let wide = |text: &str| text.encode_utf16().collect::<Vec<_>>();
    assert_eq!(wide_to_multibyte(1253, 0, &wide("ζ€Aé"), None), Ok((b"\xE6\x80Ae".to_vec(), false)));
    assert_eq!(wide_to_multibyte(1253, WC_NO_BEST_FIT_CHARS, &wide("é"), None), Ok((b"?".to_vec(), true)));
    assert_eq!(wide_to_multibyte(1253, 0, &wide("Ж"), None), Ok((b"?".to_vec(), true)));
    // Through the API, MB_ERR_INVALID_CHARS too.
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let mut call = |bytes: &[u8], flags: u32| {
        memory.write_bytes(0x1000, bytes).unwrap();
        let got = crate::win32::dispatch_with_memory(&ctx, &mut memory, "KERNEL32.dll", &ImportName::ByName("MultiByteToWideChar".into()), &[1253, flags, 0x1000, bytes.len() as u32, 0x2000, 8], 0).unwrap().value;
        (got, ctx.shared.borrow().last_error, memory.read_bytes(0x2000, 2).unwrap())
    };
    assert_eq!(call(b"\xE6", 8).0, 1);
    assert_eq!(call(b"\xE6", 8).2, [0xB6, 0x03]);
    assert_eq!(call(b"\xAA", 0).2, [0xF9, 0xF8]);
    let refused = call(b"A\xAA", 8);
    assert_eq!((refused.0, refused.1), (0, 1113));
}

/// #787: CP_OEMCP is 437 and the OEM code pages convert with their own
/// tables, not Windows-1252's; what they lack is its best fit as
/// measured on Windows (#781), else the default character.
#[test]
fn oem_code_pages() {
    assert_eq!(named_code_page(1), OEMCP);
    assert_eq!(OEMCP, 437);
    for code_page in [437, 850, 852, 866] {
        assert_eq!(named_code_page(code_page), code_page);
        for byte in 0..=255u8 {
            assert_eq!(cp_byte(code_page, cp_unit(code_page, byte)), Some(byte), "{code_page}: {byte:#x}");
        }
    }
    // MultiByteToWideChar(CP_OEMCP, "\x82") is é, not 1252's ‚.
    assert_eq!(cp_to_wide(named_code_page(1), b"\x82"), [0x00E9]);
    // Box drawing: ╔═╗ │ ░ █.
    assert_eq!(cp_to_wide(437, b"\xC9\xCD\xBB\xB3\xB0\xDB"), [0x2554, 0x2550, 0x2557, 0x2502, 0x2591, 0x2588]);
    assert_eq!(cp_to_wide(850, b"\x9D\xB5"), [0x00D8, 0x00C1], "850: Ø Á where 437 has ¥ ╡");
    assert_eq!(cp_to_wide(437, b"\x9D\xB5"), [0x00A5, 0x2561]);
    assert_eq!(cp_to_wide(852, b"\xA5\x88\xBE"), [0x0105, 0x0142, 0x017C], "852: ą ł ż");
    assert_eq!(cp_to_wide(866, b"\x8F\xE0\xA8"), [0x041F, 0x0440, 0x0438], "866: При");
    // WideCharToMultiByte back.
    let wide = |text: &str| text.encode_utf16().collect::<Vec<_>>();
    assert_eq!(wide_to_multibyte(850, 0, &wide("Ø"), None), Ok((vec![0x9D], false)));
    assert_eq!(wide_to_multibyte(named_code_page(1), 0, &wide("é╔═╗"), None), Ok((b"\x82\xC9\xCD\xBB".to_vec(), false)));
    assert_eq!(wide_to_multibyte(852, 0, &wide("Żółw"), None), Ok((b"\xBD\xA2\x88w".to_vec(), false)));
    // A character the code page lacks: its best fit (#781), else the
    // default character, "used" (€ is in none of them).
    assert_eq!(wide_to_multibyte(437, 0, &wide("ż€"), None), Ok((b"z?".to_vec(), true)));
    assert_eq!(wide_to_multibyte(437, 0, &wide("ż"), Some(b'#')), Ok((b"z".to_vec(), false)));
    assert_eq!(wide_to_multibyte(437, WC_NO_BEST_FIT_CHARS, &wide("ż"), Some(b'#')), Ok((b"#".to_vec(), true)));
    assert_eq!(wide_to_multibyte(437, 0, &wide("中"), Some(b'#')), Ok((b"#".to_vec(), true)));
    // CharToOem and OemToChar.
    assert_eq!(ansi_to_oem(b"caf\xE9 \x80"), b"caf\x82 _");
    assert_eq!(oem_to_ansi(b"caf\x82"), b"caf\xE9");
    // The OEM code page of a language (LOCALE_IDEFAULTCODEPAGE).
    assert_eq!(oem_code_page_of_language(0x0409), 437);
    assert_eq!(oem_code_page_of_language(0x0809), 850, "English (United Kingdom)");
    assert_eq!(oem_code_page_of_language(0x0407), 850, "German");
    assert_eq!(oem_code_page_of_language(0x0415), 852, "Polish");
    assert_eq!(oem_code_page_of_language(0x0419), 866, "Russian");
}

/// #826: OemToCharW and MultiByteToWideChar with MB_USEGLYPHCHARS give
/// an OEM code page's bytes 0x01-0x1F and 0x7F as the characters they
/// are drawn as; OemToCharA keeps them but three. As measured on
/// Windows Server 2025 (10.0.26100.34034, windows-oracle run
/// 50305170450: oemfit.py's cp437/850/852/866.txt M lines and
/// chartooem.txt C lines; the same on Server 2022 20348, run
/// 50303745427).
#[test]
fn oem_control_bytes_are_their_glyph_characters_as_windows_gives_them() {
    // OemToCharW: ☺ ☻ ♥ ♦ ♣ ♠ • ... ▼ and ⌂.
    assert_eq!(oem_to_wide(b"\x01\x02\x03\x04\x05\x06\x07"), [0x263A, 0x263B, 0x2665, 0x2666, 0x2663, 0x2660, 0x2022]);
    assert_eq!(oem_to_wide(b"\x0F\x14\x15\x1E\x1F\x7F"), [0x263C, 0x00B6, 0x00A7, 0x25B2, 0x25BC, 0x2302]);
    // Every other byte as the code page's: space, ~, Ç, é, ╔, 0xFF.
    assert_eq!(oem_to_wide(b" ~\x80\x82\xC9\xFF"), [0x20, 0x7E, 0x00C7, 0x00E9, 0x2554, 0x00A0]);
    let all: Vec<u8> = (1..=0xFF).collect();
    let wide = oem_to_wide(&all);
    for (&byte, &unit) in all.iter().zip(&wide) {
        let glyph = matches!(byte, 0x01..=0x1F | 0x7F);
        assert_eq!(unit != cp_unit(437, byte), glyph, "byte {byte:#04x}");
        // (No glyph is a control character or another byte's own.)
        assert!(!glyph || unit >= 0xA7, "byte {byte:#04x}");
    }
    // MB_USEGLYPHCHARS: the same glyphs in each OEM code page, none
    // in an ANSI one.
    for code_page in [437, 850, 852, 866] {
        assert_eq!(cp_glyph_unit(code_page, 0x01), 0x263A, "{code_page}");
        assert_eq!(cp_glyph_unit(code_page, 0x1B), 0x2190, "{code_page}");
        assert_eq!(cp_glyph_unit(code_page, 0x7F), 0x2302, "{code_page}");
        assert_eq!(cp_glyph_unit(code_page, 0x00), 0, "{code_page}");
        assert_eq!(cp_glyph_unit(code_page, 0x80), cp_unit(code_page, 0x80), "{code_page}");
    }
    // OemToCharA: 0x0F (☼) as ¤, 0x14 as ¶, 0x15 as §; the other
    // control bytes and 0x7F stay, 0x07 too though 1252 has •.
    assert_eq!(oem_to_ansi(b"\x0F\x14\x15"), b"\xA4\xB6\xA7");
    assert_eq!(oem_to_ansi(b"\x01\x07\x0E\x10\x13\x16\x1F\x7F"), b"\x01\x07\x0E\x10\x13\x16\x1F\x7F");
    for byte in (1..=0x7Fu8).filter(|b| !matches!(b, 0x0F | 0x14 | 0x15)) {
        assert_eq!(oem_to_ansi(&[byte]), [byte], "byte {byte:#04x}");
    }
    // The upper half through UTF-16, with best fits: é, ╔ as '+', ¥.
    assert_eq!(oem_to_ansi(b"caf\x82\xC9\x9D"), b"caf\xE9+\xA5");
}

/// #781: the OEM code pages' best fits, as WideCharToMultiByte gave them
/// on Windows Server 2022 (oem_bestfit.rs, scripts/gen-oem-bestfit.py).
#[test]
fn oem_code_pages_best_fit_as_windows_does() {
    let wide = |text: &str| text.encode_utf16().collect::<Vec<_>>();
    let fit = |code_page, text: &str| wide_to_multibyte(code_page, 0, &wide(text), None);
    // Polish letters: ż ł ć as z l c, Ż ó in 437/850 (ó is its own).
    assert_eq!(fit(437, "Żółw"), Ok((b"Z\xA2lw".to_vec(), false)));
    assert_eq!(fit(850, "zażółć"), Ok((b"zaz\xA2lc".to_vec(), false)));
    assert_eq!(fit(866, "zażółć"), Ok((b"zazolc".to_vec(), false)), "866 has no ó either");
    assert_eq!(fit(852, "zażółć"), Ok((b"za\xBE\xA2\x88\x86".to_vec(), false)), "852's own");
    // Not only letters: ☺ as the byte its glyph is drawn for, ' — ＂ ©.
    assert_eq!(fit(437, "☺\u{2018}\u{2014}＂©"), Ok((b"\x01`-\"c".to_vec(), false)));
    assert_eq!(fit(850, "\u{2018}©"), Ok((b"'\xB8".to_vec(), false)), "850 has ©");
    // Each code page its own: ∞ is 437's 0xEC, '8' in 850, none in 852.
    assert_eq!(fit(437, "∞"), Ok((vec![0xEC], false)));
    assert_eq!(fit(850, "∞"), Ok((b"8".to_vec(), false)));
    assert_eq!(fit(852, "∞"), Ok((b"?".to_vec(), true)));
    // ä is 866's 'a'; ¾ is 437's '_'; ¿ has none in 852.
    assert_eq!(fit(866, "ä"), Ok((b"a".to_vec(), false)));
    assert_eq!(fit(437, "¾"), Ok((b"_".to_vec(), false)));
    assert_eq!(fit(852, "¿"), Ok((b"?".to_vec(), true)));
    // No best fit with WC_NO_BEST_FIT_CHARS: the default character.
    assert_eq!(wide_to_multibyte(437, WC_NO_BEST_FIT_CHARS, &wide("Żółw"), None), Ok((b"?\xA2?w".to_vec(), true)));
    // CP_OEMCP is 437's.
    assert_eq!(wide_to_multibyte(1, 0, &wide("ż"), None), Ok((b"z".to_vec(), false)));
    // CharToOem best-fits the same, but what has none is '_' (€, the
    // five bytes 1252 leaves undefined, 中), as Windows gives it; a
    // '?' given stays '?'.
    assert_eq!(wide_to_oem(&wide("Żółw ¾ ☺ € 中 ?")), b"Z\xA2lw _ \x01 _ _ ?");
    assert_eq!(ansi_to_oem(b"\x80\x81\x8D\x8F\x90\x9D\x9A\xBE\xA9"), b"______s_c", "€, undefined, š ¾ ©");
    // The tables: by unit, only characters the code page lacks, never
    // to '?' (that is the default character, "used").
    for (code_page, len) in [(437, 483), (850, 479), (852, 439), (866, 384)] {
        let table = best_fits(code_page);
        assert_eq!(table.len(), len, "{code_page}");
        assert!(table.windows(2).all(|pair| pair[0].0 < pair[1].0), "{code_page}: sorted");
        for &(unit, byte) in table {
            assert_eq!(cp_byte(code_page, unit), None, "{code_page}: U+{unit:04X} is the code page's own");
            assert_ne!(cp_unit(code_page, byte), unit);
            assert_ne!(byte, b'?', "{code_page}: U+{unit:04X}");
        }
    }
}

/// #696: a character typed under the Polish layout reaches an ANSI
/// program in Windows-1250, as Windows (and Wine's
/// `map_wparam_WtoA`/`get_input_codepage`) converts it by the
/// thread's keyboard layout: GetMessageA gives ą as 0xB9 and ż as
/// 0xBF, an ANSI procedure gets them so, GetMessageW gives UTF-16; a
/// Unicode procedure gets the euro an ANSI program typed in 1250 as
/// U+20AC. Under a Western layout, Windows-1252 as before. GetACP
/// stays 1252.
#[test]
fn a_typed_character_is_in_the_input_languages_code_page() {
    const ANSI: u32 = 0x40_1000;
    const WIDE: u32 = 0x40_2000;
    const WM_CHAR: u32 = 0x0102;
    const MSG: u32 = 0x2_0000;
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x10, wndproc: ANSI, ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x14, wndproc: WIDE, ..Default::default() });
    }
    mark_unicode(&ctx, WIDE);
    let mut memory = crate::win32::nt6::testing::Calls::new(crate::win32::nt6::testing::Sparse::new(4));
    let api = |memory: &mut crate::win32::nt6::testing::Calls, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(&ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).expect(name).value
    };
    let fetch = |memory: &mut crate::win32::nt6::testing::Calls, wparam: u32, how: &str| {
        ctx.shared.borrow_mut().gui.posted.push_back(crate::win32::GuestMessage { hwnd: 0x10, message: WM_CHAR, wparam, lparam: 1 });
        assert_eq!(api(memory, how, &[MSG, 0, 0, 0]), 1);
        crate::win32::x64::View::new(memory, &crate::win32::x64::MSG, MSG).get32(memory, 2)
    };
    let sent = |memory: &mut crate::win32::nt6::testing::Calls, hwnd: u32, wparam: u32| {
        memory.calls.clear();
        crate::win32::user::send(&ctx, memory, hwnd, WM_CHAR, wparam, 1);
        memory.calls.pop().expect("the procedure is called").1[2] as u32
    };
    let polish = crate::win32::kbdlayout::POLISH.hkl();
    ctx.shared.borrow_mut().gui.keyboard_layout = polish;
    assert_eq!(input_code_page(&ctx), 1250);
    for (c, byte) in [('ą', 0xB9), ('ż', 0xBF), ('ź', 0x9F), ('ł', 0xB3), ('ó', 0xF3), ('Ś', 0x8C), ('€', 0x80)] {
        assert_eq!(fetch(&mut memory, c as u32, "GetMessageA"), byte, "{c}");
        assert_eq!(fetch(&mut memory, c as u32, "GetMessageW"), c as u32, "{c}");
        assert_eq!(sent(&mut memory, 0x10, c as u32), byte, "{c} to an ANSI procedure");
    }
    assert_eq!(fetch(&mut memory, 'ğ' as u32, "GetMessageA"), u32::from(b'g'), "none in 1250: its best fit (#707)");
    assert_eq!(fetch(&mut memory, '中' as u32, "GetMessageA"), u32::from(b'?'), "no best fit either");
    assert_eq!(sent(&mut memory, 0x14, 0x80), 0x20AC, "1250's euro to a Unicode procedure");
    assert_eq!(sent(&mut memory, 0x14, 0x8C), 0x015A, "1250's Ś");
    let acp = crate::win32::dispatch_with_memory(&ctx, &mut memory, "KERNEL32.dll", &ImportName::ByName("GetACP".into()), &[], 0).unwrap().value;
    assert_eq!(acp, 1252, "the system's, whatever the layout");
    // Russian: 1251.
    ctx.shared.borrow_mut().gui.keyboard_layout = 0x0419_0419;
    assert_eq!(input_code_page(&ctx), 1251);
    assert_eq!(fetch(&mut memory, 'ж' as u32, "GetMessageA"), 0xE6);
    // Back to a Western layout: 1252, ą as its best fit 'a' (#707).
    ctx.shared.borrow_mut().gui.keyboard_layout = crate::win32::kbdlayout::GERMAN.hkl();
    assert_eq!(fetch(&mut memory, 'ą' as u32, "GetMessageA"), u32::from(b'a'));
    assert_eq!(sent(&mut memory, 0x10, 'ż' as u32), u32::from(b'z'), "to an ANSI procedure");
    assert_eq!(fetch(&mut memory, 'ä' as u32, "GetMessageA"), 0xE4);
    assert_eq!(fetch(&mut memory, '€' as u32, "GetMessageA"), 0x80);
}
