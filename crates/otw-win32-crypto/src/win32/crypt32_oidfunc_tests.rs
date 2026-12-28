#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::read_text;
use crate::win32::nt6::testing::{wide, x86, Calls, Sparse};

fn call32(ctx: &ApiContext, m: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    super::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled")).value
}

const NAME: u32 = 0x0001_0000;
const OID: u32 = 0x0001_1000;
const ENTRIES: u32 = 0x0001_2000;
const OUT: u32 = 0x0001_3000;

#[test]
fn encodings_and_oids_match_as_on_windows() {
    // A function installed for 1 is found with 1, 0x10000 and 0x10001.
    assert_eq!([0x1, 0x1_0000, 0x1_0001, 0, 2].map(encoding_of), [1, 1, 1, 0, 2]);
    assert_eq!(Oid::parse("#431"), Oid::Number(431));
    assert_eq!(Oid::parse("1.2.3.431"), Oid::Text("1.2.3.431".into()));
    assert_eq!(Oid::Number(38_801).key(), "#38801");
}

#[test]
fn installed_functions_are_found_by_set_encoding_and_oid() {
    let (ctx, mut m) = x86();
    m.write_bytes(NAME, b"Otw431Func\0").unwrap();
    let set = call32(&ctx, &mut m, "CryptInitOIDFunctionSet", &[NAME, 0]);
    assert_ne!(set, 0);
    assert_eq!(call32(&ctx, &mut m, "CryptInitOIDFunctionSet", &[NAME, 0]), set, "one set per name");
    // {OID, address}: one OID string, one number.
    m.write_bytes(OID, b"1.2.3.431\0").unwrap();
    for (i, value) in [OID, 0x5000, 431, 0x6000].iter().enumerate() {
        m.write_u32(ENTRIES + 4 * i as u32, *value).unwrap();
    }
    assert_eq!(call32(&ctx, &mut m, "CryptInstallOIDFunctionAddress", &[0, 1, NAME, 2, ENTRIES, 0]), 1);

    let get = |m: &mut Sparse, encoding: u32, oid: u32, flags: u32| {
        m.write_u32(OUT, 0xDEAD).unwrap();
        m.write_u32(OUT + 4, 0xDEAD).unwrap();
        let ok = call32(&ctx, m, "CryptGetOIDFunctionAddress", &[set, encoding, oid, flags, OUT, OUT + 4]);
        let (function, handle) = (m.read_u32(OUT).unwrap(), m.read_u32(OUT + 4).unwrap());
        assert_eq!(ok != 0, handle != 0);
        (ok, function, ctx.shared.borrow().last_error)
    };
    for encoding in [1, 0x1_0000, 0x1_0001] {
        assert_eq!(get(&mut m, encoding, OID, 0).1, 0x5000);
        assert_eq!(get(&mut m, encoding, 431, 0).1, 0x6000);
    }
    m.write_bytes(OID + 0x100, b"#431\0").unwrap();
    assert_eq!(get(&mut m, 1, OID + 0x100, 0).1, 0x6000, "#431 is the number 431");
    assert_eq!(get(&mut m, 1, OID, 1).1, 0x5000, "installed only");
    // Not found: FALSE, both out values NULL, ERROR_FILE_NOT_FOUND.
    for encoding in [0, 2] {
        assert_eq!(get(&mut m, encoding, OID, 0), (0, 0, 2));
    }
    m.write_bytes(OID + 0x200, b"1.2.3.432\0").unwrap();
    assert_eq!(get(&mut m, 1, OID + 0x200, 0), (0, 0, 2));

    // Installed before the others: found first.
    m.write_u32(ENTRIES + 4, 0x7000).unwrap();
    call32(&ctx, &mut m, "CryptInstallOIDFunctionAddress", &[0, 1, NAME, 1, ENTRIES, 1]);
    assert_eq!(get(&mut m, 1, OID, 0).1, 0x7000);
}

/// DLLs as a test sees them: a module per name, a function per
/// (module, name).
#[derive(Default)]
struct FakeModules {
    modules: Vec<String>,
    functions: Vec<(u32, String, u32)>,
}

impl Modules for FakeModules {
    fn load(&mut self, dll: &str) -> Option<u32> {
        self.modules.iter().position(|m| m.eq_ignore_ascii_case(dll)).map(|i| 0x1000_0000 * (i as u32 + 1))
    }
    fn function(&mut self, module: u32, name: &str) -> Option<u32> {
        self.functions.iter().find(|(m, n, _)| *m == module && n == name).map(|f| f.2)
    }
}

#[test]
fn a_sip_is_its_five_registered_functions() {
    let subject = guid(0x0431_0001, 1, 2, [3, 4, 5, 6, 7, 8, 9, 10]);
    let text = crate::win32::shell::guid_text(&subject);
    let mut modules = FakeModules { modules: vec!["sip431.dll".into()], ..Default::default() };
    for (i, function) in SIP_DISPATCH.iter().enumerate() {
        let key = format!("{OID_KEY}\\EncodingType 0\\{function}\\{text}");
        registry::set_string(&key, "Dll", b"sip431.dll");
        registry::set_string(&key, "FuncName", format!("Sip431_{i}").as_bytes());
        modules.functions.push((0x1000_0000, format!("Sip431_{i}"), 0x2000 + i as u32));
    }
    assert_eq!(sip_functions(&mut modules, &subject), Some([0x2000, 0x2001, 0x2002, 0x2003, 0x2004]));
    // One missing in the DLL: no SIP.
    modules.functions.pop();
    assert_eq!(sip_functions(&mut modules, &subject), None);
    // A GUID nobody registered.
    let (ctx, mut m) = x86();
    m.write_bytes(OID, &guid(0x0431_0002, 1, 2, [0; 8])).unwrap();
    assert_eq!(call32(&ctx, &mut m, "CryptSIPLoad", &[OID, 0, OUT]), 0);
    assert_eq!(ctx.shared.borrow().last_error, SUBJECT_FORM_UNKNOWN);
}

#[test]
fn registered_functions_are_named_by_their_key() {
    let key = format!("{OID_KEY}\\EncodingType 1\\Otw431Registered");
    registry::set_string(&format!("{key}\\1.2.3.431"), "Dll", b"one431.dll");
    registry::set_string(&format!("{key}\\#431"), "Dll", b"two431.dll");
    registry::set_string(&format!("{key}\\#431"), "FuncName", b"Two");
    assert_eq!(registered(0x1_0001, "Otw431Registered", &Oid::Text("1.2.3.431".into())), Some(("one431.dll".into(), "Otw431Registered".into())));
    assert_eq!(registered(1, "Otw431Registered", &Oid::Number(431)), Some(("two431.dll".into(), "Two".into())));
    assert_eq!(registered(2, "Otw431Registered", &Oid::Number(431)), None);
    let mut modules = FakeModules { modules: vec!["two431.dll".into()], functions: vec![(0x1000_0000, "Two".into(), 0x3000)] };
    assert_eq!(load_function(&mut modules, "two431.dll", "Two"), Some((0x3000, 0x1000_0000)));
    assert_eq!(load_function(&mut modules, "one431.dll", "Otw431Registered"), None);
}

#[test]
fn the_default_dll_list_as_windows_gives_it() {
    assert_eq!(dll_list_units(&[]), [0, 0]);
    assert_eq!(dll_list_units(&["a.dll".into(), "b".into()]), "a.dll\0b\0\0".encode_utf16().collect::<Vec<_>>());

    // (Its registration stays: on a drive of its own, or the next run on
    // the same drive finds it, #2515.)
    let _drive = crate::win32::crt::TestDir::drive("crypt431-default");
    let (ctx, mut m) = x86();
    m.write_bytes(NAME, b"Otw431Default\0").unwrap();
    let set = call32(&ctx, &mut m, "CryptInitOIDFunctionSet", &[NAME, 0]);
    // None registered: two terminators.
    m.write_u32(OUT, 0).unwrap();
    assert_eq!(call32(&ctx, &mut m, "CryptGetDefaultOIDDllList", &[set, 1, 0, OUT]), 1);
    assert_eq!(m.read_u32(OUT).unwrap(), 2);
    let key = format!("{OID_KEY}\\EncodingType 1\\Otw431Default\\DEFAULT");
    registry::set(&key, "Dll", 7, b"net431.dll\0\0");
    // The size; too small a buffer: FALSE, ERROR_MORE_DATA, the size.
    assert_eq!(call32(&ctx, &mut m, "CryptGetDefaultOIDDllList", &[set, 1, 0, OUT]), 1);
    assert_eq!(m.read_u32(OUT).unwrap(), 12);
    m.write_u32(OUT, 1).unwrap();
    assert_eq!(call32(&ctx, &mut m, "CryptGetDefaultOIDDllList", &[set, 1, ENTRIES, OUT]), 0);
    assert_eq!((m.read_u32(OUT).unwrap(), ctx.shared.borrow().last_error), (12, 234));
    m.write_u32(OUT, 100).unwrap();
    assert_eq!(call32(&ctx, &mut m, "CryptGetDefaultOIDDllList", &[set, 0x1_0001, ENTRIES, OUT]), 1);
    assert_eq!(m.read_u32(OUT).unwrap(), 12);
    assert_eq!(m.read_bytes(ENTRIES, 24).unwrap(), wide("net431.dll\0"));
}

#[test]
fn files_known_by_their_first_bytes() {
    let mut pe = vec![0u8; 0x100];
    pe[..2].copy_from_slice(b"MZ");
    pe[0x3C] = 0x80;
    pe[0x80..0x84].copy_from_slice(b"PE\0\0");
    assert_eq!(builtin_subject(&pe), Some(PE_SUBJECT));
    assert_eq!(crate::win32::shell::guid_text(&PE_SUBJECT), "{C689AAB8-8E78-11D0-8C47-00C04FC295EE}");
    // MZ alone is not a PE file (Windows refuses it).
    assert_eq!(builtin_subject(b"MZ\0\0\0\0\0\0"), None);
    assert_eq!(builtin_subject(b"MSCF\0\0\0\0"), Some(CAB_SUBJECT));
    assert_eq!(crate::win32::shell::guid_text(&CAB_SUBJECT), "{C689AABA-8E78-11D0-8C47-00C04FC295EE}");
    // Java classes are no longer a subject; text never was.
    assert_eq!(builtin_subject(b"\xCA\xFE\xBA\xBE\0\0\0\0"), None);
    assert_eq!(builtin_subject(b"hello\r\n"), None);
}

#[test]
fn registered_functions_are_enumerated_with_their_values() {
    let key = format!("{OID_KEY}\\EncodingType 0\\Otw431Enum");
    registry::set_string(&format!("{key}\\{{0431}}"), "Dll", b"sip.dll");
    registry::set_string(&format!("{key}\\{{0431}}"), "FuncName", b"F");
    registry::set_string(&format!("{key}\\#5"), "Dll", b"x.dll");

    const CALLBACK: u32 = 0x4000_0000;
    let ctx = ApiContext::default();
    let mut m = Calls::new(Sparse::new(4));
    m.result = 1;
    m.write_bytes(NAME, b"Otw431Enum\0").unwrap();
    assert_eq!(call32(&ctx, &mut m, "CryptEnumOIDFunction", &[u32::MAX, NAME, 0, 0, 0x77, CALLBACK]), 1);
    assert_eq!(m.calls.len(), 2);
    let calls = m.calls.clone();
    let mut seen = Vec::new();
    for (function, args) in calls {
        let args: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        assert_eq!((function, args[0], args[8]), (u64::from(CALLBACK), 0, 0x77));
        assert_eq!(read_text(&mut m, args[1], false), "Otw431Enum");
        let oid = read_text(&mut m, args[2], false);
        // Each value: its type, UTF-16 name, and UTF-16 data with its size.
        let values: Vec<(u32, String, String, u32)> = (0..args[3])
            .map(|i| {
                let name = m.read_u32(args[5] + 4 * i).unwrap();
                let data = m.read_u32(args[6] + 4 * i).unwrap();
                (m.read_u32(args[4] + 4 * i).unwrap(), read_text(&mut m, name, true), read_text(&mut m, data, true), m.read_u32(args[7] + 4 * i).unwrap())
            })
            .collect();
        seen.push((oid, values));
    }
    seen.sort();
    assert_eq!(
        seen,
        [
            ("#5".to_string(), vec![(1, "Dll".to_string(), "x.dll".to_string(), 12)]),
            ("{0431}".to_string(), vec![(1, "Dll".to_string(), "sip.dll".to_string(), 16), (1, "FuncName".to_string(), "F".to_string(), 4)]),
        ]
    );
    // An encoding it is not under: nothing; a FALSE stops the walk.
    m.calls.clear();
    assert_eq!(call32(&ctx, &mut m, "CryptEnumOIDFunction", &[1, NAME, 0, 0, 0, CALLBACK]), 1);
    assert!(m.calls.is_empty());
    m.result = 0;
    assert_eq!(call32(&ctx, &mut m, "CryptEnumOIDFunction", &[u32::MAX, NAME, 0, 0, 0, CALLBACK]), 0);
    assert_eq!(m.calls.len(), 1);
}

#[test]
fn a_files_subject_is_read_from_the_file() {
    let drive = crate::win32::crt::TestDir::drive("crypt431-subject");
    let mut pe = vec![0u8; 0x100];
    pe[..2].copy_from_slice(b"MZ");
    pe[0x3C] = 0x80;
    pe[0x80..0x84].copy_from_slice(b"PE\0\0");
    std::fs::write(drive.join("app.exe"), &pe).unwrap();
    std::fs::write(drive.join("notes.txt"), b"hello\r\n").unwrap();
    let (ctx, mut m) = x86();
    let subject = |m: &mut Sparse, file: &str| {
        m.write_bytes(NAME, &wide(file)).unwrap();
        m.write_bytes(OUT, &[0xAA; 16]).unwrap();
        let ok = call32(&ctx, m, "CryptSIPRetrieveSubjectGuid", &[NAME, 0, OUT]);
        (ok, m.read_bytes(OUT, 16).unwrap(), ctx.shared.borrow().last_error)
    };
    let (ok, guid, _) = subject(&mut m, "C:\\app.exe");
    assert_eq!((ok, guid), (1, PE_SUBJECT.to_vec()));
    let (ok, guid, error) = subject(&mut m, "C:\\notes.txt");
    assert_eq!((ok, guid, error), (0, vec![0; 16], SUBJECT_FORM_UNKNOWN));
    let (ok, guid, error) = subject(&mut m, "C:\\missing.exe");
    assert_eq!((ok, guid, error), (0, vec![0; 16], 2));
}
