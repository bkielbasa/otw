//! The run-time library's environments against Windows' answers to
//! `conf2255 env`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{answer, both, counted, header, hex, status, unicode, wides, words, Sparse, ROUND2};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const BLOCK: u64 = 0x1_0000;
const NAME: u64 = 0x2_0000;
const VALUE: u64 = 0x3_0000;
const OUT: u64 = 0x4_0000;
const NEEDED: u64 = 0x5_0000;

/// RtlSetEnvironmentVariable on the block whose pointer is at BLOCK.
fn set(ctx: &ApiContext, m: &mut Sparse, name: &str, value: Option<&str>) -> u32 {
    unicode(m, NAME, name);
    if let Some(value) = value {
        unicode(m, VALUE, value);
    }
    status(ctx, m, "RtlSetEnvironmentVariable", &[BLOCK, NAME, if value.is_some() { VALUE } else { 0 }])
}

/// The block's strings as the probe prints them.
fn block(m: &mut Sparse) -> String {
    let mut at = u64::from(m.read_u32(BLOCK as u32).unwrap());
    let mut shown = String::new();
    loop {
        let entry = crate::win32::unicode::read_wstr_at(m, at);
        if entry.is_empty() {
            return shown;
        }
        shown += &format!(" [{}]", super::super::testing::shown(&entry));
        at += (entry.len() as u64 + 1) * 2;
    }
}

/// The probe's block: made empty, then filled by its seven calls.
fn filled(ctx: &ApiContext, m: &mut Sparse, windows: &str) {
    let _ = m.write_bytes_at(BLOCK, &[0; 8]);
    assert_eq!(status(ctx, m, "RtlCreateEnvironment", &[0, BLOCK]), 0);
    let at = m.read_u32(BLOCK as u32).unwrap();
    assert_eq!(format!("00000000 first {:04X} {:04X}", m.read_u16_at(u64::from(at)).unwrap(), m.read_u16_at(u64::from(at) + 2).unwrap()), answer(windows, "env RtlCreateEnvironment empty"));
    for (case, name, value) in [("Beta", "Beta", "two"), ("alpha", "alpha", "one"), ("Gamma empty", "Gamma", ""), ("BETA again", "BETA", "second"), ("a=b", "a=b", "x"), ("=C:", "=C:", "C:\\x"), ("noname", "", "C:\\x")] {
        assert_eq!(set(ctx, m, name, Some(value)), hex(answer(windows, &format!("env RtlSetEnvironmentVariable {case}"))), "{case}");
    }
}

#[test]
fn a_block_is_kept_sorted_and_a_name_keeps_its_first_case() {
    for (ctx, mut m, windows) in both() {
        filled(&ctx, &mut m, windows);
        assert_eq!(format!("env block:{}", block(&mut m)), format!("env block: {}", answer(windows, "env block")));
        assert_eq!(set(&ctx, &mut m, "alpha", None), hex(answer(windows, "env RtlSetEnvironmentVariable delete")));
        assert_eq!(set(&ctx, &mut m, "alpha", None), hex(answer(windows, "env RtlSetEnvironmentVariable delete absent")));
        assert_eq!(format!("env block after:{}", block(&mut m)), format!("env block after: {}", answer(windows, "env block after")));
        let at = u64::from(m.read_u32(BLOCK as u32).unwrap());
        assert_eq!(status(&ctx, &mut m, "RtlDestroyEnvironment", &[at]), hex(answer(windows, "env RtlDestroyEnvironment")));
    }
}

#[test]
fn a_variable_is_found_in_any_case_and_needs_room_for_its_terminator() {
    for (ctx, mut m, windows) in both() {
        let _ = m.write_bytes_at(BLOCK, &[0; 8]);
        assert_eq!(status(&ctx, &mut m, "RtlCreateEnvironment", &[0, BLOCK]), 0);
        let empty = u64::from(m.read_u32(BLOCK as u32).unwrap());
        unicode(&mut m, NAME, "OTWX");
        counted(&mut m, OUT, b"", 60);
        assert_eq!(status(&ctx, &mut m, "RtlQueryEnvironmentVariable_U", &[empty, NAME, OUT]), hex(answer(windows, "env query in empty")));
        assert_eq!(set(&ctx, &mut m, "OTWX", Some("value one")), 0);
        assert_eq!(set(&ctx, &mut m, "OTWEMPTY", Some("")), 0);
        let at = u64::from(m.read_u32(BLOCK as u32).unwrap());
        for (index, (name, room)) in [("OTWX", 60u16), ("otwx", 60), ("OTWX", 18), ("OTWX", 20), ("OTWX", 4), ("OTWX", 0), ("OTWNONE", 60), ("OTWEMPTY", 60), ("", 60), ("=OTW", 60)].iter().enumerate() {
            unicode(&mut m, NAME, name);
            let buffer = counted(&mut m, OUT, b"", *room);
            let _ = m.write_bytes_at(OUT, &0x77u16.to_le_bytes());
            let result = status(&ctx, &mut m, "RtlQueryEnvironmentVariable_U", &[at, NAME, OUT]);
            let shown = format!("{result:08X} {} {}", header(&mut m, OUT).0, wides(&mut m, buffer, 11));
            assert_eq!(shown, answer(windows, &format!("env RtlQueryEnvironmentVariable_U {index} room {room}")), "{name} room {room}");
        }
    }
}

#[test]
fn names_between_percent_signs_are_expanded_when_they_are_variables() {
    for (ctx, mut m, windows) in both() {
        filled(&ctx, &mut m, windows);
        assert_eq!(set(&ctx, &mut m, "alpha", None), 0);
        let at = u64::from(m.read_u32(BLOCK as u32).unwrap());
        for (index, (source, room)) in [("a%Beta%z", 60u16), ("%nope%", 60), ("%Beta", 60), ("%%", 60), ("a%Beta%z", 8), ("a%Beta%z", 0), ("", 60), ("%beta%%Gamma%!", 60)].iter().enumerate() {
            unicode(&mut m, NAME, source);
            let buffer = counted(&mut m, OUT, b"", *room);
            let _ = m.write_bytes_at(OUT, &0x77u16.to_le_bytes());
            let _ = m.write_bytes_at(NEEDED, &0xDEADu32.to_le_bytes());
            let result = status(&ctx, &mut m, "RtlExpandEnvironmentStrings_U", &[at, NAME, OUT, NEEDED]);
            let shown = format!("{result:08X} {} needs {} {}", header(&mut m, OUT).0, m.read_u32(NEEDED as u32).unwrap(), wides(&mut m, buffer, 10));
            assert_eq!(shown, answer(windows, &format!("env RtlExpandEnvironmentStrings_U {index} room {room}")), "{source} room {room}");
        }
        assert_eq!(words(windows, "env RtlCreateEnvironment copy")[0], "00000000");
    }
}

#[test]
fn characters_are_counted_where_there_is_no_counted_string() {
    // `ntdll2255 obj`: a buffer of 0x23, its first units printed.
    let units = |m: &mut Sparse, count: usize| m.read_bytes_at(OUT, 2 * count).unwrap().chunks_exact(2).map(|c| format!("{:02X}{:02X}", c[1], c[0])).collect::<String>();
    for (ctx, mut m, _) in both() {
        m.write_bytes_at(BLOCK, &"ONE=first\0TWO=2nd\0\0".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>()).unwrap();
        let mut query = |name: &str, room: u64| {
            m.write_bytes_at(OUT, &[0x23; 64]).unwrap();
            super::super::testing::text(&mut m, NAME, name, true);
            let got = status(&ctx, &mut m, "RtlQueryEnvironmentVariable", &[BLOCK, NAME, 3, OUT, room, NEEDED]);
            (format!("{got:08X} {}", m.read_u32_at(NEEDED).unwrap()), units(&mut m, 5))
        };
        let key = "obj RtlQueryEnvironmentVariable";
        let (got, shown) = query("two", 32);
        assert_eq!(format!("{got} {shown}"), answer(ROUND2, key));
        for room in 0..4 {
            let (got, shown) = query("two", room);
            assert_eq!(format!("{got} {shown}"), answer(ROUND2, &format!("{key} room{room}")));
        }
        assert_eq!(query("six", 32).0, answer(ROUND2, &format!("{key} none")));

        super::super::testing::text(&mut m, NAME, "<%one%>%no%", true);
        let mut expand = |room: u64| {
            m.write_bytes_at(OUT, &[0x23; 64]).unwrap();
            let got = status(&ctx, &mut m, "RtlExpandEnvironmentStrings", &[BLOCK, NAME, 11, OUT, room, NEEDED]);
            (got, format!("{got:08X} {} {}", m.read_u32_at(NEEDED).unwrap(), units(&mut m, 13)))
        };
        assert_eq!(expand(32).1, answer(ROUND2, "obj RtlExpandEnvironmentStrings"));
        assert_eq!((expand(12).0, expand(11).0), (0, 0xC000_0023));
    }
}
