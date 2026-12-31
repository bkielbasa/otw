//! Ctrl+A in an edit, a multiline edit and a combo box's edit, and the key
//! state and characters of keys typed in one burst, replaying what Windows
//! gave (windows-oracle ctrla2136.c, run 51767539770, #2136).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::*;
use super::*;
use crate::win32::RawInput;

const ORACLE: &str = include_str!("testdata/ctrla2136-windows.txt");
const ORACLE_V5: &str = include_str!("testdata/ctrla2136v5-windows.txt");
const MSG: u32 = 0x2_A000;
const TEXT: u32 = 0x2_A100;
const INPUTS: u32 = 0x2_A200;
const SEL: u32 = 0x2_A400;

fn api(ctx: &ApiContext, memory: &mut Sparse, name: &'static str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", crate::kernel::pe::ImportName::named(name), args, 0).map_or(0, |o| o.value)
}

/// The probe's window 0x20 with its three edits, in front with the
/// focus: the single-line edit, the multiline one and the combo box's
/// (with the combo box, whose text is the edit's).
struct Scene {
    ctx: ApiContext,
    memory: Sparse,
    edits: [(u32, u32); 3],
}

const NAMES: [&str; 3] = ["single", "multi", "combo"];

impl Scene {
    fn new(themed: bool) -> Self {
        let ctx = unicode_ctx();
        let mut memory = Sparse::default();
        ctx.shared.borrow_mut().pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        let single = made(&ctx, &mut memory, false, "Edit", "", 0x0001_0080); // WS_TABSTOP | ES_AUTOHSCROLL
        let multi = made(&ctx, &mut memory, false, "Edit", "", 0x0001_0044); // ES_MULTILINE | ES_AUTOVSCROLL
        let combo = made(&ctx, &mut memory, false, "ComboBox", "", 0x0001_0042); // CBS_DROPDOWN | CBS_AUTOHSCROLL
        let field = ctx.shared.borrow().gui.windows.iter().find(|w| w.parent == combo && w.class.eq_ignore_ascii_case("Edit")).map(|w| w.hwnd).expect("the combo box's edit");
        crate::win32::user::activate(&ctx, &mut memory, 0x20, 1);
        Self { ctx, memory, edits: [(single, single), (multi, multi), (field, combo)] }
    }

    fn api(&mut self, name: &'static str, args: &[u32]) -> u32 {
        api(&self.ctx, &mut self.memory, name, args)
    }

    /// The text "hello world", the focus and the caret at 0 in edit `i`.
    fn reset(&mut self, i: usize) {
        let (edit, owner) = self.edits[i];
        self.memory.write_bytes(TEXT, b"hello world\0").unwrap();
        self.api("SetWindowTextA", &[owner, TEXT]);
        self.api("SetFocus", &[edit]);
        self.api("SendMessageA", &[edit, 0x00B1, 0, 0]); // EM_SETSEL
        self.pump(i, false);
    }

    /// The program's message loop until nothing waits (IsDialogMessage of
    /// the window first with `dialog`): the key and character messages
    /// edit `i` got, with GetKeyState's Ctrl, Shift and Alt as it got
    /// each, as the probe prints them.
    fn pump(&mut self, i: usize, dialog: bool) -> Vec<String> {
        let edit = self.edits[i].0;
        let mut got = Vec::new();
        for _ in 0..200 {
            let Some(m) = crate::win32::user::fetch_message(&self.ctx, &mut self.memory, 0, 0, 0, true, false) else {
                return got;
            };
            if m.hwnd == edit && (0x0100..=0x0107).contains(&m.message) && m.message != 0x0103 {
                let mut down = |vk: u32| u32::from(self.api("GetKeyState", &[vk]) & 0x8000 != 0);
                let (ctrl, shift, alt) = (down(0x11), down(0x10), down(0x12));
                got.push(format!("msg={:04X} w={:02X} l={:08X} ctrl={ctrl} shift={shift} alt={alt}", m.message, m.wparam, m.lparam));
            }
            crate::win32::user::write_message(&self.ctx, &mut self.memory, MSG, m);
            if dialog && self.api("IsDialogMessageA", &[0x20, MSG]) != 0 {
                continue;
            }
            self.api("TranslateMessage", &[MSG]);
            self.api("DispatchMessageA", &[MSG]);
        }
        panic!("the queue never emptied: {got:?}");
    }

    /// EM_GETSEL and the text of edit `i`, as the probe prints them.
    fn report(&mut self, i: usize) -> String {
        let edit = self.edits[i].0;
        self.api("SendMessageA", &[edit, 0x00B0, SEL, SEL + 4]);
        let (start, end) = (self.memory.read_u32(SEL).unwrap(), self.memory.read_u32(SEL + 4).unwrap());
        self.memory.write_bytes(TEXT, &[0; 64]).unwrap();
        self.api("GetWindowTextA", &[edit, TEXT, 64]);
        let text = read_cstr(&mut self.memory, TEXT);
        format!("sel={start},{end} text=\"{}\"", String::from_utf8_lossy(&text))
    }

    /// SendInput of `mod` down, `key` down, `key` up, `mod` up, as one call.
    fn burst(&mut self, modifier: u16, key: u16) {
        for (at, (vk, up)) in [(modifier, false), (key, false), (key, true), (modifier, true)].into_iter().enumerate() {
            let input = INPUTS + 28 * at as u32;
            self.memory.write_bytes(input, &[0; 28]).unwrap();
            self.memory.write_u32(input, 1).unwrap(); // INPUT_KEYBOARD
            self.memory.write_bytes(input + 4, &vk.to_le_bytes()).unwrap();
            self.memory.write_u32(input + 8, if up { 2 } else { 0 }).unwrap(); // KEYEVENTF_KEYUP
        }
        assert_eq!(self.api("SendInput", &[4, INPUTS, 28]), 4);
    }

    /// The headless runner's script steps, fed as it feeds them.
    fn script(&mut self, steps: &[&str]) {
        self.ctx.shared.borrow_mut().gui.script = Some(steps.iter().map(|s| s.to_string()).collect());
        for _ in steps {
            assert!(crate::win32::user::feed_script(&self.ctx));
        }
    }

    /// Ctrl down or up in the thread's key state (the probe's
    /// SetKeyboardState).
    fn ctrl(&mut self, down: bool) {
        let mut shared = self.ctx.shared.borrow_mut();
        for vk in [0x11, 0xA2] {
            shared.gui.keys[vk] = if down { 0x80 } else { 0 };
        }
    }
}

/// The messages Windows' edit `edit` got in round `round` and its report.
fn windows(oracle: &str, round: &str, edit: &str) -> (Vec<String>, String) {
    let mut got = Vec::new();
    let prefix = format!("  {edit} ");
    for line in oracle.lines() {
        if let Some(message) = line.strip_prefix(&prefix) {
            got.push(message.to_string());
        } else if !line.starts_with("  ") {
            if let Some(rest) = line.strip_prefix(&format!("{round} {edit} ")) {
                return (got, rest.split(" foreground").next().unwrap().to_string());
            }
            got.clear();
        }
    }
    panic!("no round {round} of {edit}");
}

/// Ctrl, then A typed in one burst, by SendInput, by keybd_event calls
/// with nothing taken between and through IsDialogMessage: A's
/// WM_KEYDOWN has Ctrl down in GetKeyState, TranslateMessage gives it
/// WM_CHAR 0x01, and each of the three edits selects all. Shift, then A
/// types 'A'; Alt, then F WM_SYSCHAR 'f'. As on Windows, message by
/// message.
#[test]
fn keys_typed_in_one_burst_are_translated_with_the_key_state_of_their_message_as_on_windows() {
    let mut scene = Scene::new(true);
    for (i, edit) in NAMES.into_iter().enumerate() {
        for round in ["sendinput", "keybd", "dialog", "shift", "alt"] {
            scene.reset(i);
            match round {
                "shift" => scene.burst(0x10, 0x41),
                "alt" => scene.burst(0x12, 0x46),
                "keybd" => {
                    for (vk, scan, flags) in [(0x11, 0x1D, 0), (0x41, 0x1E, 0), (0x41, 0x1E, 2), (0x11, 0x1D, 2)] {
                        scene.api("keybd_event", &[vk, scan, flags, 0]);
                    }
                }
                _ => scene.burst(0x11, 0x41),
            }
            let got = scene.pump(i, round == "dialog");
            let report = scene.report(i);
            assert_eq!((got, report), windows(ORACLE, round, edit), "{round} {edit}");
        }
    }
}

/// The headless runner's script typing Ctrl+A as separate keys (`kd 17`,
/// `k 65`, `ku 17`: no character named for the A) and the desktop's
/// keyboard (Ctrl's press, then A's with its 0x01) give what Windows gave
/// keybd_event's same keys: 7-Zip's archive name selected whole (#2136).
#[test]
fn ctrl_a_from_the_script_and_the_keyboard_selects_all_in_a_combo_boxs_edit() {
    let mut scene = Scene::new(true);
    for (i, edit) in NAMES.into_iter().enumerate() {
        let windows = windows(ORACLE, "keybd", edit);
        scene.reset(i);
        scene.script(&["kd 17", "k 65", "ku 17"]);
        let got = scene.pump(i, true);
        assert_eq!((got, scene.report(i)), windows.clone(), "the script, {edit}");
        scene.reset(i);
        for (vk, down, ch) in [(0xA2, true, None), (0x41, true, Some(0x01)), (0x41, false, None), (0xA2, false, None)] {
            scene.ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down, ch, origin: None, given: None });
        }
        let got = scene.pump(i, true);
        assert_eq!((got, scene.report(i)), windows, "the keyboard, {edit}");
    }
    // A character the script names is the one typed, Ctrl held or not.
    scene.reset(0);
    scene.script(&["kd 17", "k 65 b", "ku 17"]);
    scene.pump(0, false);
    assert_eq!(scene.report(0), "sel=1,1 text=\"bhello world\"");
    // Without Ctrl a key the script names no character for types none.
    scene.reset(0);
    scene.script(&["k 65", "k 27"]);
    scene.pump(0, false);
    assert_eq!(scene.report(0), "sel=0,0 text=\"hello world\"");
}

/// The edit's own Ctrl+A: comctl32 6's selects all on WM_CHAR 0x01 alone,
/// Ctrl held or not, never on WM_KEYDOWN 'A' with Ctrl held; user32's
/// (a program without the manifest) on neither, whatever comes.
#[test]
fn an_edit_selects_all_on_ctrl_as_character_in_comctl32_6_only() {
    for (themed, oracle) in [(true, ORACLE), (false, ORACLE_V5)] {
        let mut scene = Scene::new(themed);
        for (i, edit) in NAMES.into_iter().enumerate() {
            let field = scene.edits[i].0;
            for round in ["char01", "char01ctrl", "keydown", "sendinput"] {
                scene.reset(i);
                match round {
                    "char01" | "char01ctrl" => {
                        scene.ctrl(round == "char01ctrl");
                        scene.api("SendMessageA", &[field, 0x0102, 0x01, 0x001E_0001]);
                        scene.ctrl(false);
                    }
                    "keydown" => {
                        scene.ctrl(true);
                        scene.api("SendMessageA", &[field, 0x0100, 0x41, 0x001E_0001]);
                        scene.api("SendMessageA", &[field, 0x0101, 0x41, 0xC01E_0001]);
                        scene.ctrl(false);
                    }
                    _ => scene.burst(0x11, 0x41),
                }
                scene.pump(i, false);
                assert_eq!(scene.report(i), windows(oracle, round, edit).1, "{round} {edit}, themed {themed}");
            }
        }
    }
}
