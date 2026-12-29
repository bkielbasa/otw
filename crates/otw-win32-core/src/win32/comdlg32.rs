//! COMDLG32's first functions.

#[allow(unused_imports)]

use crate::platform as std;

#[allow(unused_imports)]

use crate::platform::prelude::*;
use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CommDlgExtendedError" => 0,
        "GetSaveFileNameA" | "GetOpenFileNameA" | "ChooseFontA" => 1,
        "PrintDlgA" | "PrintDlgW" | "PrintDlgExA" | "PrintDlgExW" | "PageSetupDlgA" | "PageSetupDlgW" => 1,
        "FindTextA" | "FindTextW" | "ReplaceTextA" | "ReplaceTextW" => 1,
        "GetFileTitleA" => 3,
        _ => return None,
    })
}

pub(super) fn dispatch(
    _ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &ImportName,
    args: &[u32],
) -> Option<ApiOutcome> {
    let name = name_of(name)?;
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let outcome = match name {
        // (The OPENFILENAME whole, #2143.)
        "GetSaveFileNameA" | "GetOpenFileNameA" => ApiOutcome::new(
            crate::win32::filedlg::get_file_name_at(_ctx, memory, crate::win32::x64::whole_arg(_ctx, args, 0), name == "GetSaveFileNameA", false),
            count,
        ),
        // (The CHOOSEFONT whole, #2466.)
        "ChooseFontA" => ApiOutcome::new(crate::win32::fontdlg::choose_font_at(_ctx, memory, crate::win32::x64::whole_arg(_ctx, args, 0), false), count),
        // (Their structures whole, #2643.)
        "PrintDlgA" | "PrintDlgW" | "PrintDlgExA" | "PrintDlgExW" | "PageSetupDlgA" | "PageSetupDlgW" | "FindTextA" | "FindTextW" | "ReplaceTextA" | "ReplaceTextW" => {
            let at = crate::win32::x64::whole_arg(_ctx, args, 0);
            let wide = name.ends_with('W');
            let value = match &name[..name.len() - 1] {
                "PrintDlg" => crate::win32::printdlg::print_dlg(_ctx, memory, at, wide),
                "PrintDlgEx" => crate::win32::printdlg::print_dlg_ex(_ctx, memory, at, wide),
                "PageSetupDlg" => crate::win32::pagesetup::page_setup_dlg(_ctx, memory, at, wide),
                text => crate::win32::finddlg::open(_ctx, memory, at, text == "ReplaceText", wide),
            };
            ApiOutcome::new(value, count)
        }
        // (The path and the buffer whole, #2028.)
        "GetFileTitleA" => {
            let source = read_cstr_at(memory, crate::win32::x64::whole_arg(_ctx, args, 0));
            let title = source
                .rsplit(|byte| *byte == b'\\' || *byte == b'/')
                .next()
                .unwrap_or(&source)
                .to_vec();
            let mut title = title;
            title.truncate(args[2].saturating_sub(1) as usize);
            let _ = write_cstr_at(memory, crate::win32::x64::whole_arg(_ctx, args, 1), &title);
            ApiOutcome::new(title.len() as u32, count)
        }
        "CommDlgExtendedError" => ApiOutcome::new(crate::win32::filedlg::extended_error(_ctx), count),
        _ => return None,
    };
    Some(outcome)
}

#[cfg(test)]
#[path = "comdlg32_high_tests.rs"]
mod high_tests;
