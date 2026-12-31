use otw_win32_core::win32::user::api::dispatch;
use otw_win32_core::win32::user::{WS_POPUP, WS_VISIBLE};
use otw_win32_core::kernel::pe::ImportName;
use crate::win32::console;
// A program another program started comes up with the foreground, the
// activation and the keyboard, whether its parent has a window of its own
// or runs in a console, whose window is the console host's (#2552;
// measured, scripts/windows-oracle/notes/confg2552.md, whose cases the
// tests name).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use otw_win32_core::win32::nt6::testing::Sparse;
use otw_win32_core::win32::user::{create_window, CreateParams};
use otw_win32_core::win32::{foreground, kobj, GuestClass, RawInput};

pub(super) fn process_with_window(class: &str, style: u32, parent: u32, title: &str) -> (ApiContext, u32) {
    const PROGRESS_PROC: u32 = 0x7F00_0200;
    let pid = kobj::with(|k| k.new_pid(1, false));
    let ctx = ApiContext {
        procs: std::rc::Rc::new([(PROGRESS_PROC, "OTW_ProgressProc".to_string())].into_iter().collect()),
        builtin: std::rc::Rc::new([("OTW_ProgressProc".to_string(), PROGRESS_PROC)].into_iter().collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().pid = pid;
    ctx.shared.borrow_mut().gui.classes.push(GuestClass { name: class.into(), wndproc: PROGRESS_PROC, atom: 0xC123, ..Default::default() });
    let mut memory = Sparse(Default::default(), otw_win32_core::win32::tid::first_thread(pid));
    let params = CreateParams { class: class.into(), title: title.as_bytes().to_vec(), style, parent, width: 10, height: 10, ..CreateParams::default() };
    let hwnd = create_window(&ctx, &mut memory, params);
    assert_ne!(hwnd, 0);
    (ctx, hwnd)
}

pub(super) fn another_process() -> ApiContext {
    let asker = ApiContext::default();
    asker.shared.borrow_mut().pid = kobj::with(|k| k.new_pid(1, false));
    asker
}

pub(super) fn end_process(ctx: &ApiContext) {
    let pid = ctx.shared.borrow().pid;
    kobj::with(|k| k.end(pid, 0));
}

fn call(ctx: &ApiContext, name: &str, args: &[u32]) -> u32 {
    let mut memory = Sparse(Default::default(), otw_win32_core::win32::tid::first_thread(pid(ctx)));
    dispatch(ctx, &mut memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap()
}

fn pid(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().pid
}

fn front() -> u32 {
    kobj::with(|k| k.foreground_window())
}

/// The user presses a key, which goes to `ctx`'s program.
fn press(ctx: &ApiContext) {
    foreground::input_given(pid(ctx), &RawInput::Key { vk: 0x4B, down: true, ch: None, origin: None, given: None });
}

/// `parent` starts a program (`spawn::prepare`), its window not shown yet.
fn start(parent: &ApiContext, class: &str) -> (ApiContext, u32) {
    let (ctx, hwnd) = process_with_window(class, WS_POPUP, 0, "");
    kobj::with(|k| k.processes.get_mut(&pid(&ctx)).unwrap().parent = pid(parent));
    console::child_created(pid(parent), pid(&ctx), 0, false, None);
    (ctx, hwnd)
}

fn show(ctx: &ApiContext, hwnd: u32) {
    call(ctx, "ShowWindow", &[hwnd, 5]);
}

/// Another program (X) with a window, and the Command Prompt the user
/// opened over it: `cmd` in a console, the console's window the host's.
struct Prompt {
    x: (ApiContext, u32),
    cmd: ApiContext,
    host: (ApiContext, u32),
    id: u32,
}

impl Prompt {
    /// `cmd` runs; its console has no window yet.
    fn starting(name: &str) -> Self {
        let x = process_with_window(&format!("{name}_X"), WS_POPUP | WS_VISIBLE, 0, "");
        foreground::set_by_user(pid(&x.0), x.1);
        // The launcher starts it: the shell has the foreground.
        foreground::set_by_user(0, 0);
        let cmd = another_process();
        let id = console::with(|s| {
            let id = s.create("cmd");
            s.attach(pid(&cmd), id);
            id
        });
        let host = process_with_window(&format!("{name}_Console"), WS_POPUP, 0, "");
        Prompt { x, cmd, host, id }
    }

    /// The host shows the console's window (`console::host::run`).
    fn shown(self) -> Self {
        let host = pid(&self.host.0);
        console::with(|s| s.consoles.get_mut(&self.id).unwrap().host = Some(host));
        show(&self.host.0, self.host.1);
        foreground::console_shown(host, &console::with(|s| s.processes_of(self.id)));
        assert_eq!(front(), self.host.1, "the Command Prompt, in front");
        self
    }

    fn end(self, others: &[&ApiContext]) {
        console::process_ended(pid(&self.cmd));
        console::with(|s| s.consoles.remove(&self.id));
        for ctx in [&self.x.0, &self.cmd, &self.host.0].into_iter().chain(others.iter().copied()) {
            end_process(ctx);
        }
    }
}

/// The desktop's part (`follow_foreground`): with the foreground another
/// process's, `old` is told, and its thread hears it at its next look.
fn told_it_lost_it(old: &ApiContext, before: u64) {
    assert_ne!(foreground::current().generation, before, "the desktop sees the change");
    old.shared.borrow_mut().gui.pending_deactivate = true;
    call(old, "PeekMessageA", &[0x7000, 0, 0, 0, 0]);
    let gui = &old.shared.borrow().gui;
    assert_eq!((gui.active_hwnd, gui.focus_hwnd), (0, 0), "no active frame, no keys");
}

fn has_everything(ctx: &ApiContext, hwnd: u32, old: &ApiContext) {
    assert_eq!(front(), hwnd);
    let gui = &ctx.shared.borrow().gui;
    assert_eq!((gui.active_hwnd, gui.focus_hwnd), (hwnd, hwnd));
    assert!(gui.flashing.is_empty(), "not a background program's window");
    let programs = [(pid(old), true), (pid(ctx), true)];
    assert_eq!(foreground::keyboard_program(&programs, foreground::current()), Some(1), "the keys go to it");
}

/// `child`: `start notepad` in the Command Prompt.
#[test]
fn a_program_started_from_a_console_has_the_foreground_and_the_keyboard() {
    let prompt = Prompt::starting("OTW_Con_Child").shown();
    press(&prompt.host.0);
    let before = foreground::current().generation;
    let (notepad, window) = start(&prompt.cmd, "OTW_Con_Child_N");
    assert_eq!(front(), prompt.host.1, "nothing on show yet");
    show(&notepad, window);
    has_everything(&notepad, window, &prompt.host.0);
    told_it_lost_it(&prompt.host.0, before);
    prompt.end(&[&notepad]);
}

/// `window-child`: a parent with a window of its own.
#[test]
fn a_program_started_by_a_program_with_a_window_has_the_foreground_and_the_keyboard() {
    let (parent, theirs) = process_with_window("OTW_Win_Parent", WS_POPUP | WS_VISIBLE, 0, "");
    foreground::set_by_user(pid(&parent), theirs);
    press(&parent);
    let before = foreground::current().generation;
    let (child, window) = start(&parent, "OTW_Win_Child");
    show(&child, window);
    has_everything(&child, window, &parent);
    told_it_lost_it(&parent, before);
    end_process(&child);
    end_process(&parent);
}

/// `nested`, `nested-self`: a console program started in the console, and
/// what that one starts.
#[test]
fn what_a_console_program_in_the_console_starts_comes_up_in_front_too() {
    let prompt = Prompt::starting("OTW_Con_Nested").shown();
    press(&prompt.host.0);
    let (python, form) = start(&prompt.cmd, "OTW_Con_Nested_P");
    console::with(|s| s.attach(pid(&python), prompt.id));
    let (tool, window) = start(&python, "OTW_Con_Nested_T");
    show(&tool, window);
    assert_eq!(front(), window);
    // `two-before`: each may, also after the other.
    show(&python, form);
    assert_eq!(front(), form);
    // `two-after`: one started once another's window was in front.
    let (second, window) = start(&prompt.cmd, "OTW_Con_Nested_S");
    show(&second, window);
    assert_eq!(front(), window);
    console::process_ended(pid(&python));
    prompt.end(&[&python, &tool, &second]);
}

/// `key-in-console`, `click-x`, `attached`: not once the user typed or
/// clicked; nor (Windows lets it, `started-behind-x`; OTW does not) from
/// a console behind the window the user works in.
#[test]
fn a_program_started_from_a_console_does_not_come_up_over_what_the_user_works_in() {
    let prompt = Prompt::starting("OTW_Con_Not").shown();
    let (slow, window) = start(&prompt.cmd, "OTW_Con_Not_Slow");
    press(&prompt.host.0);
    show(&slow, window);
    assert_eq!(front(), prompt.host.1, "the user types at the prompt");
    let (late, window) = start(&prompt.cmd, "OTW_Con_Not_Late");
    foreground::set_by_user(pid(&prompt.x.0), prompt.x.1);
    show(&late, window);
    assert_eq!(front(), prompt.x.1, "the user clicked X");
    let (behind, window) = start(&prompt.cmd, "OTW_Con_Not_Behind");
    show(&behind, window);
    assert_eq!(front(), prompt.x.1, "started while X was in front");
    foreground::set_by_user(pid(&prompt.host.0), prompt.host.1);
    let (other, window) = process_with_window("OTW_Con_Not_Other", WS_POPUP, 0, "");
    console::with(|s| s.attach(pid(&other), prompt.id));
    show(&other, window);
    assert_eq!(front(), prompt.host.1, "attached to the console, not started from it");
    console::process_ended(pid(&other));
    prompt.end(&[&slow, &late, &behind, &other]);
}

/// `console-gone`, `console-gone-key`: `cmd /c start notepad`, whose
/// console closes, handing the foreground to X, before the window comes.
#[test]
fn a_program_started_from_a_console_that_closed_comes_up_in_front() {
    for typed in [false, true] {
        let prompt = Prompt::starting(&format!("OTW_Con_Gone{typed}")).shown();
        let (notepad, window) = start(&prompt.cmd, &format!("OTW_Con_Gone_N{typed}"));
        call(&prompt.host.0, "DestroyWindow", &[prompt.host.1]);
        call(&prompt.x.0, "PeekMessageA", &[0x7000, 0, 0, 0, 0]);
        assert_eq!(front(), prompt.x.1, "back to X");
        if typed {
            press(&prompt.x.0);
        }
        show(&notepad, window);
        assert_eq!(front(), if typed { prompt.x.1 } else { window });
        prompt.end(&[&notepad]);
    }
}

/// `self`: the console's window comes up after the program in it started,
/// and after what that program started at once.
#[test]
fn what_started_before_the_consoles_window_came_up_counts_as_started_from_it() {
    let prompt = Prompt::starting("OTW_Con_Early");
    let (notepad, window) = start(&prompt.cmd, "OTW_Con_Early_N");
    let prompt = prompt.shown();
    assert!(kobj::with(|k| k.may_take_foreground(pid(&prompt.cmd))), "the program in the console itself");
    show(&notepad, window);
    has_everything(&notepad, window, &prompt.host.0);
    prompt.end(&[&notepad]);
}

/// The shell's question over a busy program took the foreground, and the
/// program shows a dialog before it hears of it: the dialog has the
/// foreground and keeps the keys (PrusaSlicer's wizard, #3036).
#[test]
fn a_loss_heard_of_after_the_program_took_the_foreground_back_is_dropped() {
    let (ctx, main) = process_with_window("OTW_Late_Loss", WS_POPUP | WS_VISIBLE, 0, "");
    let wizard = main + 0x100;
    {
        let mut shared = ctx.shared.borrow_mut();
        let mut window = shared.gui.window(main).unwrap().clone();
        window.hwnd = wizard;
        window.visible = false;
        window.style &= !WS_VISIBLE;
        shared.gui.windows.push(window);
    }
    foreground::set_by_user(pid(&ctx), main);
    foreground::set_by_user(0, 0);
    ctx.shared.borrow_mut().gui.pending_deactivate = true;
    show(&ctx, wizard);
    call(&ctx, "SetFocus", &[wizard]);
    assert_eq!(front(), wizard);
    call(&ctx, "PeekMessageA", &[0x7000, 0, 0, 0, 0]);
    let gui = &ctx.shared.borrow().gui;
    assert_eq!((gui.active_hwnd, gui.focus_hwnd, gui.pending_deactivate), (wizard, wizard, false));
    end_process(&ctx);
}
