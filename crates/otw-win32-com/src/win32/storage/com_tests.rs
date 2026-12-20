//! Tests of the `com` leaf's objects as the core reaches them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::pe::ImportName;
use crate::win32::dlls::registry;
use crate::win32::nt6::testing::{call32, x64, x86};
use crate::win32::GuestMemory;

#[test]
fn a_stream_on_global_memory_is_as_long_as_the_block_was_asked_for() {
    // #656: over a 42-byte GlobalAlloc block (a GIF, OLEPIC.EXE) the
    // stream was 48 bytes, the heap's 16-byte units, and
    // OleLoadPicture kept six bytes of garbage after the GIF.
    let (ctx, mut m) = x86();
    let global = call32(&ctx, &mut m, "KERNEL32.dll", "GlobalAlloc", &[0, 42]) as u32;
    m.write_bytes(global, &[7; 42]).unwrap();
    assert_eq!(call32(&ctx, &mut m, "ole32.dll", "CreateStreamOnHGlobal", &[global, 0, 0x100]), 0);
    let stream = m.read_u32(0x100).unwrap();
    assert_eq!(super::stream_bytes(&ctx, &mut m, stream), Some(vec![7; 42]));
    assert_eq!(call32(&ctx, &mut m, "ole32.dll", "CreateILockBytesOnHGlobal", &[global, 0, 0x104]), 0);
    let bytes = m.read_u32(0x104).unwrap();
    let length = ctx.shared.borrow().ext.get::<super::StorageState>().lockbytes.get(&bytes).map(|l| l.data.len());
    assert_eq!(length, Some(42));

    // #661: over a GMEM_MOVEABLE block (most programs' kind) the
    // stream has the block's data, not the bytes at its handle.
    let moveable = call32(&ctx, &mut m, "KERNEL32.dll", "GlobalAlloc", &[0x2, 5]) as u32;
    let data = call32(&ctx, &mut m, "KERNEL32.dll", "GlobalLock", &[moveable]) as u32;
    assert_ne!(data, moveable);
    m.write_bytes(data, b"GIF89").unwrap();
    call32(&ctx, &mut m, "KERNEL32.dll", "GlobalUnlock", &[moveable]);
    assert_eq!(call32(&ctx, &mut m, "ole32.dll", "CreateStreamOnHGlobal", &[moveable, 0, 0x108]), 0);
    let stream = m.read_u32(0x108).unwrap();
    assert_eq!(super::stream_bytes(&ctx, &mut m, stream), Some(b"GIF89".to_vec()));
}

#[test]
fn ole_and_com_objects_reach_it_through_the_dll_registry() {
    // OLE's and COM's objects outside the core register with it
    // (#401): a stream on global memory and a bind context through
    // OLE32's table, their state in the leaf's; MSXML's class and
    // ProgID; the Task Scheduler's and the Windows Runtime's methods
    // for 32- and 64-bit programs; the Windows Runtime's activation.
    let (ctx, mut m) = x86();
    // CreateStreamOnHGlobal(NULL, TRUE, &stream).
    assert_eq!(call32(&ctx, &mut m, "ole32.dll", "CreateStreamOnHGlobal", &[0, 1, 0x100]), 0);
    assert_ne!(m.read_u32(0x100), Some(0));
    assert!(ctx.shared.borrow().ext.find::<super::StorageState>().is_some_and(|state| !state.streams.is_empty()), "the stream, in the leaf's state");
    ctx.shared.borrow_mut().reset_for_process();
    assert!(ctx.shared.borrow().ext.find::<super::StorageState>().is_some_and(|state| state.streams.is_empty()), "gone with the program");
    assert_eq!(call32(&ctx, &mut m, "ole32.dll", "CreateBindCtx", &[0, 0x104]), 0);
    assert_ne!(m.read_u32(0x104), Some(0));
    assert_eq!(crate::win32::arg_count("OLEAUT32.dll", &ImportName::ByName("OleLoadPicturePath".into())), Some(6));
    assert_eq!(crate::win32::arg_count("OLEAUT32.dll", &ImportName::ByName("OleCreatePictureIndirect".into())), Some(4));
    assert_eq!(crate::win32::arg_count("OLEAUT32.dll", &ImportName::Ordinal(419)), Some(4), "by ordinal");
    assert_eq!(registry::class_of_progid(crate::win32::msxml::PROGIDS[0]), Some(crate::win32::msxml::CLSID_DOMDOCUMENT));
    let entries = crate::win32::entry_points();
    let method = crate::win32::winrt::entry_names().remove(0);
    let task_method = crate::win32::taskschd::entry_names().remove(0);
    for (dll, name) in [("OLE32.dll", crate::win32::bindctx::METHODS[0]), ("combase.dll", method.as_str()), ("taskschd.dll", task_method.as_str())] {
        assert!(entries.iter().any(|(d, n)| d == dll && n == name), "{dll}!{name}");
    }
    assert!(registry::late32_arg_count("combase.dll", &ImportName::ByName(method.clone())).is_some());
    assert!(registry::late32_arg_count("taskschd.dll", &ImportName::ByName(task_method.clone())).is_some());
    assert_eq!(registry::late32_arg_count("kernel32.dll", &ImportName::ByName("GetTickCount".into())), None);

    let (ctx, mut m) = x64();
    assert!(crate::win32::x64::arg_count(&ctx, "taskschd.dll", &ImportName::ByName(task_method)).is_some());
    let class = "Windows.UI.ViewManagement.UISettings";
    let _ = m.write_bytes(0x200, &crate::win32::shell::parse_guid("00000000-0000-0000-C000-000000000046").unwrap());
    let mut memory = crate::kernel::memory::AsDyn(&mut m);
    assert_eq!(registry::activation_factory(&ctx, &mut memory, class, 0x200, 0x300), Some(0));
    assert_eq!(registry::activation_factory(&ctx, &mut memory, "Windows.Nothing", 0x200, 0x300), None);
    assert_ne!(m.read_u64(0x300), Some(0));
}
