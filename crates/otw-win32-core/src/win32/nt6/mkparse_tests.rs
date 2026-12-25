//! `mkparse` against what Windows answered (`com1607.c` round 2, run
//! 51310164134, Server 2025 64-bit; 32-bit alike).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{call, x64, x86, Sparse};

const WINDOWS: &str = include_str!("testdata/com1607-windows.txt");

fn windows(prefix: &str) -> &'static str {
    WINDOWS.lines().find(|l| l.starts_with(prefix)).unwrap_or_else(|| panic!("{prefix}"))
}

const TEXT: u64 = 0x1000;
const EATEN: u64 = 0x100;
const OUT: u64 = 0x110;
const BIND: u64 = 0x400;

fn text(m: &mut Sparse, text: &str) {
    let wide: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes(TEXT as u32, &wide).unwrap();
}

/// The probe's line for MkParseDisplayName(name): hr, eaten, and the
/// moniker's kind and display name (a file moniker's path).
fn parse_line(ctx: &ApiContext, m: &mut Sparse, label: &str, name: &str) -> String {
    text(m, name);
    m.write_u32(EATEN as u32, 0xAAAA).unwrap();
    m.write_ptr(OUT as u32, 0xAAAA).unwrap();
    let hr = call(ctx, m, "MkParseDisplayName", &[BIND, TEXT, EATEN, OUT]);
    let eaten = m.read_u32(EATEN as u32).unwrap();
    let moniker = m.read_ptr(OUT as u32).unwrap();
    let shown = match moniker {
        0xAAAA => " mk=untouched".to_owned(),
        0 => " mk=null".to_owned(),
        _ => format!(" mksys=2 dn-hr=00000000 dn={}", String::from_utf16_lossy(&super::super::moniker::file_path(ctx, moniker).unwrap())),
    };
    format!("mkparse {label} hr={hr:08x} eaten={eaten}{shown}")
}

#[test]
fn a_display_name_is_parsed_into_a_file_moniker_as_windows_parses_it() {
    let root = crate::win32::crt::TestDir::drive("mkparse1607").kept();
    // (Spelled as the registry's folder, or there may be two, #2248.)
    std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
    std::fs::write(root.join("WINDOWS/notepad.exe"), b"MZ").unwrap();
    for (ctx, mut m) in [x64(), x86()] {
        for (label, name) in [
            ("existing", "C:\\Windows\\notepad.exe"),
            ("existing-lower", "c:\\windows\\notepad.exe"),
            ("missing", "C:\\NoSuch1607\\file1607.txt"),
            ("missing-file-existing-dir", "C:\\Windows\\file1607.txt"),
            ("relative", "notepad.exe"),
            ("relative-missing", "nosuch1607.txt"),
            ("scheme", "nosuchscheme1607:foo"),
            ("empty", ""),
            ("existing-bang-item", "C:\\Windows\\notepad.exe!item"),
        ] {
            assert_eq!(parse_line(&ctx, &mut m, label, name), windows(&format!("mkparse {label} ")));
        }
        // No bind context, NULL arguments.
        text(&mut m, "C:\\Windows\\notepad.exe");
        assert_eq!(call(&ctx, &mut m, "MkParseDisplayName", &[0, TEXT, EATEN, OUT]), E_INVALIDARG, "{}", windows("mkparse nullbc"));
        for args in [[BIND, 0, EATEN, OUT], [BIND, TEXT, 0, OUT], [BIND, TEXT, EATEN, 0]] {
            assert_eq!(call(&ctx, &mut m, "MkParseDisplayName", &args), E_INVALIDARG);
        }
    }
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
}

#[test]
fn a_file_monikers_relative_path_counts_its_file_as_a_component() {
    let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let relative = |a: &str, b: &str| relative_path(&wide(a), &wide(b)).map(|p| String::from_utf16_lossy(&p));
    // The probe's `mkrel` lines: IMoniker::RelativePathTo's display names.
    for (label, from, to) in [
        ("sibling-dirs", "C:\\a\\b\\c.txt", "C:\\a\\d\\e.txt"),
        ("same-dir", "C:\\a\\b\\c.txt", "C:\\a\\b\\f.txt"),
        ("same", "C:\\a\\b\\c.txt", "C:\\a\\b\\c.txt"),
        ("deeper", "C:\\a\\c.txt", "C:\\a\\b\\d\\e.txt"),
        ("shallower", "C:\\a\\b\\d\\e.txt", "C:\\a\\c.txt"),
        ("drives", "C:\\x\\y.txt", "D:\\x\\y.txt"),
        ("case", "C:\\A\\B\\c.txt", "c:\\a\\d\\e.txt"),
        ("root", "C:\\c.txt", "C:\\d.txt"),
        ("relative-src", "a\\b.txt", "a\\c.txt"),
    ] {
        let line = windows(&format!("mkrel {label} "));
        let method = line.split("| method ").nth(1).unwrap();
        let (hr, shown) = match relative(from, to) {
            Some(path) => (0, path),
            None => (0x0004_01E5, to.to_owned()),
        };
        assert_eq!(format!("hr={hr:08x} mksys=2 dn-hr=00000000 dn={shown}"), method, "{label}");
    }
}

#[test]
fn moniker_relative_path_to_and_common_prefix_answer_as_on_windows() {
    let (ctx, mut m) = x64();
    text(&mut m, "C:\\a\\b\\c.txt");
    call(&ctx, &mut m, "CreateFileMoniker", &[TEXT, 0x200]);
    let source = m.read_ptr(0x200).unwrap();
    text(&mut m, "C:\\a\\d\\e.txt");
    call(&ctx, &mut m, "CreateFileMoniker", &[TEXT, 0x208]);
    let destination = m.read_ptr(0x208).unwrap();
    // The function: the destination itself, MK_S_HIM; reserved FALSE and
    // a NULL out refused.
    let line = windows("mkrel sibling-dirs ");
    assert!(line.starts_with("mkrel sibling-dirs hr=000401e5 mksys=2 dn-hr=00000000 dn=C:\\a\\d\\e.txt | prefix hr=800401ee mk=null"), "{line}");
    assert_eq!(call(&ctx, &mut m, "MonikerRelativePathTo", &[source, destination, OUT, 1]), MK_S_HIM);
    assert_eq!(m.read_ptr(OUT as u32).unwrap(), destination);
    assert_eq!(call(&ctx, &mut m, "MonikerCommonPrefixWith", &[source, destination, OUT]), MK_E_NOPREFIX);
    assert_eq!(m.read_ptr(OUT as u32).unwrap(), 0);
    assert!(windows("mkrel reserved-false ").starts_with("mkrel reserved-false hr=80070057 mk=null"));
    m.write_ptr(OUT as u32, 0xAAAA).unwrap();
    assert_eq!(call(&ctx, &mut m, "MonikerRelativePathTo", &[source, destination, OUT, 0]), E_INVALIDARG);
    assert_eq!(m.read_ptr(OUT as u32).unwrap(), 0);
    assert_eq!(format!("mkrel nullout hr={:08x}", call(&ctx, &mut m, "MonikerRelativePathTo", &[source, source, 0, 1])), windows("mkrel nullout"));
    // The method: a new file moniker of the relative path.
    assert_eq!(call(&ctx, &mut m, "Mk_RelativePathTo", &[source, destination, OUT]), S_OK);
    let relative = m.read_ptr(OUT as u32).unwrap();
    assert_eq!(String::from_utf16_lossy(&super::super::moniker::file_path(&ctx, relative).unwrap()), "..\\..\\d\\e.txt");
}
