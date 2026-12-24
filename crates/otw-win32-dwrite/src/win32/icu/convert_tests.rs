//! The conversions against Windows' answers (`icu1875.c`, run
//! 51530066778): each line made as the probe made it and compared whole,
//! in a 64-bit and a 32-bit process.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::test_support::*;
use crate::win32::{ApiContext, GuestMemory};

const E_ACUTE: [u8; 4] = [b'A', 0xC3, 0xA9, b'B'];
const SMILE: [u8; 5] = [0xF0, 0x9F, 0x98, 0x80, b'Z'];
const SJIS: [u8; 4] = [b'a', 0x82, 0xA0, b'b'];
const BAD8: [u8; 14] = [b'a', 0xC3, b'b', 0xFF, b'c', 0xE4, 0xB8, b'd', 0xC0, 0x80, 0xED, 0xA0, 0x80, b'e'];
const WIDE: [u16; 6] = [b'x' as u16, 0xE9, 0x4E2D, 0xD83D, 0xDE00, b'y' as u16];

/// Windows' line for `wide`: the 32-bit run's callback arguments are 28
/// bytes.
fn windows(line: &str, wide: bool) -> String {
    if wide { line.to_owned() } else { line.replace("size=56", "size=28") }
}

fn reset(ctx: &ApiContext, guest: &mut Guest, cnv: u64) {
    icu(ctx, guest, "ucnv_reset", &[cnv]);
}

/// Bytes ICU's converters have no character for, or another one, than
/// the code page of Windows' own that OTW reads them with: the probe's
/// lines that differ (`name:line`).
const OTHER_THAN_WINDOWS_TABLES: &[&str] = &[];

#[test]
fn each_converter_converts_the_probes_text_and_bytes_as_windows() {
    let (ctx, mut guest) = process(true);
    let upper: Vec<u8> = (0x80..=0xFFu8).collect();
    let mut differ = Vec::new();
    let mut checked = 0;
    for line in WINDOWS.lines().filter(|line| line.starts_with("C ")) {
        let name = &line[2..];
        if NOT_OTWS.contains(&name) {
            continue;
        }
        let (cnv, _) = open(&ctx, &mut guest, Some(name));
        assert_ne!(cnv, 0, "{name}");
        let ours = [
            from_u(&ctx, &mut guest, cnv, &format!("{name}:text"), &TEXT, 300, true, false),
            {
                reset(&ctx, &mut guest, cnv);
                to_u(&ctx, &mut guest, cnv, &format!("{name}:upper"), &upper, 300, true, false)
            },
            {
                reset(&ctx, &mut guest, cnv);
                to_u(&ctx, &mut guest, cnv, &format!("{name}:tail"), &TAIL, 300, true, true)
            },
        ];
        for ours in ours {
            if !measured(&ours) {
                let what = ours.split(' ').nth(1).unwrap().to_owned();
                let theirs = WINDOWS.lines().find(|l| l.split(' ').nth(1) == Some(what.as_str())).unwrap_or("");
                let changed: Vec<String> = ours
                    .split(' ')
                    .zip(theirs.split(' '))
                    .enumerate()
                    .filter(|(_, (a, b))| a != b)
                    .map(|(index, (a, b))| format!("#{index} ours {a} Windows {b}"))
                    .collect();
                eprintln!("{what}: {changed:?}");
                differ.push(what);
            }
            checked += 1;
        }
        icu(&ctx, &mut guest, "ucnv_close", &[cnv]);
    }
    assert_eq!(checked, 3 * 49);
    assert_eq!(differ, OTHER_THAN_WINDOWS_TABLES);
}

#[test]
fn a_character_split_over_calls_and_a_full_target_go_on_in_the_next_call() {
    for wide in [true, false] {
        let (ctx, mut guest) = process(wide);
        let g = &mut guest;
        let (cnv, _) = open(&ctx, g, Some("UTF-8"));
        let mut ours = vec![
            to_u(&ctx, g, cnv, "utf8 A+lead", &E_ACUTE[..2], 300, false, true),
            to_u(&ctx, g, cnv, "utf8 trail+B", &E_ACUTE[2..], 300, true, true),
            to_u(&ctx, g, cnv, "utf8 A+lead flush", &E_ACUTE[..2], 300, true, true),
            to_u(&ctx, g, cnv, "utf8 then", &E_ACUTE[3..], 300, true, true),
            to_u(&ctx, g, cnv, "utf8 smile room1", &SMILE, 1, true, true),
            to_u(&ctx, g, cnv, "utf8 smile next", &SMILE[4..], 300, true, true),
            to_u(&ctx, g, cnv, "utf8 AeB room2", &E_ACUTE, 2, true, true),
            to_u(&ctx, g, cnv, "utf8 AeB room2 next", &E_ACUTE[3..], 300, true, true),
            to_u(&ctx, g, cnv, "utf8 bad", &BAD8, 300, true, true),
        ];
        reset(&ctx, g, cnv);
        ours.push(to_u(&ctx, g, cnv, "utf8 smile 3 bytes", &SMILE[..3], 300, false, true));
        reset(&ctx, g, cnv);
        ours.push(to_u(&ctx, g, cnv, "utf8 after reset", &SMILE[3..], 300, true, true));
        ours.push(from_u(&ctx, g, cnv, "utf8 wide", &WIDE, 300, true, true));
        ours.push(from_u(&ctx, g, cnv, "utf8 wide room2", &WIDE, 2, true, true));
        ours.push(from_u(&ctx, g, cnv, "utf8 wide room2 next", &WIDE[2..], 300, true, true));
        ours.push(from_u(&ctx, g, cnv, "utf8 split", &[b'p' as u16, 0xD83D], 300, false, true));
        ours.push(from_u(&ctx, g, cnv, "utf8 rest", &[0xDE00, b'q' as u16], 300, true, true));
        ours.push(from_u(&ctx, g, cnv, "utf8 split flush", &[b'p' as u16, 0xD83D], 300, true, true));
        ours.push(from_u(&ctx, g, cnv, "utf8 room0", &WIDE, 0, true, false));
        let (sjis, _) = open(&ctx, g, Some("Shift_JIS"));
        ours.push(to_u(&ctx, g, sjis, "sjis a+lead", &SJIS[..2], 300, false, true));
        ours.push(to_u(&ctx, g, sjis, "sjis trail+b", &SJIS[2..], 300, true, true));
        ours.push(to_u(&ctx, g, sjis, "sjis a+lead flush", &SJIS[..2], 300, true, true));
        ours.push(from_u(&ctx, g, sjis, "sjis wide", &WIDE, 300, true, true));
        for line in &ours {
            assert!(measured(line), "wide={wide}: {line}");
        }
    }
}

#[test]
fn arguments_that_are_no_conversion_are_illegal_and_an_error_on_entry_stops_it() {
    for wide in [true, false] {
        let (ctx, mut guest) = process(wide);
        let g = &mut guest;
        let (cnv, _) = open(&ctx, g, Some("UTF-8"));
        put(g, SOURCE, &E_ACUTE);
        let call = |g: &mut Guest, cnv: u64, target_p: u64, limit: u64, source_limit: u64, code: i32| {
            set_ptr(g, TARGET_P, TARGET);
            set_ptr(g, SOURCE_P, SOURCE);
            set_err(g, code);
            icu(&ctx, g, "ucnv_toUnicode", &[cnv, target_p, limit, SOURCE_P, source_limit, 0, 1, ERR]);
            (err(g), ptr(g, SOURCE_P) - SOURCE, (ptr(g, TARGET_P) - TARGET) / 2)
        };
        let lines = [
            (call(g, cnv, TARGET_P, TARGET + 16, SOURCE + 4, 15), "A failure on entry -> err=15 read=0 wrote=0"),
            (call(g, 0, TARGET_P, TARGET + 16, SOURCE + 4, 0), "A NULL converter -> err=1"),
            (call(g, cnv, TARGET_P, TARGET, SOURCE + 4, 0), "A target==limit -> err=15 read=0"),
            (call(g, cnv, TARGET_P, TARGET - 8, SOURCE + 4, 0), "A target>limit -> err=1"),
            (call(g, cnv, TARGET_P, TARGET + 16, SOURCE - 1, 0), "A source>limit -> err=1"),
            (call(g, cnv, 0, TARGET + 16, SOURCE + 4, 0), "A NULL target -> err=1"),
            (call(g, cnv, TARGET_P, TARGET + 16, SOURCE, 0), "A empty -> err=0 wrote=0"),
        ];
        for ((code, read, wrote), line) in lines {
            assert!(measured(line), "{line}");
            let ours = if line.contains("entry") {
                format!("A failure on entry -> err={code} read={read} wrote={wrote}")
            } else if line.contains("==") {
                format!("A target==limit -> err={code} read={read}")
            } else if line.contains("empty") {
                format!("A empty -> err={code} wrote={wrote}")
            } else {
                format!("{} -> err={code}", line.split(" -> ").next().unwrap())
            };
            assert_eq!(ours, line, "wide={wide}");
        }
    }
}

// ── A program's callbacks, as Qt's ─────────────────────────────────────

const TO_U: u64 = 0x40_1000;
const FROM_U: u64 = 0x40_2000;
const CONTEXT: u64 = 0x40_3000;
const SCRATCH: u64 = 0x8_0000;

fn context_of(at: u64) -> &'static str {
    match at {
        CONTEXT => "mine",
        0 => "NULL",
        _ => "other",
    }
}

fn i32_at(g: &mut Guest, at: u64) -> i32 {
    let b = get(g, at, 4);
    i32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// The args' pointer field `index` (1 the converter, 2 the source, ...).
fn field(g: &mut Guest, args: u64, index: u64) -> u64 {
    let size = u64::from(g.ptr_size());
    ptr(g, args + index * size)
}

/// The probe's `my_to_u`: prints what it is given; two bytes it makes
/// "<>!", anything else what UCNV_TO_U_CALLBACK_SUBSTITUTE makes of it.
fn my_to_u(g: &mut Guest, a: &[u64]) {
    let (args, units, length, reason, err_at) = (a[1], a[2], a[3] as u32 as i32, a[4] as u32, a[5]);
    let size = u16::from_le_bytes(get(g, args, 2).try_into().unwrap());
    let flush = get(g, args + 2, 1)[0];
    let error = i32_at(g, err_at);
    let bytes: Vec<i64> = get(g, units, length.max(0) as usize).into_iter().map(i64::from).collect();
    let mut line = format!("  toU callback context={} size={size} flush={flush} reason={reason} err={error} length={length}", context_of(a[0]));
    line += &hex("units", &bytes, 1);
    let source_left = field(g, args, 3).wrapping_sub(field(g, args, 2)) as i64;
    let target_left = (field(g, args, 5).wrapping_sub(field(g, args, 4)) as i64) / 2;
    let offsets = if field(g, args, 6) != 0 { "set" } else { "NULL" };
    line += &format!(" source-left={source_left} target-left={target_left} offsets={offsets}");
    g.log.push(line);
    if reason <= 2 {
        if length == 2 {
            put(g, SCRATCH, &[b'<', 0, b'>', 0, b'!', 0]);
            put(g, err_at, &0i32.to_le_bytes());
            super::call(g, "ucnv_cbToUWriteUChars", &[args, SCRATCH, 3, 0, err_at]);
            let error = i32_at(g, err_at);
            g.log.push(format!("  cbToUWriteUChars -> err={error}"));
            return;
        }
        super::call(g, "UCNV_TO_U_CALLBACK_SUBSTITUTE", &[0, args, units, length as u64, u64::from(reason), err_at]);
        let error = i32_at(g, err_at);
        g.log.push(format!("  substitute -> err={error}"));
    }
}

/// The probe's `my_from_u`: 中 it makes "[?]", anything else what
/// UCNV_FROM_U_CALLBACK_SUBSTITUTE makes of it.
fn my_from_u(g: &mut Guest, a: &[u64]) {
    let (args, units, length, cp, reason, err_at) = (a[1], a[2], a[3] as u32 as i32, a[4] as u32, a[5] as u32, a[6]);
    let size = u16::from_le_bytes(get(g, args, 2).try_into().unwrap());
    let flush = get(g, args + 2, 1)[0];
    let error = i32_at(g, err_at);
    let values: Vec<i64> = get(g, units, length.max(0) as usize * 2).chunks_exact(2).map(|u| i64::from(u16::from_le_bytes([u[0], u[1]]))).collect();
    let mut line = format!("  fromU callback context={} size={size} flush={flush} reason={reason} err={error} length={length} cp={cp:x}", context_of(a[0]));
    line += &hex("units", &values, 2);
    g.log.push(line);
    if reason <= 2 {
        if cp == 0x4E2D {
            put(g, SCRATCH, &[b'[', 0, b'?', 0, b']', 0]);
            set_ptr(g, SCRATCH + 0x100, SCRATCH);
            put(g, err_at, &0i32.to_le_bytes());
            super::call(g, "ucnv_cbFromUWriteUChars", &[args, SCRATCH + 0x100, SCRATCH + 6, 0, err_at]);
            let read = (ptr(g, SCRATCH + 0x100) - SCRATCH) / 2;
            let error = i32_at(g, err_at);
            g.log.push(format!("  cbFromUWriteUChars -> err={error} read={read}"));
            return;
        }
        super::call(g, "UCNV_FROM_U_CALLBACK_SUBSTITUTE", &[0, args, units, length as u64, u64::from(cp), u64::from(reason), err_at]);
        let error = i32_at(g, err_at);
        g.log.push(format!("  substitute -> err={error}"));
    }
}

#[test]
fn a_programs_callbacks_are_called_and_call_back_as_qts_do() {
    for wide in [true, false] {
        for (name, count) in [("UTF-8", 56), ("windows-1252", 22), ("Shift_JIS", 40)] {
            let (ctx, mut guest) = process(wide);
            let g = &mut guest;
            g.programs = vec![(TO_U, my_to_u as Program), (FROM_U, my_from_u as Program)];
            let (cnv, _) = open(&ctx, g, Some(name));
            set_err(g, 0);
            icu(&ctx, g, "ucnv_setToUCallBack", &[cnv, TO_U, CONTEXT, 0, 0, ERR]);
            icu(&ctx, g, "ucnv_setFromUCallBack", &[cnv, FROM_U, CONTEXT, 0, 0, ERR]);
            assert_eq!(err(g), 0);
            let mut runs: Vec<Box<dyn Fn(&ApiContext, &mut Guest) -> String>> = vec![
                Box::new(move |ctx, g| to_u(ctx, g, cnv, "cb bad", &BAD8, 300, true, true)),
                Box::new(move |ctx, g| to_u(ctx, g, cnv, "cb bad room3", &BAD8, 3, true, true)),
                Box::new(move |ctx, g| to_u(ctx, g, cnv, "cb tail", &TAIL, 300, true, true)),
                Box::new(move |ctx, g| to_u(ctx, g, cnv, "cb lead only", &SJIS[..2], 300, true, true)),
                Box::new(move |ctx, g| from_u(ctx, g, cnv, "cb text", &TEXT, 300, true, true)),
                Box::new(move |ctx, g| from_u(ctx, g, cnv, "cb text room3", &TEXT, 3, true, true)),
            ];
            for run in runs.drain(..) {
                let line = run(&ctx, g);
                g.log.push(line);
            }
            g.log.push("K reset".to_owned());
            reset(&ctx, g, cnv);
            g.log.push("K close".to_owned());
            icu(&ctx, g, "ucnv_close", &[cnv]);
            // Windows' block from the first line after the callbacks are set.
            let lines: Vec<&str> = WINDOWS.lines().collect();
            let at = lines.iter().position(|line| *line == format!("K {name} default toU=other context=NULL fromU=other context=NULL")).unwrap() + 4;
            let theirs: Vec<String> = lines[at..at + count].iter().map(|line| windows(line, wide)).collect();
            assert_eq!(g.log, theirs, "{name} wide={wide}");
        }
    }
}

#[test]
fn the_stop_and_skip_callbacks_and_set_substitution_bytes_as_windows() {
    for wide in [true, false] {
        let (ctx, mut guest) = process(wide);
        let g = &mut guest;
        let thunk = |name: &str| u64::from(crate::win32::kernel32::dynamic_thunk(&ctx, "icuuc.dll", name).unwrap());
        let set = |g: &mut Guest, cnv: u64, to: bool, callback: &str| {
            set_err(g, 0);
            let function = if to { "ucnv_setToUCallBack" } else { "ucnv_setFromUCallBack" };
            icu(&ctx, g, function, &[cnv, thunk(callback), 0, 0, 0, ERR]);
        };
        let (cnv, _) = open(&ctx, g, Some("windows-1252"));
        let mut ours = Vec::new();
        for subst in ["?", "ab"] {
            put(g, OUT, subst.as_bytes());
            set_err(g, 0);
            icu(&ctx, g, "ucnv_setSubstChars", &[cnv, OUT, subst.len() as u64, ERR]);
            ours.push(from_u(&ctx, g, cnv, &format!("subst {subst}"), &TEXT, 300, true, false));
        }
        set(g, cnv, false, "UCNV_FROM_U_CALLBACK_STOP");
        ours.push(from_u(&ctx, g, cnv, "stop", &TEXT, 300, true, true));
        reset(&ctx, g, cnv);
        set(g, cnv, false, "UCNV_FROM_U_CALLBACK_SKIP");
        ours.push(from_u(&ctx, g, cnv, "skip", &TEXT, 300, true, true));
        set(g, cnv, true, "UCNV_TO_U_CALLBACK_STOP");
        ours.push(to_u(&ctx, g, cnv, "stop", &TAIL, 300, true, true));
        reset(&ctx, g, cnv);
        set(g, cnv, true, "UCNV_TO_U_CALLBACK_SKIP");
        ours.push(to_u(&ctx, g, cnv, "skip", &TAIL, 300, true, true));
        let (utf8, _) = open(&ctx, g, Some("UTF-8"));
        set(g, utf8, true, "UCNV_TO_U_CALLBACK_STOP");
        ours.push(to_u(&ctx, g, utf8, "utf8 stop", &BAD8, 300, true, true));
        reset(&ctx, g, utf8);
        ours.push(to_u(&ctx, g, utf8, "utf8 stop truncated", &E_ACUTE[..2], 300, true, true));
        for line in &ours {
            assert!(measured(line), "wide={wide}: {line}");
        }
        assert_eq!(g.called, 0, "the built-in callbacks are called without leaving OTW");
    }
}

#[test]
fn the_built_in_callbacks_called_by_a_program_do_as_they_do_inside() {
    // A program that sets UCNV_TO_U_CALLBACK_STOP through its import (an
    // address OTW does not know as the export's) has it called as any
    // program function: it comes back to OTW with its arguments.
    fn stop(g: &mut Guest, a: &[u64]) {
        super::call(g, "UCNV_TO_U_CALLBACK_STOP", a);
    }
    fn skip(g: &mut Guest, a: &[u64]) {
        super::call(g, "UCNV_FROM_U_CALLBACK_SKIP", a);
    }
    let (ctx, mut guest) = process(true);
    let g = &mut guest;
    g.programs = vec![(TO_U, stop as Program), (FROM_U, skip as Program)];
    let (utf8, _) = open(&ctx, g, Some("UTF-8"));
    set_err(g, 0);
    icu(&ctx, g, "ucnv_setToUCallBack", &[utf8, TO_U, 0, 0, 0, ERR]);
    assert!(measured(&to_u(&ctx, g, utf8, "utf8 stop", &BAD8, 300, true, true)));
    let (cnv, _) = open(&ctx, g, Some("windows-1252"));
    set_err(g, 0);
    icu(&ctx, g, "ucnv_setFromUCallBack", &[cnv, FROM_U, 0, 0, 0, ERR]);
    assert!(measured(&from_u(&ctx, g, cnv, "skip", &TEXT, 300, true, true)));
    assert_eq!(g.called, 1 + 5, "C3 once; ą, 中, U+FFFD, 😀 and the lone surrogate");
}

#[test]
fn utf16_reads_a_byte_order_mark_and_writes_one() {
    let (ctx, mut guest) = process(true);
    let g = &mut guest;
    let (cnv, _) = open(&ctx, g, Some("UTF-16"));
    // A little-endian mark: read as such, not written out.
    let line = to_u(&ctx, g, cnv, "bom", &[0xFF, 0xFE, 0x41, 0x00, 0x3D, 0xD8, 0x00, 0xDE], 300, true, true);
    assert_eq!(line, "T bom room=300 flush=1 -> err=0 read=8 wrote=3 units=0041 d83d de00 offsets=2 4 4 pending=0");
    // Big-endian, and none: big-endian ("T UTF-16:tail" 8081 ...).
    let line = to_u(&ctx, g, cnv, "be", &[0xFE, 0xFF, 0x00, 0x41], 300, true, false);
    assert_eq!(line, "T be room=300 flush=1 -> err=0 read=4 wrote=1 units=0041 pending=0");
    // A mark split over two calls.
    assert_eq!(to_u(&ctx, g, cnv, "half", &[0xFF], 300, false, false), "T half room=300 flush=0 -> err=0 read=1 wrote=0 units=- pending=1");
    assert_eq!(to_u(&ctx, g, cnv, "rest", &[0xFE, 0x42, 0x00], 300, true, false), "T rest room=300 flush=1 -> err=0 read=3 wrote=1 units=0042 pending=0");
    // Written: the mark, then little-endian, each conversion.
    for _ in 0..2 {
        assert!(from_u(&ctx, g, cnv, "w", &[0x41], 300, true, false).ends_with("bytes=ff fe 41 00 pending=0"));
    }
}

#[test]
fn qts_decoder_with_room_for_every_character_converts_text_in_one_call() {
    // QStringDecoder over ICU: ucnv_toUnicode with a target as long as
    // the input, flush, no offsets; then ucnv_toUCountPending.
    for wide in [true, false] {
        let (ctx, mut guest) = process(wide);
        let g = &mut guest;
        for (name, text, bytes) in [
            ("Shift_JIS", "日本語のテキスト", &[0x93, 0xFA, 0x96, 0x7B, 0x8C, 0xEA, 0x82, 0xCC, 0x83, 0x65, 0x83, 0x4C, 0x83, 0x58, 0x83, 0x67][..]),
            ("windows-1250", "Zażółć", &[0x5A, 0x61, 0xBF, 0xF3, 0xB3, 0xE6][..]),
            ("GBK", "中文", &[0xD6, 0xD0, 0xCE, 0xC4][..]),
            ("IBM866", "Привет", &[0x8F, 0xE0, 0xA8, 0xA2, 0xA5, 0xE2][..]),
        ] {
            let (cnv, _) = open(&ctx, g, Some(name));
            let line = to_u(&ctx, g, cnv, name, bytes, bytes.len(), true, false);
            let units: Vec<i64> = text.encode_utf16().map(i64::from).collect();
            let expected = format!("T {name} room={} flush=1 -> err=0 read={} wrote={}{} pending=0", bytes.len(), bytes.len(), units.len(), hex("units", &units, 2));
            assert_eq!(line, expected);
            // And back.
            let wide_text: Vec<u16> = text.encode_utf16().collect();
            let line = from_u(&ctx, g, cnv, name, &wide_text, 64, true, false);
            let out: Vec<i64> = bytes.iter().map(|&b| i64::from(b)).collect();
            assert!(line.contains(&hex("bytes", &out, 1)), "{line}");
        }
    }
}
