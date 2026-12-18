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
