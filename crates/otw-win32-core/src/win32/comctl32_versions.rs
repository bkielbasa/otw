//! Which functions each of the two COMCTL32s has: version 5, a program's
//! without the common controls manifest, and version 6. As Windows Server
//! 2025's GetProcAddress finds them, by name and by ordinal
//! (`scripts/windows-oracle/cc2263.c`, #2263, runs 52384603661 and
//! 52385457310), in 32-bit and 64-bit programs alike.

/// The names version 5 lacks.
const NAMES_OF_6: &[&str] = &[
    "AttachScrollBars",
    "CCEnableScrollBar",
    "CCGetScrollInfo",
    "CCSetScrollInfo",
    "DPA_GetSize",
    "DSA_Clone",
    "DSA_GetSize",
    "DSA_Sort",
    "DetachScrollBars",
    "DllInstall",
    "DrawScrollBar",
    "DrawShadowText",
    "DrawSizeBox",
    // (Version 5 has it by its ordinal, 411.)
    "GetWindowSubclass",
    "HIMAGELIST_QueryInterface",
    "HandleScrollCmd",
    "ImageList_CoCreateInstance",
    "ImageList_DestroyShared",
    "ImageList_ReadEx",
    "ImageList_Resize",
    "ImageList_WriteEx",
    "LoadIconMetric",
    "LoadIconWithScaleDown",
    "QuerySystemGestureStatus",
    "ScrollBar_Menu",
    "ScrollBar_MouseMove",
    "SizeBoxHwnd",
    // (#887, LABELS guests, run 50394543470.)
    "TaskDialog",
    "TaskDialogIndirect",
];

/// Whether the COMCTL32 a process has (version 6 with the common controls
/// manifest, `version_6`, else version 5) exports `name` (an ordinal as
/// `#n`), as far as the other version has it: yes for a name neither has.
pub fn exports(name: &str, version_6: bool) -> bool {
    match name.strip_prefix('#').and_then(|ordinal| ordinal.parse::<u16>().ok()) {
        // COMCTL32's memory functions are version 5's alone.
        Some(71..=74 | 163) => !version_6,
        Some(165 | 174 | 200..=210 | 343..=349 | 380 | 381 | 391..=395 | 423) => version_6,
        Some(_) => true,
        None => version_6 || !NAMES_OF_6.contains(&name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_function_of_one_version_is_not_in_the_other() {
        for name in NAMES_OF_6.iter().copied().chain(["#343", "#346", "#347", "#348", "#380", "#381"]) {
            assert!(exports(name, true) && !exports(name, false), "{name}");
        }
        for name in ["#71", "#72", "#73", "#74"] {
            assert!(!exports(name, true) && exports(name, false), "{name}");
        }
        for name in ["DPA_Create", "Str_SetPtrW", "DllGetVersion", "SetWindowSubclass", "#411", "#17", "#151", "#236", "#320", "#340", "#385", "#390", "#404"] {
            assert!(exports(name, true) && exports(name, false), "{name}");
        }
    }
}
