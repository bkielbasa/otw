//! OTW's own small programs (#2412): Notepad and Calculator.
//!
//! Each is a program file on drive C: where Windows has its program of
//! that name (`C:\WINDOWS\NOTEPAD.EXE`, `C:\WINDOWS\SYSTEM\notepad.exe`,
//! which is System32, ...), so Run, ShellExecute, CreateProcess and a
//! file's association find and start it as any program, and a caller can
//! wait for its process and read its exit code. The file is a few hundred
//! bytes: a program whose entry point is `KERNEL32!OTW_Notepad`
//! (`spawn::stub_program_for`), which OTW carries out here, in Rust, with
//! the same windows, controls and dialogs a Windows program gets.
//!
//! A drive that already has a program of that name (Windows 95's
//! NOTEPAD.EXE, say) keeps it: [`install`] only writes what is missing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

pub mod calc;
pub mod notepad;
pub mod ui;

#[cfg(test)]
mod tests;

/// The window procedure of the programs' own windows (one of
/// `BUILTIN_PROCS`).
pub const PROC: &str = "OTW_AppProc";

/// One of OTW's own programs.
pub struct Program {
    /// Its name in the lists (the launcher's, Open with).
    pub name: &'static str,
    /// The function its program file starts.
    pub function: &'static str,
    /// Where its file is on drive C:, under `C:\WINDOWS` (the first is
    /// the one associations name): `SYSTEM` is the system folder of a
    /// Windows 95 program and a 64-bit program's System32; `system32` is
    /// the folder itself, for a path typed in Run or opened by the shell;
    /// SysWOW64 has the 32-bit kind beside.
    pub files: &'static [&'static str],
}

pub const PROGRAMS: &[Program] = &[
    Program { name: "Notepad", function: "OTW_Notepad", files: &["NOTEPAD.EXE", "SYSTEM/notepad.exe", "system32/notepad.exe"] },
    Program { name: "Calculator", function: "OTW_Calc", files: &["SYSTEM/calc.exe", "system32/calc.exe", "CALC.EXE"] },
];

/// The file types Notepad opens when nothing else is registered for
/// them: the extension, its class, and the class's name.
pub const TEXT_TYPES: [(&str, &str, &str); 5] = [
    (".txt", "txtfile", "Text Document"),
    (".log", "txtfile", "Text Document"),
    (".cfg", "txtfile", "Text Document"),
    (".md", "txtfile", "Text Document"),
    (".ini", "inifile", "Configuration settings"),
];

const CLASSES: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes";
/// How a text file's class opens and prints it.
pub const NOTEPAD_OPEN: &str = "C:\\WINDOWS\\NOTEPAD.EXE \"%1\"";
pub const NOTEPAD_PRINT: &str = "C:\\WINDOWS\\NOTEPAD.EXE /p \"%1\"";

/// Put OTW's own programs on drive C: (`root`: its folder) where they
/// are missing, and register Notepad for the text file types that have
/// no class. What the drive or the registry already has stays.
pub fn install(root: &std::path::Path) {
    for program in PROGRAMS {
        let leaf = program.files[0].rsplit('/').next().unwrap_or(program.files[0]);
        let in_windows = |file: &str| crate::win32::crt::drive_file(root, &format!("WINDOWS/{file}"));
        let files: Vec<std::path::PathBuf> = program.files.iter().map(|file| in_windows(file)).collect();
        // Another program of that name (Windows 95's, in `C:\WINDOWS`) is
        // the drive's: OTW's is not put in front of it anywhere.
        let windows = in_windows(leaf);
        if files.iter().chain([&windows]).any(|path| path.exists() && !is_own(path, program.function)) {
            continue;
        }
        for path in files {
            if !path.exists() {
                if let Some(folder) = path.parent() {
                    let _ = std::fs::create_dir_all(folder);
                }
                let _ = std::fs::write(&path, crate::win32::spawn::stub_program_for(program.function, 2));
            }
        }
        // The 32-bit kind a 32-bit program under WOW64 starts by its
        // System32 path (`spawn::builtin_program_for` has the others').
        let wow64 = in_windows("SysWOW64");
        let path = in_windows(&format!("SysWOW64/{}", leaf.to_ascii_lowercase()));
        if !path.exists() {
            let _ = std::fs::create_dir_all(&wow64);
            let _ = std::fs::write(&path, crate::win32::spawn::as_wow64_program(crate::win32::spawn::stub_program_x86_for(program.function, 2)));
        }
    }
    add_shortcuts(root);
    register_text_types();
}

/// Each program's shortcut in the Start Menu's Accessories for everyone,
/// where the Menu and the launcher find the programs as they find those
/// installed (#2505). It names the file of that name on the drive, OTW's
/// or the drive's own; a shortcut already there stays.
fn add_shortcuts(root: &std::path::Path) {
    use crate::win32::lnk::{self, ShellLink};
    let programs = crate::win32::security::profile::COMMON_PROGRAMS.trim_start_matches("C:\\").replace('\\', "/");
    let folder = root.join(programs).join("Accessories");
    for program in PROGRAMS {
        let link = folder.join(format!("{}.lnk", program.name));
        if link.exists() {
            continue;
        }
        let leaf = program.files[0].rsplit('/').next().unwrap_or(program.files[0]).to_ascii_uppercase();
        let Some(file) = std::iter::once(leaf.as_str()).chain(program.files.iter().copied()).find(|file| crate::win32::crt::drive_file(root, &format!("WINDOWS/{file}")).exists()) else {
            continue;
        };
        let _ = std::fs::create_dir_all(&folder);
        let shortcut = ShellLink { target: format!("C:\\WINDOWS\\{}", file.replace('/', "\\")), working_dir: "C:\\WINDOWS".into(), ..Default::default() };
        let _ = std::fs::write(&link, lnk::write(&shortcut));
    }
}

/// Whether a program file is OTW's own for `function`: small, and
/// importing it.
fn is_own(path: &std::path::Path, function: &str) -> bool {
    let small = std::fs::metadata(path).is_ok_and(|data| data.len() < 16 << 10);
    small && std::fs::read(path).is_ok_and(|bytes| bytes.windows(function.len()).any(|window| window == function.as_bytes()))
}

/// A key's default value, when it has one that says something.
fn default_of(path: &str) -> Option<String> {
    let (kind, data) = crate::win32::registry::query(path, "")?;
    let text = String::from_utf8_lossy(&data).trim_end_matches('\0').to_string();
    (matches!(kind, 1 | 2) && !text.is_empty()).then_some(text)
}

fn register_text_types() {
    use crate::win32::registry::set_string;
    for (extension, class, name) in TEXT_TYPES {
        if default_of(&format!("{CLASSES}\\{extension}")).is_none() {
            set_string(&format!("{CLASSES}\\{extension}"), "", class.as_bytes());
        }
        if default_of(&format!("{CLASSES}\\{class}\\shell\\open\\command")).is_none() {
            if default_of(&format!("{CLASSES}\\{class}")).is_none() {
                set_string(&format!("{CLASSES}\\{class}"), "", name.as_bytes());
            }
            set_string(&format!("{CLASSES}\\{class}\\shell\\open\\command"), "", NOTEPAD_OPEN.as_bytes());
            if default_of(&format!("{CLASSES}\\{class}\\shell\\print\\command")).is_none() {
                set_string(&format!("{CLASSES}\\{class}\\shell\\print\\command"), "", NOTEPAD_PRINT.as_bytes());
            }
        }
    }
}

pub fn arg_count(name: &str) -> Option<usize> {
    PROGRAMS.iter().any(|program| program.function == name).then_some(0)
}

/// A program file's entry: the program runs until its window closes and
/// the process ends with its exit code.
pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, _args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let code = match name {
        "OTW_Notepad" => notepad::run(ctx, memory),
        "OTW_Calc" => calc::run(ctx, memory),
        _ => return None,
    };
    Some(ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(code) })
}

/// The procedure of the programs' windows, by the window's class.
pub fn window_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let class = ctx.shared.borrow().gui.window(hwnd).map(|w| w.class.clone()).unwrap_or_default();
    if class.eq_ignore_ascii_case(notepad::CLASS) {
        return notepad::window_proc(ctx, memory, hwnd, msg, wparam, lparam);
    }
    if class.eq_ignore_ascii_case(calc::CLASS) {
        return calc::window_proc(ctx, memory, hwnd, msg, wparam, lparam);
    }
    crate::win32::user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
}

/// The common dialogs (`comdlg32`, `filedlg`, `fontdlg`, `printdlg`) and
/// built-in programs (`apps`), registered with the core (#2821).
pub struct AppsDialogs;

/// What `leaves` registers.
pub static DLL: AppsDialogs = AppsDialogs;

impl crate::win32::dlls::Dll for AppsDialogs {
    fn name(&self) -> &'static str {
        "dialogs"
    }

    fn order(&self) -> u8 {
        130
    }

    fn apps_arg_count(&self, name: &str) -> Option<usize> {
        arg_count(name)
    }

    fn apps_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
        dispatch(ctx, memory, name, args)
    }

    fn comdlg_arg_count(&self, name: &str) -> Option<usize> {
        crate::win32::comdlg32::arg_count(name)
    }

    fn comdlg_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &crate::kernel::pe::ImportName, args: &[u32]) -> Option<ApiOutcome> {
        crate::win32::comdlg32::dispatch(ctx, memory, name, args)
    }

    fn xp_dialog_arg_count(&self, name: &str) -> Option<usize> {
        match name {
            "GetOpenFileNameW" | "GetSaveFileNameW" | "ChooseFontW" => Some(1),
            _ => None,
        }
    }

    fn xp_dialog_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
        let count = self.xp_dialog_arg_count(name)?;
        if args.len() < count {
            return None;
        }
        let value = match name {
            // The dialog is Unicode: the path comes back whole (#714), the
            // OPENFILENAME at its whole address (#2143).
            "GetOpenFileNameW" | "GetSaveFileNameW" => {
                crate::win32::filedlg::get_file_name_at(ctx, memory, crate::win32::x64::whole_arg(ctx, args, 0), name == "GetSaveFileNameW", true)
            }
            // The Font dialog, its CHOOSEFONT at its whole address (#2466).
            "ChooseFontW" => crate::win32::fontdlg::choose_font_at(ctx, memory, crate::win32::x64::whole_arg(ctx, args, 0), true),
            _ => return None,
        };
        Some(ApiOutcome::new(value, count))
    }

    fn window_proc(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, proc_name: &str, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
        match proc_name {
            PROC => Some(window_proc(ctx, memory, hwnd, msg, wparam, lparam)),
            _ => None,
        }
    }

    fn def_dlg_message(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dialog: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
        use crate::win32::user::{def_window_proc, hi, lo, WM_COMMAND, WM_CTLCOLORSTATIC};
        // WM_NOTIFY: what a file dialog's bars and folder view tell it (the
        // views button's menu, the tooltips, the list's selection, #2361).
        if msg == 0x004E && crate::win32::filedlg::is_file_dialog(ctx, dialog) {
            let header = crate::win32::x64::message_params(ctx, dialog, msg, wparam, lparam).1;
            if let Some(answer) = crate::win32::filedlg::notified(ctx, memory, dialog, header) {
                return Some(answer);
            }
        }
        // The Find, Replace, Print and Page Setup dialogs (#2643).
        if let Some(answer) = crate::win32::printdlg::dialog_message(ctx, memory, dialog, msg, wparam, lparam) {
            return Some(answer);
        }
        match msg {
            // WM_SIZE: a sizable file dialog places its controls anew.
            0x0005 if crate::win32::filedlg::is_file_dialog(ctx, dialog) => {
                crate::win32::filedlg::resized(ctx, memory, dialog, wparam);
                Some(0)
            }
            // WM_GETMINMAXINFO: how small and large it can be sized.
            0x0024 if crate::win32::filedlg::is_file_dialog(ctx, dialog) => {
                let info = crate::win32::x64::message_params(ctx, dialog, msg, wparam, lparam).1;
                crate::win32::filedlg::min_max(ctx, memory, dialog, info);
                Some(0)
            }
            // CDM_*: a file dialog's hook asks it.
            0x0464..=0x046A if crate::win32::filedlg::is_file_dialog(ctx, dialog) => {
                Some(crate::win32::filedlg::custom_message(ctx, memory, dialog, msg, wparam, lparam).unwrap_or(0))
            }
            // The Font dialog (#2466): its controls, what a hook asks it
            // (WM_CHOOSEFONT_*, the LOGFONT whole), the sample's colour.
            WM_COMMAND if crate::win32::fontdlg::is_font_dialog(ctx, dialog) => {
                crate::win32::fontdlg::command(ctx, memory, dialog, lo(wparam) as u32, hi(wparam) as u32);
                Some(0)
            }
            0x0401 | 0x0465 | 0x0466 if crate::win32::fontdlg::is_font_dialog(ctx, dialog) => {
                let whole = crate::win32::x64::message_params(ctx, dialog, msg, wparam, lparam).1;
                Some(crate::win32::fontdlg::message(ctx, memory, dialog, msg, whole))
            }
            WM_CTLCOLORSTATIC if crate::win32::fontdlg::is_font_dialog(ctx, dialog) => {
                let brush = def_window_proc(ctx, memory, dialog, msg, wparam, lparam);
                crate::win32::fontdlg::colour_sample(ctx, dialog, wparam, lparam);
                Some(brush)
            }
            WM_COMMAND if crate::win32::filedlg::is_file_dialog(ctx, dialog) => {
                crate::win32::filedlg::command(ctx, memory, dialog, lo(wparam) as u32, hi(wparam) as u32);
                Some(0)
            }
            _ => None,
        }
    }

    fn install_drive(&self, root: &std::path::Path) {
        install(root);
    }
}
