//! GetIconInfoEx's resource id and names (#2111), replayed from Windows:
//! `scripts/windows-oracle/icon2111.c`, run 51758548636 of bkielbasa/otw
//! on Windows Server 2025 and Server 2022 (x64), which printed the same
//! but for the bytes ExA leaves past its module name's NUL; kept as
//! `testdata/icon2111-windows.txt` (Server 2025).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::icon_files_tests::line;
use super::icon_loaded_tests::{call, group, image_of, module_with, process, BYTES, INFO, MODULE};
use super::icon_planes::{icon_info, icon_planes};
use crate::win32::{nt6::testing::Sparse, ApiContext, GuestMemory};

/// The probe's GetIconInfoEx line of case `name` (`ExA` or `ExW`):
/// fIcon, hot spot, wResID and its module and resource names as printed
/// (`<self>`: the program's own path).
fn measured_ex(name: &str, which: &str) -> (u32, (u32, u32), u32, String, String) {
    let words: Vec<&str> = line(name, which).split_whitespace().collect();
    let after = |key: &str| words[words.iter().position(|w| *w == key).unwrap() + 1];
    let hot = after("hot").split_once(',').unwrap();
    let text = |w: &str| w.trim_matches('"').to_string();
    (after("fIcon").parse().unwrap(), (hot.0.parse().unwrap(), hot.1.parse().unwrap()), after("wResID").parse().unwrap(), text(after("mod")), text(after("res")))
}

/// GetIconInfoExA or ExW (`wide`) of `icon` as [`measured_ex`] says it,
/// `program` printed `<self>`; and the module name's bytes as ExA wrote
/// them.
fn ex_of(ctx: &ApiContext, memory: &mut Sparse, icon: u32, wide: bool, program: &str) -> ((u32, (u32, u32), u32, String, String), Vec<u8>) {
    let ptr = memory.ptr_size() as u32;
    let size = (16 + 2 * ptr + 2 + 520 * if wide { 2 } else { 1 }).next_multiple_of(ptr);
    memory.write_bytes(INFO, &vec![0xAB; size as usize]);
    memory.write_u32(INFO, size);
    // (GetIconInfoExA and ExW answer by `icon_info`, in comctl32's crate.)
    assert!(icon_info(ctx, memory, icon, u64::from(INFO), Some(wide)), "{icon:x} wide {wide}");
    let names = INFO + 16 + 2 * ptr;
    let text = |memory: &mut Sparse, at: u32| -> String {
        let bytes = memory.read_bytes(at, 260 * if wide { 2 } else { 1 }).unwrap();
        let text = if wide {
            let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            String::from_utf16_lossy(&units)
        } else {
            String::from_utf8_lossy(&bytes[..bytes.iter().position(|&b| b == 0).unwrap()]).into_owned()
        };
        if !text.is_empty() && text == program { "<self>".into() } else { text }
    };
    let module = text(memory, names + 2);
    let resource = text(memory, names + 2 + 260 * if wide { 2 } else { 1 });
    let bytes = memory.read_bytes(names + 2, 260).unwrap();
    let read = |memory: &mut Sparse, at: u32| memory.read_u32(INFO + at).unwrap();
    ((read(memory, 4), (read(memory, 8), read(memory, 12)), memory.read_bytes(names, 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as u32).unwrap(), module, resource), bytes)
}

/// #2111: GetIconInfoEx of an icon or cursor of a module's resources
/// says which: wResID its id (0 for a name), szModName the module's
/// whole path (GetModuleFileNameW's; the system's icons `USER32`),
/// szResName its name as the program gave it (empty for an id); ExA's
/// module name has a NUL for its second character ("D" of "D:\a\...",
/// the rest after it). A copy says nothing. A cbSize too small: FALSE,
/// ERROR_INVALID_PARAMETER. (An icon of an image's bytes says nothing
/// either: `icon_loaded_tests`.)
#[test]
fn get_icon_info_ex_says_which_resource_of_which_module() {
    const PROGRAM: &str = "C:\\Probe\\icon2111.exe";
    let pal4 = image_of("pal4");
    let mut cursor = vec![3u8, 0, 5, 0];
    cursor.extend(&pal4);
    for (ptr, named) in [(4, false), (8, false), (4, true), (8, true)] {
        let (mut ctx, mut memory) = process(ptr);
        ctx.image_base = MODULE;
        ctx.shared.borrow_mut().program_path = PROGRAM.as_bytes().to_vec();
        // The icon group by id 1 or by a string name: its entry's high
        // bit, where its text is.
        let group_name = if named { 0x8000_0000 | 0x800 } else { 1 };
        module_with(&mut memory, &[(14, group_name, group(4, pal4.len() as u32, false)), (3, 1, pal4.clone()), (12, 7, group(4, cursor.len() as u32, true)), (1, 1, cursor.clone())]);
        let text: Vec<u8> = [9u16].into_iter().chain("NAMED2111".encode_utf16()).flat_map(|u| u.to_le_bytes()).collect();
        memory.write_bytes(MODULE + 0x1000 + 0x800, &text);
        memory.write_bytes(BYTES, b"Named2111\0");
        let first_icon = call(&ctx, &mut memory, "USER32.dll", "LoadIconA", &[MODULE, if named { BYTES } else { 1 }]);
        let loaded = if named {
            vec![("loadicon-name", first_icon), ("loadimage-name-0", call(&ctx, &mut memory, "USER32.dll", "LoadImageA", &[MODULE, BYTES, 1, 0, 0, 0]))]
        } else {
            vec![
                ("loadicon-id", first_icon),
                ("loadimage-id-16", call(&ctx, &mut memory, "USER32.dll", "LoadImageA", &[MODULE, 1, 1, 16, 16, 0])),
                ("loadcursor-id", call(&ctx, &mut memory, "USER32.dll", "LoadCursorA", &[MODULE, 7])),
                ("copyicon-of-id", call(&ctx, &mut memory, "USER32.dll", "CopyIcon", &[first_icon])),
                ("loadicon-system", call(&ctx, &mut memory, "USER32.dll", "LoadIconA", &[0, 32512])),
            ]
        };
        for (name, icon) in loaded {
            assert_ne!(icon, 0, "{name}");
            assert!(icon_planes(&ctx, icon).is_some() || ctx.shared.borrow().gui.icons.contains_key(&icon), "{name}: an icon OTW has");
            let (got, bytes) = ex_of(&ctx, &mut memory, icon, true, PROGRAM);
            assert_eq!(got, measured_ex(name, "ExW"), "{name} ExW ({ptr}-byte pointers)");
            let (got, a_bytes) = ex_of(&ctx, &mut memory, icon, false, PROGRAM);
            let (is_icon, hot, id, module, resource) = measured_ex(name, "ExA");
            // ExA's module: its first character alone, as Windows gives it
            // ("D" of the runner's "D:\a\...": here "C" of PROGRAM's).
            let first = |text: &str| text.chars().next().map(String::from).unwrap_or_default();
            let whole = match measured_ex(name, "ExW").3.as_str() {
                "<self>" => PROGRAM.to_string(),
                other => other.to_string(),
            };
            assert_eq!(module.chars().count(), usize::from(!whole.is_empty()), "{name}: Windows' ExA module one character");
            if whole != PROGRAM {
                assert_eq!(module, first(&whole), "{name}");
            }
            assert_eq!((got.0, got.1, got.2, got.3.clone(), got.4), (is_icon, hot, id, first(&whole), resource), "{name} ExA");
            let full = String::from_utf16_lossy(&bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect::<Vec<_>>());
            if full.len() > 1 {
                let mut expected = full.into_bytes();
                expected[1] = 0;
                assert_eq!(&a_bytes[..expected.len()], &expected[..], "{name}: the rest of ExA's module after its NUL");
            }
        }
        // Too small a cbSize.
        memory.write_u32(INFO, if ptr == 8 { 559 } else { 547 });
        assert!(!icon_info(&ctx, &mut memory, first_icon, u64::from(INFO), Some(false)));
        assert_eq!(ctx.shared.borrow().last_error, 87);
        assert!(line("loadicon-id", "ExA cbSize-1").ends_with("0 error 87"));
    }
}
