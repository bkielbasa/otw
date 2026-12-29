//! SHCreateShellItemArrayFromShellItem replayed against what Windows
//! answered (`testdata/lo2712-items.txt`, `lo2712.c`), in a 64-bit and a
//! 32-bit process, each call as a program makes it; an item of the
//! program's own; pointers above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::{x64, x86, High, Sparse};

const WINDOWS: &str = include_str!("testdata/lo2712-items.txt");

const OUT: u32 = 0x3000;
const IID: u32 = 0x3100;
/// IShellItemArray, IShellItem, IUnknown, and none there is.
const ARRAY: [u8; 16] = [0x6D, 0xA7, 0x3E, 0xB6, 0x85, 0x1F, 0x6F, 0x45, 0xA1, 0x9C, 0x48, 0x15, 0x9E, 0xFA, 0x85, 0x8B];
const ITEM: [u8; 16] = [0x1E, 0x6D, 0x82, 0x43, 0x18, 0xE7, 0xEE, 0x42, 0xBC, 0x55, 0xA1, 0xE2, 0x61, 0xC3, 0x7B, 0xFE];
const UNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const OTHER: [u8; 16] = [0x78, 0x56, 0x34, 0x12, 0x34, 0x12, 0x34, 0x12, 1, 2, 3, 4, 5, 6, 7, 8];
/// SFGAO_FOLDER | SFGAO_FILESYSTEM | SFGAO_STREAM, as the probe asked.
const MASK: u64 = 0x6040_0000;

fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u64]) -> u32 {
    let import = ImportName::ByName(name.into());
    assert_eq!(SystemCalls::arg_count(ctx, dll, &import), Some(args.len()), "{name}");
    let args = if memory.ptr_size() == 8 { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&arg| arg as u32).collect::<Vec<_>>()) };
    SystemCalls::call(ctx, memory, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name}: no answer")).value
}

fn method(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u32 {
    filedialog::dispatch(ctx, memory, name, &args.iter().map(|&arg| arg as u32).collect::<Vec<_>>()).unwrap_or_else(|| panic!("{name}")).value
}

/// The array of `item`: the answer and the array.
fn array_of(ctx: &ApiContext, memory: &mut Sparse, item: u64, iid: &[u8; 16]) -> (u32, u64) {
    let _ = memory.write_bytes(IID, iid);
    let _ = memory.write_ptr(OUT, 0x77);
    let hr = call(ctx, memory, "SHELL32.dll", "SHCreateShellItemArrayFromShellItem", &[item, IID.into(), OUT.into()]);
    (hr, read_ptr(memory, OUT.into()))
}

fn name(ctx: &ApiContext, memory: &mut Sparse, item: u64, form: u64) -> String {
    assert_eq!(method(ctx, memory, "ShellItem_GetDisplayName", &[item, form, OUT.into()]), 0);
    let text = read_ptr(memory, OUT.into());
    wide_at(memory, text)
}

#[test]
fn an_array_of_one_item_answers_as_on_windows() {
    // (Whether a path is a folder is asked of the drive.)
    let root = crate::win32::crt::TestDir::drive("itemarray");
    let windows_folder = root.join("WINDOWS");
    let _ = ::std::fs::create_dir_all(&windows_folder);
    for (ctx, mut m) in [x64(), x86()] {
        let mut said = Vec::new();
        for (tag, path) in [("file", "C:\\Windows\\win.ini"), ("folder", "C:\\Windows")] {
            let item = u64::from(filedialog::create_item(&ctx, &mut m, path));
            let (hr, array) = array_of(&ctx, &mut m, item, &ARRAY);
            said.push(format!("arr-{tag} -> {hr:#x} array={} refs=+0", if array == 0 { "NULL" } else { "set" }).replace("0x0 ", "0 "));
            let hr = method(&ctx, &mut m, "ShellItemArray_GetCount", &[array, OUT.into()]);
            said.push(format!("arr-{tag} count -> {hr} {}", m.read_u32(OUT).unwrap()));
            assert_eq!(method(&ctx, &mut m, "ShellItemArray_GetItemAt", &[array, 0, OUT.into()]), 0);
            let first = read_ptr(&mut m, OUT.into());
            let which = if first == item { "same" } else { "another" };
            let (path, url) = (name(&ctx, &mut m, first, SIGDN_FILESYSPATH.into()), name(&ctx, &mut m, first, 0x8006_8000));
            said.push(format!("arr-{tag} item0 -> 0 {which} path=\"{}\" url=\"{url}\"", path.replace('\\', "\\\\")));
            assert_eq!(method(&ctx, &mut m, "ShellItem_Release", &[first]), 0);
            let hr = method(&ctx, &mut m, "ShellItemArray_GetItemAt", &[array, 1, OUT.into()]);
            said.push(format!("arr-{tag} item1 -> {hr:#x} {}", if read_ptr(&mut m, OUT.into()) == 0 { "NULL" } else { "set" }));
            for how in [1, 2] {
                let hr = method(&ctx, &mut m, "ShellItemArray_GetAttributes", &[array, how, MASK, OUT.into()]);
                said.push(format!("arr-{tag} attributes{how} -> {hr:#x} {:#x}", m.read_u32(OUT).unwrap()));
            }
            if tag == "folder" {
                said.push(format!("arr-{tag} released -> {} refs=+0", method(&ctx, &mut m, "ShellItemArray_Release", &[array])));
            }
            // The program's item is counted as before, and still its own.
            assert_eq!(method(&ctx, &mut m, "ShellItem_Release", &[item]), 0);
        }
        let item = u64::from(filedialog::create_item(&ctx, &mut m, "C:\\Windows"));
        for (tag, iid) in [("unknown", UNKNOWN), ("item", ITEM), ("other", OTHER)] {
            let (hr, array) = array_of(&ctx, &mut m, item, &iid);
            said.push(format!("arr-iid-{tag} -> {} {}", if hr == 0 { "0".into() } else { format!("{hr:#x}") }, if array == 0 { "NULL" } else { "set" }));
        }
        let expected: Vec<&str> = WINDOWS.lines().filter(|line| !line.starts_with('#')).collect();
        assert_eq!(said, expected);
        // Windows faults for these.
        assert_eq!(array_of(&ctx, &mut m, 0, &ARRAY), (E_INVALIDARG, 0));
        assert_eq!(call(&ctx, &mut m, "SHELL32.dll", "SHCreateShellItemArrayFromShellItem", &[item, IID.into(), 0]), E_INVALIDARG);
    }
}

/// What LibreOffice does with the choice of its Save dialog: the array of
/// one item it makes of GetResult's names the same path, in any language.
#[test]
fn the_name_to_save_to_is_whole_in_the_array() {
    for (ctx, mut m) in [x64(), x86()] {
        let path = "C:\\Work\\Zażółć gęślą.odt";
        let item = filedialog::create_item(&ctx, &mut m, path).into();
        let (hr, array) = array_of(&ctx, &mut m, item, &ARRAY);
        assert_eq!(hr, 0);
        assert_eq!(method(&ctx, &mut m, "ShellItem_Release", &[item]), 0);
        assert_eq!(method(&ctx, &mut m, "ShellItemArray_GetItemAt", &[array, 0, OUT.into()]), 0);
        let first = read_ptr(&mut m, OUT.into());
        assert_eq!(name(&ctx, &mut m, first, SIGDN_FILESYSPATH.into()), path);
    }
}

/// An item of the program's own is asked for its path; the IID and the out
/// pointer whole.
#[test]
fn a_programs_own_item_above_4_gib_is_asked_for_its_path() {
    const OBJECT: u64 = 0x2_0000_1000;
    const IID: u64 = 0x2_0000_2000;
    const OUT: u64 = 0x2_0000_3000;
    const CODE: u64 = 0x3_0000_0000;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    m.object(OBJECT, OBJECT + 0x100, &[CODE, CODE + 1, CODE + 2, 0, 0, CODE + 5]);
    let text: Vec<u8> = "C:\\Work\\own.odt\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let name = ctx.shared.borrow_mut().heap.alloc(64).unwrap();
    let _ = m.write_bytes_at(name.into(), &text);
    m.answers = vec![(CODE + 5, 2, name.into())];
    let _ = m.write_bytes_at(IID, &ARRAY);
    assert_eq!(call(&ctx, &mut m, "SHELL32.dll", "SHCreateShellItemArrayFromShellItem", &[OBJECT, IID, OUT]), 0);
    assert_ne!(read_ptr(&mut m, OUT), 0);
    let asked:Vec<(u64, Vec<u64>)> = m.take_calls().iter().map(|(code, args)| (*code, args[..2].to_vec())).collect();
    assert_eq!(asked, [(CODE + 5, vec![OBJECT, SIGDN_FILESYSPATH.into()])]);
    let paths: Vec<String> = ctx.shared.borrow().ext.get::<filedialog::Objects>().values().filter_map(|object| match object {
        filedialog::Object::Items(paths, _) => Some(paths[0].clone()),
        _ => None,
    }).collect();
    assert_eq!(paths, ["C:\\Work\\own.odt"]);
    // One that answers nothing: no array.
    m.answers = Vec::new();
    write_ptr(&mut m, OUT, 0x77);
    assert_eq!(call(&ctx, &mut m, "SHELL32.dll", "SHCreateShellItemArrayFromShellItem", &[OBJECT, IID, OUT]), E_INVALIDARG);
    assert_eq!(read_ptr(&mut m, OUT), 0);
}
