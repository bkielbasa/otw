//! The registry `assoc2440.c` set up on Windows, for the tests that replay
//! its kept output (testdata/assoc2440-windows.txt, #2440).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::registry;

/// What Windows printed.
pub const LINES: &str = include_str!("testdata/assoc2440-windows.txt");

/// The probe's work folder, as the kept lines have it.
pub const WORK: &str = "D:\\a\\_temp\\a2440w";

/// The system folder of the Windows that was measured.
pub const SYSTEM: &str = "C:\\Windows\\system32";

/// The programs the probe put in its work folder (`a42gone.exe` is not).
pub fn is_there(program: &str) -> bool {
    [format!("{WORK}\\a40app.exe"), format!("{WORK}\\a45app.exe")].iter().any(|there| there.eq_ignore_ascii_case(program))
}

/// The texts in quotes of the first part of a kept line (`<W>` the work
/// folder).
pub fn quoted(part: &str) -> Vec<String> {
    part.split('"').skip(1).step_by(2).map(|text| text.replace("<W>", WORK)).collect()
}

/// The probe's classes, application and capabilities, under the user's
/// keys as the probe made them. Not its choice without a hash for `.a46`:
/// Windows ignores that one, OTW honours a choice as it is written.
pub fn register(hkcu: &str) {
    let set = |key: &str, name: &str, text: &str| registry::set_string(&format!("{hkcu}\\{key}"), name, text.as_bytes());
    let class = |key: &str, name: &str, text: &str| set(&format!("Software\\Classes\\{key}"), name, text);
    class(".a40", "", "a40doc");
    class("a40doc", "", "A40 Document");
    class("a40doc\\shell\\open\\command", "", &format!("\"{WORK}\\a40app.exe\" \"%1\""));
    class("a40doc\\shell\\edit\\command", "", &format!("\"{WORK}\\a40app.exe\" /e \"%1\""));
    class(".a42", "", "a42doc");
    class("a42doc\\shell\\open\\command", "", &format!("\"{WORK}\\a42gone.exe\" \"%1\""));
    registry::set(&format!("{hkcu}\\Software\\Classes\\.a43\\OpenWithProgids"), "a40doc", 0, &[]);
    class(".a45", "", "a45doc");
    class("a45doc\\shell\\open\\command", "", &format!("{WORK}\\a45app.exe -o %1"));
    class("Applications\\a45app.exe", "FriendlyAppName", "A45 Friendly");
    class("Applications\\a45app.exe\\shell\\open\\command", "", &format!("\"{WORK}\\a45app.exe\" \"%1\""));
    class(".a46", "", "a45doc");
    registry::create_key(&format!("{hkcu}\\Software\\Classes\\.a47\\OpenWithList\\a45app.exe"));
    class("a40link", "", "URL:A40 Link");
    class("a40link", "URL Protocol", "");
    let link = format!("\"{WORK}\\a40app.exe\" -url \"%1\"");
    class("a40link\\shell\\open\\command", "", &link);
    class("a42link\\shell\\open\\command", "", &link);
    class("a40url", "", "A40 URL");
    class("a40url", "URL Protocol", "");
    class("a40url\\shell\\open\\command", "", &format!("\"{WORK}\\a45app.exe\" -app \"%1\""));
    set("Software\\RegisteredApplications", "A40App", "Software\\A40App\\Capabilities");
    set("Software\\A40App\\Capabilities", "ApplicationName", "A40 Application");
    set("Software\\A40App\\Capabilities", "ApplicationDescription", "The probe's test application");
    set("Software\\A40App\\Capabilities\\FileAssociations", ".a40", "a40doc");
    set("Software\\A40App\\Capabilities\\FileAssociations", ".a44", "a40doc");
    class(".a48", "", "a45doc");
    set("Software\\A40App\\Capabilities\\FileAssociations", ".a48", "a40doc");
    set("Software\\A40App\\Capabilities\\URLAssociations", "a40link", "a40url");
    set("Software\\A40App\\Capabilities\\URLAssociations", "a43link", "a40url");
}
