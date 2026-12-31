use otw_win32_core::win32::user::api::dispatch;
use otw_win32_core::win32::user::{WS_POPUP, WS_VISIBLE};
use otw_win32_core::kernel::pe::ImportName;
use crate::win32::console;
// #3081: the right to take the foreground passes on to what a started
// program starts, itself ended meanwhile or not, until the user's next
// key or click; and OTW's own question over the foreground program ends
// none of it. Windows' part: scripts/windows-oracle/fgpass3081.c
// (notes/fgpass3081.md, runs 52775558965 and 52777292173, Windows Server
// 2025 and 2022), whose cases the tests name.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use otw_win32_core::win32::nt6::testing::Sparse;
use super::started_front_tests::{another_process, end_process, process_with_window};
use super::*;
use otw_win32_core::win32::{foreground, kobj, RawInput};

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
    foreground::process_started(pid(parent), pid(&ctx));
    (ctx, hwnd)
}

fn show(ctx: &ApiContext, hwnd: u32) {
    call(ctx, "ShowWindow", &[hwnd, 5]);
}

/// A program with a window, which the user works in.
fn in_use(class: &str) -> (ApiContext, u32) {
    let (ctx, hwnd) = process_with_window(class, WS_POPUP | WS_VISIBLE, 0, "");
    foreground::set_by_user(pid(&ctx), hwnd);
    (ctx, hwnd)
}

/// Another program (X) with a window, and the Command Prompt the user
/// opened over it: `cmd` in a console, the console's window the host's,
/// in front.
struct Prompt {
    x: (ApiContext, u32),
    cmd: ApiContext,
    host: (ApiContext, u32),
    id: u32,
}

fn prompt(name: &str) -> Prompt {
    let x = in_use(&format!("{name}_X"));
    // The launcher starts it: the shell has the foreground.
    foreground::set_by_user(0, 0);
    let cmd = another_process();
    let id = console::with(|s| {
        let id = s.create("cmd");
        s.attach(pid(&cmd), id);
        id
    });
    let host = process_with_window(&format!("{name}_Console"), WS_POPUP, 0, "");
    let host_pid = pid(&host.0);
    console::with(|s| s.consoles.get_mut(&id).unwrap().host = Some(host_pid));
    show(&host.0, host.1);
    foreground::console_shown(host_pid, &console::with(|s| s.processes_of(id)));
    assert_eq!(front(), host.1, "the Command Prompt, in front");
    Prompt { x, cmd, host, id }
}

impl Prompt {
    fn end(self, others: &[&ApiContext]) {
        console::process_ended(pid(&self.cmd));
        console::with(|s| s.consoles.remove(&self.id));
        for ctx in [&self.x.0, &self.cmd, &self.host.0].into_iter().chain(others.iter().copied()) {
            end_process(ctx);
        }
    }
}

/// `w-grandchild`, `w-grandchild-ended`, `w-great-ended`: the foreground
/// program starts A, which shows nothing and starts B; B's window takes
/// the foreground, A ended or not, and so does the window of what B
/// starts.
#[test]
fn what_a_program_the_foreground_program_started_starts_comes_up_in_front() {
    for ended in [false, true] {
        let (parent, _) = in_use(&format!("OTW_Chain_P{ended}"));
        press(&parent);
        let (a, _) = start(&parent, "OTW_Chain_A");
        let (b, window) = start(&a, "OTW_Chain_B");
        if !ended {
            show(&b, window);
            assert_eq!(front(), window, "A still runs");
            for ctx in [&a, &b, &parent] {
                end_process(ctx);
            }
            continue;
        }
        end_process(&a);
        let (c, last) = start(&b, "OTW_Chain_C");
        end_process(&b);
        show(&c, last);
        assert_eq!(front(), last, "A and B ended");
        end_process(&c);
        end_process(&parent);
    }
}

/// `w-grandchild-click-x`, `w-grandchild-key-after`,
/// `w-grandchild-key-between`: not once the user clicked another program
/// or pressed a key after it started; one started after that key may
/// again.
#[test]
fn what_a_started_program_starts_does_not_come_up_over_what_the_user_works_in() {
    let x = in_use("OTW_Chain_Not_X");
    let (parent, theirs) = in_use("OTW_Chain_Not_P");
    let (a, _) = start(&parent, "OTW_Chain_Not_A");
    let (clicked, window) = start(&a, "OTW_Chain_Not_B1");
    foreground::set_by_user(pid(&x.0), x.1);
    show(&clicked, window);
    assert_eq!(front(), x.1, "the user clicked X");

    foreground::set_by_user(pid(&parent), theirs);
    let (typed, window) = start(&a, "OTW_Chain_Not_B2");
    press(&parent);
    show(&typed, window);
    assert_eq!(front(), theirs, "the user typed after it started");
    let (after, window) = start(&a, "OTW_Chain_Not_B3");
    show(&after, window);
    assert_eq!(front(), window, "started after that key");
    for ctx in [&clicked, &typed, &after, &a, &parent, &x.0] {
        end_process(ctx);
    }
}

/// `c-grandchild`, `c-grandchild-ended`, `c-grandchild-key-after`,
/// `c-grandchild-key-between`: the same from a console, whose window is
/// the console host's: `cmd` starts a window program A (which has no
/// console), A starts B.
#[test]
fn what_a_program_started_from_a_console_starts_comes_up_in_front() {
    for case in ["alive", "ended", "key-after", "key-between"] {
        let prompt = prompt(&format!("OTW_Chain_Con_{case}"));
        press(&prompt.host.0);
        let (a, _) = start(&prompt.cmd, "OTW_Chain_Con_A");
        if case == "key-between" {
            press(&prompt.host.0);
        }
        let (b, window) = start(&a, "OTW_Chain_Con_B");
        if case != "alive" {
            end_process(&a);
        }
        if case == "key-after" {
            press(&prompt.host.0);
        }
        show(&b, window);
        assert_eq!(front(), if case == "key-after" { prompt.host.1 } else { window }, "{case}");
        if case == "alive" {
            prompt.end(&[&a, &b]);
        } else {
            prompt.end(&[&b]);
        }
    }
}

/// A question of OTW's own shell over the console (a dialog, which takes
/// the foreground; the elevation question does not) while a program the
/// console started has shown no window yet: the answer is input to the
/// question, not to a program, so what the console's programs had before
/// it they have when the shell gives the foreground back, and what one of
/// them started while it was up has it too. A window of the shell's the
/// user worked in, whose closing hands the foreground on, the user
/// picking the console himself, or typing in it, end it as before.
#[test]
fn otws_own_question_over_the_console_ends_no_right_to_the_foreground() {
    for how in ["given back", "during", "handed on", "itself", "picked", "typed"] {
        let prompt = prompt(&format!("OTW_Chain_Ask_{}", how.replace(' ', "_")));
        let host = pid(&prompt.host.0);
        press(&prompt.host.0);
        let (first, own) = start(&prompt.cmd, "OTW_Chain_Ask_First");
        // The question has the foreground (`deactivate_programs`).
        foreground::set_by_user(0, 0);
        let during = (how == "during").then(|| start(&first, "OTW_Chain_Ask_Second"));
        match how {
            "handed on" => {
                assert!(foreground::shell_window_gone());
                call(&prompt.host.0, "PeekMessageA", &[0x7000, 0, 0, 0, 0]);
            }
            "picked" => foreground::set_by_user(host, prompt.host.1),
            _ => foreground::given_back(host, prompt.host.1),
        }
        assert_eq!(front(), prompt.host.1, "{how}: the console again");
        if how == "typed" {
            press(&prompt.host.0);
        }
        match how {
            "given back" | "during" => {
                let (second, window) = during.unwrap_or_else(|| start(&first, "OTW_Chain_Ask_Second"));
                end_process(&first);
                show(&second, window);
                assert_eq!(front(), window, "{how}");
                prompt.end(&[&second]);
            }
            _ => {
                show(&first, own);
                let kept = how == "itself";
                assert_eq!(front(), if kept { own } else { prompt.host.1 }, "{how}");
                prompt.end(&[&first]);
            }
        }
    }
}

/// The processes a process descends from, the nearest first; a loop of
/// parents ends the walk.
#[test]
fn ancestors_are_the_parents_up_the_chain() {
    let top = another_process();
    let (middle, _) = start(&top, "OTW_Chain_Anc_M");
    let (last, _) = start(&middle, "OTW_Chain_Anc_L");
    let found = kobj::with(|k| foreground::ancestors(k, pid(&last)));
    assert_eq!(found[..2], [pid(&middle), pid(&top)]);
    kobj::with(|k| k.processes.get_mut(&pid(&top)).unwrap().parent = pid(&last));
    assert_eq!(kobj::with(|k| foreground::ancestors(k, pid(&last))), [pid(&middle), pid(&top), pid(&last)]);
    for ctx in [&last, &middle, &top] {
        end_process(ctx);
    }
}

/// LibreOffice's first start: its launcher, which shows nothing, starts
/// it, it shows a window, ends and is started again by the launcher. The
/// second one was started since the user's last key too, so its window
/// takes the foreground; OTW left it behind the program used before,
/// which got the user's keys. A key in between ends it (a process started
/// before that key: `w-grandchild-key-after`).
#[test]
fn a_launcher_starting_its_program_again_brings_it_up_in_front() {
    for key in [false, true] {
        let (x, x_window) = in_use(&format!("OTW_Again_X{key}"));
        // Started from OTW's launcher.
        foreground::set_by_user(0, 0);
        let launcher = another_process();
        let (first, window) = start(&launcher, "OTW_Again_First");
        show(&first, window);
        assert_eq!(front(), window);
        call(&first, "ShowWindow", &[window, 0]);
        end_process(&first);
        assert!(kobj::with(|k| k.take_foreground(pid(&x), x_window)), "the one before has it");
        let (second, window) = start(&launcher, "OTW_Again_Second");
        if key {
            press(&x);
        }
        show(&second, window);
        assert_eq!(front(), if key { x_window } else { window }, "key {key}");
        for ctx in [&second, &launcher, &x] {
            end_process(ctx);
        }
    }
}
