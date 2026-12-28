//! The path of a DLL OTW provides, asked by its handle (#2545):
//! GetModuleFileName(Ex) in 32-bit (WOW64 and Windows 95) and 64-bit
//! processes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{unicode, ApiContext, GuestMemory, ImportName};

const OUT: u64 = 0x2000;

fn call(ctx: &ApiContext, m: &mut Sparse, dll: &str, name: &str, args: &[u64]) -> u64 {
    let import = ImportName::ByName(name.into());
    let args = if m.1 == 8 { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
    let outcome = SystemCalls::call(ctx, m, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn text(m: &mut Sparse, wide: bool) -> String {
    if wide {
        String::from_utf16_lossy(&unicode::read_wstr_at(m, OUT))
    } else {
        String::from_utf8_lossy(&crate::win32::read_cstr_at(m, OUT)).into_owned()
    }
}

#[test]
fn a_system_dll_s_handle_gives_its_file_in_the_system_directory() {
    for (x64, needs_nt, folder) in [(false, true, "C:\\WINDOWS\\SYSTEM32"), (true, true, "C:\\WINDOWS\\SYSTEM"), (false, false, "C:\\WINDOWS\\SYSTEM")] {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = x64;
            shared.needs_nt = needs_nt;
            shared.pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
            shared.program_path = b"C:\\APP\\APP.EXE".to_vec();
        }
        let mut m = Sparse::new(if x64 { 8 } else { 4 });
        let me = if x64 { u64::MAX } else { u64::from(u32::MAX) };
        for dll in ["KERNEL32.dll", "ntdll.dll", "USER32.dll"] {
            // (GetModuleHandle's answer for it.)
            let module = u64::from(crate::win32::kernel32::process_module_handle(&ctx, dll).unwrap());
            let path = format!("{folder}\\{dll}");
            let length = path.len() as u64;
            for (wide, form) in [(false, "A"), (true, "W")] {
                let at = format!("{dll} {form} x64 {x64} nt {needs_nt}");
                let name = format!("GetModuleFileName{form}");
                assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", &name, &[module, OUT, 260]), length, "{at}");
                assert_eq!(text(&mut m, wide), path, "{at}");
                // Too small: cut with its NUL, the size, ERROR_INSUFFICIENT_BUFFER.
                ctx.shared.borrow_mut().last_error = 0;
                assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", &name, &[module, OUT, 5]), 5, "{at}");
                assert_eq!((text(&mut m, wide), ctx.shared.borrow().last_error), (path[..4].to_string(), 122), "{at}");
                // The Ex forms, of this process's modules.
                for (from, ex) in [("PSAPI.DLL", "GetModuleFileNameEx"), ("KERNEL32.dll", "K32GetModuleFileNameEx")] {
                    let _ = m.write_bytes_at(OUT, &[0; 4]);
                    assert_eq!(call(&ctx, &mut m, from, &format!("{ex}{form}"), &[me, module, OUT, 260]), length, "{ex} {at}");
                    assert_eq!(text(&mut m, wide), path, "{ex} {at}");
                }
            }
        }
    }
}
