//! UiaLookupId as Windows answers (#2839; `uia2839.c`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::{call32, last_error, x86, High}, shell::parse_guid, ApiContext, GuestMemory};

const PROPERTY: u32 = 0;
const PATTERN: u32 = 1;
const EVENT: u32 = 2;
const CONTROL: u32 = 3;
const TEXT_ATTRIBUTE: u32 = 4;
const ANNOTATION: u32 = 6;

/// (type, GUID, id) as Windows printed them, one of each kind.
const KNOWN: [(u32, &str, u32); 6] = [
    (PROPERTY, "a39eebfa-7fba-4c89-b4d4-b99e2de7d160", 30000),
    (PATTERN, "d976c2fc-66ea-4a6e-b28f-c24c7546ad37", 10000),
    (EVENT, "a5c09e9c-c77d-4f25-b491-e5bb7017cbd4", 20036),
    (CONTROL, "5a78e369-c6a1-4f33-a9d7-79f20d0c788e", 50000),
    (TEXT_ATTRIBUTE, "588cbb38-e62f-497c-b5d1-ccdf0ee823d8", 40042),
    (ANNOTATION, "ae85567e-9ece-423f-81b7-96c43d53e50e", 60001),
];

#[test]
fn every_line_of_the_table_is_found_by_its_own_type_only() {
    let rows: Vec<Vec<&str>> = IDS.lines().filter(|l| !l.starts_with('#')).map(|l| l.split(' ').collect()).collect();
    assert_eq!(rows.len(), 364);
    for row in rows {
        let [kind, id, text, name] = row[..] else { panic!("{row:?}") };
        let (kind, id) = (kind.parse::<u32>().unwrap(), id.parse::<u32>().unwrap());
        let guid = parse_guid(text).unwrap();
        assert_eq!(lookup(kind, &guid), Some(id), "{name}");
        assert_eq!((0..10).filter(|&k| k != kind).find_map(|k| lookup(k, &guid)), None, "{name}");
    }
}

#[test]
fn a_32_bit_program_looks_up_ids_and_gets_0_for_the_unknown() {
    let (ctx, mut m) = x86();
    ctx.shared.borrow_mut().last_error = 12345;
    let mut look = |kind: u32, guid: u32| call32(&ctx, &mut m, "UIAutomationCore.dll", "UiaLookupId", &[kind, guid]);
    assert_eq!(look(PROPERTY, 0), 0, "no GUID");
    for (kind, text, id) in KNOWN {
        m.write_bytes(0x100, &parse_guid(text).unwrap()).unwrap();
        let mut look = |kind: u32| call32(&ctx, &mut m, "UIAutomationCore.dll", "UiaLookupId", &[kind, 0x100]);
        assert_eq!(look(kind), u64::from(id), "{text}");
        assert_eq!(look(kind + 1), 0, "another type");
        assert_eq!(look(u32::MAX), 0, "no such type");
    }
    m.write_bytes(0x100, &[7; 16]).unwrap();
    assert_eq!(call32(&ctx, &mut m, "UIAutomationCore.dll", "UiaLookupId", &[PROPERTY, 0x100]), 0);
    assert_eq!(last_error(&ctx), 12345, "the last error is left");
}

/// The GUID above 4 GiB is read whole.
#[test]
fn a_64_bit_programs_guid_may_be_anywhere() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let at = 0x8_0000_0100u64;
    for (kind, text, id) in KNOWN {
        m.write_bytes_at(at, &parse_guid(text).unwrap()).unwrap();
        let import = ImportName::ByName("UiaLookupId".into());
        // (The type's upper half is not the callee's to read.)
        let args = Args::new(vec![0xABCD_0000_0000 | u64::from(kind), at], true);
        let outcome = SystemCalls::call(&ctx, &mut m, "UIAutomationCore.dll", &import, &args, 0).expect("served");
        assert_eq!(outcome.value, id, "{text}");
    }
}
