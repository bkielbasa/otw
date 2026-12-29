//! NtQueryEaFile and NtSetEaFile as `ea2694.c` calls them on a FAT32
//! volume, against what Windows printed (`testdata/ea2694-windows.txt`,
//! #2694).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::query_tests::{Me, BUFFER, FOLDER, SCRATCH};
use crate::win32::GuestMemory;

const WINDOWS: &str = include_str!("../testdata/ea2694-windows.txt");
const IO: u32 = 0x2800;

/// The probe's line of one call of `function`, its status block and buffer
/// after it.
fn line(me: &mut Me, case: &str, function: &str, handle: u64, rest: &[u64]) -> String {
    let ptr = me.ptr();
    me.m.write_bytes(BUFFER, &[0xCC; 256]).unwrap();
    me.m.write_ptr(IO, 0x1111_1111).unwrap();
    me.m.write_ptr(IO + ptr, 0x2222).unwrap();
    let args: Vec<u64> = [handle, u64::from(IO)].into_iter().chain(rest.iter().copied()).collect();
    let status = me.nt(function, &args);
    let io = me.m.read_ptr(IO).unwrap() as u32;
    let information = me.m.read_ptr(IO + ptr).unwrap();
    let kept = me.m.read_bytes(BUFFER, 256).unwrap().iter().all(|&b| b == 0xCC);
    format!("fat32-{case} status=0x{status:08x} io=0x{io:08x}/0x{information:x} buffer={}", if kept { "as-it-was" } else { "written" })
}

#[test]
fn a_volume_without_extended_attributes_refuses_them_as_a_fat32_one_does() {
    for wide in [false, true] {
        let mut me = Me::new("ea2694", wide);
        let file = me.file("ea2694.txt", 0xC000_0000, 7, 2, 0);
        // (The probe's own folder stands for its `ea2694.dir`.)
        let folder = me.open(FOLDER, 0xC000_0000, 7, 3, 0x0200_0000);
        let narrow = me.file("ea2694.txt", 0x80, 7, 3, 0);
        let event = me.call("CreateEventW", &[0, 1, 0, 0]);
        let names = u64::from(SCRATCH);
        me.m.write_bytes(SCRATCH, &[0, 0, 0, 0, 4, b'N', b'A', b'M', b'E', 0]).unwrap();
        let one = u64::from(SCRATCH + 0x40);
        me.m.write_bytes(SCRATCH + 0x40, b"\0\0\0\0\0\x04\x05\0NAME\0value").unwrap();
        let buffer = u64::from(BUFFER);
        let mut lines = Vec::new();
        for (case, handle, size, names, length) in [
            ("query-none", file, 256, 0, 0),
            ("query-none-named", file, 256, names, 10),
            ("query-none-small", file, 4, 0, 0),
            ("query-none-nothing", file, 0, 0, 0),
            ("query-folder", folder, 256, 0, 0),
            ("query-no-right", narrow, 256, 0, 0),
            ("query-bad-handle", 0x12344, 256, 0, 0),
            ("query-null-handle", 0, 256, 0, 0),
            ("query-event", event, 256, 0, 0),
        ] {
            let at = if size == 0 { 0 } else { buffer };
            lines.push(line(&mut me, case, "NtQueryEaFile", handle, &[at, size, 0, names, length, 0, 1]));
        }
        for (case, handle, size) in [
            ("set-nothing", file, 0),
            ("set-short", file, 3),
            ("set-no-right", narrow, 18),
            ("set-bad-handle", 0x12344, 18),
            ("set-event", event, 18),
            ("set-one", file, 18),
            ("set-folder", folder, 18),
        ] {
            lines.push(line(&mut me, case, "NtSetEaFile", handle, &[one, size]));
        }
        assert_eq!(lines, WINDOWS.lines().filter(|l| l.starts_with("fat32-")).collect::<Vec<_>>(), "wide {wide}");
    }
}

#[test]
fn the_zw_names_are_the_same_calls() {
    let mut me = Me::new("ea2694zw", true);
    let file = me.file("ea2694.txt", 0xC000_0000, 7, 2, 0);
    for (function, rest) in [("ZwQueryEaFile", &[0u64; 7][..]), ("ZwSetEaFile", &[0; 2])] {
        assert!(line(&mut me, "zw", function, file, rest).starts_with("fat32-zw status=0xc0000010 "), "{function}");
    }
}
