//! A WinForms program built for the .NET Framework 4.8 (AnyCPU, so a
//! 64-bit process) shows its form on the genuine framework, takes typing
//! and Enter, and closes on Alt+F4 (#443, #57). On the way the framework
//! reads its configuration, impersonates (a stack walk through clr.dll's
//! native frames), asks BCrypt whether FIPS mode is on and catches the
//! C++ exceptions clr.dll throws through its cold code blocks, gets GDI's
//! halftone palette through GDI+, and runs the message loop.
//! Its `Application.EnableVisualStyles()` makes an activation context of
//! System.Windows.Forms.dll's comctl32 6 manifest (`CreateActCtxA`), which
//! turns OTW's built-in visual style on: WinForms finds comctl32 6 (it
//! looks up `ImageList_WriteEx`, #458), `IsAppThemed` is true, and the
//! button draws itself through the theme (`DrawThemeBackground`), the text
//! box gets the theme's field border (#480).
//!
//! The .NET Framework is not distributed with OTW: the test drive is the
//! one of `tests/netfx48_hello.rs` (`OTW_NETFX48_C`, `binaries/apps/
//! netfx48/C` or `~/otw-netfx48/C`) with the program at
//! `C:\apps\winhello\winhello.exe` (and its `.config`), built with the .NET
//! SDK for `net48` (Microsoft.NETFramework.ReferenceAssemblies):
//!
//! ```csharp
//! class MainForm : Form {
//!     public MainForm() {
//!         Text = "Hello WinForms on .NET Framework";
//!         ClientSize = new Size(360, 160);
//!         var label = new Label { Text = "Hello from .NET Framework " + Environment.Version, AutoSize = true, Location = new Point(16, 16) };
//!         var box = new TextBox { Location = new Point(16, 48), Width = 320 };
//!         var button = new Button { Text = "Greet", Location = new Point(16, 84) };
//!         button.Click += (s, e) => label.Text = "Hello, " + box.Text + "!";
//!         Controls.Add(label); Controls.Add(box); Controls.Add(button);
//!         AcceptButton = button;
//!     }
//! }
//! static class Program {
//!     [STAThread]
//!     static void Main() {
//!         Application.EnableVisualStyles();
//!         Application.Run(new MainForm());
//!     }
//! }
//! ```
//!
//! (`<OutputType>WinExe</OutputType>`, `<TargetFramework>net48</TargetFramework>`,
//! `<UseWindowsForms>true</UseWindowsForms>`, AnyCPU.)

#[path = "common/test_dir.rs"]
mod test_dir;

#[path = "common/stubs.rs"]
mod stubs;

use std::{cell::RefCell, fs, path::{Path, PathBuf}, rc::Rc};

use otw_vm::{vm::{NestedLauncher, Vm}, win32::SharedState};

const PROGRAM: &str = "C:\\apps\\winhello\\winhello.exe";

fn drive() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let home = std::env::var_os("HOME").map(|home| PathBuf::from(home).join("otw-netfx48/C"));
    let found = std::env::var_os("OTW_NETFX48_C")
        .map(PathBuf::from)
        .into_iter()
        .chain([root.join("binaries/apps/netfx48/C")])
        .chain(home)
        .find(|dir| dir.join("WINDOWS/Microsoft.NET/Framework64/v4.0.30319/clr.dll").is_file() && dir.join("apps/winhello/winhello.exe").is_file());
    if found.is_none() {
        eprintln!("skipping: no drive C: with the .NET Framework 4.8 and apps\\winhello\\winhello.exe");
    }
    found
}

/// A PPM screenshot: its width and its pixels (0xRRGGBB).
fn read_ppm(path: &Path) -> (usize, Vec<u32>) {
    let bytes = fs::read(path).expect("the screenshot");
    let mut fields = Vec::new();
    let mut at = 0;
    while fields.len() < 4 {
        while bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let start = at;
        while !bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        fields.push(String::from_utf8_lossy(&bytes[start..at]).into_owned());
    }
    let width: usize = fields[1].parse().unwrap();
    let pixels = bytes[at + 1..].chunks_exact(3).map(|c| (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32).collect();
    (width, pixels)
}

fn typing(text: &str) -> String {
    text.chars().map(|c| format!("k {} {c}; ", c.to_ascii_uppercase() as u32)).collect()
}

#[test]
#[ignore = "needs the genuine .NET Framework 4.8 on a test drive; `make test-real`"]
fn a_net_framework_winforms_form_shows_takes_enter_and_closes() {
    let Some(drive) = drive() else {
        return;
    };
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(600));
        eprintln!("did not finish in 10 minutes");
        std::process::exit(1);
    });
    let shots = test_dir::TestDir::new("netfx48-winforms");
    fs::create_dir_all(&shots).unwrap();
    let (before, after) = (shots.join("before.ppm"), shots.join("after.ppm"));
    let fonts = std::env::var_os("OTW_FONTS_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fonts"));
    std::env::set_var("OTW_FONT_DIRS", &fonts);
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    std::env::set_var("OTW_IDLE_EXIT", "60");
    // The text box has the focus; Enter clicks the form's AcceptButton.
    let script = format!(
        "f Hello 300; t 3; s {}; {}k 13; t 2; s {}; f Hello 10; kd 0x12; k 0x73; ku 0x12",
        before.display(),
        typing("OTW"),
        after.display()
    );
    std::env::set_var("OTW_INPUT", &script);
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let vm = Vm::from_drive(PROGRAM.as_bytes(), format!("\"{PROGRAM}\"").as_bytes(), shared.clone()).expect("loads");
    let code = vm.run().expect("runs").exit_code;
    let idle = shared.borrow().gui.idle_exits;
    assert_eq!(idle, 0, "Alt+F4 closed the form, not the end of the script");
    assert_eq!(code, 0, "Application.Run returned and Main ended");

    // The form on the desktop: the part of the screen that is not the
    // desktop's colour, its label the first row of text in it.
    let (width, shown) = read_ppm(&before);
    let (_, greeted) = read_ppm(&after);
    let desktop = shown[shown.len() - 1];
    let height = shown.len() / width;
    let rows: Vec<usize> = (0..height).filter(|&y| (0..width).any(|x| shown[y * width + x] != desktop)).collect();
    assert!(rows.len() > 100, "a form on the screen ({} rows)", rows.len());
    let dark = |pixels: &[u32], y: usize| (0..width).filter(|&x| (0..3).all(|i| pixels[y * width + x] >> (8 * i) & 0xFF < 0x60)).count();
    let changed: Vec<usize> = rows.iter().copied().filter(|&y| (0..width).any(|x| shown[y * width + x] != greeted[y * width + x])).collect();
    assert!(!changed.is_empty(), "Enter changed the form");
    assert!(changed.iter().any(|&y| dark(&shown, y) > 0 && dark(&greeted, y) > 0), "the label's text was redrawn");

    // Themed (#480): the Greet button (75 x 23, the AcceptButton, so
    // "defaulted") is the theme's light face in an accent outline; the
    // focused text box (320 wide) the theme's field, outlined in the
    // accent, its top and bottom lines as wide as the box.
    use otw_vm::win32::{theme, uxtheme::look};
    let count = |colour: u32| shown.iter().filter(|&&p| p == colour).count();
    assert!(count(look::FACE) > 900, "the button's themed face: {} pixels", count(look::FACE));
    assert!(count(theme::ACCENT_STRONG) > 150, "the default button's outline: {} pixels", count(theme::ACCENT_STRONG));
    let longest_run = |y: usize, colour: u32| {
        let (mut best, mut run) = (0, 0);
        for x in 0..width {
            run = if shown[y * width + x] == colour { run + 1 } else { 0 };
            best = best.max(run);
        }
        best
    };
    let box_edges = rows.iter().filter(|&&y| (300..=330).contains(&longest_run(y, theme::ACCENT))).count();
    assert!(box_edges >= 2, "the focused text box's accent outline ({box_edges} rows)");
    let _ = fs::remove_dir_all(&shots);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
