//! The measured testdata/prog2771-windows.txt (#2771) replayed: what the
//! progress dialog answers before Start, while it is up and after Stop, its
//! window with each flag, and Cancel; a 32-bit program and a 64-bit one
//! with everything of its own above 4 GiB. The dialog's thread is a thread
//! here too: it runs when the program waits for it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::memory::ThreadRun;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{High, Sparse};

const MEASURED: &str = include_str!("testdata/prog2771-windows.txt");
/// Where a 64-bit program's things are.
const H: u64 = 0x2_F000_0000;
const MINE: [&str; 5] = ["probe title", "probe one", "probe two", "probe three", "probe cancel"];
/// The dialog's thread.
const DIALOGS: u32 = 2;

/// A program: thread 1 makes the calls and never looks for messages.
struct Program {
    ctx: ApiContext,
    memory: Box<dyn GuestMemory>,
    base: u64,
    thread: u32,
    /// The dialog's thread, made and not run yet: its object.
    waiting: Option<u32>,
    owner: u32,
    last: Look,
}

impl GuestMemory for Program {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes_at(va, len)
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes_at(va, bytes)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn has_host(&self) -> bool {
        true
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn create_thread(&mut self, entry: u32, param: u32, _stack: u32) -> Option<u32> {
        assert_eq!(entry, self.ctx.builtin_proc(THREAD));
        self.waiting = Some(param);
        Some(DIALOGS)
    }
    fn waiting_threads(&self) -> Vec<u32> {
        self.waiting.map(|_| DIALOGS).into_iter().collect()
    }
    fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
        assert_eq!(id, DIALOGS);
        let object = self.waiting.take()?;
        let ctx = self.ctx.clone();
        self.thread = DIALOGS;
        let window = open(&ctx, self, object);
        self.thread = 1;
        assert_ne!(window, 0);
        Some(ThreadRun::Waiting)
    }
}

fn programs() -> [Program; 2] {
    [false, true].map(|x64| {
        let names = crate::win32::BUILTIN_PROCS.iter().copied().chain(methods());
        let procs: Vec<(u32, &str)> = names.enumerate().map(|(i, name)| (0x7000_0000 + i as u32 * 4, name)).collect();
        let ctx = ApiContext {
            procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
            builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
            ..ApiContext::default()
        };
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = x64;
            shared.gui.screen = (1024, 768);
        }
        let memory: Box<dyn GuestMemory> = if x64 { Box::new(High::new()) } else { Box::new(Sparse::new(4)) };
        let mut program = Program { ctx: ctx.clone(), memory, base: if x64 { H } else { 0x5_0000 }, thread: 1, waiting: None, owner: 0, last: BLANK };
        program.owner = user::create_window(&ctx, &mut program, CreateParams { class: "#32770".into(), style: 0x90CF_0000, x: 100, y: 80, width: 500, height: 400, ..CreateParams::default() });
        assert_ne!(program.owner, 0);
        program
    })
}

impl Program {
    /// CoCreateInstance for `iid`: the answer and the interface.
    fn make(&mut self, iid: &str) -> (u32, u64) {
        let ctx = self.ctx.clone();
        self.write_bytes(0x200, &guid(CLSID)).unwrap();
        self.write_bytes(0x300, &guid(iid)).unwrap();
        let args = Args::narrow(&[0x200, 0, 1, 0x300, 0x400]);
        let hr = SystemCalls::call(&ctx, self, "ole32.dll", &ImportName::ByName("CoCreateInstance".into()), &args, 0).unwrap().value;
        (hr, self.read_ptr(0x400).unwrap())
    }

    /// A method as the program calls it: its slot of the interface's table.
    fn call(&mut self, name: &str, args: &[u64]) -> u32 {
        let ctx = self.ctx.clone();
        let import = ImportName::ByName(name.into());
        let count = SystemCalls::arg_count(&ctx, "ole32.dll", &import).unwrap();
        let args = if self.ptr_size() == 8 {
            Args::new(args.iter().copied().chain([0; 5]).take(count).collect(), true)
        } else {
            assert_eq!(args.len(), count, "{name}");
            Args::narrow(&args.iter().map(|&arg| arg as u32).collect::<Vec<_>>())
        };
        SystemCalls::call(&ctx, self, "ole32.dll", &import, &args, 0).unwrap().value
    }

    fn dialog(&mut self, method: &str, object: u64, args: &[u64]) -> u32 {
        self.call(&format!("ProgressDialog_{method}"), &[&[object], args].concat())
    }

    /// `text` where the program keeps such things; None: NULL.
    fn text(&mut self, text: Option<&str>) -> u64 {
        let at = self.base + 0x1000;
        let Some(text) = text else { return 0 };
        self.write_bytes_at(at, &crate::win32::nt6::testing::wide(text)).unwrap();
        at
    }

    fn title(&mut self, object: u64, text: Option<&str>) -> u32 {
        let at = self.text(text);
        self.dialog("SetTitle", object, &[at])
    }

    fn line(&mut self, object: u64, line: u64, text: Option<&str>) -> u32 {
        let at = self.text(text);
        self.dialog("SetLine", object, &[line, at, 0, 0])
    }

    fn cancel_message(&mut self, object: u64, text: Option<&str>) -> u32 {
        let at = self.text(text);
        self.dialog("SetCancelMsg", object, &[at, 0])
    }

    fn progress64(&mut self, object: u64, done: u64, total: u64) -> u32 {
        if self.ptr_size() == 8 {
            self.dialog("SetProgress64", object, &[done, total])
        } else {
            self.dialog("SetProgress64", object, &[done & 0xFFFF_FFFF, done >> 32, total & 0xFFFF_FFFF, total >> 32])
        }
    }

    fn start(&mut self, object: u64, owner: u32, flags: u32) -> u32 {
        self.dialog("StartProgressDialog", object, &[owner.into(), 0, flags.into(), 0])
    }

    /// IOleWindow::GetWindow: the answer and the window.
    fn window(&mut self, object: u64) -> (u32, u32) {
        let (iid, out) = (self.base + 0x100, self.base + 0x200);
        self.write_bytes_at(iid, &guid(IID_IOLEWINDOW)).unwrap();
        assert_eq!(self.dialog("QueryInterface", object, &[iid, out]), S_OK);
        let ole = crate::win32::nt6::typeinfo::read_ptr(self, out);
        assert_ne!(ole, object);
        let hr = self.call("ProgressDialogWindow_GetWindow", &[ole, out]);
        let window = crate::win32::nt6::typeinfo::read_ptr(self, out);
        self.call("ProgressDialogWindow_Release", &[ole]);
        (hr, window as u32)
    }

    /// The dialog's thread looks, `ms` after Start; whether the dialog
    /// goes on. It takes its window down when not.
    fn look(&mut self, object: u64, ms: u64) -> bool {
        let (ctx, object) = (self.ctx.clone(), object as u32);
        let started = with(&ctx, object, |dialog| dialog.started).unwrap();
        self.thread = DIALOGS;
        let mut last = std::mem::replace(&mut self.last, BLANK);
        let on = update(&ctx, self, object, started + ms, &mut last);
        if on {
            self.last = last;
        } else {
            close(&ctx, self, object);
        }
        self.thread = 1;
        on
    }

    /// The probe's `answers`.
    fn answers(&mut self, object: u64, when: &str) -> Vec<String> {
        let line = |text: String| format!("states {when} {text}");
        let mut lines = vec![];
        lines.push(line(format!("SetTitle={:08x} null={:08x}", self.title(object, Some(MINE[0])), self.title(object, None))));
        let set: Vec<u32> = [(0, Some("x")), (1, Some(MINE[1])), (2, Some(MINE[2])), (3, Some(MINE[3])), (4, Some("x")), (1, None)].map(|(n, text)| self.line(object, n, text)).to_vec();
        lines.push(line(format!("SetLine 0={:08x} 1={:08x} 2={:08x} 3={:08x} 4={:08x} null={:08x}", set[0], set[1], set[2], set[3], set[4], set[5])));
        lines.push(line(format!("SetCancelMsg={:08x} null={:08x}", self.cancel_message(object, Some(MINE[4])), self.cancel_message(object, None))));
        lines.push(line(format!("SetAnimation none={:08x} bad={:08x}", self.dialog("SetAnimation", object, &[0, 0]), self.dialog("SetAnimation", object, &[0x40_0000, 77]))));
        // (All within the 100 ms after Start or another.)
        let now = self.ctx.shared.borrow().ticks();
        with(&self.ctx, object as u32, |dialog| dialog.taken = Some(now + 1_000_000));
        let mut set = [(1, 4), (0, 0), (9, 4)].map(|(done, total)| self.dialog("SetProgress", object, &[done, total])).to_vec();
        set.extend([(1, 4), (0, 0)].map(|(done, total)| self.progress64(object, done, total)));
        lines.push(line(format!("SetProgress={:08x} zero={:08x} over={:08x} SetProgress64={:08x} zero={:08x}", set[0], set[1], set[2], set[3], set[4])));
        let timer = [1, 2, 3, 9].map(|action| self.dialog("Timer", object, &[action, 0]));
        lines.push(line(format!("Timer reset={:08x} pause={:08x} resume={:08x} other={:08x}", timer[0], timer[1], timer[2], timer[3])));
        lines.push(line(format!("HasUserCancelled={}", self.dialog("HasUserCancelled", object, &[]))));
        lines
    }

    fn found(&mut self, object: u64, when: &str) -> (String, u32) {
        let (hr, window) = self.window(object);
        (format!("states {when} IOleWindow=00000000 GetWindow={hr:08x} window={}", if window == 0 { "none" } else { "some" }), window)
    }

    /// The probe's line for the window, and those for its button and bar.
    fn shown(&mut self, part: &str, when: &str, window: u32) -> [String; 3] {
        let ctx = self.ctx.clone();
        let bar = controls::dialog_item_of(&ctx, window, BAR_ID);
        // PBM_GETPOS, PBM_GETRANGE.
        let [pos, low, high] = [(0x408, 0), (0x407, 1), (0x407, 0)].map(|(message, which)| user::send(&ctx, self, bar, message, which, 0));
        let shared = ctx.shared.borrow();
        let w = shared.gui.window(window).unwrap();
        let (l, t, r, b) = user::frame_metrics(&shared.gui).nc_insets_for(w.style, w.ex_style, false);
        let (cw, ch) = (w.width - l - r, w.height - t - b);
        let flag = |on: bool| u8::from(on);
        let text = |title: &str| MINE.iter().position(|mine| *mine == title).map_or_else(|| format!("len{}", title.len()), |i| format!("mine{i}"));
        let bits = |w: &crate::win32::GuestWindow| w.style & !(WS_VISIBLE | 0x0800_0000 | WS_TABSTOP) | if w.visible { WS_VISIBLE } else { 0 } | if w.disabled { 0x0800_0000 } else { 0 };
        let owner = shared.gui.window(self.owner).unwrap();
        // (Windows' frame of the probe's DPI: 16 and 39 more than the client.)
        let top = format!(
            "{part} {when} class={} mythread={} mypid=1 visible={} enabled={} owner={} parent=desktop ownerenabled={} style={:08x} ex={:08x} size={}x{} client={cw}x{ch} answers=1 text={}",
            w.class,
            flag(w.thread == 1),
            flag(w.visible),
            flag(!w.disabled),
            if w.owner == self.owner { "owner" } else { "none" },
            flag(!owner.disabled),
            bits(w),
            w.ex_style,
            cw + 16,
            ch + 39,
            text(&w.title),
        );
        let child = |id: u32| {
            let c = shared.gui.windows.iter().find(|c| c.parent == window && c.id == id).unwrap();
            // (Windows hides the window around a hidden control, not it.)
            let style = bits(c) | WS_VISIBLE;
            format!("{part}   child class={} id=0 style={style:08x} ex=00000000 visible={} enabled={} at={},{} size={}x{} text=len{}", c.class, flag(c.visible), flag(!c.disabled), c.x, c.y, c.width, c.height, c.title.len())
        };
        [top, child(IDCANCEL), format!("{} bar pos={pos} low={low} high={high}", child(BAR_ID))]
    }
}

fn measured(part: &str) -> Vec<&'static str> {
    let lines: Vec<&str> = MEASURED.lines().filter(|line| line.starts_with(&format!("{part} "))).collect();
    assert!(!lines.is_empty(), "{part}");
    lines
}

#[test]
fn the_object_answers_before_start_while_it_is_up_and_after_stop_as_on_windows() {
    for mut p in programs() {
        let (hr, object) = p.make(IID_IPROGRESSDIALOG);
        assert_eq!(hr, S_OK);
        let mut lines = vec![p.found(object, "before").0, format!("states before Stop={:08x}", p.dialog("StopProgressDialog", object, &[]))];
        lines.extend(p.answers(object, "before"));
        lines.push(format!("states Start={:08x}", p.start(object, p.owner, 0)));
        let (line, window) = p.found(object, "started");
        lines.push(line);
        p.dialog("AddRef", object, &[]);
        lines.push(format!("states refs while up={}", p.dialog("Release", object, &[])));
        lines.push(format!("states Start again={:08x}", p.start(object, p.owner, 0)));
        let (line, again) = p.found(object, "started again");
        lines.push(line);
        lines.push(format!("states same window={}", u8::from(window == again)));
        lines.extend(p.answers(object, "up"));
        lines.push(format!("states Stop={:08x}", p.dialog("StopProgressDialog", object, &[])));
        assert!(!p.look(object, 10));
        assert!(!user::is_window(&p.ctx, window));
        lines.push(p.found(object, "stopped").0);
        lines.extend(p.answers(object, "stopped"));
        lines.push(format!("states Stop again={:08x}", p.dialog("StopProgressDialog", object, &[])));
        lines.push(format!("states Start after Stop={:08x}", p.start(object, p.owner, 0)));
        lines.push(format!("states Stop of that={:08x}", p.dialog("StopProgressDialog", object, &[])));
        assert_eq!(lines, measured("states"));
        assert_eq!(p.dialog("Release", object, &[]), 0);
        assert!(p.ctx.shared.borrow().ext.get::<Dialogs>().0.is_empty());
    }
}

#[test]
fn the_window_is_on_a_thread_of_its_own_and_shows_after_a_second_with_each_flag_as_on_windows() {
    for (part, flags, owned) in [
        ("flags normal", 0, true),
        ("flags noowner", 0, false),
        ("flags modal", PROGDLG_MODAL, true),
        ("flags nominimize", PROGDLG_NOMINIMIZE, true),
        ("flags marquee", PROGDLG_MARQUEEPROGRESS, true),
        ("flags nocancel", PROGDLG_NOCANCEL, true),
    ] {
        for mut p in programs() {
            let (_, object) = p.make(IID_IPROGRESSDIALOG);
            p.title(object, Some(MINE[0]));
            assert_eq!(p.start(object, if owned { p.owner } else { 0 }, flags), S_OK);
            let window = p.window(object).1;
            let mut lines = vec![p.shown(part, "at once", window)[0].clone()];
            assert!(p.look(object, HIDDEN_MS - 1));
            assert!(!p.ctx.shared.borrow().gui.window(window).unwrap().visible);
            p.progress64(object, 0x3_0000_0000, 0x4_0000_0000);
            assert!(p.look(object, HIDDEN_MS));
            lines.extend(p.shown(part, "at 3/4 of 16 GiB", window));
            assert_eq!(lines, measured(part));
            // Its owner is enabled again when it goes.
            p.dialog("StopProgressDialog", object, &[]);
            assert!(!p.look(object, HIDDEN_MS + 10));
            assert!(!p.ctx.shared.borrow().gui.window(p.owner).unwrap().disabled, "{part}");
        }
    }
}

#[test]
fn without_a_bar_the_window_is_its_height_less() {
    for mut p in programs() {
        let (_, object) = p.make(IID_IPROGRESSDIALOG);
        assert_eq!(p.start(object, 0, PROGDLG_NOPROGRESSBAR), S_OK);
        let window = p.window(object).1;
        let [top, button, bar] = p.shown("flags nobar", "at once", window);
        assert!(top.contains(" client=400x148 "), "{top}");
        assert!(button.contains(" visible=1 ") && button.contains(" at=303,114 size=75x25 "), "{button}");
        assert!(bar.contains(" visible=0 "), "{bar}");
    }
}

#[test]
fn cancel_is_known_as_its_message_returns_and_the_window_stays_until_stop() {
    for (part, flags) in [("cancel command", 0), ("cancel nocancel", PROGDLG_NOCANCEL)] {
        // The button's WM_COMMAND, and WM_CLOSE.
        for (message, wparam) in [(user::WM_COMMAND, IDCANCEL), (0x10, 0)] {
            for mut p in programs() {
                let ctx = p.ctx.clone();
                let (_, object) = p.make(IID_IPROGRESSDIALOG);
                p.title(object, Some(MINE[0]));
                p.cancel_message(object, Some(MINE[4]));
                p.line(object, 2, Some(MINE[2]));
                p.start(object, p.owner, flags);
                let window = p.window(object).1;
                p.dialog("SetProgress", object, &[1, 4]);
                assert!(p.look(object, HIDDEN_MS));
                let cancelled = |p: &mut Program| p.dialog("HasUserCancelled", object, &[]);
                let mut lines = vec![format!("{part} before={}", cancelled(&mut p))];
                user::send(&ctx, &mut p, window, message, wparam, 0);
                lines.push(format!("{part} sent=1 cancelled as it returns={}", cancelled(&mut p)));
                assert!(p.look(object, HIDDEN_MS + 20));
                let line = |p: &Program, line: usize| {
                    let shared = p.ctx.shared.borrow();
                    let found = shared.gui.windows.iter().find(|w| w.parent == window && w.id == LINE_IDS[line - 1]).unwrap();
                    found.title.clone()
                };
                if flags == PROGDLG_NOCANCEL {
                    lines.push(p.shown(part, "after", window)[0].clone());
                    assert_eq!(line(&p, 2), MINE[2]);
                } else {
                    lines.extend(p.shown(part, "after", window));
                    assert_eq!([line(&p, 2), line(&p, 3)], ["", MINE[4]]);
                    // What the program sets now is shown; the bar stays.
                    p.title(object, Some(MINE[1]));
                    p.line(object, 2, Some(MINE[3]));
                    p.dialog("SetProgress", object, &[2, 4]);
                    assert!(p.look(object, HIDDEN_MS + 40));
                    let [top, _, bar] = p.shown(part, "set after", window);
                    lines.push(top);
                    assert!(bar.ends_with(" bar pos=0 low=0 high=1000"), "{bar}");
                    assert_eq!(line(&p, 2), MINE[3]);
                    lines.push(format!("{part} Stop={:08x} cancelled={}", p.dialog("StopProgressDialog", object, &[]), cancelled(&mut p)));
                    assert!(!p.look(object, HIDDEN_MS + 60));
                    lines.push(format!("{part} cancelled once gone={}", cancelled(&mut p)));
                }
                assert_eq!(lines, measured(part));
            }
        }
    }
}

#[test]
fn a_dialog_cancelled_without_a_message_of_its_programs_says_so_itself() {
    let mut dialog = Dialog { title: "Copying".encode_utf16().collect(), ..Dialog::default() };
    assert!(dialog.cancel());
    let look = dialog.look(0);
    assert_eq!((String::from_utf16_lossy(&look.title), String::from_utf16_lossy(&look.lines[2])), (CANCELLING.to_string(), CANCELLING.to_string()));
    assert_eq!((look.bar, look.cancel), (None, false));
}

#[test]
fn the_class_answers_the_interfaces_it_has_and_is_not_aggregated() {
    use crate::win32::dlls::Dll;
    let server = measured("round3")[0].split(['=', ' ']).nth(2).unwrap();
    let class = crate::win32::shelllink::DLL.classes().into_iter().find(|class| is_class(&class.clsid)).unwrap();
    assert_eq!(class.dll, server);
    for mut p in programs() {
        for (iid, answer) in [(IID_IUNKNOWN, S_OK), (IID_IPROGRESSDIALOG, S_OK), (IID_IOLEWINDOW, S_OK), ("6D5140C1-7436-11CE-8034-00AA006009FA", E_NOINTERFACE)] {
            let (hr, object) = p.make(iid);
            assert_eq!((hr, object != 0), (answer, answer == S_OK), "{iid}");
        }
        let ctx = p.ctx.clone();
        assert_eq!(crate::win32::shelllink::DLL.create_instance(&ctx, &mut p, &guid(CLSID), 0x1234, 0x300, 0x400), Some(0x8004_0110));
    }
}

#[test]
fn a_dialog_let_go_without_stop_stays_up() {
    for mut p in programs() {
        let (_, object) = p.make(IID_IPROGRESSDIALOG);
        p.start(object, 0, 0);
        assert_eq!(p.dialog("Release", object, &[]), OWN_REFS);
        assert!(p.look(object, HIDDEN_MS));
    }
}

#[test]
fn a_dialog_whose_thread_cannot_be_made_is_not_started() {
    // (`Sparse` makes none.)
    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    assert_eq!(create(&ctx, &mut m, &guid(IID_IPROGRESSDIALOG), 0x400), S_OK);
    let object = m.read_u32(0x400).unwrap();
    let mut call = |name: &str, args: &[u32]| dispatch(&ctx, &mut m, name, args).unwrap().value;
    assert_eq!(call("ProgressDialog_StartProgressDialog", &[object, 0, 0, 0, 0]), E_OUTOFMEMORY);
    assert_eq!(call("ProgressDialog_StopProgressDialog", &[object]), S_OK);
    assert_eq!(call("ProgressDialog_Release", &[object]), 0);
}

#[test]
fn progress_is_taken_every_tenth_of_a_second_and_kept_in_between() {
    let mut dialog = Dialog { window: 1, taken: Some(5000), ..Dialog::default() };
    assert_eq!(dialog.progress(1, 4, 5050), S_FALSE);
    assert_eq!(dialog.look(5050).bar, Some(250));
    assert_eq!(dialog.progress(3, 4, 5100), S_OK);
    assert_eq!(dialog.progress(3, 4, 5199), S_FALSE);
    assert_eq!(dialog.progress(3, 4, 5200), S_OK);
}

#[test]
fn the_bar_holds_a_thousandth_rounded_down_and_nothing_past_the_end() {
    // The probe's part `timeline`.
    for (done, total, position) in [(2, 3, 666), (9, 4, 0), (1, 0, 0), (0, 0, 0), (1999, 2000, 999), (4, 4, 1000), (u64::MAX, u64::MAX, 1000)] {
        assert_eq!(permille(done, total), position, "{done} of {total}");
    }
}

#[test]
fn the_time_left_is_told_once_it_can_be_and_not_while_the_clock_stands() {
    assert_eq!(time_left(2999, 1, 2), "");
    assert_eq!(time_left(10_000, 0, 2), "");
    assert_eq!(time_left(10_000, 2, 2), "");
    assert_eq!(time_left(10_000, 50, 100), "About 15 seconds left");
    assert_eq!(time_left(60_000, 50, 100), "About 1 minute left");
    assert_eq!(time_left(60_000, 10, 100), "About 9 minutes left");
    assert_eq!(time_left(3_600_000, 25, 100), "About 3 hours left");
    let mut clock = Clock::default();
    clock.act(PDTIMER_RESET, 1000);
    clock.act(PDTIMER_PAUSE, 3000);
    assert_eq!(clock.elapsed(90_000), 2000);
    clock.act(PDTIMER_RESUME, 90_000);
    assert_eq!(clock.elapsed(91_000), 3000);
    clock.act(PDTIMER_RESET, 95_000);
    assert_eq!(clock.elapsed(95_500), 500);
    // The program's own third line stands until then.
    let mut dialog = Dialog { flags: PROGDLG_AUTOTIME, done: 50, total: 100, ..Dialog::default() };
    dialog.lines[2] = vec![0x78];
    dialog.clock.act(PDTIMER_RESET, 0);
    assert_eq!(dialog.look(100).lines[2], [0x78]);
    assert_eq!(String::from_utf16_lossy(&dialog.look(10_000).lines[2]), "About 15 seconds left");
}

#[test]
fn a_path_too_long_for_its_line_loses_its_middle() {
    let short = |path: &str, width: i32| String::from_utf16_lossy(&compacted(&path.encode_utf16().collect::<Vec<_>>(), width, |units| units.len() as i32));
    assert_eq!(short("C:\\a\\b.txt", 10), "C:\\a\\b.txt");
    assert_eq!(short("C:\\folder\\deeper\\b.txt", 16), "C:\\fold...\\b.txt");
    assert_eq!(short("C:\\folder\\a long name.txt", 8), "\\a lo...");
    assert_eq!(short("C:\\folder\\b.txt", 2), "");
}

#[test]
fn marquee_flag_and_cancel_both_start_the_progress_bars_marquee_timer() {
    for mut p in programs() {
        let ctx = p.ctx.clone();
        // PROGDLG_MARQUEEPROGRESS: marquee timer (id 1, 30 ms) runs from the start.
        let (_, object) = p.make(IID_IPROGRESSDIALOG);
        p.start(object, 0, PROGDLG_MARQUEEPROGRESS);
        let window = p.window(object).1;
        assert!(p.look(object, HIDDEN_MS));
        let bar = controls::dialog_item_of(&ctx, window, BAR_ID);
        let has_marquee_timer = |bar: u32| {
            ctx.shared.borrow().gui.timers.iter().any(|t| t.hwnd == bar && t.id == 1 && t.interval == 30)
        };
        assert!(has_marquee_timer(bar), "PROGDLG_MARQUEEPROGRESS starts marquee timer");
        p.dialog("StopProgressDialog", object, &[]);
        assert!(!p.look(object, HIDDEN_MS + 10));

        // PROGDLG_NORMAL: no marquee timer until Cancel turns the bar into a marquee (#2833).
        let (_, object) = p.make(IID_IPROGRESSDIALOG);
        p.start(object, 0, 0);
        let window = p.window(object).1;
        p.dialog("SetProgress", object, &[1, 4]);
        assert!(p.look(object, HIDDEN_MS));
        let bar = controls::dialog_item_of(&ctx, window, BAR_ID);
        assert!(!has_marquee_timer(bar), "determinate bar has no marquee timer before Cancel");
        user::send(&ctx, &mut p, window, user::WM_COMMAND, IDCANCEL, 0);
        assert!(p.look(object, HIDDEN_MS + 20));
        assert!(has_marquee_timer(bar), "Cancel turns the bar into a running marquee");
        p.dialog("StopProgressDialog", object, &[]);
        assert!(!p.look(object, HIDDEN_MS + 40));
    }
}
