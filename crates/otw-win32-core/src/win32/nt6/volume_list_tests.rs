//! The volumes listed (#2163) against Windows' answers (`reg2162.c`
//! `vol-*`, `testdata/reg2162-windows.txt`): FindFirstVolumeW,
//! FindNextVolumeW, FindVolumeClose and GetVolumePathNamesForVolumeNameW,
//! and GLib's way through them, with a 64-bit program's buffers above
//! 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::High;
use crate::win32::GuestMemoryAt;

const WINDOWS: &str = include_str!("../testdata/reg2162-windows.txt");
const HEAP: u64 = 0x8_0000_0000;
/// C: and D:, as the runner had them.
const DRIVES: u32 = 1 << 2 | 1 << 3;

fn measured(prefix: &str) -> &'static str {
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix)).unwrap_or_else(|| panic!("{prefix} measured"))
}

fn last_error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

fn x64() -> ApiContext {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx
}

/// A volume name's shape as the probe printed it.
fn shape(name: &str) -> String {
    let mut in_guid = false;
    name.chars()
        .map(|c| {
            in_guid = (in_guid || c == '{') && c != '}';
            if in_guid && c.is_ascii_hexdigit() { 'x' } else { c }
        })
        .collect()
}

fn text(m: &mut High, at: u64) -> String {
    read_text_at(m, at, true)
}

#[test]
fn the_first_volume_needs_room_for_its_name() {
    let ctx = x64();
    let mut m = High::new();
    for room in [49u32, 48, 1, 0] {
        write_text_at(&mut m, HEAP, "#", true);
        set_error(&ctx, 0);
        assert_eq!(find_first(&ctx, &mut m, HEAP, room, true, DRIVES), u64::from(u32::MAX), "{room}");
        assert_eq!(last_error(&ctx), ERROR_FILENAME_EXCED_RANGE);
        assert_eq!(text(&mut m, HEAP), "#", "left as it was");
        assert_eq!(measured(&format!("vol-first room={room} ")), "ret=invalid gle=206 first=0023");
    }
    let search = find_first(&ctx, &mut m, HEAP, 50, true, DRIVES);
    assert_ne!(search, u64::from(u32::MAX));
    assert_eq!(last_error(&ctx), ERROR_MORE_DATA, "even so");
    let name = text(&mut m, HEAP);
    assert_eq!(name, volume_name(b'C'));
    assert_eq!(measured("vol-first room=50 "), format!("ret=handle gle=234 text={}", shape(&name)));
    assert_eq!(measured("vol-c-listed "), "at=0", "C:'s first");
}

#[test]
fn glibs_listing_goes_through_each_drives_volume_and_its_path() {
    // FindFirstVolumeW(name, MAX_PATH); for each: the paths' length
    // (GetVolumePathNamesForVolumeNameW(name, NULL, 0, &n), FALSE and
    // ERROR_MORE_DATA), the paths; FindNextVolumeW until
    // ERROR_NO_MORE_FILES; FindVolumeClose.
    let ctx = x64();
    let mut m = High::new();
    let (name, paths, length) = (HEAP, HEAP + 0x1000, HEAP + 0x2000);
    let search = find_first(&ctx, &mut m, name, 260, true, DRIVES) as u32;
    let mut seen = Vec::new();
    loop {
        let volume = text(&mut m, name);
        m.write_u32_at(length, 77).unwrap();
        assert_eq!(path_names(&ctx, &mut m, &[name, 0, 0, length], true, DRIVES), 0);
        assert_eq!((last_error(&ctx), m.read_u32_at(length)), (ERROR_MORE_DATA, Some(5)), "{volume}");
        assert_eq!(measured("vol-paths c-0 "), "room=0 ret=0 gle=234 len=5");
        assert_eq!(path_names(&ctx, &mut m, &[name, paths, 5, length], true, DRIVES), 1);
        assert_eq!(last_error(&ctx), ERROR_MORE_DATA, "as Windows sets it");
        let units: Vec<u16> = (0..5).map(|i| u16::from_le_bytes(m.read_bytes_at(paths + 2 * i, 2).unwrap().try_into().unwrap())).collect();
        seen.push(String::from_utf16_lossy(&units));
        set_error(&ctx, 0);
        if find_next(&ctx, &mut m, search, name, 260, true, DRIVES) == 0 {
            break;
        }
        assert_eq!(last_error(&ctx), 0, "a volume found leaves the last error");
    }
    assert_eq!(seen, ["C:\\\0\0", "D:\\\0\0"]);
    assert_eq!(measured("vol-paths list-0 "), "room=512 ret=1 gle=234 len=5 text=C:\\||");
    assert_eq!(measured("vol-paths list-1 "), "room=512 ret=1 gle=234 len=5 text=D:\\||");
    assert_eq!(last_error(&ctx), ERROR_NO_MORE_FILES);
    assert!(measured("vol-next end ").starts_with("gle=18 "));
    // Again at the end: the same.
    assert_eq!(find_next(&ctx, &mut m, search, name, 260, true, DRIVES), 0);
    assert_eq!(last_error(&ctx), ERROR_NO_MORE_FILES);
    assert_eq!(measured("vol-next again "), "ret=0 gle=18");
    // FindVolumeClose: TRUE, then the handle is none.
    let close = |m: &mut High| call(&ctx, m, "FindVolumeClose", &[u64::from(search)]);
    assert_eq!(close(&mut m), Some(1));
    assert_eq!(measured("vol-close "), "ret=1 gle=0");
    assert_eq!(close(&mut m), Some(0));
    assert_eq!(last_error(&ctx), ERROR_INVALID_HANDLE);
}

#[test]
fn a_next_name_without_room_leaves_the_search_where_it_was() {
    let ctx = x64();
    let mut m = High::new();
    let search = find_first(&ctx, &mut m, HEAP, 50, true, DRIVES) as u32;
    for room in [10u32, 49] {
        write_text_at(&mut m, HEAP, "#", true);
        set_error(&ctx, 0);
        assert_eq!(find_next(&ctx, &mut m, search, HEAP, room, true, DRIVES), 0);
        assert_eq!(last_error(&ctx), ERROR_FILENAME_EXCED_RANGE);
        assert_eq!(text(&mut m, HEAP), "#");
        assert_eq!(measured(&format!("vol-next room={room} ")), "ret=0 gle=206 first=0023");
    }
    set_error(&ctx, 0);
    assert_eq!(find_next(&ctx, &mut m, search, HEAP, 50, true, DRIVES), 1);
    assert_eq!(text(&mut m, HEAP), volume_name(b'D'), "the second volume, not the third");
    assert!(measured("vol-next room=50 ").starts_with("ret=1 gle=0 ") && measured("vol-next room=50 ").ends_with("second=yes"));
}

#[test]
fn path_names_answer_each_room_and_name_as_windows() {
    let ctx = x64();
    let mut m = High::new();
    let (volume, paths, length) = (HEAP, HEAP + 0x1000, HEAP + 0x2000);
    write_text_at(&mut m, volume, &volume_name(b'C'), true);
    for room in [512u32, 5, 4, 3, 1, 0] {
        let line = measured(&format!("vol-paths c-{room} "));
        let units: Vec<u8> = "########".encode_utf16().flat_map(u16::to_le_bytes).collect();
        m.write_bytes_at(paths, &units).unwrap();
        m.write_u32_at(length, 77).unwrap();
        set_error(&ctx, 0);
        let ret = path_names(&ctx, &mut m, &[volume, if room == 0 { 0 } else { paths }, u64::from(room), length], true, DRIVES);
        let len = m.read_u32_at(length).unwrap();
        let mut ours = format!("room={room} ret={ret} gle={} len={len}", last_error(&ctx));
        let shown = |m: &mut High, n: u32| -> String {
            (0..n).map(|i| u16::from_le_bytes(m.read_bytes_at(paths + 2 * u64::from(i), 2).unwrap().try_into().unwrap())).map(|u| if u == 0 { '|' } else { char::from_u32(u32::from(u)).unwrap() }).collect()
        };
        if ret == 1 {
            ours += &format!(" text={}", shown(&mut m, len));
        } else if room != 0 {
            ours += &format!(" left={}", shown(&mut m, (room + 1).min(8)));
        }
        assert_eq!(ours, line, "room {room}");
    }
    // Names that are no volume's: the length and the buffer left alone.
    let mut other = volume_name(b'C');
    other.pop();
    let upper = volume_name(b'C').to_uppercase();
    for (tag, name) in [
        ("c-noslash", other.as_str()),
        ("c-upper", upper.as_str()),
        ("unknown", "\\\\?\\Volume{00000000-0000-0000-0000-000000000000}\\"),
        ("drive", "C:\\"),
        ("empty", ""),
    ] {
        write_text_at(&mut m, volume, name, true);
        m.write_u32_at(length, 77).unwrap();
        let ret = path_names(&ctx, &mut m, &[volume, paths, 512, length], true, DRIVES);
        let ours = format!("room=512 ret={ret} gle={} len={} left=########", last_error(&ctx), m.read_u32_at(length).unwrap());
        assert_eq!(ours, measured(&format!("vol-paths {tag} ")), "{tag}");
    }
    // No length pointer: TRUE all the same.
    write_text_at(&mut m, volume, &volume_name(b'C'), true);
    assert_eq!(path_names(&ctx, &mut m, &[volume, paths, 64, 0], true, DRIVES), 1);
    assert_eq!(measured("vol-paths nolen "), "ret=1 gle=234");
}

#[test]
fn the_ansi_forms_and_the_dispatch_take_the_same_way() {
    let ctx = x64();
    let mut m = High::new();
    // The dispatch's functions and their argument counts.
    for (name, count) in [("FindFirstVolumeW", 2), ("FindFirstVolumeA", 2), ("FindNextVolumeW", 3), ("FindVolumeClose", 1), ("GetVolumePathNamesForVolumeNameW", 4)] {
        assert_eq!(arg_count(name), Some(count), "{name}");
    }
    assert_eq!(call(&ctx, &mut m, "FindFirstVolumeW", &[HEAP, 49]), Some(u64::from(u32::MAX)));
    assert_eq!(last_error(&ctx), ERROR_FILENAME_EXCED_RANGE);
    let search = find_first(&ctx, &mut m, HEAP, 50, false, DRIVES);
    assert_eq!(read_text_at(&mut m, HEAP, false), volume_name(b'C'));
    write_text_at(&mut m, HEAP + 0x100, &volume_name(b'D'), false);
    assert_eq!(path_names(&ctx, &mut m, &[HEAP + 0x100, HEAP + 0x200, 5, 0], false, DRIVES), 1);
    assert_eq!(m.read_bytes_at(HEAP + 0x200, 5).unwrap(), b"D:\\\0\0");
    assert_eq!(call(&ctx, &mut m, "FindVolumeClose", &[search]), Some(1));
    // A 64-bit program's import: INVALID_HANDLE_VALUE all ones; a 32-bit
    // one's reaches it too.
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    let import = ImportName::ByName("FindFirstVolumeW".into());
    let outcome = SystemCalls::call(&ctx, &mut m, "KERNEL32.dll", &import, &Args::new(vec![HEAP, 49], true), 0).expect("served");
    assert_eq!(outcome.wide.unwrap_or(u64::from(outcome.value)), u64::MAX);
    let narrow = ApiContext::default();
    // (An NT program's: Windows 95 had no volume list.)
    narrow.shared.borrow_mut().needs_nt = true;
    let mut low = crate::win32::nt6::testing::Sparse::new(4);
    let outcome = SystemCalls::call(&narrow, &mut low, "KERNEL32.dll", &import, &Args::new(vec![0x100, 49], false), 0).expect("served");
    assert_eq!(outcome.value, u32::MAX);
    // No drives: no volume.
    assert_eq!(find_first(&ctx, &mut m, HEAP, 50, true, 0), u64::from(u32::MAX));
    assert_eq!(last_error(&ctx), ERROR_NO_MORE_FILES);
}

#[test]
fn a_volumes_paths_are_its_drives_root() {
    assert_eq!(volumes(DRIVES), [b'C', b'D']);
    assert_eq!(volume_paths(&volume_name(b'D'), DRIVES), Ok("D:\\\0\0".to_owned()));
    assert_eq!(volume_paths(&volume_name(b'E'), DRIVES), Err(ERROR_FILE_NOT_FOUND));
    assert_eq!(paths_in("C:\\\0\0", 5), (true, "C:\\\0\0".to_owned(), 5));
    assert_eq!(paths_in("C:\\\0\0", 3), (false, "C:\\".to_owned(), 6));
    // The name a volume has here is the one GetVolumeNameForVolumeMountPoint gives.
    assert_eq!(mount_point_volume("C:\\", DRIVES).ok().as_deref(), Some(volume_name(b'C').as_str()));
}
