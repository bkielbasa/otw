//! Logging off with unsaved work in NotepadNext (#51): the session's end
//! (`otw_vm::win32::endsession`, as the bare-metal desktop runs it) asks
//! the program first with WM_QUERYENDSESSION and ENDSESSION_LOGOFF.
//!
//! NotepadNext runs as the headless runner runs a program; a thread of
//! the test stands in for the desktop and sends the session's messages
//! across processes (`xmsg`), as the desktop does.
//!
//! Neither installer is distributed with OTW. Put `vc_redist.x64.exe` and
//! `NotepadNext-v0.14-Installer.exe` in the repository root or in
//! `binaries/apps/` to run this test.

#[path = "common/stubs.rs"]
mod stubs;
#[path = "common/notepadnext.rs"]
mod notepadnext;

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use notepadnext::PROGRAM;
use otw_vm::win32::{
    endsession::{EndSession, Messenger, Program, Progress},
    kobj, xmsg,
};

/// The session's messages as the desktop sends them; real time.
struct Desk {
    start: Instant,
    log: Arc<Mutex<Vec<String>>>,
}

impl Desk {
    fn say(&self, what: String) {
        eprintln!("[desk {:.1}s] {what}", self.start.elapsed().as_secs_f32());
        self.log.lock().unwrap().push(what);
    }
}

impl Messenger for Desk {
    fn send(&mut self, pid: u32, hwnd: u32, message: u32, wparam: u32, lparam: u32) -> u64 {
        self.say(format!("send {message:#x} to {hwnd:#x} ({wparam:#x}, {lparam:#x})"));
        let message = xmsg::Message { id: 0, high: (0, 0), from: 0, thread: 0, hwnd, message, wparam, lparam, wide: false, kind: xmsg::Kind::Sent, data: None };
        xmsg::deliver_to(pid, message)
    }
    fn answer(&mut self, id: u64) -> Option<u32> {
        let answer = xmsg::take_answer(id).map(|reply| reply.result);
        if let Some(a) = answer {
            self.say(format!("answer {id}: {a}"));
        }
        answer
    }
    fn abandon(&mut self, pid: u32, id: u64) {
        self.say(format!("abandon {id}"));
        xmsg::abandon(pid, id);
    }
    fn alive(&mut self, pid: u32) -> bool {
        kobj::with(|k| !k.top_levels_of(pid).is_empty())
    }
    fn now_ms(&mut self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }
}

fn typing(text: &str) -> String {
    text.chars().map(|c| format!("k {} {c}; ", c.to_ascii_uppercase() as u32)).collect()
}

fn foreground() -> Option<(String, String)> {
    kobj::with(|k| k.foreground_top_level())
}

/// The desktop: once NotepadNext has unsaved changes, log off; on a
/// hold-up, Cancel.
fn desktop(log: Arc<Mutex<Vec<String>>>) {
    let start = Instant::now();
    let (pid, windows) = loop {
        if start.elapsed() > Duration::from_secs(300) {
            log.lock().unwrap().push("no unsaved NotepadNext".into());
            return;
        }
        if foreground().is_some_and(|(_, title)| title.starts_with('*')) {
            let hwnd = kobj::with(|k| k.foreground.hwnd);
            let pid = kobj::window_process(hwnd).unwrap();
            break (pid, kobj::with(|k| k.top_levels_of(pid)));
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    std::thread::sleep(Duration::from_secs(2));
    let mut desk = Desk { start: Instant::now(), log };
    desk.say(format!("log off: process {pid:#x}, windows {windows:x?}"));
    let mut end = EndSession::start(vec![Program { pid, name: "NotepadNext.exe".into(), windows }], true, false, false, &mut desk);
    let mut last = None;
    let mut seen = foreground();
    let mut cancelled = false;
    loop {
        std::thread::sleep(Duration::from_millis(20));
        let progress = end.step(&mut desk);
        let now = foreground();
        if now != seen {
            desk.say(format!("foreground {now:?}"));
            seen = now;
        }
        if last.as_ref() != Some(&progress) {
            desk.say(format!("progress {progress:?}"));
            last = Some(progress.clone());
        }
        match progress {
            Progress::Blocked(_) if !cancelled => {
                desk.say("cancel".into());
                end.cancel(&mut desk);
                cancelled = true;
            }
            Progress::Finished(_) | Progress::Cancelled => break,
            _ => {}
        }
        if desk.start.elapsed() > Duration::from_secs(60) {
            desk.say("gave up".into());
            break;
        }
    }
    // The user answers NotepadNext's own box (Cancel): it runs on, its
    // document still unsaved.
    for _ in 0..600 {
        std::thread::sleep(Duration::from_millis(100));
        let now = foreground();
        if now != seen {
            desk.say(format!("foreground {now:?}"));
            seen = now;
        }
        if seen.as_ref().is_some_and(|(_, title)| title.starts_with("*New")) && !kobj::with(|k| k.top_levels_of(pid)).is_empty() {
            desk.say(format!("kept {:?}", seen.as_ref().unwrap().1));
            break;
        }
    }
}

#[test]
#[ignore = "runs real installers and NotepadNext; `make test-real`"]
fn logging_off_asks_notepadnext_first_and_cancel_keeps_the_session() {
    let _stubs = stubs::Watch::start();
    let Some((drive, kept)) = notepadnext::installed("logoff") else {
        return;
    };
    let log = Arc::new(Mutex::new(Vec::new()));
    let desk = std::thread::spawn({
        let log = log.clone();
        move || desktop(log)
    });
    // Type; once the desktop has logged off and NotepadNext asks "Save
    // File?", the user picks Cancel on the desktop's screen first (5 s
    // on), then Cancel (Escape) in NotepadNext's own box. (Answered in its
    // box alone, NotepadNext returns from WM_ENDSESSION and is ended, as
    // on Windows.) Left with its changes, it is ended by the idle exit
    // afterwards.
    std::env::set_var("OTW_IDLE_EXIT", "15");
    let script = format!("f New 120; t 5; {}t 2; f Save 120; t 10; k 0x1B #27; t 2; f *New 30; t 5", typing("hello"));
    let code = notepadnext::run(PROGRAM, &format!("\"{PROGRAM}\""), &script);
    eprintln!("[test] NotepadNext ended: {code}");
    desk.join().unwrap();
    let log = log.lock().unwrap().clone();
    eprintln!("[test] {log:#?}");

    // Every window asked first, flagged as a log-off; it agrees.
    let sent: Vec<&String> = log.iter().filter(|l| l.starts_with("send ")).collect();
    let first_end = sent.iter().position(|l| l.starts_with("send 0x16")).expect("WM_ENDSESSION sent");
    assert!(first_end > 0 && sent[..first_end].iter().all(|l| l.starts_with("send 0x11") && l.ends_with(", 0x80000000)")), "{sent:?}");
    assert!(sent[first_end..].iter().all(|l| l.starts_with("send 0x16") && l.ends_with("(0x1, 0x80000000)")), "{sent:?}");
    // Told the session ends, it asks whether to save (Qt 6 closes its
    // windows only then): the session waits and names it.
    assert!(log.iter().any(|l| l.starts_with("foreground") && l.contains("Save File - Notepad Next")), "{log:?}");
    assert!(log.iter().any(|l| l.starts_with("progress Blocked") && l.contains("NotepadNext.exe") && l.contains("NotResponding")), "{log:?}");
    // Cancel keeps the session: NotepadNext runs on with its changes.
    assert!(log.iter().any(|l| l == "progress Cancelled"), "{log:?}");
    assert!(log.iter().any(|l| l.starts_with("kept \"*New")), "{log:?}");
    assert!(!log.iter().any(|l| l.starts_with("progress Finished")), "{log:?}");
    assert_eq!(code, 0);
    if !kept {
        let _ = std::fs::remove_dir_all(&drive);
    }
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
