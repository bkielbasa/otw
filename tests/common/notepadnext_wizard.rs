//! NotepadNext's installer (NotepadNext-v0.14-Installer.exe: NSIS with
//! Modern UI) clicked through as a user does, for its real-program tests.
//!
//! Include it with `#[path = "common/notepadnext_wizard.rs"] mod notepadnext_wizard;`.

#![allow(dead_code)]

/// Next, I Agree, Next, Next and Install, and Finish: all at this place.
pub const BUTTON: &str = "m 643 516; d; u";
/// "Create Desktop Shortcut" on "Choose Components".
pub const DESKTOP_SHORTCUT: &str = "m 449 340; d; u";
/// "For me (admin)" on "Choose Users".
pub const FOR_ME: &str = "m 337 360; d; u";
/// "Run Notepad Next v0.14" on the Finish page.
pub const RUN_BOX: &str = "m 449 332; d; u";

/// A wait for the Finish page, however long the installing takes: the
/// dark blue picture on its left (at least 20000 of the 22500 pixels
/// darker than the grey of the pages before it, which have at most about
/// 2000 such, their text). A fixed wait (120 s) clicked the Run box on
/// the installing page of a slow host, and waited for nothing on a fast
/// one (#763; the same race as Notepad++'s, #761).
pub const FINISH_PAGE: &str = "p 270 300 150 150 <450 20000 600";

/// The whole wizard: `pages` (the steps up to and including the click on
/// Install), then a wait for the Finish page, "Run Notepad Next" unticked
/// and Finish clicked.
pub fn wizard(pages: &str) -> String {
    format!("{pages}; {FINISH_PAGE}; t 1; {RUN_BOX}; t 1; {BUTTON}")
}

/// The wizard for all users (the elevated copy takes over the input on
/// "Choose Users"), with the desktop shortcut ticked or not.
pub fn for_everyone(desktop_shortcut: bool) -> String {
    let shortcut = if desktop_shortcut { format!("{DESKTOP_SHORTCUT}; t 1; ") } else { String::new() };
    wizard(&format!("t 6; {BUTTON}; t 3; {BUTTON}; t 3; {BUTTON}; t 10; {shortcut}{BUTTON}; t 4; {BUTTON}"))
}

/// The wizard for the user alone ("For me"): it does not elevate.
pub fn for_me() -> String {
    wizard(&format!("t 6; {BUTTON}; t 3; {BUTTON}; t 3; {FOR_ME}; t 1; {BUTTON}; t 3; {BUTTON}; t 4; {BUTTON}"))
}
