//! Notepad++'s installer (npp.8.9.9.1.Installer.exe: NSIS with Modern UI)
//! clicked through as a user does, for its real-program tests.
//!
//! Include it with `#[path = "common/notepadpp.rs"] mod notepadpp;`.

#![allow(dead_code)]

/// Next, I Agree, Next, Next and Install, and Finish: all at this place.
pub const BUTTON: &str = "m 643 516; d; u";
/// "Run Notepad++" on the Finish page.
pub const RUN_BOX: &str = "m 449 332; d; u";

/// The wizard up to its Finish page, with "Run Notepad++" unticked; the
/// caller adds how it presses Finish. OK on the language box (Enter);
/// Next, I Agree, Next, Next and Install; then a wait for the Finish
/// page itself, however long the installing takes: its big green picture
/// on the left (at least 20000 of the 22500 pixels darker than the grey
/// of the other pages). Clicking on in time (the same button again,
/// a disabled Next while it installs) lost the race on a fast machine
/// (#761): the installing was done before the next click, which pressed
/// Finish with the box still ticked, and Notepad++ started.
pub fn to_finish() -> String {
    format!(
        "t 6; k 13; t 3; {BUTTON}; t 3; {BUTTON}; t 3; {BUTTON}; t 3; {BUTTON}; t 3; {BUTTON}; p 270 300 150 150 <450 20000 600; t 1; {RUN_BOX}; t 1"
    )
}

/// The whole wizard: [`to_finish`], then Finish clicked.
pub fn wizard() -> String {
    format!("{}; {BUTTON}", to_finish())
}
