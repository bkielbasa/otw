//! The hooks typed keys, clicks and the system's modal loops go past
//! (#801, #802), in the headless runner: `HOOKS.EXE` and `HOOKS32.EXE`
//! (scripts/guests/hooks.c, built by scripts/build-hooks-guest.sh) set
//! WH_KEYBOARD, WH_MOUSE, WH_CBT and WH_MSGFILTER hooks on their thread and
//! WH_KEYBOARD_LL and WH_MOUSE_LL ones for every thread, and are typed at
//! and clicked by the input script, with a message box, a popup menu, a
//! scroll bar's thumb dragged and the window moved with the keyboard. As
//! Windows: a key or click taken from the queue goes past WH_KEYBOARD or
//! WH_MOUSE first, and one refused is gone (HCBT_KEYSKIPPED,
//! HCBT_CLICKSKIPPED); raw input goes past the low-level hooks before it
//! is anything; each message a modal loop takes goes past WH_MSGFILTER
//! with the loop's code (MSGF_DIALOGBOX, MSGF_MENU, MSGF_SIZE,
//! MSGF_SCROLLBAR), one it took never handled (Escape eaten: the box ends
//! with OK, the menu with its item); the end of the move asks
//! HCBT_MOVESIZE with the new rectangle, and its refusal puts the window
//! back.

#[path = "common/test_dir.rs"]
mod test_dir;

const HOOKS_EXE: &[u8] = include_bytes!("../binaries/guests/HOOKS.EXE");
const HOOKS32_EXE: &[u8] = include_bytes!("../binaries/guests/HOOKS32.EXE");

/// A press, A, B (refused by WH_KEYBOARD), L (refused by
/// WH_KEYBOARD_LL); a left and a right click (refused by WH_MOUSE); M (a
/// message box: Escape, Enter), P (a popup menu: Escape, Down, Enter), a
/// drag of the scroll bar's thumb, V (move: Right, Enter), Q.
const SCRIPT: &str = "f HOOKS 20; t 1; k 0x41 a; k 0x42 b; k 0x4C l; m 150 150; d; u; rd; ru; \
    k 0x4D m; w 2; k 0x1B; k 0x0D; w 2; k 0x50 p; w 2; k 0x1B; k 0x28; k 0x0D; w 2; \
    m 392 120; d; m 392 200; u; w 2; k 0x56 v; w 2; k 0x27; k 0x0D; w 2; k 0x51 q; t 5";

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn keys_clicks_and_modal_loops_go_past_their_hooks() {
    for (exe, bytes) in [("HOOKS.EXE", HOOKS_EXE), ("HOOKS32.EXE", HOOKS32_EXE)] {
        let drive = test_dir::TestDir::new(&format!("hooks-{exe}"));
        std::fs::create_dir_all(drive.join("OTW")).unwrap();
        std::fs::write(drive.join("OTW").join(exe), bytes).unwrap();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
            .arg("--run")
            .arg(drive.join("OTW").join(exe))
            .env("OTW_DRIVE_C", &drive)
            .env("OTW_HOST_CLIPBOARD", "0")
            .env("OTW_INPUT", SCRIPT)
            .env_remove("OTW_IDLE_EXIT")
            .output()
            .expect("otw-vm runs");
        let _ = std::fs::remove_dir_all(&drive);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let context = format!("{exe}\nstdout:\n{stdout}\nstderr:\n{}", String::from_utf8_lossy(&output.stderr));
        let words = ["hooks", "key", "mouse", "cbt", "filter", "llkey", "llmouse", "msgbox", "popup", "moved", "vscroll-end", "done"];
        let lines: Vec<&str> = stdout
            .lines()
            .map(str::trim)
            .filter(|l| l.split(' ').next().is_some_and(|w| words.contains(&w) || w.starts_with("wnd-")))
            .collect();
        let expected = [
            "hooks 6",
            // A: the low-level hook, then WH_KEYBOARD as the loop takes
            // the key (HC_ACTION, the virtual key, the transition bit).
            "llkey 100 41", "key 0 41 0", "wnd-key 41", "wnd-char 61", "key 0 41 1",
            // B refused by WH_KEYBOARD (down and up): skipped, no character.
            "llkey 100 42", "key 0 42 0", "cbt 7 42 0", "key 0 42 1", "cbt 7 42 0",
            // L refused by WH_KEYBOARD_LL: never a message.
            "llkey 100 4c",
            // A left click (HTCLIENT), then a right one whose press
            // WH_MOUSE refused: skipped, its release goes on.
            "mouse 0 201 1", "wnd-lbutton", "mouse 0 202 1",
            "llmouse 204", "mouse 0 204 1", "cbt 6 204 1", "mouse 0 205 1",
            // M: the message box's loop asks WH_MSGFILTER (MSGF_DIALOGBOX);
            // Escape taken there, Enter is OK (IDOK).
            "llkey 100 4d", "key 0 4d 0", "wnd-key 4d", "wnd-char 6d", "key 0 4d 1",
            "llkey 100 1b", "key 0 1b 0", "filter 0 100 1b", "key 0 1b 1",
            "llkey 100 d", "key 0 d 0", "filter 0 100 d", "msgbox 1", "key 0 d 1",
            // P: the popup menu's loop (MSGF_MENU); Escape taken, Down and
            // Enter choose its first item (101).
            "llkey 100 50", "key 0 50 0", "wnd-key 50", "key 0 50 1",
            "llkey 100 1b", "key 0 1b 0", "filter 2 100 1b", "key 0 1b 1",
            "llkey 100 28", "key 0 28 0", "filter 2 100 28", "key 0 28 1",
            "llkey 100 d", "key 0 d 0", "filter 2 100 d", "popup 65", "wnd-char 70", "key 0 d 1",
            // The scroll bar's thumb pressed (WM_NCLBUTTONDOWN, HTVSCROLL),
            // dragged and let go in its loop (MSGF_SCROLLBAR).
            "mouse 0 a1 7", "mouse 0 202 1", "filter 5 202 0", "vscroll-end",
            // V: the move loop (MSGF_SIZE) moves the window 8 to the
            // right; HCBT_MOVESIZE gets the new rectangle (108,100) and
            // refuses it: the window is back at 100.
            "llkey 100 56", "key 0 56 0", "wnd-key 56", "key 0 56 1",
            "llkey 100 27", "key 0 27 0", "filter 4 100 27", "key 0 27 1",
            "llkey 100 d", "key 0 d 0", "filter 4 100 d", "cbt 0 6c 64", "moved 64", "wnd-char 76", "key 0 d 1",
            "llkey 100 51", "key 0 51 0", "wnd-key 51", "wnd-char 71", "key 0 51 1",
            "done",
        ];
        assert_eq!(lines, expected, "{context}");
        assert!(stdout.contains("guest exited with status 0x00000000"), "{context}");
    }
}

/// #803: the low-level hooks of another program ("HOOKS.EXE watch", no
/// window) and of another thread of this one see the keys and clicks of
/// a window they do not own, each called on the thread that set it, the
/// later hook first, in one chain (#815): the thread's CallNextHookEx
/// calls the watcher's and returns its answer. A goes past both; R
/// refused by the thread's (the watcher never sees it); X refused by the
/// watcher's (the thread's CallNextHookEx answers 1); Y refused by the
/// watcher's but let go by the thread's; Z let go by the thread's without
/// CallNextHookEx (the watcher never sees it); a right click;
/// I types J (SendInput), K (keybd_event) and clicks (mouse_event),
/// injected with their dwExtraInfo; S keeps the watcher's hook past
/// LowLevelHooksTimeout: the key goes on after a second and the hook is
/// removed (Q is not seen there).
const TWO_SCRIPT: &str = "f HOOKS2 20; t 2; k 0x41 a; k 0x52 r; k 0x58 x; k 0x59 y; k 0x5A z; m 150 150; rd; ru; k 0x49 i; t 1; \
    k 0x53 s; t 3; k 0x51 q; t 5";

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn other_threads_and_programs_low_level_hooks_see_the_input() {
    for (exe, bytes) in [("HOOKS.EXE", HOOKS_EXE), ("HOOKS32.EXE", HOOKS32_EXE)] {
        let drive = test_dir::TestDir::new(&format!("hooks-two-{exe}"));
        std::fs::create_dir_all(drive.join("OTW")).unwrap();
        std::fs::write(drive.join("OTW").join(exe), bytes).unwrap();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
            .arg("--run")
            .arg(drive.join("OTW").join(exe))
            .arg("--args")
            .arg("two")
            .env("OTW_DRIVE_C", &drive)
            .env("OTW_HOST_CLIPBOARD", "0")
            .env("OTW_INPUT", TWO_SCRIPT)
            .env_remove("OTW_IDLE_EXIT")
            .output()
            .expect("otw-vm runs");
        let _ = std::fs::remove_dir_all(&drive);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let context = format!("{exe}\nstdout:\n{stdout}\nstderr:\n{}", String::from_utf8_lossy(&output.stderr));
        let words = ["bg-hooks", "thr-hooks", "bg-llkey", "thr-llkey", "thr-next", "bg-llmouse", "sendinput", "bg-late", "bg-done", "no-watcher", "done"];
        let lines: Vec<&str> = stdout
            .lines()
            .map(str::trim)
            .filter(|l| l.split(' ').next().is_some_and(|w| words.contains(&w) || w.starts_with("wnd-")))
            .collect();
        let expected = [
            "bg-hooks 2", "thr-hooks 1",
            // A: the thread's hook (set later) first, then the watcher's.
            // (through the thread's CallNextHookEx, #815).
            "thr-llkey 100 41", "bg-llkey 41 0 0", "thr-next 41 0", "wnd-key 41", "wnd-char 61",
            // R refused by the thread's: nobody else hears of it.
            "thr-llkey 100 52",
            // X refused by the watcher's: the thread's CallNextHookEx
            // answers 1, which it returns.
            "thr-llkey 100 58", "bg-llkey 58 0 0", "thr-next 58 1",
            // Y refused by the watcher's, but the thread's lets it go.
            "thr-llkey 100 59", "bg-llkey 59 0 0", "thr-next 59 1", "wnd-key 59", "wnd-char 79",
            // Z: the thread's answers without CallNextHookEx: the
            // watcher never hears of it.
            "thr-llkey 100 5a", "wnd-key 5a", "wnd-char 7a",
            // A right click past the watcher's mouse hook.
            "bg-llmouse 204 0 0", "wnd-rbutton",
            // I: SendInput's J and keybd_event's K come LLKHF_INJECTED
            // (0x10) with their dwExtraInfo, mouse_event's click
            // LLMHF_INJECTED.
            "thr-llkey 100 49", "bg-llkey 49 0 0", "thr-next 49 0", "wnd-key 49", "sendinput 2", "wnd-char 69",
            "thr-llkey 100 4a", "bg-llkey 4a 10 5a5a", "thr-next 4a 0", "wnd-key 4a", "wnd-char 6a",
            "thr-llkey 100 4b", "bg-llkey 4b 10 77", "thr-next 4b 0", "wnd-key 4b", "wnd-char 6b",
            "bg-llmouse 204 1 99", "wnd-rbutton",
            // S: the watcher sleeps past the timeout; the key goes on
            // before it wakes, and its hook is gone after.
            // (The thread's CallNextHookEx answers 0 once the watcher is
            // passed over.)
            "thr-llkey 100 53", "bg-llkey 53 0 0", "thr-next 53 0", "wnd-key 53", "wnd-char 73", "bg-late", "bg-done",
            "thr-llkey 100 51", "thr-next 51 0", "wnd-key 51", "wnd-char 71",
            "done",
        ];
        // The hooks are called as the input comes, the window takes it
        // when its loop gets to it (as on Windows): each in its order,
        // and a key reaches the window only after its hooks were called.
        let window = |l: &&str| l.starts_with("wnd-") || l.starts_with("sendinput") || *l == "done";
        let (window_lines, hook_lines): (Vec<&str>, Vec<&str>) = lines.iter().copied().partition(window);
        let (window_expected, hook_expected): (Vec<&str>, Vec<&str>) = expected.iter().copied().partition(window);
        assert_eq!(hook_lines, hook_expected, "{context}");
        assert_eq!(window_lines, window_expected, "{context}");
        for (at, line) in lines.iter().enumerate() {
            if let Some(vk) = line.strip_prefix("wnd-key ") {
                let hooked = format!("thr-llkey 100 {vk}");
                assert!(lines[..at].contains(&hooked.as_str()), "{line} before its hooks: {context}");
            }
        }
        assert!(stdout.contains("guest exited with status 0x00000000"), "{context}");
    }
}

/// #830: the low-level hooks get Shift, Ctrl and Alt as the left or right
/// key (VK_LSHIFT a0 ... VK_RMENU a5; one that came without a side is the
/// left one), the right ones LLKHF_EXTENDED (1); the window gets VK_SHIFT,
/// VK_CONTROL or VK_MENU, and GetKeyState tells which side is down
/// ("wnd-sides VK LEFT RIGHT"). E: SendInput's VK_CONTROL with
/// KEYEVENTF_EXTENDEDKEY is the right Ctrl, injected (0x11). W: SendInput's
/// left Win key goes past the hooks injected (the watcher swallows only
/// the keyboard's) and, with no shell here, on to the window (#831: on
/// bare metal it opens Start).
const SIDES_SCRIPT: &str = "f HOOKS2 20; t 2; k 0x10; k 0xA1; kd 0xA2; k 0xA3; ku 0xA2; k 0xA5; k 0x45 e; t 1; k 0x57 w; t 1; \
    k 0x53 s; t 3; k 0x51 q; t 5";

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn low_level_hooks_and_key_states_tell_left_from_right() {
    for (exe, bytes) in [("HOOKS.EXE", HOOKS_EXE), ("HOOKS32.EXE", HOOKS32_EXE)] {
        let drive = test_dir::TestDir::new(&format!("hooks-sides-{exe}"));
        std::fs::create_dir_all(drive.join("OTW")).unwrap();
        std::fs::write(drive.join("OTW").join(exe), bytes).unwrap();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
            .arg("--run")
            .arg(drive.join("OTW").join(exe))
            .arg("--args")
            .arg("two")
            .env("OTW_DRIVE_C", &drive)
            .env("OTW_HOST_CLIPBOARD", "0")
            .env("OTW_INPUT", SIDES_SCRIPT)
            .env_remove("OTW_IDLE_EXIT")
            .output()
            .expect("otw-vm runs");
        let _ = std::fs::remove_dir_all(&drive);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let context = format!("{exe}\nstdout:\n{stdout}\nstderr:\n{}", String::from_utf8_lossy(&output.stderr));
        let words = ["bg-hooks", "thr-hooks", "bg-llkey", "thr-llkey", "thr-next", "bg-late", "bg-done", "no-watcher", "done"];
        let lines: Vec<&str> = stdout
            .lines()
            .map(str::trim)
            .filter(|l| l.split(' ').next().is_some_and(|w| words.contains(&w) || w.starts_with("wnd-")))
            .collect();
        let expected = [
            "bg-hooks 2", "thr-hooks 1",
            // VK_SHIFT without a side: the left key for the hooks.
            "thr-llkey 100 a0", "bg-llkey a0 0 0", "thr-next a0 0", "wnd-key 10", "wnd-sides 10 1 0",
            // The right Shift: extended for the hooks.
            "thr-llkey 100 a1", "bg-llkey a1 1 0", "thr-next a1 0", "wnd-key 10", "wnd-sides 10 0 1",
            // The left Ctrl held, the right one pressed with it.
            "thr-llkey 100 a2", "bg-llkey a2 0 0", "thr-next a2 0", "wnd-key 11", "wnd-sides 11 1 0",
            "thr-llkey 100 a3", "bg-llkey a3 1 0", "thr-next a3 0", "wnd-key 11", "wnd-sides 11 1 1",
            // The right Alt: WM_SYSKEYDOWN, LLKHF_ALTDOWN and extended.
            "thr-llkey 104 a5", "bg-llkey a5 21 0", "thr-next a5 0", "wnd-syskey 12", "wnd-sides 12 0 1",
            // E: the window types the right Ctrl (injected, extended).
            "thr-llkey 100 45", "bg-llkey 45 0 0", "thr-next 45 0", "wnd-key 45", "wnd-char 65",
            "thr-llkey 100 a3", "bg-llkey a3 11 0", "thr-next a3 0", "wnd-key 11", "wnd-sides 11 0 1",
            // W: the window types the left Win key; injected, it goes on.
            "thr-llkey 100 57", "bg-llkey 57 0 0", "thr-next 57 0", "wnd-key 57", "wnd-char 77",
            // (Not LLKHF_EXTENDED: typed without KEYEVENTF_EXTENDEDKEY, #840.)
            "thr-llkey 100 5b", "bg-llkey 5b 10 0", "thr-next 5b 0", "wnd-key 5b",
            "thr-llkey 100 53", "bg-llkey 53 0 0", "thr-next 53 0", "wnd-key 53", "wnd-char 73", "bg-late", "bg-done",
            "thr-llkey 100 51", "thr-next 51 0", "wnd-key 51", "wnd-char 71",
            "done",
        ];
        let window = |l: &&str| l.starts_with("wnd-") || *l == "done";
        let (window_lines, hook_lines): (Vec<&str>, Vec<&str>) = lines.iter().copied().partition(window);
        let (window_expected, hook_expected): (Vec<&str>, Vec<&str>) = expected.iter().copied().partition(window);
        assert_eq!(hook_lines, hook_expected, "{context}");
        assert_eq!(window_lines, window_expected, "{context}");
        assert!(stdout.contains("guest exited with status 0x00000000"), "{context}");
    }
}

/// #840: what a low-level keyboard hook, the window and the key states
/// get for keys typed with SendInput. `HOOKS.EXE inject` drives itself: a
/// WH_KEYBOARD_LL hook on a second thread, a window with the focus, and
/// 61 KEYBDINPUTs typed down and up ("inj-case N VK SCAN FLAGS"): the
/// hook's "inj-ll MSG VK SCAN FLAGS", the window's "inj-wnd MSG WPARAM",
/// and for Shift, Ctrl and Alt "inj-state VK G L R AG AL AR" while the
/// key is down (GetKeyState of the key without a side, the left and the
/// right one, then GetAsyncKeyState of the three).
///
/// Every line expected is what the same two programs printed on real
/// Windows: Windows Server 2025, build 10.0.26100.34034 (GitHub's
/// windows-latest runner, image windows-2025-vs2026 20261213.340.1,
/// scripts/windows-oracle/guests.py), run
/// https://github.com/bkielbasa/otw/actions/runs/50322233212; the 32-bit
/// and the 64-bit program printed the same. Two things OTW does not do
/// as Windows yet (#848) are left out of the comparison, and
/// said so below: the window message's lParam (Windows puts wScan and
/// KEYEVENTF_EXTENDEDKEY there too; here it is the key's own), and
/// GetKeyState's side where the flag and the key named disagree.
#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn a_hook_gets_sendinputs_keys_as_on_windows() {
    #[rustfmt::skip]
    let windows = [
        "inj-hook 1", "inj-fg 1",
        "inj-map 10 2a", "inj-map a0 2a", "inj-map a1 36", "inj-map 11 1d", "inj-map a2 1d", "inj-map a3 1d", "inj-map 12 38", "inj-map a4 38", "inj-map a5 38", "inj-map 41 1e", "inj-map d 1c", "inj-map 25 4b", "inj-map 2d 52", "inj-map 60 52",
        // VK_SHIFT, VK_LSHIFT, VK_RSHIFT, each plain and with
        // KEYEVENTF_EXTENDEDKEY (no scan code): the hook's key is the left
        // Shift but for VK_RSHIFT, which is extended whatever the flag.
        "inj-case 1 10 0 0", "inj-ll 100 a0 0 10", "inj-wnd 100 10 1", "inj-state 10 1 1 0 1 1 0", "inj-ll 101 a0 0 90", "inj-wnd 101 10 c0000001",
        "inj-case 2 10 0 1", "inj-ll 100 a0 0 11", "inj-wnd 100 10 1", "inj-state 10 1 0 1 1 1 0", "inj-ll 101 a0 0 91", "inj-wnd 101 10 c0000001",
        "inj-case 3 a0 0 0", "inj-ll 100 a0 0 10", "inj-wnd 100 10 1", "inj-state 10 1 1 0 1 1 0", "inj-ll 101 a0 0 90", "inj-wnd 101 10 c0000001",
        "inj-case 4 a0 0 1", "inj-ll 100 a0 0 11", "inj-wnd 100 10 1", "inj-state 10 1 0 1 1 1 0", "inj-ll 101 a0 0 91", "inj-wnd 101 10 c0000001",
        "inj-case 5 a1 0 0", "inj-ll 100 a1 0 11", "inj-wnd 100 10 1", "inj-state 10 1 0 1 1 0 1", "inj-ll 101 a1 0 91", "inj-wnd 101 10 c0000001",
        "inj-case 6 a1 0 1", "inj-ll 100 a1 0 11", "inj-wnd 100 10 1", "inj-state 10 1 0 1 1 0 1", "inj-ll 101 a1 0 91", "inj-wnd 101 10 c0000001",
        // VK_CONTROL, VK_LCONTROL, VK_RCONTROL: VK_CONTROL with the flag is
        // the right Ctrl; a side named stays, extended only by the flag.
        "inj-case 7 11 0 0", "inj-ll 100 a2 0 10", "inj-wnd 100 11 1", "inj-state 11 1 1 0 1 1 0", "inj-ll 101 a2 0 90", "inj-wnd 101 11 c0000001",
        "inj-case 8 11 0 1", "inj-ll 100 a3 0 11", "inj-wnd 100 11 1000001", "inj-state 11 1 0 1 1 0 1", "inj-ll 101 a3 0 91", "inj-wnd 101 11 c1000001",
        "inj-case 9 a2 0 0", "inj-ll 100 a2 0 10", "inj-wnd 100 11 1", "inj-state 11 1 1 0 1 1 0", "inj-ll 101 a2 0 90", "inj-wnd 101 11 c0000001",
        "inj-case a a2 0 1", "inj-ll 100 a2 0 11", "inj-wnd 100 11 1000001", "inj-state 11 1 0 1 1 1 0", "inj-ll 101 a2 0 91", "inj-wnd 101 11 c1000001",
        "inj-case b a3 0 0", "inj-ll 100 a3 0 10", "inj-wnd 100 11 1", "inj-state 11 1 1 0 1 0 1", "inj-ll 101 a3 0 90", "inj-wnd 101 11 c0000001",
        "inj-case c a3 0 1", "inj-ll 100 a3 0 11", "inj-wnd 100 11 1000001", "inj-state 11 1 0 1 1 0 1", "inj-ll 101 a3 0 91", "inj-wnd 101 11 c1000001",
        // VK_MENU, VK_LMENU, VK_RMENU: as Ctrl; WM_SYSKEYDOWN with
        // LLKHF_ALTDOWN (0x20), the Alt let go WM_KEYUP for the hook.
        "inj-case d 12 0 0", "inj-ll 104 a4 0 30", "inj-wnd 104 12 20000001", "inj-state 12 1 1 0 1 1 0", "inj-ll 101 a4 0 90", "inj-wnd 105 12 c0000001",
        "inj-case e 12 0 1", "inj-ll 104 a5 0 31", "inj-wnd 104 12 21000001", "inj-state 12 1 0 1 1 0 1", "inj-ll 101 a5 0 91", "inj-wnd 105 12 c1000001",
        "inj-case f a4 0 0", "inj-ll 104 a4 0 30", "inj-wnd 104 12 20000001", "inj-state 12 1 1 0 1 1 0", "inj-ll 101 a4 0 90", "inj-wnd 105 12 c0000001",
        "inj-case 10 a4 0 1", "inj-ll 104 a4 0 31", "inj-wnd 104 12 21000001", "inj-state 12 1 0 1 1 1 0", "inj-ll 101 a4 0 91", "inj-wnd 105 12 c1000001",
        "inj-case 11 a5 0 0", "inj-ll 104 a5 0 30", "inj-wnd 104 12 20000001", "inj-state 12 1 1 0 1 0 1", "inj-ll 101 a5 0 90", "inj-wnd 105 12 c0000001",
        "inj-case 12 a5 0 1", "inj-ll 104 a5 0 31", "inj-wnd 104 12 21000001", "inj-state 12 1 0 1 1 0 1", "inj-ll 101 a5 0 91", "inj-wnd 105 12 c1000001",
        // With a scan code: the hook gets it; VK_SHIFT with the right
        // Shift's (0x36) is the right Shift.
        "inj-case 13 10 2a 0", "inj-ll 100 a0 2a 10", "inj-wnd 100 10 2a0001", "inj-state 10 1 1 0 1 1 0", "inj-ll 101 a0 2a 90", "inj-wnd 101 10 c02a0001",
        "inj-case 14 10 36 0", "inj-ll 100 a1 36 11", "inj-wnd 100 10 360001", "inj-state 10 1 0 1 1 0 1", "inj-ll 101 a1 36 91", "inj-wnd 101 10 c0360001",
        "inj-case 15 a1 36 0", "inj-ll 100 a1 36 11", "inj-wnd 100 10 360001", "inj-state 10 1 0 1 1 0 1", "inj-ll 101 a1 36 91", "inj-wnd 101 10 c0360001",
        "inj-case 16 a0 36 0", "inj-ll 100 a0 36 10", "inj-wnd 100 10 360001", "inj-state 10 1 1 0 1 1 0", "inj-ll 101 a0 36 90", "inj-wnd 101 10 c0360001",
        "inj-case 17 11 1d 0", "inj-ll 100 a2 1d 10", "inj-wnd 100 11 1d0001", "inj-state 11 1 1 0 1 1 0", "inj-ll 101 a2 1d 90", "inj-wnd 101 11 c01d0001",
        "inj-case 18 11 1d 1", "inj-ll 100 a3 1d 11", "inj-wnd 100 11 11d0001", "inj-state 11 1 0 1 1 0 1", "inj-ll 101 a3 1d 91", "inj-wnd 101 11 c11d0001",
        "inj-case 19 12 38 1", "inj-ll 104 a5 38 31", "inj-wnd 104 12 21380001", "inj-state 12 1 0 1 1 0 1", "inj-ll 101 a5 38 91", "inj-wnd 105 12 c1380001",
        // Other keys: the scan code as given (0 stays 0, another key's,
        // the low byte), LLKHF_EXTENDED as KEYEVENTF_EXTENDEDKEY.
        "inj-case 1a 41 0 0", "inj-ll 100 41 0 10", "inj-wnd 100 41 1", "inj-ll 101 41 0 90", "inj-wnd 101 41 c0000001",
        "inj-case 1b 41 1e 0", "inj-ll 100 41 1e 10", "inj-wnd 100 41 1e0001", "inj-ll 101 41 1e 90", "inj-wnd 101 41 c01e0001",
        "inj-case 1c 41 55 0", "inj-ll 100 41 55 10", "inj-wnd 100 41 550001", "inj-ll 101 41 55 90", "inj-wnd 101 41 c0550001",
        "inj-case 1d 41 1234 0", "inj-ll 100 41 34 10", "inj-wnd 100 41 340001", "inj-ll 101 41 34 90", "inj-wnd 101 41 c0340001",
        "inj-case 1e 41 9e 0", "inj-ll 100 41 9e 10", "inj-wnd 100 41 9e0001", "inj-ll 101 41 9e 90", "inj-wnd 101 41 c09e0001",
        "inj-case 1f 41 0 1", "inj-ll 100 41 0 11", "inj-wnd 100 41 1000001", "inj-ll 101 41 0 91", "inj-wnd 101 41 c1000001",
        "inj-case 20 41 1e 1", "inj-ll 100 41 1e 11", "inj-wnd 100 41 11e0001", "inj-ll 101 41 1e 91", "inj-wnd 101 41 c11e0001",
        "inj-case 21 d 0 0", "inj-ll 100 d 0 10", "inj-wnd 100 d 1", "inj-ll 101 d 0 90", "inj-wnd 101 d c0000001",
        "inj-case 22 d 1c 1", "inj-ll 100 d 1c 11", "inj-wnd 100 d 11c0001", "inj-ll 101 d 1c 91", "inj-wnd 101 d c11c0001",
        "inj-case 23 25 0 0", "inj-ll 100 25 0 10", "inj-wnd 100 25 1", "inj-ll 101 25 0 90", "inj-wnd 101 25 c0000001",
        "inj-case 24 25 0 1", "inj-ll 100 25 0 11", "inj-wnd 100 25 1000001", "inj-ll 101 25 0 91", "inj-wnd 101 25 c1000001",
        "inj-case 25 25 4b 1", "inj-ll 100 25 4b 11", "inj-wnd 100 25 14b0001", "inj-ll 101 25 4b 91", "inj-wnd 101 25 c14b0001",
        "inj-case 26 2d 0 0", "inj-ll 100 2d 0 10", "inj-wnd 100 2d 1", "inj-ll 101 2d 0 90", "inj-wnd 101 2d c0000001",
        "inj-case 27 64 0 0", "inj-ll 100 64 0 10", "inj-wnd 100 64 1", "inj-ll 101 64 0 90", "inj-wnd 101 64 c0000001",
        "inj-case 28 9 0 0", "inj-ll 100 9 0 10", "inj-wnd 100 9 1", "inj-ll 101 9 0 90", "inj-wnd 101 9 c0000001",
        // KEYEVENTF_SCANCODE: the key is the scan code's (wVk not looked
        // at), the extended ones with the flag; none: 0xFF (extended: 0).
        "inj-case 29 0 1e 8", "inj-ll 100 41 1e 10", "inj-wnd 100 41 1e0001", "inj-ll 101 41 1e 90", "inj-wnd 101 41 c01e0001",
        "inj-case 2a 42 1e 8", "inj-ll 100 41 1e 10", "inj-wnd 100 41 1e0001", "inj-ll 101 41 1e 90", "inj-wnd 101 41 c01e0001",
        "inj-case 2b 0 2a 8", "inj-ll 100 a0 2a 10", "inj-wnd 100 10 2a0001", "inj-state 10 1 1 0 1 1 0", "inj-ll 101 a0 2a 90", "inj-wnd 101 10 c02a0001",
        "inj-case 2c 0 36 8", "inj-ll 100 a1 36 11", "inj-wnd 100 10 360001", "inj-state 10 1 0 1 1 0 1", "inj-ll 101 a1 36 91", "inj-wnd 101 10 c0360001",
        "inj-case 2d 0 36 9", "inj-ll 100 0 36 11", "inj-wnd 100 0 1360001", "inj-state 10 0 0 0 0 0 0", "inj-ll 101 0 36 91", "inj-wnd 101 0 81360001",
        "inj-case 2e 0 1d 8", "inj-ll 100 a2 1d 10", "inj-wnd 100 11 1d0001", "inj-state 11 1 1 0 1 1 0", "inj-ll 101 a2 1d 90", "inj-wnd 101 11 c01d0001",
        "inj-case 2f 0 1d 9", "inj-ll 100 a3 1d 11", "inj-wnd 100 11 11d0001", "inj-state 11 1 0 1 1 0 1", "inj-ll 101 a3 1d 91", "inj-wnd 101 11 c11d0001",
        "inj-case 30 0 e01d 8", "inj-ll 100 a2 1d 10", "inj-wnd 100 11 1d0001", "inj-state 11 1 1 0 1 1 0", "inj-ll 101 a2 1d 90", "inj-wnd 101 11 c01d0001",
        "inj-case 31 0 38 8", "inj-ll 104 a4 38 30", "inj-wnd 104 12 20380001", "inj-state 12 1 1 0 1 1 0", "inj-ll 101 a4 38 90", "inj-wnd 105 12 c0380001",
        "inj-case 32 0 38 9", "inj-ll 104 a5 38 31", "inj-wnd 104 12 21380001", "inj-state 12 1 0 1 1 0 1", "inj-ll 101 a5 38 91", "inj-wnd 105 12 c1380001",
        "inj-case 33 0 1c 8", "inj-ll 100 d 1c 10", "inj-wnd 100 d 1c0001", "inj-ll 101 d 1c 90", "inj-wnd 101 d c01c0001",
        "inj-case 34 0 1c 9", "inj-ll 100 d 1c 11", "inj-wnd 100 d 11c0001", "inj-ll 101 d 1c 91", "inj-wnd 101 d c11c0001",
        "inj-case 35 0 4b 8", "inj-ll 100 25 4b 10", "inj-wnd 100 25 4b0001", "inj-ll 101 25 4b 90", "inj-wnd 101 25 c04b0001",
        "inj-case 36 0 4b 9", "inj-ll 100 25 4b 11", "inj-wnd 100 25 14b0001", "inj-ll 101 25 4b 91", "inj-wnd 101 25 c14b0001",
        "inj-case 37 0 52 8", "inj-ll 100 2d 52 10", "inj-wnd 100 2d 520001", "inj-ll 101 2d 52 90", "inj-wnd 101 2d c0520001",
        "inj-case 38 0 52 9", "inj-ll 100 2d 52 11", "inj-wnd 100 2d 1520001", "inj-ll 101 2d 52 91", "inj-wnd 101 2d c1520001",
        "inj-case 39 0 9e 8", "inj-ll 100 41 1e 10", "inj-wnd 100 41 1e0001", "inj-ll 101 41 1e 90", "inj-wnd 101 41 c01e0001",
        "inj-case 3a 0 7f 8", "inj-ll 100 ff 7f 10", "inj-wnd 100 ff 7f0001", "inj-ll 101 ff 7f 90", "inj-wnd 101 ff c07f0001",
        "inj-case 3b 0 0 8", "inj-ll 100 ff 0 10", "inj-wnd 100 ff 1", "inj-ll 101 ff 0 90", "inj-wnd 101 ff c0000001",
        // KEYEVENTF_UNICODE: VK_PACKET, the character as the scan code.
        "inj-case 3c 0 17c 4", "inj-ll 100 e7 17c 10", "inj-wnd 100 e7 1", "inj-ll 101 e7 17c 90", "inj-wnd 101 e7 c0000001",
        // No key at all: typed as it is.
        "inj-case 3d 0 0 0", "inj-ll 100 0 0 10", "inj-wnd 100 0 1", "inj-ll 101 0 0 90", "inj-wnd 101 0 80000001",
        "done",
    ];
    // GetKeyState tells the side by the message's extended bit on
    // Windows (VK_SHIFT, VK_LSHIFT, VK_LCONTROL, VK_LMENU with
    // KEYEVENTF_EXTENDEDKEY: the right key; VK_RCONTROL, VK_RMENU without
    // it: the left one) while the hook and GetAsyncKeyState have the key
    // named. OTW's key message has the side of the key named: in these
    // cases its GetKeyState says what GetAsyncKeyState says (#848).
    const KEY_STATE_AS_ASYNC: [&str; 6] = ["2", "4", "a", "b", "10", "11"];
    let mut expected = Vec::new();
    let mut case = "";
    for line in windows {
        let words: Vec<&str> = line.split(' ').collect();
        match words[0] {
            "inj-case" => case = words[1],
            // (The lParam: not compared.)
            "inj-wnd" => {
                expected.push(words[..3].join(" "));
                continue;
            }
            "inj-state" if KEY_STATE_AS_ASYNC.contains(&case) => {
                expected.push(format!("inj-state {} {} {}", words[1], words[5..8].join(" "), words[5..8].join(" ")));
                continue;
            }
            _ => {}
        }
        expected.push(line.to_string());
    }
    for (exe, bytes) in [("HOOKS.EXE", HOOKS_EXE), ("HOOKS32.EXE", HOOKS32_EXE)] {
        let drive = test_dir::TestDir::new(&format!("hooks-inject-{exe}"));
        std::fs::create_dir_all(drive.join("OTW")).unwrap();
        std::fs::write(drive.join("OTW").join(exe), bytes).unwrap();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
            .arg("--run")
            .arg(drive.join("OTW").join(exe))
            .arg("--args")
            .arg("inject")
            .env("OTW_DRIVE_C", &drive)
            .env("OTW_HOST_CLIPBOARD", "0")
            .env_remove("OTW_INPUT")
            .env_remove("OTW_IDLE_EXIT")
            .output()
            .expect("otw-vm runs");
        let _ = std::fs::remove_dir_all(&drive);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let context = format!("{exe}\nstdout:\n{stdout}\nstderr:\n{}", String::from_utf8_lossy(&output.stderr));
        let lines: Vec<String> = stdout
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("inj-") || *l == "done")
            .map(|l| if l.starts_with("inj-wnd ") { l.split(' ').take(3).collect::<Vec<_>>().join(" ") } else { l.to_string() })
            .collect();
        // The hook is called on its own thread as each key is typed, the
        // window takes the key when its loop gets to it: each in its
        // order (the hook's lines come before the window's on Windows,
        // where SendInput waits for the hook).
        let hook = |l: &&String| l.starts_with("inj-ll") || l.starts_with("inj-hook");
        let (hook_lines, window_lines): (Vec<&String>, Vec<&String>) = lines.iter().partition(hook);
        let (hook_expected, window_expected): (Vec<&String>, Vec<&String>) = expected.iter().partition(hook);
        assert_eq!(hook_lines, hook_expected, "{context}");
        assert_eq!(window_lines, window_expected, "{context}");
        assert!(stdout.contains("guest exited with status 0x00000000"), "{context}");
    }
}
