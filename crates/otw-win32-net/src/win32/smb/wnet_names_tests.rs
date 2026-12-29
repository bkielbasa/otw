//! WNetGetUniversalName and WNetGetResourceInformation replayed against
//! what Windows answered (`testdata/lo2712-windows.txt`,
//! `scripts/windows-oracle/lo2712.c`), in a 64-bit and a 32-bit process,
//! with a test server's `C$` for the runner's own; and a 64-bit program's
//! pointers above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{High, Sparse};
use crate::win32::smb::{redirector, testserver, tests::machine};

const WINDOWS: &str = include_str!("testdata/lo2712-windows.txt");

const NAME: u32 = 0x1000;
const PROVIDER_NAME: u32 = 0x1800;
const RESOURCE: u32 = 0x2000;
const SIZE: u32 = 0x3000;
const SYSTEM: u32 = 0x3010;
const BUFFER: u32 = 0x10000;
const FILL: u8 = 0xCC;

/// Windows' lines of the probe of one width.
fn windows(x64: bool) -> impl Iterator<Item = &'static str> {
    let of = |name: &str| WINDOWS.split(name).nth(1).unwrap();
    let part = if x64 { of("[x64]\n").split("[x86]").next().unwrap() } else { of("[x86]\n") };
    part.lines().filter(|line| !line.is_empty())
}

/// The name a line of the probe asked about (`NAMES` and `mapped` there).
fn name_of(tag: &str) -> Option<&'static str> {
    Some(match tag {
        "file" => r"C:\Windows\win.ini",
        "none" => r"C:\Windows\no-such-file.odt",
        "root" => r"C:\",
        "drive" => "C:",
        "sizes-local" => r"C:\Windows",
        "missing" => r"Q:\none.odt",
        "sizes-missing" => r"Q:\a",
        "slashes" => "C:/Windows/win.ini",
        "polish" => "C:\\Zażółć.odt",
        "unc" => r"\\localhost\C$\Windows\win.ini",
        "sizes-unc" | "type9-unc" | "provider-unc" => r"\\localhost\C$\Windows",
        "uncslashes" => "//localhost/C$/Windows",
        "share" => r"\\localhost\C$",
        "shareslash" => r"\\localhost\C$\",
        "server" => r"\\localhost",
        "serverslash" => r"\\localhost\",
        "noserveralone" => r"\\no-such-server-2712",
        "long" => r"\\?\C:\Windows",
        "longunc" => r"\\?\UNC\localhost\C$\Windows",
        "relative" => "a.odt",
        "rooted" => r"\Windows",
        "empty" => "",
        "zfile" => r"Z:\Windows\win.ini",
        "znone" => r"Z:\no\such.odt",
        "zroot" => r"Z:\",
        "zdrive" => "Z:",
        "zlower" => r"z:\Windows",
        "znoslash" => "Z:Windows",
        "zforward" => "Z:/Windows/win.ini",
        "zdots" => r"Z:\Windows\..\a.odt",
        "zsizes" | "znosize" | "znobuffer" => r"Z:\Windows",
        "null" => return None,
        _ => panic!("no name for {tag}"),
    })
}

/// A process of either width with Z: mapped to `\\localhost\C$`.
fn process(x64: bool) -> (ApiContext, Sparse) {
    let (state, ctx, _) = machine(true);
    state.lock().unwrap().shares.insert("c$".into(), testserver::Share::new().dir("Windows"));
    redirector::connect_for_tests(move |server| {
        if server == "localhost" {
            Ok(Box::new(testserver::Connection::new(state.clone())) as Box<_>)
        } else {
            Err(errors::BAD_NETPATH)
        }
    });
    ctx.shared.borrow_mut().x64 = x64;
    let redirector = crate::win32::netfs::redirector().unwrap();
    redirector.add_connection(&Caller::of(&ctx), Some('Z'), r"\\localhost\C$", None, None).expect("Z: is mapped");
    (ctx, Sparse::new(if x64 { 8 } else { 4 }))
}

/// The value of `key=` in a line.
fn value<'a>(line: &'a str, key: &str) -> &'a str {
    line.split(&format!(" {key}=")).nth(1).unwrap_or_else(|| panic!("{key} in {line}")).split(' ').next().unwrap()
}

fn pointer(memory: &mut Sparse, at: u32) -> u32 {
    memory.read_ptr_at(at.into()).unwrap() as u32
}

/// A string of the buffer as the probe prints it: its text and offset.
fn shown(memory: &mut Sparse, key: &str, at: u32, wide: bool) -> String {
    if at == 0 {
        return format!(" {key}=NULL");
    }
    let text = read_text_at(memory, at.into(), wide);
    let offset = at - BUFFER;
    match key {
        "comment" => format!(" comment=len{}@{offset}", text.len()),
        _ => format!(" {key}=\"{}\"@{offset}", text.replace('\\', "\\\\")),
    }
}

/// OTW's answer to a line's call, as the probe prints it (the last error
/// after a success, which Windows leaves at whatever it was, and whether
/// the buffer was touched by a failure left out).
fn answer(ctx: &ApiContext, memory: &mut Sparse, line: &str) -> String {
    let (call, _) = line.split_once(" -> ").unwrap();
    let mut words = call.split(' ');
    let whole = words.next().unwrap();
    let (kind, tag) = whole.split_once('-').unwrap();
    let (tag, suffix) = tag.rsplit_once('-').unwrap();
    let wide = suffix == "w";
    let name = name_of(tag);
    if let Some(name) = name {
        write_text_at(memory, NAME.into(), name, wide);
    }
    let name = if name.is_some() { NAME } else { 0 };
    let size: i32 = value(call, "size").parse().unwrap();
    let _ = memory.write_u32(SIZE, size as u32);
    let size_at = if size == -1 { 0 } else { SIZE };
    let buffer = if value(call, "buffer") == "1" { BUFFER } else { 0 };
    let _ = memory.write_bytes(BUFFER, &[FILL; 512]);
    let run = |memory: &mut Sparse, name: &str, args: [u32; 4]| {
        ctx.shared.borrow_mut().last_error = 48879;
        super::super::wnet::call(ctx, memory, &format!("{name}{}", if wide { "W" } else { "A" }), &args.map(u64::from)).unwrap()
    };
    let ptr = memory.ptr_size();
    let told = |memory: &mut Sparse, code: u64| {
        let error = ctx.shared.borrow().last_error;
        assert_eq!(u64::from(error), if code == 0 { 48879 } else { code }, "{line}: the last error");
        let size = if size == -1 { -1 } else { memory.read_u32(SIZE).unwrap() as i32 };
        if code != 0 {
            assert_eq!(memory.read_bytes(BUFFER, 512).unwrap(), [FILL; 512], "{line}: the buffer of a failure");
        }
        format!("{call} -> {code} size={size}")
    };
    if kind == "uni" {
        let level: u32 = value(call, "level").parse().unwrap();
        let code = run(memory, "WNetGetUniversalName", [name, level, buffer, size_at]);
        let mut out = told(memory, code);
        if code == 0 {
            for (i, key) in ["universal", "connection", "remaining"].into_iter().take(if level == 1 { 1 } else { 3 }).enumerate() {
                let at = pointer(memory, BUFFER + i as u32 * ptr);
                out += &shown(memory, key, at, wide);
            }
        }
        return out;
    }
    let _ = memory.write_bytes(RESOURCE, &[0; 48]);
    let _ = memory.write_u32(RESOURCE + 4, value(call, "type").parse().unwrap());
    let _ = memory.write_ptr(RESOURCE + 16 + ptr, name.into());
    if tag == "provider-unc" {
        write_text_at(memory, PROVIDER_NAME.into(), "No Such Provider", wide);
        let _ = memory.write_ptr(RESOURCE + 16 + 3 * ptr, PROVIDER_NAME.into());
    }
    let _ = memory.write_ptr(SYSTEM, 0x77);
    let mut code = run(memory, "WNetGetResourceInformation", [RESOURCE, buffer, size_at, SYSTEM]);
    // The runner's share has a comment of 13 characters, OTW's none: the
    // same again with one.
    if line.contains("comment=len13") || line.contains(" -> 234 ") {
        let _ = memory.write_u32(SIZE, size as u32);
        let _ = memory.write_bytes(BUFFER, &[FILL; 512]);
        let mut named = network_name(ctx, name_of(tag).unwrap()).unwrap_or_else(|error| panic!("{line}: {error}"));
        named.comment = "x".repeat(13);
        code = tell(memory, BUFFER.into(), SIZE.into(), SYSTEM.into(), &named, wide).into();
        ctx.shared.borrow_mut().last_error = if code == 0 { 48879 } else { code as u32 };
    }
    let mut out = told(memory, code);
    let system = pointer(memory, SYSTEM);
    if code != 0 {
        return out + if system == 0x77 { " system=untouched" } else if system == 0 { " system=NULL" } else { " system=set" };
    }
    let field = |memory: &mut Sparse, i: u32| memory.read_u32(BUFFER + 4 * i).unwrap();
    out += &format!(" scope={} type={} display={} usage={:#x}", field(memory, 0), field(memory, 1), field(memory, 2), field(memory, 3));
    for (i, key) in ["local", "remote", "comment", "provider"].into_iter().enumerate() {
        let at = pointer(memory, BUFFER + 16 + i as u32 * ptr);
        out += &shown(memory, key, at, wide);
    }
    out + &shown(memory, "system", system, wide)
}

/// Windows' line without what [`answer`] leaves out.
fn windows_answer(line: &str) -> String {
    let words = line.split(' ').filter(|word| !word.starts_with("le=") && !word.starts_with("touched="));
    words.collect::<Vec<_>>().join(" ")
}

#[test]
fn names_on_the_network_are_told_as_windows_tells_them() {
    for x64 in [true, false] {
        let (ctx, mut memory) = process(x64);
        let mut count = 0;
        for line in windows(x64) {
            assert_eq!(answer(&ctx, &mut memory, line), windows_answer(line), "64-bit: {x64}");
            count += 1;
        }
        assert_eq!(count, if x64 { 83 } else { 20 });
    }
}

/// What LibreOffice needed as it started with a document: an error for a
/// path of a local drive, not a success with nothing filled in; and with
/// OTW's own share, whose comment is empty, every pointer filled in.
#[test]
fn a_local_path_is_an_error_and_a_success_leaves_no_null_name() {
    for x64 in [true, false] {
        let (ctx, mut m) = process(x64);
        let ptr = m.ptr_size();
        let mut call = |m: &mut Sparse, name: &str, first: u32, second: u32, buffer: u32, last: u32| {
            super::super::wnet::call(&ctx, m, name, &[first, second, buffer, last].map(u64::from)).unwrap()
        };
        let _ = m.write_u32(SIZE, 1024);
        write_text_at(&mut m, NAME.into(), r"C:\Work\in.odt", true);
        assert_eq!(call(&mut m, "WNetGetUniversalNameW", NAME, 1, BUFFER, SIZE), errors::NOT_CONNECTED.into());
        let _ = m.write_bytes(RESOURCE, &[0; 48]);
        let _ = m.write_ptr(RESOURCE + 16 + ptr, NAME.into());
        assert_eq!(call(&mut m, "WNetGetResourceInformationW", RESOURCE, BUFFER, SIZE, SYSTEM), errors::BAD_NET_NAME.into());
        write_text_at(&mut m, NAME.into(), r"\\localhost\C$\in.odt", true);
        assert_eq!(call(&mut m, "WNetGetResourceInformationW", RESOURCE, BUFFER, SIZE, SYSTEM), 0);
        let mut text = |at: u32| {
            let at = pointer(&mut m, at);
            assert_ne!(at, 0);
            read_text_at(&mut m, at.into(), true)
        };
        let found = [1, 2, 3].map(|i| text(BUFFER + 16 + i * ptr));
        assert_eq!(found, [r"\\localhost\C$", "", PROVIDER]);
        assert_eq!(text(SYSTEM), r"\in.odt");
        // A share the server has not.
        write_text_at(&mut m, NAME.into(), r"\\localhost\none\in.odt", true);
        assert_eq!(call(&mut m, "WNetGetResourceInformationW", RESOURCE, BUFFER, SIZE, SYSTEM), errors::BAD_NET_NAME.into());
    }
}

/// Every pointer whole: names, buffers and outs above 4 GiB, and the
/// strings' pointers written into them.
#[test]
fn a_64_bit_programs_pointers_above_4_gib_are_whole() {
    const H: u64 = 0x8_0000_0000;
    const NAME: u64 = H + 0x100;
    const RESOURCE: u64 = H + 0x400;
    const BUFFER: u64 = H + 0x1000;
    const SIZE: u64 = H + 0x500;
    const SYSTEM: u64 = H + 0x510;
    let (ctx, _) = process(true);
    let mut m = High::new();
    for (suffix, wide) in [("W", true), ("A", false)] {
        let mut mpr = |m: &mut High, name: &str, args: [u64; 4]| {
            let import = crate::kernel::pe::ImportName::ByName(format!("{name}{suffix}"));
            crate::win32::x64::call(&ctx, m, "mpr.dll", &import, &crate::kernel::syscall::Args::new(args.to_vec(), true), 0).unwrap().value
        };
        write_text_at(&mut m, NAME, r"Z:\a.odt", wide);
        m.write_u32_at(SIZE, 0x400).unwrap();
        assert_eq!(mpr(&mut m, "WNetGetUniversalName", [NAME, 2, BUFFER, SIZE]), 0, "{suffix}");
        let names = [0, 8, 16].map(|at| m.read_u64_at(BUFFER + at).unwrap()).map(|at| read_text_at(&mut m, at, wide));
        assert_eq!(names, [r"\\localhost\C$\a.odt", r"\\localhost\C$", r"\a.odt"]);
        write_text_at(&mut m, NAME, r"\\localhost\C$\a.odt", wide);
        m.write_bytes_at(RESOURCE, &[0; 48]).unwrap();
        m.write_u64_at(RESOURCE + 24, NAME).unwrap();
        assert_eq!(mpr(&mut m, "WNetGetResourceInformation", [RESOURCE, BUFFER, SIZE, SYSTEM]), 0, "{suffix}");
        let names = [BUFFER + 24, BUFFER + 40, SYSTEM].map(|at| m.read_u64_at(at).unwrap()).map(|at| read_text_at(&mut m, at, wide));
        assert_eq!(names, [r"\\localhost\C$", PROVIDER, r"\a.odt"]);
    }
    let written = (0..0x1_0000u32).any(|at| m.low.memory.0.contains_key(&at));
    assert!(!written, "written at the low halves");
}
