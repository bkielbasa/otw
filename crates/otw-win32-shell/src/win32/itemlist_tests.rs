//! SHGetIDListFromObject against what Windows answered (nana2588.cpp
//! `shell`, run 52408905041), in a 64-bit and a 32-bit process; a 64-bit
//! program's object above 4 GiB, and SHCreateItemFromParsingName's
//! pointers there.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::{x64, x86, High, Sparse};

const OUT: u32 = 0x3000;

fn shell32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u32 {
    let import = ImportName::ByName(name.into());
    assert_eq!(SystemCalls::arg_count(ctx, "SHELL32.dll", &import), Some(args.len()), "{name}");
    let args = if memory.ptr_size() == 8 { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&arg| arg as u32).collect::<Vec<_>>()) };
    SystemCalls::call(ctx, memory, "SHELL32.dll", &import, &args, 0).expect("an answer").value
}

/// The answer, and the list's path (None: NULL).
fn list(ctx: &ApiContext, memory: &mut Sparse, object: u32) -> (u32, Option<Option<String>>) {
    let _ = memory.write_ptr(OUT, 0x77);
    let hr = shell32(ctx, memory, "SHGetIDListFromObject", &[object.into(), OUT.into()]);
    let list = read_ptr(memory, OUT.into());
    (hr, (list != 0).then(|| shellfolder::pidl_path_at(memory, list)))
}

#[test]
fn items_and_folders_have_a_list_and_nothing_else_has() {
    for (ctx, mut memory) in [x64(), x86()] {
        let path = |path: &str| (0, Some(Some(path.to_owned())));
        let item = filedialog::create_item(&ctx, &mut memory, "C:\\Docs\\hello.txt");
        assert_eq!(list(&ctx, &mut memory, item), path("C:\\Docs\\hello.txt"));
        let folder = shellfolder::folder(&ctx, &mut memory, "C:\\Docs");
        assert_eq!(list(&ctx, &mut memory, folder), path("C:\\Docs"));
        // The desktop's is the empty list.
        let desktop = shellfolder::desktop(&ctx, &mut memory);
        assert_eq!(list(&ctx, &mut memory, desktop).0, 0);
        let empty = read_ptr(&mut memory, OUT.into());
        assert_eq!(memory.read_bytes_at(empty, 2), Some(vec![0, 0]));
        // An object that answers nothing, and none.
        let _ = memory.write_bytes(0x5000, &[0; 64]);
        for object in [0x5000, 0] {
            assert_eq!(list(&ctx, &mut memory, object), (0x8000_4002, None));
        }
    }
}

#[test]
fn a_programs_object_above_4_gib_gives_its_own_list() {
    const OBJECT: u64 = 0x2_0000_1000;
    const FOUND: u64 = 0x2_0000_1800;
    const LIST: u64 = 0x2_0000_2000;
    const OUT: u64 = 0x2_0000_3000;
    const CODE: u64 = 0x3_0000_0000;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    m.object(OBJECT, OBJECT + 0x100, &[CODE, CODE + 1, CODE + 2]);
    m.object(FOUND, FOUND + 0x100, &[CODE + 0x10, CODE + 0x11, CODE + 0x12, 0, 0, CODE + 0x15]);
    m.answers = vec![(CODE, 2, FOUND), (CODE + 0x15, 1, LIST)];
    assert_eq!(shell32(&ctx, &mut m, "SHGetIDListFromObject", &[OBJECT, OUT]), 0);
    assert_eq!(read_ptr(&mut m, OUT), LIST);
    let called: Vec<(u64, u64)> = m.take_calls().iter().map(|(code, args)| (*code, args[0])).collect();
    assert_eq!(called, [(CODE, OBJECT), (CODE + 0x15, FOUND), (CODE + 0x12, FOUND)], "asked, taken, released");
}

#[test]
fn an_item_is_made_of_a_name_above_4_gib() {
    const AT: u64 = 0x2_0000_1000;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let name: Vec<u8> = "Q:\\none.txt\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let _ = m.write_bytes_at(AT, &name);
    // IID_IShellItem {43826d1e-e718-42ee-bc55-a1e261c37bfe}.
    let _ = m.write_bytes_at(AT + 0x100, &[0x1E, 0x6D, 0x82, 0x43, 0x18, 0xE7, 0xEE, 0x42, 0xBC, 0x55, 0xA1, 0xE2, 0x61, 0xC3, 0x7B, 0xFE]);
    write_ptr(&mut m, AT + 0x200, 0x77);
    let hr = shell32(&ctx, &mut m, "SHCreateItemFromParsingName", &[AT, 0, AT + 0x100, AT + 0x200]);
    // The name and the IID were read whole: no such file, not "no such
    // interface".
    assert_eq!((hr, read_ptr(&mut m, AT + 0x200)), (0x8007_0002, 0));
}
