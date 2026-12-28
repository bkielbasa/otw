//! The registry functions against Windows' answers to `ntdll2255 key`, in
//! a 32-bit and a 64-bit process, with a memory that records the calls of
//! RtlQueryRegistryValues' function.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{answer, unicode, words, ROUND2};
use super::*;
use crate::win32::nt6::testing::{x64, x86, Calls};

const PATH: u64 = 0x1_0000;
const NAME: u64 = 0x1_1000;
const DATA: u64 = 0x1_2000;
const TABLE: u64 = 0x1_3000;
const OUT: u64 = 0x1_4000;
const ROUTINE: u64 = 0x40_1000;

/// The lines the probe's function printed, from `first` on.
struct Probe {
    ctx: ApiContext,
    m: Calls,
    path: &'static str,
}

impl Probe {
    /// `path`: a key under HKEY_CURRENT_USER no other test uses.
    fn both(paths: [&'static str; 2]) -> [Probe; 2] {
        let mut paths = paths.into_iter();
        [x64(), x86()].map(|(ctx, m)| {
            ctx.shared.borrow_mut().needs_nt = true;
            let mut probe = Probe { ctx, m: Calls::new(m), path: paths.next().unwrap() };
            probe.clear();
            probe
        })
    }

    /// The test's keys deleted: a run before this one may have left them.
    fn clear(&mut self) {
        for end in ["", "new", "taken"] {
            self.text(PATH, &format!("{}{end}", self.path));
            win32(&self.ctx, &mut self.m, ADVAPI, "RegDeleteTreeW", &[HKEY_CURRENT_USER, PATH]);
        }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u32 {
        super::super::call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name}")).value
    }

    fn text(&mut self, at: u64, text: &str) -> u64 {
        self.m.write_bytes_at(at, &terminated(&text.encode_utf16().collect::<Vec<u16>>())).unwrap();
        at
    }

    fn write(&mut self, name: &str, kind: u64, data: &[u8]) -> u32 {
        self.text(PATH, self.path);
        self.text(NAME, name);
        self.m.write_bytes_at(DATA, data).unwrap();
        self.call("RtlWriteRegistryValue", &[5, PATH, NAME, kind, DATA, data.len() as u64])
    }

    /// One entry and the table's end.
    fn table(&mut self, name: Option<&str>, flags: u32, context: u64, (kind, data, length): (u32, u64, u32)) {
        let ptr = u64::from(self.m.ptr_size());
        self.m.write_bytes_at(TABLE, &[0; 14 * 8]).unwrap();
        let name_at = name.map_or(0, |name| self.text(NAME, name));
        for (index, value) in [if flags & DIRECT != 0 { 0 } else { ROUTINE }, u64::from(flags), name_at, context, kind.into(), data, length.into()].into_iter().enumerate() {
            self.m.write_ptr_at(TABLE + ptr * index as u64, value).unwrap();
        }
    }

    fn query(&mut self, context: u64) -> u32 {
        self.m.calls.clear();
        self.text(PATH, self.path);
        self.call("RtlQueryRegistryValues", &[5, PATH, TABLE, context, 0])
    }

    /// The calls made, as the probe printed them.
    fn seen(&mut self) -> Vec<String> {
        let calls = core::mem::take(&mut self.m.calls);
        calls
            .into_iter()
            .map(|(routine, args)| {
                assert_eq!(routine, ROUTINE);
                let name = if args[0] == 0 { "null".into() } else { read_wstr_at(&mut self.m, args[0]).iter().map(|u| format!("{u:04X}")).collect::<String>() };
                let data = if args[2] == 0 { "null".into() } else { self.m.read_bytes_at(args[2], args[3] as usize).unwrap().iter().map(|b| format!("{b:02X}")).collect::<String>() };
                format!("{name} type {} length {} data {data} context {} entry {}", args[1], args[3], args[4], args[5])
            })
            .collect()
    }
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn printed(numbers: core::ops::RangeInclusive<usize>) -> Vec<String> {
    numbers.map(|number| answer(ROUND2, &format!("key callback {number}")).to_string()).collect()
}

#[test]
fn values_are_queried_as_on_windows() {
    for mut p in Probe::both(["Software\\otw2255q64", "Software\\otw2255q32"]) {
        assert_eq!(p.write("number", 4, &[7, 0, 0, 0]), 0);
        assert_eq!(p.write("text", 1, &wide("hello\0")), 0);
        assert_eq!(p.write("expand", 2, &wide("%OTW2255%!\0")), 0);
        assert_eq!(p.write("multi", 7, &wide("a\0bc\0\0")), 0);
        let (name, value) = (p.text(NAME, "OTW2255"), p.text(DATA, "value"));
        assert_eq!(win32(&p.ctx, &mut p.m, "KERNEL32.dll", "SetEnvironmentVariableW", &[name, value]) as u32, 1);
        // A type of each, expanded and split, or as it is.
        for (value, flags, lines) in [("number", 0, 0..=0), ("text", 0, 1..=1), ("expand", 0, 2..=2), ("expand", NOEXPAND, 3..=3), ("multi", 0, 4..=6)] {
            p.table(Some(value), flags, 42, (0, 0, 0));
            assert_eq!((p.query(7), p.seen()), (0, printed(lines)), "{value}");
        }
        p.table(None, NOVALUE, 42, (0, 0, 0));
        assert_eq!((p.query(7), p.seen()), (0, printed(8..=8)));
        // All of them: the multiple string's empty end is no call.
        p.table(None, 0, 42, (0, 0, 0));
        assert_eq!(p.query(7), 0);
        let mut all = p.seen();
        all.sort();
        let mut expected = [printed(0..=2), printed(4..=5)].concat();
        expected.sort();
        assert_eq!(all, expected);
        // One that is not there: nothing, an error, or its default.
        p.table(Some("nothere"), 0, 42, (0, 0, 0));
        assert_eq!((p.query(7), p.seen()), (0, Vec::new()));
        p.table(Some("nothere"), REQUIRED, 42, (0, 0, 0));
        assert_eq!((p.query(7), p.seen()), (STATUS_OBJECT_NAME_NOT_FOUND, Vec::new()));
        p.m.write_u32_at(DATA, 7).unwrap();
        p.table(Some("nothere"), 0, 0, (4, DATA, 4));
        assert_eq!((p.query(0), p.seen()), (0, printed(15..=15)));
        p.text(DATA, "dflt");
        p.table(Some("nothere"), 0, 0, (1, DATA, 0));
        assert_eq!((p.query(0), p.seen()), (0, printed(16..=16)));
        // Taken out once read.
        p.table(Some("number"), DELETE, 42, (0, 0, 0));
        assert_eq!((p.query(7), p.seen()), (0, printed(0..=0)));
        p.table(Some("number"), REQUIRED, 42, (0, 0, 0));
        assert_eq!(p.query(7), STATUS_OBJECT_NAME_NOT_FOUND);
        // A failing function ends the query with its status.
        p.m.result = u64::from(STATUS_ACCESS_DENIED);
        p.table(None, 0, 42, (0, 0, 0));
        assert_eq!((p.query(7), p.seen().len()), (STATUS_ACCESS_DENIED, 1));
        p.m.result = 0;

        // Straight into variables.
        assert_eq!(p.write("number", 4, &[9, 0, 0, 0]), 0);
        p.m.write_u32_at(OUT, 0x1111_1111).unwrap();
        p.table(Some("number"), DIRECT, OUT, (0, 0, 0));
        assert_eq!(format!("{:08X} {:X}", p.query(0), p.m.read_u32_at(OUT).unwrap()), answer(ROUND2, "key direct number"));
        p.table(Some("nothere"), DIRECT, OUT, (0, 0, 0));
        assert_eq!(format!("{:08X} {:X}", p.query(0), p.m.read_u32_at(OUT).unwrap()), answer(ROUND2, "key direct missing"));
        p.table(Some("nothere"), DIRECT | REQUIRED, OUT, (0, 0, 0));
        assert_eq!(format!("{:08X}", p.query(0)), answer(ROUND2, "key direct required"));
        for (line, maximum, room) in [("text", 0u16, 0u64), ("room", 64, OUT + 0x40), ("small", 6, OUT + 0x40)] {
            p.m.write_bytes_at(OUT + 0x40, &[0x23; 32]).unwrap();
            set_counted(&mut p.m, OUT, 0, maximum, room);
            p.table(Some("text"), DIRECT, OUT, (0, 0, 0));
            let got = p.query(0);
            let (length, maximum, buffer) = counted(&mut p.m, OUT);
            let expected = words(ROUND2, &format!("key direct {line}"));
            assert_eq!(format!("{got:08X} {length} {maximum}"), expected[..3].join(" "), "{line}");
            if let Some(shown) = expected.get(3) {
                let ours: String = units_of(&p.m.read_bytes_at(buffer, shown.len() / 2).unwrap()).iter().map(|u| format!("{u:04X}")).collect();
                assert_eq!(ours, *shown, "{line}");
            }
        }
        // The type wanted, in the default type's high byte.
        p.table(Some("text"), DIRECT | TYPECHECK, OUT, (4 << 24, 0, 0));
        assert_eq!(p.query(0), STATUS_OBJECT_TYPE_MISMATCH);
    }
}

#[test]
fn keys_and_values_are_made_and_deleted() {
    for mut p in Probe::both(["Software\\otw2255k64", "Software\\otw2255k32"]) {
        p.text(PATH, p.path);
        let check = |p: &mut Probe| p.call("RtlCheckRegistryKey", &[5, PATH]);
        assert_eq!(format!("{:08X}", check(&mut p)), answer(ROUND2, "key RtlCheckRegistryKey none"));
        assert_eq!([p.call("RtlCreateRegistryKey", &[5, PATH]), p.call("RtlCreateRegistryKey", &[5, PATH]), check(&mut p)], [0; 3]);
        // (OPTIONAL: a key that is not there is no error of a query.)
        p.text(PATH, "Software\\otw2255none");
        p.table(None, 0, 0, (0, 0, 0));
        assert_eq!(p.call("RtlQueryRegistryValues", &[5, PATH, TABLE, 0, 0]), STATUS_OBJECT_NAME_NOT_FOUND);
        assert_eq!(p.call("RtlQueryRegistryValues", &[0x8000_0005, PATH, TABLE, 0, 0]), 0);
        assert_eq!(p.call("RtlCheckRegistryKey", &[9, PATH]), STATUS_INVALID_PARAMETER);
        assert_eq!(p.write("text", 1, &wide("hello\0")), 0);
        p.text(NAME, "text");
        let ours = [0, 0].map(|_| format!("{:08X}", p.call("RtlDeleteRegistryValue", &[5, PATH, NAME])));
        p.text(PATH, "Software\\otw2255none");
        let nokey = p.call("RtlDeleteRegistryValue", &[5, PATH, NAME]);
        assert_eq!(format!("{} again {} nokey {nokey:08X}", ours[0], ours[1]), answer(ROUND2, "key RtlDeleteRegistryValue"));

        // The native calls, of a handle.
        assert_eq!(p.write("multi", 7, &wide("a\0\0")), 0);
        let key = open_under(&p.ctx, &mut p.m, HKEY_CURRENT_USER, p.path, false, KEY_ALL_ACCESS).unwrap().0;
        // (A key made through its handle: RTL_REGISTRY_HANDLE.)
        assert_eq!(p.call("RtlCheckRegistryKey", &[RTL_REGISTRY_HANDLE.into(), key]), 0);
        unicode(&mut p.m.memory, NAME, "multi");
        let deleted = [key, key, 0x7770].map(|key| p.call("NtDeleteValueKey", &[key, NAME]));
        assert_eq!(format!("{:08X} again {:08X} handle {:08X}", deleted[0], deleted[1], deleted[2]), answer(ROUND2, "key NtDeleteValueKey"));
        assert_eq!(format!("{:08X} {:08X}", p.call("NtFlushKey", &[key]), p.call("NtFlushKey", &[0x7770])), answer(ROUND2, "key NtFlushKey"));
        let new = format!("{}new", p.path);
        let taken = format!("{}taken", p.path);
        p.text(PATH, &taken);
        assert_eq!(p.call("RtlCreateRegistryKey", &[5, PATH]), 0);
        let rename = |p: &mut Probe, key: u64, name: &str| {
            unicode(&mut p.m.memory, NAME, name);
            p.call("NtRenameKey", &[key, NAME])
        };
        let leaf = |path: &str| path.rsplit('\\').next().unwrap().to_owned();
        let renamed = rename(&mut p, key, &leaf(&new));
        p.text(PATH, p.path);
        let old = check(&mut p);
        p.text(PATH, &new);
        let there = check(&mut p);
        let (path, empty, sibling, handle) = (rename(&mut p, key, "a\\b"), rename(&mut p, key, ""), rename(&mut p, key, &leaf(&taken)), rename(&mut p, 0x7770, "x"));
        assert_eq!(
            format!("{renamed:08X} old {old:08X} new {there:08X} path {path:08X} empty {empty:08X} taken {sibling:08X} handle {handle:08X}"),
            answer(ROUND2, "key NtRenameKey")
        );
    }
}

#[test]
fn a_path_is_relative_to_what_it_says() {
    assert_eq!(place(0, "\\registry\\MACHINE\\Software\\x"), Ok((HKEY_LOCAL_MACHINE, "Software\\x".into())));
    assert_eq!(place(0, "\\Registry\\User\\S-1-5-18"), Ok((HKEY_USERS, "S-1-5-18".into())));
    assert_eq!(place(0, "\\Registry\\Machines"), Err(STATUS_OBJECT_NAME_NOT_FOUND));
    assert_eq!(place(1, "Tcpip"), Ok((HKEY_LOCAL_MACHINE, "System\\CurrentControlSet\\Services\\Tcpip".into())));
    assert_eq!(place(2, ""), Ok((HKEY_LOCAL_MACHINE, "System\\CurrentControlSet\\Control".into())));
    assert_eq!(place(3, "Fonts"), Ok((HKEY_LOCAL_MACHINE, "Software\\Microsoft\\Windows NT\\CurrentVersion\\Fonts".into())));
    assert_eq!(place(5, "\\x"), Ok((HKEY_CURRENT_USER, "x".into())));
    assert_eq!(place(6, "x"), Err(STATUS_INVALID_PARAMETER));
}
