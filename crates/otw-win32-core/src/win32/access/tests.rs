#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, ImportName};

const WINDOWS: &str = include_str!("../testdata/access553-windows.txt");

fn spi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: [u32; 4]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value
}

/// The value after `prefix` on the first line of Windows' output that
/// starts with it, up to the next space.
fn windows_value<'a>(prefix: &str, field: &str) -> &'a str {
    let line = WINDOWS.lines().find(|l| l.starts_with(prefix)).unwrap_or_else(|| panic!("{prefix}"));
    let at = line.find(&format!("{field}=")).unwrap_or_else(|| panic!("{field} in {line}")) + field.len() + 1;
    line[at..].split(' ').next().unwrap()
}

fn hex(text: &str) -> u32 {
    u32::from_str_radix(text.trim_start_matches("0x"), 16).unwrap()
}

/// What a program reads with nothing chosen is what Windows starts with
/// (the runner's, but for animations, which Windows Server keeps off).
#[test]
fn programs_read_what_windows_starts_with() {
    let _drive = crate::win32::crt::TestDir::drive("access-programs_rea");
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    // HIGHCONTRASTA: cbSize 12 in a 32-bit program.
    memory.write_u32(0x1000, 12);
    assert_eq!(spi(&ctx, &mut memory, "SystemParametersInfoA", [SPI_GETHIGHCONTRAST, 0, 0x1000, 0]), 1, "uiParam is not looked at");
    assert_eq!(memory.read_u32(0x1004), Some(hex(windows_value("default: SPI_GETHIGHCONTRAST r=1", "flags"))));
    let scheme = memory.read_u32(0x1008).unwrap();
    assert!(scheme != 0, "a scheme of \"\", not NULL");
    assert_eq!(memory.read_bytes(scheme, 1), Some(vec![0]));
    assert!(WINDOWS.contains("default: SPI_GETHIGHCONTRAST r=1 err=0 cbSize=16 flags=0x7e scheme=\"\""));
    // STICKYKEYS.
    memory.write_u32(0x1100, 8);
    assert_eq!(spi(&ctx, &mut memory, "SystemParametersInfoW", [SPI_GETSTICKYKEYS, 8, 0x1100, 0]), 1);
    assert_eq!(memory.read_u32(0x1104), Some(hex(windows_value("default: SPI_GETSTICKYKEYS", "flags"))));
    // The message duration.
    assert_eq!(spi(&ctx, &mut memory, "SystemParametersInfoW", [SPI_GETMESSAGEDURATION, 0, 0x1200, 0]), 1);
    assert_eq!(memory.read_u32(0x1200).unwrap().to_string(), windows_value("default: SPI_GETMESSAGEDURATION", "value"));
    // Animations: on, as Windows 10 and 11 have them (the runner, a
    // Windows Server, keeps them off: its UserPreferencesMask has the
    // bit clear, and setting them on set it).
    assert_eq!(spi(&ctx, &mut memory, "SystemParametersInfoW", [SPI_GETCLIENTAREAANIMATION, 0, 0x1300, 0]), 1);
    assert_eq!(memory.read_u32(0x1300), Some(1));
    assert!(WINDOWS.contains("UserPreferencesMask r=0 type=3 bin=9012038010000000"));
    assert!(WINDOWS.contains("UserPreferencesMask r=0 type=3 bin=9012038012000000"), "on: byte 4's bit 1");
}

/// The structures' size is checked, uiParam is not; a NULL pointer fails
/// the plain values with ERROR_NOACCESS (998), as on Windows.
#[test]
fn a_wrong_size_or_no_buffer_fails_as_on_windows() {
    let _drive = crate::win32::crt::TestDir::drive("access-a_wrong_size");
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    for (line, ok) in [
        ("SPI_GETHIGHCONTRAST uiParam=0 cbSize=0: r=0", false),
        ("SPI_GETHIGHCONTRAST uiParam=0 cbSize=ok: r=1", true),
        ("SPI_GETHIGHCONTRAST uiParam=ok cbSize=0: r=0", false),
        ("SPI_GETSTICKYKEYS uiParam=0 cbSize=0: r=0", false),
        ("SPI_GETSTICKYKEYS uiParam=0 cbSize=ok: r=1", true),
        ("SPI_GETSTICKYKEYS uiParam=ok cbSize=0: r=0", false),
    ] {
        assert!(WINDOWS.contains(line), "{line}");
        let (action, size) = if line.contains("HIGHCONTRAST") { (SPI_GETHIGHCONTRAST, 12) } else { (SPI_GETSTICKYKEYS, 8) };
        let ui = if line.contains("uiParam=ok") { size } else { 0 };
        memory.write_u32(0x2000, if ok { size } else { 0 });
        ctx.shared.borrow_mut().last_error = 0;
        assert_eq!(spi(&ctx, &mut memory, "SystemParametersInfoW", [action, ui, 0x2000, 0]), u32::from(ok), "{line}");
        assert_eq!(ctx.shared.borrow().last_error, 0, "no error code: {line}");
    }
    for action in [SPI_GETCLIENTAREAANIMATION, SPI_GETMESSAGEDURATION] {
        assert_eq!(spi(&ctx, &mut memory, "SystemParametersInfoW", [action, 0, 0, 0]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 998);
    }
    assert!(WINDOWS.contains("SPI_GETCLIENTAREAANIMATION null: r=0 err=998"));
    assert!(WINDOWS.contains("SPI_GETMESSAGEDURATION null: r=0 err=998"));
    // A 64-bit program's HIGHCONTRAST is 16 bytes, its scheme a pointer
    // at 8.
    let mut wide = Sparse::new(8);
    wide.write_u32(0x2000, 12);
    assert_eq!(spi(&ctx, &mut wide, "SystemParametersInfoW", [SPI_GETHIGHCONTRAST, 0, 0x2000, 0]), 0);
    wide.write_u32(0x2000, 16);
    assert_eq!(spi(&ctx, &mut wide, "SystemParametersInfoW", [SPI_GETHIGHCONTRAST, 0, 0x2000, 0]), 1);
    assert!(wide.read_u64(0x2008).unwrap() != 0);
}

/// A program's SET changes what every program reads; SPIF_UPDATEINIFILE
/// keeps it where Windows keeps it, SPIF_SENDCHANGE tells the windows
/// WM_SETTINGCHANGE with the action as wParam and "" as lParam; without
/// them nothing is kept or told (Windows answered 7 after an unsaved set
/// and kept 30 in the registry).
#[test]
fn a_programs_set_is_read_kept_and_told_as_its_flags_say() {
    let _drive = crate::win32::crt::TestDir::drive("access-a_programs_s");
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    test_told();
    assert_eq!(spi(&ctx, &mut memory, "SystemParametersInfoW", [SPI_SETMESSAGEDURATION, 0, 30, 3]), 1);
    assert_eq!(current().message_seconds, 30);
    assert_eq!(test_told(), [SPI_SETMESSAGEDURATION]);
    let key = format!("HKEY_CURRENT_USER\\{ACCESSIBILITY}");
    assert_eq!(crate::win32::registry::query(&key, "MessageDuration"), Some((REG_DWORD, 30u32.to_le_bytes().to_vec())));
    assert_eq!(spi(&ctx, &mut memory, "SystemParametersInfoW", [SPI_SETMESSAGEDURATION, 0, 7, 0]), 1);
    assert_eq!(current().message_seconds, 7);
    assert!(test_told().is_empty());
    assert_eq!(crate::win32::registry::query(&key, "MessageDuration"), Some((REG_DWORD, 30u32.to_le_bytes().to_vec())), "not kept");
    assert!(WINDOWS.contains("after 7 unsaved: SPI_GETMESSAGEDURATION r=1 err=0 value=7"));
    assert!(WINDOWS.contains("  value MessageDuration type=4 size=4 dword=30"));
    // A program's write of the registry alone changes nothing.
    crate::win32::registry::set(&key, "MessageDuration", REG_DWORD, &12u32.to_le_bytes());
    assert_eq!(current().message_seconds, 7);
    assert!(WINDOWS.contains("after the registry write: SPI_GETMESSAGEDURATION r=1 err=0 value=7"));
    // Animations off, saved: the mask's bit.
    assert_eq!(spi(&ctx, &mut memory, "SystemParametersInfoA", [SPI_SETCLIENTAREAANIMATION, 0, 0, 3]), 1);
    assert!(!animation());
    let mask = crate::win32::registry::query(&format!("HKEY_CURRENT_USER\\{DESKTOP_KEY}"), "UserPreferencesMask").unwrap().1;
    assert_eq!(mask[4] & 0x02, 0);
    // Sticky keys on through STICKYKEYS: SPIF_SENDCHANGE alone tells
    // nobody (spi1226), with SPIF_UPDATEINIFILE it does.
    memory.write_u32(0x3000, 8);
    memory.write_u32(0x3004, 0x1FF);
    assert_eq!(spi(&ctx, &mut memory, "SystemParametersInfoW", [SPI_SETSTICKYKEYS, 8, 0x3000, 2]), 1);
    assert!(sticky_keys());
    assert_eq!(test_told(), [SPI_SETCLIENTAREAANIMATION]);
    assert_eq!(spi(&ctx, &mut memory, "SystemParametersInfoW", [SPI_SETSTICKYKEYS, 8, 0x3000, 3]), 1);
    assert_eq!(test_told(), [SPI_SETSTICKYKEYS]);
    // Each wParam as Windows sent it, lParam "".
    for (phase, action) in [
        ("SPI_SETCLIENTAREAANIMATION flip", SPI_SETCLIENTAREAANIMATION),
        ("SPI_SETMESSAGEDURATION 30", SPI_SETMESSAGEDURATION),
        ("SPI_SETSTICKYKEYS on", SPI_SETSTICKYKEYS),
        ("SPI_SETHIGHCONTRAST on", SPI_SETHIGHCONTRAST),
    ] {
        for who in ["A", "W"] {
            let line = format!("  [{phase}] {who} WM_SETTINGCHANGE wp={action:#x} lp=\"\"");
            assert!(WINDOWS.lines().any(|l| l == line), "{line}");
        }
        assert_eq!(messages_for(action)[0], (WM_SETTINGCHANGE, action, Some("")));
    }
}

/// High contrast on: HCF_HIGHCONTRASTON, the scheme "High Contrast
/// Black", its system colours, WM_SYSCOLORCHANGE after the setting's
/// message, and the palette OTW draws with.
#[test]
fn high_contrast_is_windows_high_contrast_black() {
    let _drive = crate::win32::crt::TestDir::drive("access-high_contras");
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let before = crate::win32::gdi::sys_color(5);
    memory.write_u32(0x1000, 12);
    memory.write_u32(0x1004, HIGH_CONTRAST_FLAGS | HCF_HIGHCONTRASTON);
    memory.write_u32(0x1008, 0);
    assert_eq!(spi(&ctx, &mut memory, "SystemParametersInfoW", [SPI_SETHIGHCONTRAST, 12, 0x1000, 3]), 1);
    assert!(high_contrast());
    memory.write_u32(0x1100, 12);
    assert_eq!(spi(&ctx, &mut memory, "SystemParametersInfoW", [SPI_GETHIGHCONTRAST, 12, 0x1100, 0]), 1);
    assert_eq!(memory.read_u32(0x1104), Some(hex(windows_value("high contrast on: SPI_GETHIGHCONTRAST r=1", "flags"))));
    let scheme = memory.read_u32(0x1108).unwrap();
    let units: Vec<u16> = memory.read_bytes(scheme, 64).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
    assert_eq!(String::from_utf16(&units).unwrap(), "High Contrast Black");
    assert!(WINDOWS.contains("high contrast on: SPI_GETHIGHCONTRAST r=1 err=0 cbSize=16 flags=0x7f scheme=\"High Contrast Black\""));
    // The ANSI structure's name is ANSI.
    memory.write_u32(0x1200, 12);
    assert_eq!(spi(&ctx, &mut memory, "SystemParametersInfoA", [SPI_GETHIGHCONTRAST, 12, 0x1200, 0]), 1);
    let ansi = memory.read_u32(0x1208).unwrap();
    assert_eq!(memory.read_bytes(ansi, 20).unwrap(), b"High Contrast Black\0");
    // Kept as Windows keeps it.
    let key = format!("HKEY_CURRENT_USER\\{HIGH_CONTRAST_KEY}");
    assert_eq!(crate::win32::registry::query(&key, "Flags").map(|(t, d)| (t, String::from_utf8(d).unwrap())), Some((REG_SZ, "127".into())));
    assert!(WINDOWS.contains("  value Flags type=1 size=8 sz=\"127\""));
    assert_eq!(crate::win32::registry::query(&key, "High Contrast Scheme").map(|(_, d)| d), Some(b"High Contrast Black".to_vec()));
    // GetSysColor: each of Windows' (COLORREF in the output).
    let line = WINDOWS.lines().find(|l| l.starts_with("high contrast on: colours")).unwrap();
    for item in line.split(' ').skip(4) {
        let (index, colour) = item.split_once('=').unwrap();
        let index: u32 = index.parse().unwrap();
        assert_eq!(crate::win32::gdi::sys_color(index), crate::win32::gfx::colorref_to_rgb(hex(colour)), "colour {index}");
        assert_eq!(HIGH_CONTRAST_COLOURS[index as usize], crate::win32::gfx::colorref_to_rgb(hex(colour)));
    }
    // OTW's own palette is high contrast's.
    assert_eq!(crate::win32::theme::palette(), &crate::win32::theme::HIGH_CONTRAST);
    // The messages: the setting's, then WM_SYSCOLORCHANGE (Windows sent
    // it right after), and the look's word.
    let messages = messages_for(SPI_SETHIGHCONTRAST);
    assert_eq!(messages[1], (WM_SYSCOLORCHANGE, 0, None));
    assert!(WINDOWS.contains("  [SPI_SETHIGHCONTRAST on] W message 0x15 wp=0 lp=0"));
    assert!(WINDOWS.contains("  [SPI_SETHIGHCONTRAST on] W WM_SETTINGCHANGE wp=0 lp=\"ImmersiveColorSet\""));
    assert_eq!(messages[2], (WM_SETTINGCHANGE, 0, Some("ImmersiveColorSet")));
    // Off: the colours are the look's again; Windows keeps the scheme's
    // name.
    let off = current().with_high_contrast(false);
    assert_eq!(set(off), [SPI_SETHIGHCONTRAST]);
    assert_eq!(crate::win32::gdi::sys_color(5), before);
    memory.write_u32(0x1300, 12);
    spi(&ctx, &mut memory, "SystemParametersInfoW", [SPI_GETHIGHCONTRAST, 12, 0x1300, 0]);
    assert_eq!(memory.read_u32(0x1304), Some(0x7E));
    assert!(WINDOWS.contains("high contrast off: SPI_GETHIGHCONTRAST r=1 err=0 cbSize=16 flags=0x7e scheme=\"High Contrast Black\""));
    let kept = memory.read_u32(0x1308).unwrap();
    assert_eq!(memory.read_bytes(kept, 2), Some(vec![b'H', 0]), "still named");
}

/// The shell's switches: kept and read back under the user's key, each
/// change told to every window as its own WM_SETTINGCHANGE, a cross-
/// process notification with its text copied.
#[test]
fn the_shells_switches_are_kept_and_told() {
    let _drive = crate::win32::crt::TestDir::drive("access-the_shells_s");
    let hkcu = "HKEY_USERS\\S-1-5-21-553-553-553-1001";
    assert_eq!(saved(hkcu), Settings::default(), "Windows' own when nothing is kept");
    let mine = Settings { high_contrast: 0x7F, sticky_keys: 0x1FF, animation: false, message_seconds: 30 };
    test_told();
    assert_eq!(apply(hkcu, mine), [SPI_SETHIGHCONTRAST, SPI_SETSTICKYKEYS, SPI_SETCLIENTAREAANIMATION, SPI_SETMESSAGEDURATION]);
    assert_eq!(test_told(), [SPI_SETHIGHCONTRAST, SPI_SETSTICKYKEYS, SPI_SETCLIENTAREAANIMATION, SPI_SETMESSAGEDURATION]);
    assert_eq!(current(), mine);
    assert_eq!(saved(hkcu), mine);
    assert_eq!(crate::win32::registry::query(&format!("{hkcu}\\{STICKY_KEYS_KEY}"), "Flags").map(|(_, d)| d), Some(b"511".to_vec()));
    assert!(apply(hkcu, mine).is_empty(), "nothing changed: nobody told");
    assert!(test_told().is_empty());
    // Loaded at log-on.
    set(Settings::default());
    load(hkcu);
    assert_eq!(current(), mine);
    // The messages, to each window.
    let messages = change_messages(&[SPI_SETSTICKYKEYS, SPI_SETHIGHCONTRAST], &[(0x1_0010, 7), (0x2_0010, 9)]);
    assert_eq!(messages.len(), 2 + 4 * 2);
    let (pid, first) = &messages[0];
    assert_eq!((*pid, first.hwnd, first.message, first.wparam, first.from), (7, 0x1_0010, WM_SETTINGCHANGE, SPI_SETSTICKYKEYS, 0));
    assert!(first.wide && first.kind == crate::win32::xmsg::Kind::Notify && first.lparam != 0);
    assert_eq!(first.data.as_deref(), Some(&[0u8, 0][..]), "\"\": its terminator alone");
    let syscolor = messages.iter().find(|(_, m)| m.message == WM_SYSCOLORCHANGE).unwrap();
    assert_eq!((syscolor.1.lparam, syscolor.1.data.as_ref()), (0, None));
    // The frames follow high contrast's message, not sticky keys'.
    assert!(!is_look_change(&messages[0].1));
    let hc = messages.iter().find(|(_, m)| m.wparam == SPI_SETHIGHCONTRAST).unwrap();
    assert!(is_look_change(&hc.1));
    assert!(crate::win32::theme::is_change(&messages[messages.len() - 3].1), "ImmersiveColorSet");
    // Then the theme's change (high contrast is on), lParam 1 (#1051).
    let (_, last) = messages.last().unwrap();
    assert_eq!((last.message, last.wparam, last.lparam, last.data.as_ref()), (WM_THEMECHANGED, HC_THEME_OFF, 1, None));
}

/// Keys a program types pass sticky keys by: with sticky keys on,
/// Windows typed SendInput's Shift, then a, as "a" (the shift up between),
/// and Ctrl, then c, as "c". OTW latches only the keyboard's keys
/// (`keymap::Sticky`, in the desktop's keyboard path).
#[test]
fn windows_does_not_latch_a_programs_keys() {
    let typed: Vec<&str> = WINDOWS.lines().filter(|l| l.starts_with("  [typing: shift tapped, a, a] W ")).collect();
    assert!(typed.iter().any(|l| l.ends_with("W key up vk=0x10 lp=0xc02a0001 shift=0x1 ctrl=0 alt=0")), "Shift went up at once");
    assert!(typed.iter().filter(|l| l.contains(" char ")).all(|l| l.contains("char 0x61 shift=0x1")), "lower-case a");
    assert!(WINDOWS.contains("  [typing: ctrl tapped, c, c] W char 0x63 shift=0 ctrl=0x1"));
    assert!(WINDOWS.contains("typing: shift tapped, a, a: SPI_GETSTICKYKEYS r=1 err=0 cbSize=8 flags=0x1ff"), "while it was on");
}
