//! In which module a resource is looked for (#2503): the one given, the
//! program's own for NULL whichever module's code asks, and no other,
//! against what Windows printed (`testdata/resnull2503-windows.txt`, the
//! probe `scripts/windows-oracle/resnull2503.c`), in 64- and 32-bit
//! processes. Not replayed here: PropertySheet's lines (COMCTL32's
//! crate), and DialogBoxParam of a dialog that is there.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};

const PROBE: &str = include_str!("testdata/resnull2503-windows.txt");

/// The probe's "beef" last error, set before each call.
const BEFORE: u32 = 0xBEEF;

/// Resource `id` of each type, with `text` and the accelerator's command
/// `command`; its string is the first of block `id`.
fn resources(id: u32, text: &'static str, command: u16) -> Vec<Res> {
    let v = V { lang: command, text, n: id };
    [(4, menu(v)), (5, dialog(v)), (6, strings(text, "")), (9, accelerators(v)), (10, text.as_bytes().to_vec())]
        .into_iter()
        .map(|(kind, bytes)| (K::I(kind), K::I(id), 0x409, bytes))
        .collect()
}

/// The probe's program and its DLL, loaded; the DLL's base.
fn loaded(p: &mut Proc) -> u64 {
    file("C:\\w\\probe.exe", &dll(p.wide, &resources(1, "exe", 101)));
    let mut helper = Vec::new();
    // (A type's names together, in order, as a linker writes them.)
    for (one, two) in resources(1, "dll", 201).into_iter().zip(resources(2, "dll2", 202)) {
        helper.extend([one, two]);
    }
    file("C:\\w\\helper.dll", &dll(p.wide, &helper));
    p.ctx.image_base = module(p, "C:\\w\\probe.exe") as u32;
    module(p, "C:\\w\\helper.dll")
}

/// `call` of resource `id` of `h` made by the code at `caller`: what the
/// probe prints of it; None for what is not replayed.
fn asked(p: &mut Proc, call: &str, h: u64, id: u64, caller: u32) -> Option<String> {
    let mut run = |p: &mut Proc, name: &str, args: &[u64]| {
        let dll = if name == "FindResourceW" { "kernel32.dll" } else { "user32.dll" };
        p.ctx.shared.borrow_mut().last_error = BEFORE;
        let _ = p.m.write_u32(p.m.current_tib() + crate::win32::native::TEB_LAST_ERROR, BEFORE);
        let outcome = SystemCalls::call(&p.ctx, &mut p.m, dll, &ImportName::ByName(name.into()), &Args::from_wide(args, p.wide), caller).unwrap();
        (outcome.wide.unwrap_or(u64::from(outcome.value)), p.ctx.shared.borrow().last_error)
    };
    let string = (id - 1) * 16 + 1;
    let buffer = u64::from(BUFFER);
    p.m.write_bytes(BUFFER, &[0; 64]).unwrap();
    let (value, error) = match call {
        "FindResource" => run(p, "FindResourceW", &[h, id, 10]),
        "LoadStringW" => run(p, "LoadStringW", &[h, string, buffer, 32]),
        "LoadStringW0" => run(p, "LoadStringW", &[h, string, buffer, 0]),
        "LoadStringA" => run(p, "LoadStringA", &[h, string, buffer, 32]),
        "LoadMenu" => run(p, "LoadMenuW", &[h, id]),
        "LoadAccelerators" => run(p, "LoadAcceleratorsW", &[h, id]),
        "CreateDialogParam" => run(p, "CreateDialogParamW", &[h, id, 0, DIALOG_PROC, 0]),
        "DialogBoxParam" => match run(p, "DialogBoxParamW", &[h, id, 0, DIALOG_PROC, 1]) {
            (value, error) if value as u32 == u32::MAX => (0, error),
            other => other,
        },
        _ => return None,
    };
    if value == 0 {
        return Some(format!("- err {error}"));
    }
    let text = match call {
        "FindResource" => {
            let size = p.ctx.shared.borrow().resource_sizes[&(value as u32)] as usize;
            let at = p.k32("LoadResource", &[0, value]) as u32;
            String::from_utf8(p.m.read_bytes(at, size).unwrap()).unwrap()
        }
        "LoadStringW" => text_at(p),
        "LoadStringW0" => {
            let at = p.word(BUFFER);
            let bytes = p.m.read_bytes(at as u32, value as usize * 2).unwrap();
            String::from_utf16(&bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).unwrap()
        }
        "LoadStringA" => String::from_utf8(crate::win32::read_cstr(&mut p.m, BUFFER)).unwrap(),
        "LoadMenu" => {
            p.call("user32.dll", "GetMenuStringW", &[value, 0, buffer, 32, 0x400]);
            text_at(p)
        }
        "LoadAccelerators" => {
            assert_eq!(p.call("user32.dll", "CopyAcceleratorTableW", &[value, buffer, 1]).0, 1);
            u16::from_le_bytes(p.m.read_bytes(BUFFER + 4, 2).unwrap().try_into().unwrap()).to_string()
        }
        _ => {
            p.call("user32.dll", "GetWindowTextW", &[value, buffer, 32]);
            let text = text_at(p);
            p.call("user32.dll", "DestroyWindow", &[value]);
            // (The probe prints 0 for a dialog that was made.)
            return Some(format!("{text} err 0"));
        }
    };
    Some(format!("{text} err {error}"))
}

#[test]
fn a_resource_is_looked_for_in_the_module_given_and_null_is_the_programs_own() {
    both("resnull2503", |p| {
        let helper = loaded(p);
        let program = u64::from(p.ctx.image_base);
        let mut replayed = 0;
        for line in PROBE.lines().filter(|line| !line.starts_with('#')) {
            let (label, windows) = line.split_once(": ").unwrap();
            let words: Vec<&str> = label.split(' ').collect();
            let h = match words[1] {
                "NULL" => 0,
                "program" => program,
                _ => helper,
            };
            // (A modal dialog that is there needs a user.)
            if words[2] == "DialogBoxParam" && !windows.starts_with('-') {
                continue;
            }
            // (Every kept line's call is the DLL's code's.)
            let Some(ours) = asked(p, words[2], h, words[3].parse().unwrap(), helper as u32 + 0x1000) else { continue };
            assert_eq!(ours, windows, "{label}, {} bits", if p.wide { 64 } else { 32 });
            replayed += 1;
        }
        // (Not the four PropertySheet lines, nor the two dialogs that are there.)
        assert_eq!(replayed, 30);
    });
}

/// The loaders of images through `find_group` and `find_resource_any`:
/// an icon, a cursor and a bitmap that only the DLL has are not the
/// program's.
#[test]
fn a_dlls_images_are_not_found_in_the_program() {
    both("resnull2503-images", |p| {
        let v = V { lang: 0x409, text: "dll", n: 1 };
        file("C:\\w\\probe.exe", &dll(p.wide, &resources(1, "exe", 101)));
        file("C:\\w\\images.dll", &built(p.wide, None, &[1, 2, 3, 12, 14], &[v]));
        p.ctx.image_base = module(p, "C:\\w\\probe.exe") as u32;
        let images = module(p, "C:\\w\\images.dll");
        let program = u64::from(p.ctx.image_base);
        for (name, extra) in [("LoadIconW", None), ("LoadCursorW", None), ("LoadBitmapW", None), ("LoadImageW", Some(0)), ("LoadImageW", Some(1)), ("LoadImageW", Some(2))] {
            let args = |h: u64| match extra {
                None => vec![h, 1],
                Some(kind) => vec![h, 1, kind, 0, 0, 0],
            };
            assert_ne!(p.call("user32.dll", name, &args(images)).0, 0, "{name} {extra:?} of the DLL");
            // (No type at all in the program: ERROR_RESOURCE_TYPE_NOT_FOUND.)
            assert_eq!(p.call("user32.dll", name, &args(program)), (0, 1813), "{name} {extra:?} of the program");
        }
    });
}
