//! Tests of the wheel, clicks, keys after clicks, the system fonts and drag detection.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::GuestWindow;
use super::windowpos_tests::{PROGRAM_PROC, Program};
use super::keyboard_tests::take_all;

/// Memory of a program on the desktop (a host is there), noting how
/// often it waited for input.
struct OnDesktop {
    memory: crate::win32::nt6::testing::Sparse,
    waits: u32,
}

impl GuestMemory for OnDesktop {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn has_host(&self) -> bool {
        true
    }
    fn pump(&mut self, _block: bool) {
        self.waits += 1;
        assert!(self.waits < 100, "waited for input that will not come");
    }
}

#[test]
fn the_wheel_goes_to_the_window_under_the_pointer() {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let window = GuestWindow { hwnd: 0x10, visible: true, x: 100, y: 100, width: 300, height: 200, ..Default::default() };
    ctx.shared.borrow_mut().gui.windows.push(window);
    // A notch towards the user, Shift held (on the keyboard: the flags
    // tell of the keys as the wheel turned).
    ctx.shared.borrow_mut().gui.async_keys[0x10] = 0x80;
    assert!(route_input(&ctx, &mut memory, RawInput::Wheel { x: 150, y: 160, delta: -WHEEL_DELTA, horizontal: false }));
    let message = ctx.shared.borrow_mut().gui.queue.pop_back().unwrap();
    assert_eq!((message.hwnd, message.message), (0x10, WM_MOUSEWHEEL));
    assert_eq!(message.wparam, 0xFF88_0004, "-120 in the high word, MK_SHIFT in the low");
    assert_eq!(message.lparam, make_long(150, 160), "screen coordinates");
    // Two notches to the right.
    assert!(route_input(&ctx, &mut memory, RawInput::Wheel { x: 150, y: 160, delta: 2 * WHEEL_DELTA, horizontal: true }));
    let message = ctx.shared.borrow_mut().gui.queue.pop_back().unwrap();
    assert_eq!((message.message, message.wparam >> 16), (WM_MOUSEHWHEEL, 240));
    // Over no window: nobody's. A disabled top-level window has it
    // (hit2710.c, #2710).
    assert!(!route_input(&ctx, &mut memory, RawInput::Wheel { x: 10, y: 10, delta: WHEEL_DELTA, horizontal: false }));
    assert!(ctx.shared.borrow().gui.queue.is_empty());
    ctx.shared.borrow_mut().gui.windows[0].disabled = true;
    assert!(route_input(&ctx, &mut memory, RawInput::Wheel { x: 150, y: 160, delta: WHEEL_DELTA, horizontal: false }));
    assert_eq!(ctx.shared.borrow().gui.queue.back().map(|m| (m.hwnd, m.message)), Some((0x10, WM_MOUSEWHEEL)));
}

/// #2097: the lock keys' toggle bits are as of the key messages taken,
/// like every key's (keys2088.c's A: Caps Lock pressed and let go, caps
/// 0000 until it took the WM_KEYDOWN, 0001 after), GetKeyboardState's
/// bytes too; GetAsyncKeyState tells nothing of them.
#[test]
fn the_lock_keys_toggle_bits_follow_the_messages_taken() {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let mut call = |name: &str, args: &[u32]| dispatch(&ctx, &mut memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
    let messages = [0x14, 0x91].map(|vk| [(WM_KEYDOWN, vk, true), (WM_KEYUP, vk, false)]).concat();
    for &(_, vk, down) in &messages {
        crate::win32::keystate::routed(&mut ctx.shared.borrow_mut().gui, vk, down);
    }
    assert_eq!(call("GetKeyState", &[0x14]), 0, "not taken: as it was");
    for &(message, vk, _) in &messages {
        crate::win32::keystate::taken(&mut ctx.shared.borrow_mut().gui, &GuestMessage { hwnd: 1, message, wparam: vk, lparam: 1 });
    }
    assert_eq!(call("GetKeyState", &[0x14]), 1, "VK_CAPITAL toggled");
    assert_eq!(call("GetKeyState", &[0x90]), 0);
    assert_eq!(call("GetKeyState", &[0x91]), 1);
    assert_eq!(call("GetAsyncKeyState", &[0x14]), 0, "not held");
    assert_eq!(call("GetKeyboardState", &[0x2000]), 1);
    let keys = memory.read_bytes(0x2000, 256).unwrap();
    assert_eq!((keys[0x14], keys[0x90], keys[0x91]), (1, 0, 1));
}

/// A process with top-level popup windows (no frame: all client)
/// handled by DefWindowProc, `hwnd` at (x, y) `width` by `height`,
/// later ones on top; the first one active.
fn windows_at(tops: &[(u32, i32, i32, i32, i32)]) -> ApiContext {
    let ctx = ApiContext { procs: std::rc::Rc::new([(0x7000, "DefWindowProcA".to_string())].into_iter().collect()), ..ApiContext::default() };
    for &(hwnd, x, y, width, height) in tops {
        let window = GuestWindow { hwnd, visible: true, style: WS_POPUP, wndproc: 0x7000, x, y, width, height, ..Default::default() };
        ctx.shared.borrow_mut().gui.windows.push(window);
    }
    ctx.shared.borrow_mut().gui.active_hwnd = tops[0].0;
    ctx
}

#[test]
fn after_a_middle_click_the_wheel_goes_to_the_window_under_the_pointer() {
    // #53, as Firefox takes a middle click on a link (seen in QEMU
    // with a PS/2 wheel mouse): it captures the mouse on any press
    // and releases it on a button-up whose wParam has no button down
    // (MK_LBUTTON, MK_RBUTTON, MK_MBUTTON); the new tab opens in the
    // background, and the notches after it scroll the page.
    let ctx = windows_at(&[(0x10, 100, 100, 300, 200), (0x20, 600, 100, 100, 100)]);
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
    let take = || ctx.shared.borrow_mut().gui.queue.pop_back().map(|m| (m.hwnd, m.message, m.wparam));
    assert!(route_input(&ctx, &mut memory, RawInput::Button { x: 150, y: 160, button: 2, down: true }));
    assert_eq!(take(), Some((0x10, 0x0207, 0x10)), "WM_MBUTTONDOWN with MK_MBUTTON");
    call(&mut memory, "SetCapture", &[0x10]);
    assert!(route_input(&ctx, &mut memory, RawInput::Button { x: 150, y: 160, button: 2, down: false }));
    assert_eq!(take(), Some((0x10, 0x0208, 0)), "WM_MBUTTONUP with no button down: Firefox lets the capture go");
    call(&mut memory, "ReleaseCapture", &[]);
    assert_eq!(call(&mut memory, "GetCapture", &[]), 0);
    for delta in [-WHEEL_DELTA, -WHEEL_DELTA, WHEEL_DELTA] {
        assert!(route_input(&ctx, &mut memory, RawInput::Wheel { x: 150, y: 160, delta, horizontal: false }));
        assert_eq!(take(), Some((0x10, WM_MOUSEWHEEL, (delta as i16 as u16 as u32) << 16)), "no MK_MBUTTON left in the flags");
    }
    assert_eq!(take(), None);
}

#[test]
fn a_click_and_then_space_reach_a_window_that_draws_its_own_button() {
    // #58: a WPF window is one window (HwndWrapper) with no child
    // windows; WPF finds its Button itself from the client point of
    // WM_LBUTTONDOWN, captures the mouse, and runs Click on the
    // WM_LBUTTONUP, asking GetKeyState(VK_LBUTTON) which buttons are
    // down as it takes each. Then Space, to the window with the focus,
    // presses the focused Button again. The window at (40, 40), its
    // button's middle at (104, 222) on the screen.
    let ctx = windows_at(&[(0x1008, 40, 40, 400, 260)]);
    ctx.shared.borrow_mut().gui.focus_hwnd = 0x1008;
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
    let mut take = |memory: &mut crate::win32::nt6::testing::Sparse| {
        let m = fetch_message(&ctx, memory, 0, 0, 0, true, false).map(|m| (m.hwnd, m.message, m.wparam, m.lparam));
        let held = call(memory, "GetKeyState", &[0x01]) & 0x8000 != 0;
        (m, held)
    };
    assert!(route_input(&ctx, &mut memory, RawInput::Button { x: 104, y: 222, button: 0, down: true }));
    assert_eq!(take(&mut memory), (Some((0x1008, 0x0201, 0x01, make_long(64, 182))), true), "WM_LBUTTONDOWN, MK_LBUTTON, at the client point; the button down");
    call(&mut memory, "SetCapture", &[0x1008]);
    assert!(route_input(&ctx, &mut memory, RawInput::Button { x: 104, y: 222, button: 0, down: false }));
    assert_eq!(take(&mut memory), (Some((0x1008, 0x0202, 0, make_long(64, 182))), false), "WM_LBUTTONUP with no button down; the button up");
    assert_eq!(call(&mut memory, "ReleaseCapture", &[]), 1);
    assert_eq!(call(&mut memory, "GetCapture", &[]), 0);
    for down in [true, false] {
        assert!(route_input(&ctx, &mut memory, RawInput::Key { vk: 0x20, down, ch: down.then_some(0x20), origin: None, given: None }));
    }
    let keys: Vec<(u32, u32, u32)> = std::iter::from_fn(|| fetch_message(&ctx, &mut memory, 0, 0, 0, true, false)).map(|m| (m.hwnd, m.message, m.wparam)).collect();
    assert_eq!(keys, [(0x1008, WM_KEYDOWN, 0x20), (0x1008, WM_KEYUP, 0x20)], "Space to the window with the focus");
}

#[test]
fn a_click_into_the_active_focused_window_changes_no_win32_focus_or_activation() {
    // #467: WPF keeps its element focus apart from Win32's. The click
    // on a row of ILSpy's assembly tree reaches its one HWND (the
    // window active and focused since it was shown) as WM_LBUTTONDOWN
    // and its WM_MOUSEACTIVATE (which Windows sends the active window
    // too, #882): no WM_KILLFOCUS/WM_SETFOCUS (which
    // would run WPF's focus restoring, HwndKeyboardInputProvider's
    // OnSetFocus). Each Focus() of a WPF element then asks
    // GetFocus, SetFocus(itself), GetFocus: SetFocus of the window
    // that already has the focus sends nothing and answers it, and
    // GetFocus still names it, so WPF's AcquireFocus succeeds. That
    // the first click there only activates the pane is ILSpy's own
    // doing (AssemblyListPane focuses itself when its pane becomes
    // active with nothing selected), as on Windows.
    let ctx = windows_at(&[(0x1008, 10, 10, 750, 550)]);
    let mut program = Program::default();
    ctx.shared.borrow_mut().gui.windows[0].wndproc = PROGRAM_PROC;
    ctx.shared.borrow_mut().gui.focus_hwnd = 0x1008;
    assert!(route_input(&ctx, &mut program, RawInput::Button { x: 100, y: 207, button: 0, down: true }));
    let sent: Vec<u32> = program.sent.iter().map(|&(_, message, _, _)| message).collect();
    for message in [WM_ACTIVATE, WM_NCACTIVATE, WM_KILLFOCUS, WM_SETFOCUS, WM_WINDOWPOSCHANGING, WM_WINDOWPOSCHANGED] {
        assert!(!sent.contains(&message), "{message:#x} sent: {sent:x?}");
    }
    let messages: Vec<u32> = take_all(&ctx, &mut program).iter().map(|&(_, message, _, _)| message).collect();
    assert!(messages.contains(&WM_LBUTTONDOWN), "{messages:x?}");
    program.sent.clear();
    let mut call = |name: &str, args: &[u32]| dispatch(&ctx, &mut program, &ImportName::ByName(name.into()), args, 0).unwrap().value;
    for _ in 0..2 {
        assert_eq!(call("GetFocus", &[]), 0x1008);
        assert_eq!(call("SetFocus", &[0x1008]), 0x1008, "the window that had it");
        assert_eq!(call("GetFocus", &[]), 0x1008);
        assert_eq!(call("GetActiveWindow", &[]), 0x1008);
    }
    assert_eq!(program.sent, [], "nothing sent to the window");
}

#[test]
fn scripted_keys_after_a_click_are_key_messages_and_translate_gives_their_characters() {
    // #58: the WPF program's script clicks into its text box (WPF
    // moves its own element focus; the one HWND keeps Win32's), types
    // a, b and c, and closes the window with Escape; ILSpy's moves in
    // its tree with Down and Right. Each key is WM_KEYDOWN and
    // WM_KEYUP to the window with the focus; a letter's WM_CHAR comes
    // only once TranslateMessage is given its WM_KEYDOWN (WPF's
    // dispatcher loop does that), next in the queue, before the
    // key-up. Escape as the script types it (`k 27`, no character)
    // and the arrows are keys alone.
    let ctx = windows_at(&[(0x1008, 40, 40, 400, 260)]);
    ctx.shared.borrow_mut().pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().gui.focus_hwnd = 0x1008;
    ctx.shared.borrow_mut().gui.script = Some(["m 354 224", "d", "u", "k 65 a", "k 66 b", "k 67 c", "k 40", "k 39", "k 27"].map(String::from).into());
    for _ in 0..9 {
        assert!(feed_script(&ctx));
    }
    assert_eq!(ctx.shared.borrow().gui.script.as_ref().map(|s| s.len()), Some(0), "the whole script fed");
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    const MSG: u32 = 0x2000;
    let mut taken = Vec::new();
    while let Some(m) = fetch_message(&ctx, &mut memory, 0, 0, 0, true, false) {
        if ![WM_LBUTTONDOWN, WM_LBUTTONUP, WM_KEYDOWN, WM_KEYUP, WM_CHAR].contains(&m.message) {
            continue;
        }
        let mut translated = None;
        if m.message == WM_KEYDOWN {
            write_message(&ctx, &mut memory, MSG, m);
            translated = Some(dispatch(&ctx, &mut memory, &ImportName::ByName("TranslateMessage".into()), &[MSG], 0).unwrap().value);
        }
        let lparam = if matches!(m.message, WM_LBUTTONDOWN | WM_LBUTTONUP) { m.lparam } else { 0 };
        taken.push((m.hwnd, m.message, m.wparam, lparam, translated));
        assert!(taken.len() < 40, "{taken:x?}");
    }
    let at = make_long(314, 184);
    let key = |vk: u32, ch: Option<char>| {
        // (TranslateMessage: nonzero for a key-down that types nothing
        // too, as on Windows, #2233.)
        let mut messages = vec![(0x1008, WM_KEYDOWN, vk, 0, Some(1))];
        messages.extend(ch.map(|c| (0x1008, WM_CHAR, c as u32, 0, None)));
        messages.push((0x1008, WM_KEYUP, vk, 0, None));
        messages
    };
    let mut expected = vec![(0x1008, WM_LBUTTONDOWN, 0x01, at, None), (0x1008, WM_LBUTTONUP, 0, at, None)];
    for (vk, ch) in [(0x41, Some('a')), (0x42, Some('b')), (0x43, Some('c')), (0x28, None), (0x27, None), (0x1B, None)] {
        expected.extend(key(vk, ch));
    }
    assert_eq!(taken, expected, "(window, message, wParam, a click's lParam, TranslateMessage's answer)");
    assert_eq!(ctx.shared.borrow().gui.focus_hwnd, 0x1008, "the focus where it was");
}

/// #998: the window with the mouse captured does not take the wheel
/// turned over another window (Windows, user940.c `994`, run
/// 50504955567; the whole section in `movesize_tests`).
#[test]
fn the_wheel_goes_to_the_window_under_the_pointer_whoever_has_the_mouse_captured() {
    let ctx = windows_at(&[(0x10, 100, 100, 300, 200), (0x20, 600, 100, 100, 100)]);
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
    let wheel_to = |memory: &mut crate::win32::nt6::testing::Sparse| {
        assert!(route_input(&ctx, memory, RawInput::Wheel { x: 150, y: 160, delta: -WHEEL_DELTA, horizontal: false }));
        ctx.shared.borrow_mut().gui.queue.pop_back().map(|m| m.hwnd)
    };
    call(&mut memory, "SetCapture", &[0x20]);
    assert_eq!(wheel_to(&mut memory), Some(0x10), "the window under the pointer's, not the captured one's");
    assert!(!route_input(&ctx, &mut memory, RawInput::Wheel { x: 900, y: 600, delta: -WHEEL_DELTA, horizontal: false }), "over no window: none, the capture's neither");
    call(&mut memory, "ReleaseCapture", &[]);
    assert_eq!(wheel_to(&mut memory), Some(0x10));
}

#[test]
fn the_wheel_goes_to_a_popup_under_the_pointer_and_past_it_once_hidden() {
    // A middle click off a link: Firefox's autoscroll popup
    // (MozillaDropShadowWindowClass) shows under the pointer, as a
    // top-level window over the browser's. The first notch is the
    // popup's (Windows gives the wheel to the window under the
    // pointer, and Firefox ends autoscrolling); once it is hidden, the
    // browser's window takes the next ones.
    let ctx = windows_at(&[(0x10, 100, 100, 300, 200), (0x30, 134, 144, 32, 32)]);
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let mut wheel_to = || {
        assert!(route_input(&ctx, &mut memory, RawInput::Wheel { x: 150, y: 160, delta: -WHEEL_DELTA, horizontal: false }));
        ctx.shared.borrow_mut().gui.queue.pop_back().map(|m| m.hwnd)
    };
    assert_eq!(wheel_to(), Some(0x30));
    ctx.shared.borrow_mut().gui.windows[1].visible = false;
    assert_eq!(wheel_to(), Some(0x10));
}

/// The system's fonts (#493): what Windows 10 gives at 96 dpi.
/// NONCLIENTMETRICS' caption, small caption, menu, status and message
/// fonts and the icon title font are Segoe UI 9 (an em of 12 pixels),
/// regular, in the ANSI and the wide structures alike;
/// DEFAULT_GUI_FONT is still "MS Shell Dlg" 8, and a theme's system
/// fonts are NONCLIENTMETRICS'.
#[test]
fn the_system_fonts_are_segoe_ui_9_and_the_gui_font_ms_shell_dlg() {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let api = |memory: &mut crate::win32::nt6::testing::Sparse, dll: &str, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(&ctx, memory, dll, &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
    };
    let ansi = |memory: &mut crate::win32::nt6::testing::Sparse, at: u32| {
        let lf = memory.read_bytes(at, 60).unwrap();
        let face: Vec<u8> = lf[28..60].iter().copied().take_while(|&b| b != 0).collect();
        (i32::from_le_bytes(lf[0..4].try_into().unwrap()), u32::from_le_bytes(lf[16..20].try_into().unwrap()), String::from_utf8(face).unwrap())
    };
    let wide = |memory: &mut crate::win32::nt6::testing::Sparse, at: u32| {
        let lf = memory.read_bytes(at, 92).unwrap();
        let units: Vec<u16> = lf[28..92].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        (i32::from_le_bytes(lf[0..4].try_into().unwrap()), u32::from_le_bytes(lf[16..20].try_into().unwrap()), String::from_utf16(&units).unwrap())
    };
    let segoe = (-12, 400, "Segoe UI".to_string());
    // SPI_GETNONCLIENTMETRICS, NONCLIENTMETRICSA: the five LOGFONTAs.
    memory.write_bytes(0x2000, &[0xAA; 344]);
    memory.write_u32(0x2000, 340);
    assert_eq!(api(&mut memory, "USER32.dll", "SystemParametersInfoA", &[0x29, 340, 0x2000, 0]), 1);
    for at in [24, 92, 160, 220, 280] {
        assert_eq!(ansi(&mut memory, 0x2000 + at), segoe, "the LOGFONTA at {at}");
    }
    // NONCLIENTMETRICSW (with iPaddedBorderWidth, as Vista's has it),
    // as .NET's SystemFonts.MessageBoxFont asks: lfMessageFont at 408.
    memory.write_bytes(0x3000, &[0xAA; 504]);
    memory.write_u32(0x3000, 504);
    assert_eq!(api(&mut memory, "USER32.dll", "SystemParametersInfoW", &[0x29, 504, 0x3000, 0]), 1);
    for at in [24, 124, 224, 316, 408] {
        assert_eq!(wide(&mut memory, 0x3000 + at), segoe, "the LOGFONTW at {at}");
    }
    // SPI_GETICONTITLELOGFONT.
    assert_eq!(api(&mut memory, "USER32.dll", "SystemParametersInfoA", &[0x1F, 60, 0x4000, 0]), 1);
    assert_eq!(ansi(&mut memory, 0x4000), segoe);
    assert_eq!(api(&mut memory, "USER32.dll", "SystemParametersInfoW", &[0x1F, 92, 0x4100, 0]), 1);
    assert_eq!(wide(&mut memory, 0x4100), segoe);
    // GetThemeSysFont(TMT_MSGBOXFONT): the message font.
    assert_eq!(api(&mut memory, "UxTheme.dll", "GetThemeSysFont", &[0, 805, 0x4200]), 0);
    assert_eq!(wide(&mut memory, 0x4200), segoe);
    // DEFAULT_GUI_FONT: MS Shell Dlg, an em of 11 pixels (8 points).
    let font = api(&mut memory, "GDI32.dll", "GetStockObject", &[17]);
    assert_eq!(api(&mut memory, "GDI32.dll", "GetObjectA", &[font, 60, 0x5000]), 60);
    assert_eq!(ansi(&mut memory, 0x5000), (-11, 400, "MS Shell Dlg".to_string()));
}

/// #742: DragDetect(hwnd, pt) follows the mouse until the button is
/// let go (FALSE), Esc is pressed (FALSE) or the pointer leaves the
/// SM_CXDRAG x SM_CYDRAG rectangle around pt with the button held
/// (TRUE); it takes the input meanwhile, and lets the capture go.
#[test]
fn drag_detect_ends_with_the_release_esc_or_a_move_out_of_the_drag_rectangle() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x10, visible: true, style: WS_POPUP, x: 100, y: 100, width: 300, height: 200, ..Default::default() });
    let mut memory = OnDesktop { memory: crate::win32::nt6::testing::Sparse::new(4), waits: 0 };
    let mut call = |args: &[u32], input: &[RawInput], held: u32| {
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.keys[0x01] = if held & 1 != 0 { 0x80 } else { 0 };
            shared.gui.keys[0x02] = if held & 2 != 0 { 0x80 } else { 0 };
            for event in input {
                shared.gui.push_input(*event);
            }
        }
        let result = dispatch(&ctx, &mut memory, &ImportName::ByName("DragDetect".into()), args, 0).map(|o| o.value).unwrap();
        let left = ctx.shared.borrow_mut().gui.input.drain(..).collect::<Vec<_>>();
        (result, left)
    };
    assert_eq!(system_metric(68, 800, 600), 4, "SM_CXDRAG");
    assert_eq!(system_metric(69, 800, 600), 4, "SM_CYDRAG");
    let (move_to, up) = (|x, y| RawInput::Move { x, y }, |x, y| RawInput::Button { x, y, button: 0, down: false });
    // The button already up (its release taken elsewhere): FALSE at once.
    assert_eq!(call(&[0x10, 200, 150], &[], 0), (0, vec![]));
    // Moves inside the rectangle, then the release: FALSE.
    assert_eq!(call(&[0x10, 200, 150], &[move_to(203, 147), move_to(196, 153), up(196, 153)], 1), (0, vec![]));
    // A move out of it: TRUE; the rest of the input is the program's.
    assert_eq!(call(&[0x10, 200, 150], &[move_to(202, 150), move_to(204, 150), up(204, 150)], 1), (1, vec![up(204, 150)]));
    assert_eq!(call(&[0x10, 200, 150], &[move_to(200, 145)], 1), (1, vec![]), "up and out");
    // Esc: FALSE.
    assert_eq!(call(&[0x10, 200, 150], &[RawInput::Key { vk: 0x1B, down: true, ch: None, origin: None, given: None }, move_to(240, 150)], 1), (0, vec![move_to(240, 150)]));
    // Another button pressed: FALSE.
    assert_eq!(call(&[0x10, 200, 150], &[RawInput::Button { x: 200, y: 150, button: 1, down: true }], 1).0, 0);
    assert_eq!(ctx.shared.borrow().gui.capture, 0, "the capture let go");
    // A release already queued as a message comes first: taken, FALSE.
    ctx.shared.borrow_mut().gui.queue.push_back(GuestMessage { hwnd: 0x10, message: WM_LBUTTONUP, wparam: 0, lparam: make_long(100, 50) });
    assert_eq!(call(&[0x10, 200, 150], &[move_to(260, 150)], 1), (0, vec![move_to(260, 150)]));
    assert!(ctx.shared.borrow().gui.queue.is_empty(), "the release is never a message");
    // Queued moves (at client points), the second out of the
    // rectangle: TRUE.
    let (cx, cy) = client_screen_origin(&ctx.shared.borrow().gui, 0x10);
    ctx.shared.borrow_mut().gui.queue.push_back(GuestMessage { hwnd: 0x10, message: WM_MOUSEMOVE, wparam: 1, lparam: make_long(201 - cx, 150 - cy) });
    ctx.shared.borrow_mut().gui.queue.push_back(GuestMessage { hwnd: 0x10, message: WM_MOUSEMOVE, wparam: 1, lparam: make_long(230 - cx, 150 - cy) });
    assert_eq!(call(&[0x10, 200, 150], &[], 1).0, 1);
    assert!(ctx.shared.borrow().gui.queue.is_empty(), "both taken");
    // The right button's loop (a list view's LVN_BEGINRDRAG).
    let right_up = RawInput::Button { x: 200, y: 150, button: 1, down: false };
    ctx.shared.borrow_mut().gui.keys[0x02] = 0x80;
    ctx.shared.borrow_mut().gui.push_input(right_up);
    assert!(!drag_detect(&ctx, &mut memory, (200, 150), 1));
    ctx.shared.borrow_mut().gui.keys[0x02] = 0x80;
    ctx.shared.borrow_mut().gui.push_input(move_to(200, 160));
    assert!(drag_detect(&ctx, &mut memory, (200, 150), 1));
}

#[test]
fn the_wheel_scrolls_three_lines_a_notch() {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    for what in [SPI_GETWHEELSCROLLLINES, SPI_GETWHEELSCROLLCHARS] {
        memory.write_u32(0x2000, 0xAAAA).unwrap();
        let result = dispatch(&ctx, &mut memory, &ImportName::ByName("SystemParametersInfoA".into()), &[what, 0, 0x2000, 0], 0).map(|o| o.value);
        assert_eq!(result, Some(1));
        assert_eq!(memory.read_bytes(0x2000, 4), Some(3u32.to_le_bytes().to_vec()));
    }
}

#[test]
fn following_a_press_ends_when_the_button_is_up() {
    // Another thread of the program took the release (it is a message
    // now): the window being dragged must not follow the pointer until
    // the next click.
    let ctx = ApiContext::default();
    let mut memory = OnDesktop { memory: crate::win32::nt6::testing::Sparse::new(4), waits: 0 };
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x10, visible: true, x: 100, y: 100, width: 300, height: 200, ..Default::default() });
    assert_eq!(next_raw_input_held(&ctx, &mut memory), None);
    assert_eq!(memory.waits, 0, "no wait for a release");
    // The caption dragged: a move after the release does not move it.
    ctx.shared.borrow_mut().gui.push_input(RawInput::Move { x: 400, y: 300 });
    move_size_loop(&ctx, &mut memory, 0x10, HTCAPTION, 150, 110);
    let window = ctx.shared.borrow().gui.window(0x10).map(|w| (w.x, w.y));
    assert_eq!(window, Some((100, 100)));
    // Held, the press is followed until its release.
    ctx.shared.borrow_mut().gui.keys[0x01] = 0x80;
    ctx.shared.borrow_mut().gui.push_input(RawInput::Button { x: 400, y: 300, button: 0, down: false });
    assert!(matches!(next_raw_input_held(&ctx, &mut memory), Some(RawInput::Move { .. })));
    assert!(matches!(next_raw_input_held(&ctx, &mut memory), Some(RawInput::Button { down: false, .. })));
    assert_eq!(next_raw_input_held(&ctx, &mut memory), None, "up now");
}

#[test]
fn get_key_state_answers_for_the_key_taken_not_the_keys_typed_since() {
    // Ctrl+L typed quickly (#71): Firefox peeks for a character after
    // each key, which turns all the input into messages at once; when
    // it handles the L, GetKeyState must still say Ctrl is held.
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(GuestWindow { hwnd: 0x10, visible: true, ..Default::default() });
        shared.gui.focus_hwnd = 0x10;
        for (vk, down) in [(0x11, true), (0x4C, true), (0x4C, false), (0x11, false)] {
            shared.gui.push_input(RawInput::Key { vk, down, ch: None, origin: None, given: None });
        }
    }
    let state = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str| {
        dispatch(&ctx, memory, &ImportName::ByName(name.into()), &[0x11], 0).unwrap().value & 0x8000 != 0
    };
    assert_eq!(fetch_message(&ctx, &mut memory, 0, WM_CHAR, WM_CHAR, false, false), None);
    assert!(ctx.shared.borrow().gui.input.is_empty(), "all of it is messages now");
    assert!(!state(&mut memory, "GetKeyState"), "no key taken yet");
    assert!(!state(&mut memory, "GetAsyncKeyState"), "the keyboard: Ctrl is up again");
    let mut seen = Vec::new();
    while let Some(m) = fetch_message(&ctx, &mut memory, 0, WM_KEYDOWN, WM_KEYUP, true, false) {
        seen.push((m.message, m.wparam, state(&mut memory, "GetKeyState")));
    }
    assert_eq!(
        seen,
        [(WM_KEYDOWN, 0x11, true), (WM_KEYDOWN, 0x4C, true), (WM_KEYUP, 0x4C, true), (WM_KEYUP, 0x11, false)],
        "Ctrl held from its WM_KEYDOWN to its WM_KEYUP"
    );
}
