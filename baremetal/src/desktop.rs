//! The desktop: OTW's own shell (`otw_vm::shell`), the same code as on
//! Linux, drawn on the framebuffer and driven by the PS/2 or USB keyboard
//! and mouse.

use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::sync::atomic::{AtomicPtr, Ordering};

use otw_vm::shell::volume::Volume;
use otw_vm::shell::{Button, Key, Layer, Mods, PointerOutcome, Shell, Task};
use otw_vm::win32::cursor::{Pointer, Shape};
use otw_vm::win32::gfx::{Rect, Region, Surface};
use otw_vm::win32::user::{shown_rects, WHEEL_DELTA, WS_CHILD};
// (At a point of the screen: a DPI-unaware program's windows are mapped, #1771.)
use otw_vm::win32::virtualized::top_level_at;
use otw_vm::win32::llhook::{self, Info};
use otw_vm::win32::{KeyOrigin, RawInput, SharedState};

use crate::io::{self, Input};
use crate::{apic, log, System};

pub mod bridge;
mod ending;
mod frames;
mod kept;
mod stacking;
mod tray;

/// What the frames cost, for the About page (#1770).
static FRAMES: otw_vm::platform::sync::Mutex<frames::Counters> = otw_vm::platform::sync::Mutex::new(frames::Counters::new());

/// How the framebuffer is mapped, as the page tables and IA32_PAT say now.
#[cfg(target_arch = "x86_64")]
fn framebuffer_mapping(address: u64) -> String {
    match crate::paging::kernel_entry(address) {
        Some((entry, large)) => frames::x86_mapping(crate::arch::read_msr(0x277), entry, large),
        None => String::from("not mapped"),
    }
}

#[cfg(target_arch = "aarch64")]
fn framebuffer_mapping(_address: u64) -> String {
    String::from("normal non-cacheable (MAIR index 1, write-combining)")
}

/// Settings' About page's "Display" row: the screen's mode, its
/// framebuffer's mapping, the last second's frames by phase.
fn display_summary() -> String {
    let (size, framebuffer) = {
        let shown = SHOWN.lock().unwrap();
        ((shown.width, shown.height), shown.framebuffer)
    };
    let mapping = framebuffer_mapping(framebuffer as u64);
    let now = apic::now_us();
    let (second, busiest) = {
        let mut counters = FRAMES.lock().unwrap();
        (counters.last_second(now), counters.busiest(now))
    };
    frames::describe(size, &mapping, &second, busiest)
}

struct Input8042 {
    pointer: (i32, i32),
    buttons: u8,
    /// The PS/2 mouse's bytes, put together.
    mouse: crate::ps2mouse::Packets,
    /// Modifiers and lock keys held (`keymap`).
    keyboard: crate::keymap::Keyboard,
    /// The logo key: Start alone, the shell's shortcuts with a key.
    logo: crate::keymap::LogoKey,
    /// Alt+Tab: which keys are the switcher's (#841).
    alt_tab: crate::keymap::AltTab,
    extended: bool,
    /// The right Alt went down as AltGr: programs got a Ctrl with it,
    /// which goes up with it (#505).
    altgr_ctrl: bool,
    /// The scan code and extended flag of the key a program typed
    /// (SendInput) while the desktop carries it out (`injected_key`).
    given: Given,
    /// Ctrl+Alt+Del, by the keys as pressed: no hook takes it (#814).
    secure: crate::keymap::SecureAttention,
    /// Sticky keys' latched and locked modifiers (#553).
    sticky: crate::keymap::Sticky,
    /// The buttons as the mice's last report had them: a report's
    /// buttons that differ went down or up. (`buttons` follows the
    /// events carried out: one a hook refused never happened, #814.)
    reported_buttons: u8,
    /// Where a tablet's last report put the pointer: its next one moves
    /// it only to another point (while input is held the pointer itself
    /// is behind, #832).
    reported_at: Option<(i32, i32)>,
}

/// A program on the desktop: its windows, and where its input goes.
type Program = Rc<RefCell<SharedState>>;

/// A running program, as the desktop sees it: its Win32 state (reached
/// only under its subsystem lock) and name.
struct Running {
    id: u64,
    shared: *const RefCell<SharedState>,
    lock: alloc::sync::Arc<otw_vm::kernel::lock::BigLock>,
    name: String,
    /// Started by OTW itself in the background (the updater): it takes
    /// neither the keyboard nor a place on the taskbar.
    background: bool,
    /// What the desktop reads of it without its lock: whether it drew
    /// anything new, the pointer it asks for (#270).
    shown: alloc::sync::Arc<otw_vm::win32::published::Shown>,
    /// Its process id and user, which never change: what log off, the
    /// foreground and the session's ending need of it, without its lock.
    pid: u32,
    user: otw_vm::win32::security::Sid,
    /// Whether it lets the desktop have its lock: the desktop never waits
    /// for it without limit (#563).
    answering: otw_vm::win32::published::Answering,
    /// What the desktop could not give it while its lock was busy.
    owed: otw_vm::win32::published::Owed,
}

struct RunningList(Vec<Running>);
// Each program's state is touched only under its own lock.
unsafe impl Send for RunningList {}

/// The programs on the desktop, the front one last. A program adds and
/// removes itself while not holding its lock; the desktop takes this list,
/// then a program's lock (never the other way round).
static RUNNING: otw_vm::platform::sync::Mutex<RunningList> = otw_vm::platform::sync::Mutex::new(RunningList(Vec::new()));
static NEXT_RUNNING: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(1);
/// How many programs the shell asked to start (a dialog that started one
/// gives the foreground to it, not back, #654).
static LAUNCHES: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
/// The names of programs OTW runs in the background.
static BACKGROUND: otw_vm::platform::sync::Mutex<Vec<String>> = otw_vm::platform::sync::Mutex::new(Vec::new());
/// Whether the updater OTW started still runs.
static UPDATER_RUNNING: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Messages to show (title, text): how programs ended.
static NOTICES: otw_vm::platform::sync::Mutex<Vec<(String, String)>> = otw_vm::platform::sync::Mutex::new(Vec::new());

/// What waits while the low-level hooks are asked about it (#803,
/// #814), in order.
#[derive(Clone, Copy, Debug)]
enum HeldEvent {
    /// Input for a program (by the desktop's id; None: as
    /// `route_to_program` finds it): the shell's pastes, what SendInput
    /// typed without a key (KEYEVENTF_UNICODE).
    Program(Option<u64>, RawInput),
    /// A key from the keyboard (its scan code byte), before the desktop
    /// decided anything about it: the shell's shortcuts and the Win key
    /// go past the hooks too, as on Windows. `injected`: one a program
    /// typed (SendInput, keybd_event), carried out as the keyboard's
    /// (#831), with the scan code and KEYEVENTF_EXTENDEDKEY it gave
    /// (`RawInput::Key`'s `given`, #848).
    Key { code: u8, extended: bool, injected: Option<Given> },
    /// The mouse's, one event each (`llhook::report_events`), before
    /// the shell or a program has it: taskbar clicks too. A relative
    /// move with how far it goes: from where the pointer is when its
    /// turn comes (`llhook::place`, #832).
    Mouse(RawInput, Option<(i32, i32)>),
}

/// The scan code and extended flag a program typed a key with.
type Given = Option<(u8, bool)>;

static HELD: otw_vm::platform::sync::Mutex<llhook::Held<HeldEvent>> = otw_vm::platform::sync::Mutex::new(llhook::Held::new());

/// Whether `HELD` has input (a look without its lock).
static HOLDING: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

fn trace_hooks() -> bool {
    otw_vm::platform::env::var("OTW_TRACE_HOOKS").is_ok()
}

/// Why the desktop took a program's lock (counted for OTW_PROFILE's
/// reports: `[desktop looks]`).
#[derive(Clone, Copy)]
enum Look {
    /// Drawing its windows into a frame (and, in the same hold, what the
    /// taskbar and the pointer need of it until the next frame, #270).
    Compose,
    /// Input for it (or a click on its taskbar button).
    Input,
    /// The rest: the screen's mode, the foreground, the session ending.
    Other,
}

static LOOKS: [core::sync::atomic::AtomicU64; 3] = [const { core::sync::atomic::AtomicU64::new(0) }; 3];

/// A top-level window as the desktop took it with its program's lock, to
/// compose without it (#277).
#[derive(Clone)]
struct Shot {
    program: u64,
    hwnd: u32,
    x: i32,
    y: i32,
    /// Where it shows on the screen.
    place: Vec<Rect>,
    shot: otw_vm::win32::gdi::WindowShot,
    /// What washing it out needs of it.
    ghost: otw_vm::shell::taskmgr::Ghost,
    /// It does not respond (washed out).
    hung: bool,
    /// Stretched by this DPI (a DPI-unaware program's, #1771).
    stretch: Option<u32>,
    /// Its band of the desktop's Z order (`zorder::band`, bottom first).
    band: u8,
}

/// What the last frame took of a program under its lock: its windows, its
/// taskbar buttons, what the pointer is over. While its lock is busy the
/// desktop draws (and points at) this, washed out once the program does
/// not respond, as Windows' window manager shows a hung program's windows
/// as they last were (#563).
struct Kept {
    view: otw_vm::win32::published::View,
    tasks: Vec<Task>,
    shots: Vec<Shot>,
    /// What it drew on the screen DC (#955).
    ink: otw_vm::win32::gdi::screen::ScreenInk,
    /// Its top-level windows' threads: (window, thread), which decide
    /// whether each answers while the lock is busy (`kept.rs`, #2026).
    threads: Vec<(u32, u32)>,
}

/// How long a look at a program waits for its lock at most, as its
/// answering so far says (`published::Answering`).
fn look_limit(r: &Running, why: Look) -> core::time::Duration {
    core::time::Duration::from_micros(r.answering.wait_us(matches!(why, Look::Compose), otw_vm::win32::procs::now()))
}

/// A look at program `r` had its lock (`got`) or found it busy: note it,
/// and say when one hold has kept it for 5 s (and when it is given up),
/// which its heartbeat hears of (#2026).
fn note_look(r: &Running, got: bool) {
    use otw_vm::win32::published::Turn;
    match r.answering.note(got, r.lock.holds_begun(), otw_vm::win32::procs::now(), || otw_vm::win32::procs::heartbeat_of(r.pid)) {
        Turn::Same => {}
        Turn::Busy => {
            if otw_vm::platform::env::var("OTW_TRACE_INPUT").is_ok() {
                log!("OTW kernel: {} (process {:#x}) is busy: the desktop draws it as it last was", r.name, r.pid);
            }
        }
        Turn::Unanswered => {
            log!("OTW kernel: {} (process {:#x}) has kept its lock from the desktop for 5 s in one hold: its threads not waiting for messages do not respond (its lock is {})", r.name, r.pid, r.lock.holder_said());
            // Which call of which thread keeps it (#1698).
            if let Some(holder) = r.lock.holder() {
                log!("{}", crate::runner::describe_task(holder.as_u64()));
            }
        }
        Turn::Answered => {
            log!("OTW kernel: {} (process {:#x}) gives its lock up again: it responds", r.name, r.pid);
        }
    }
}

/// Take a program's lock to look at its Win32 state (ahead of its own
/// threads), waiting for it a while at most (#563: a program that kept
/// its lock froze the whole desktop); None if the lock stayed busy, or
/// the program was given up (a block its call needed could not be had,
/// #349: its state is no one's to look at, and it leaves the list). The
/// borrow goes back before the lock, however the result is used (#387: a
/// borrow that outlived the lock met the program's next call).
fn look_state(r: &Running, why: Look) -> Option<otw_vm::kernel::lock::Looked<'_, SharedState>> {
    LOOKS[why as usize].fetch_add(1, Ordering::Relaxed);
    // SAFETY: the program leaves the list (which the caller holds) before
    // its state goes.
    match otw_vm::kernel::lock::Hold::look_at_within(&r.lock, unsafe { &*r.shared }, look_limit(r, why)) {
        otw_vm::kernel::lock::Seen::Got(state) => {
            note_look(r, true);
            Some(state)
        }
        otw_vm::kernel::lock::Seen::Busy => {
            note_look(r, false);
            None
        }
        otw_vm::kernel::lock::Seen::Gone => None,
    }
}

/// As [`look_state`], to change it.
fn look_state_mut(r: &Running, why: Look) -> Option<otw_vm::kernel::lock::LookedMut<'_, SharedState>> {
    LOOKS[why as usize].fetch_add(1, Ordering::Relaxed);
    // SAFETY: as in `look_state`.
    match otw_vm::kernel::lock::Hold::look_at_mut_within(&r.lock, unsafe { &*r.shared }, look_limit(r, why)) {
        otw_vm::kernel::lock::Seen::Got(state) => {
            note_look(r, true);
            Some(state)
        }
        otw_vm::kernel::lock::Seen::Busy => {
            note_look(r, false);
            None
        }
        otw_vm::kernel::lock::Seen::Gone => None,
    }
}

/// Give programs what the desktop owes them from looks that could not
/// have their locks (#563): the screen's new size, their windows made
/// inactive, the input meant for them, in order. (`screen`: the
/// screen's size now.)
fn settle_owed(screen: (i32, i32)) {
    let running = RUNNING.lock().unwrap();
    for r in running.0.iter().filter(|r| r.owed.any()) {
        let Some(mut shared) = look_state_mut(r, Look::Other) else { continue };
        if r.owed.screen.swap(false, Ordering::AcqRel) {
            otw_vm::win32::user::screen_changed(&mut shared.gui, screen.0, screen.1);
        }
        let deactivated = r.owed.deactivate.swap(false, Ordering::AcqRel) && shared.gui.active_hwnd != 0;
        if deactivated {
            shared.gui.pending_deactivate = true;
        }
        let input = r.owed.take_input();
        let mut any = !input.is_empty() || deactivated;
        for event in input {
            otw_vm::win32::virtualized::push_input(&mut shared.gui, event);
        }
        if r.owed.left.swap(false, Ordering::AcqRel) {
            any |= otw_vm::win32::user::pointer_left_program(&mut shared.gui);
        }
        drop(shared);
        if any {
            otw_vm::win32::kobj::wake(r.pid, otw_vm::win32::kobj::KEY_MESSAGES);
        }
    }
}

/// The desktop's state, shared by its own loop and by programs' waits
/// (which keep the desktop going while a program waits for input).
pub struct Desktop {
    shell: Shell,
    input: Input8042,
    frame: Surface,
    /// The desktop under the programs' windows, painted when the shell
    /// changes (painting it takes tens of milliseconds) and copied into
    /// each frame.
    background: Surface,
    background_stale: bool,
    /// The programs' window surfaces as the desktop last copied them: a
    /// frame is composed from these, without the programs' locks; a
    /// surface is copied again (with its program's lock) only once it
    /// changed (#277).
    copies: otw_vm::win32::gdi::SurfaceCopies,
    /// DPI-unaware programs' windows, stretched to the screen's scale (#1771).
    stretched: otw_vm::win32::gdi::stretched::StretchedWindows,
    /// The taskbar's buttons as the last frame showed them (a click picks
    /// one of these).
    tasks: Vec<Task>,
    /// The programs as the last frame showed them, back to front: which
    /// one the pointer is over, and the pointer it asks for (#270).
    views: Vec<otw_vm::win32::published::View>,
    screen: ScreenCopy,
    stats: FrameStats,
    dirty: bool,
    width: i32,
    height: i32,
    /// Programs were running at the last step.
    had_programs: bool,
    /// The shell (desktop, folder window or a dialog) was in use at the
    /// last step, and the program it goes back to after a dialog (#654).
    activation: otw_vm::shell::activation::Activation,
    last_frame: u64,
    /// When the pointer last moved (frames at the display's rate after it,
    /// #1770).
    pointer_moved_at: u64,
    /// When a program's caret shown in the last frame next blinks
    /// (`otw_vm::win32::caret::now_us`'s clock, #630): a frame is due then.
    caret_due: Option<u64>,
    /// The caret of the shell's text box with the keyboard as the last
    /// frame showed it: it blinks by itself, only its rectangle redrawn
    /// (#647).
    shell_caret: Option<otw_vm::shell::ShellCaret>,
    /// The display adapter's changes the desktop has followed.
    mode_generation: u64,
    /// The foreground changes the desktop has followed.
    foreground_generation: u64,
    /// A button press went to a program: until every button is up, the
    /// pointer is that program's (resizing its window, dragging).
    program_pressed: bool,
    /// The program (the desktop's id) the pointer was last over: it hears
    /// when the pointer leaves it for the shell or another program
    /// (WM_MOUSELEAVE, #699).
    pointer_program: core::cell::Cell<Option<u64>>,
    /// When the last step began (OTW_PROFILE).
    last_step: u64,
    /// The event the desktop carries out now went past the low-level
    /// hooks already (#814): the input it makes for programs goes to them
    /// at once.
    hooks_asked: core::cell::Cell<bool>,
    /// When a key went to a program that no frame has shown since
    /// (OTW_PROFILE).
    key_at: Option<u64>,
    /// The session ending (shut down, restart): its programs asked first.
    ending: Option<ending::Flow>,
    /// A shutdown a program asked for, waiting out its delay.
    delayed: Option<ending::Delayed>,
    /// The programs' notification-area icons (`tray`).
    tray: otw_vm::shell::tray_bridge::Bridge,
    /// Someone was at the desktop at the last step (programs were told
    /// `TaskbarCreated` then).
    taskbar_announced: bool,
    /// What the last frame took of each program (by `Running::id`): drawn
    /// again while its lock is busy (#563).
    kept: alloc::collections::BTreeMap<u64, Kept>,
    /// The programs' windows the last frame showed, the front one first,
    /// and the one in use: what a screenshot can pick (#504).
    targets: Vec<otw_vm::shell::capture::Target>,
    active_target: Option<usize>,
}

static DESKTOP: AtomicPtr<Desktop> = AtomicPtr::new(core::ptr::null_mut());
/// How long the desktop is on the screen before a kernel on trial counts
/// as working.
const DESKTOP_UP_US: u64 = 10_000_000;

pub fn run(system: &System) -> ! {
    let info = &system.info;
    // The screen as it is now: the kernel may have changed the firmware's
    // mode already (the one kept for this start, vga::init).
    let screen = crate::vga::screen().unwrap_or(crate::vga::Screen::of(info));
    let (width, height) = (screen.width, screen.height);
    let started = apic::now_us();
    // Console programs get console windows on the desktop; drive C: has
    // the programs OTW carries out itself (the command prompt).
    otw_vm::win32::console::enable_windows();
    // SendInput's events come here, routed as the hardware's (#803).
    llhook::set_desktop();
    otw_vm::win32::crt::prepare_drive();
    let mut shell = Shell::new(Some(Volume::drive_c()), Vec::new());
    // Alt+Tab's switcher shows the windows as the desktop draws them.
    shell.set_switcher_pictured(true);
    // Updates of OTW's parts.
    shell.set_update_host(Box::new(UpdateHost));
    // Is there internet? Checked after each change of network (#497).
    shell.enable_network_check();
    // Scheduled tasks run in the desktop's session (#73).
    shell.enable_tasks();
    shell.set_screen(width as i32, height as i32);
    // Someone logs on first (or makes the first account).
    shell.enable_accounts(Box::new(otw_vm::shell::DriveAccounts));
    // What a logon starts: the Startup folders, the Run keys (#547).
    shell.enable_startup();
    // What the computer has, for Settings' About page.
    let disks = system.disks.clone();
    shell.set_facts(Box::new(move || facts(&disks)));
    // The test bridge's icon, while it is on (#1787).
    shell.set_test_bridge(crate::bridge::on());
    // Programs' system prompts (the firewall's questions) are shown here.
    otw_vm::win32::prompt::attach_host();
    // The time zones for programs, and the clock set from a time server
    // now and every hour (when that is on).
    otw_vm::win32::clock::start();
    // The network as Settings left it (addresses, name servers, the
    // computer's name, the hosts file).
    otw_vm::win32::netcfg::start();
    // The services set to start automatically, before anyone logs on
    // (#143).
    start_services();
    start_boot_program();
    crate::report::start();
    crate::bridge::start(info.boot_unix_time);
    // Processes that end but keep their lock in a call for good are given
    // up (#572).
    crate::runner::start_watch();
    crate::sched::spawn(|| loop {
        let uptime = apic::now_us() / 1_000_000;
        otw_vm::win32::clock::sntp::step(uptime);
        if uptime % 10 == 0 {
            otw_vm::win32::netcfg::record_leases();
        }
        crate::sched::sleep_us(1_000_000);
    });
    log!("OTW kernel: shell ready in {} ms ({} ms since start)", (apic::now_us() - started) / 1000, crate::ms_since_start());
    for note in &system.notes {
        log!("OTW kernel: {note}");
    }
    let desktop = Box::leak(Box::new(Desktop {
        shell,
        input: Input8042 {
            pointer: (width as i32 / 2, height as i32 / 2),
            buttons: 0,
            mouse: crate::ps2mouse::Packets::new(io::ps2_mouse_id()),
            keyboard: crate::keymap::Keyboard::default(),
            logo: crate::keymap::LogoKey::default(),
            alt_tab: crate::keymap::AltTab::default(),
            altgr_ctrl: false,
            given: None,
            extended: false,
            secure: crate::keymap::SecureAttention::default(),
            sticky: crate::keymap::Sticky::default(),
            reported_buttons: 0,
            reported_at: None,
        },
        frame: Surface::new(width as i32, height as i32, 24),
        background: Surface::new(width as i32, height as i32, 24),
        background_stale: true,
        copies: otw_vm::win32::gdi::SurfaceCopies::default(),
        stretched: Default::default(),
        tasks: Vec::new(),
        views: Vec::new(),
        screen: ScreenCopy::new(&screen),
        stats: FrameStats::default(),
        dirty: true,
        width: width as i32,
        height: height as i32,
        had_programs: false,
        activation: Default::default(),
        last_frame: 0,
        pointer_moved_at: 0,
        caret_due: None,
        shell_caret: None,
        mode_generation: otw_vm::win32::adapter::generation(),
        foreground_generation: 0,
        program_pressed: false,
        pointer_program: core::cell::Cell::new(None),
        last_step: 0,
        hooks_asked: core::cell::Cell::new(false),
        key_at: None,
        ending: None,
        delayed: None,
        tray: Default::default(),
        taskbar_announced: false,
        kept: alloc::collections::BTreeMap::new(),
        targets: Vec::new(),
        active_target: None,
    }));
    DESKTOP.store(desktop, Ordering::SeqCst);
    // When the desktop has been on the screen a while, a kernel on trial
    // (an update) has shown it works.
    let mut first_frame: Option<u64> = None;
    loop {
        let desktop = unsafe { &mut *DESKTOP.load(Ordering::SeqCst) };
        desktop.step(true);
        if desktop.stats.frames > 0 {
            let at = *first_frame.get_or_insert_with(apic::now_us);
            if apic::now_us() - at > DESKTOP_UP_US {
                crate::update::desktop_up();
            }
        }
        desktop.bridge_step();
        if let Some(request) = desktop.shell.take_launch() {
            launch_with(&request.path, &request.name, &request.arguments, request.token, request.start);
        }
        // A window the launcher switched to comes to the front.
        if let Some((pid, hwnd)) = desktop.shell.take_switch() {
            desktop.switch_to(pid, hwnd);
            desktop.dirty = true;
        }
        // A keyboard layout picked in the notification area, or at log-on
        // (#505); and the indicator shows what the keys type now (the
        // program with the keyboard may have its own).
        desktop.apply_layout_switch();
        let layout = desktop.typing_layout();
        if desktop.shell.set_layout_shown(layout) {
            desktop.dirty = true;
        }
        // An item picked from clipboard history: Ctrl+V for the program
        // that has the keyboard (#503).
        if desktop.shell.take_paste() {
            desktop.paste_into_program();
        }
        if let Some(user) = desktop.shell.take_session_end() {
            end_session(&user);
        }
        // Shutting down and restarting: programs are asked first.
        desktop.power_step();
    }
}

/// Start services.exe (built in, `otw_vm::win32::services::boot`) as
/// LocalSystem, outside any session, when a service is set to start
/// automatically: it starts them in dependency order and logs what fails.
fn start_services() {
    use otw_vm::win32::services;
    let automatic = services::boot::services().iter().filter(|s| s.start == services::SERVICE_AUTO_START).count();
    if automatic == 0 {
        log!("OTW kernel: no service starts automatically");
        return;
    }
    log!("OTW kernel: services.exe starts {automatic} automatic services");
    crate::sched::spawn(|| {
        let ended = crate::process::run(services::boot::PROGRAM, services::boot::COMMAND_LINE, Some(services::local_system()));
        match ended {
            crate::process::Ended::Exited(code) | crate::process::Ended::Terminated(code) | crate::process::Ended::Crashed(code) => {
                log!("OTW kernel: services.exe is done ({code})")
            }
            crate::process::Ended::Failed(why) => log!("OTW kernel: services.exe failed: {why}"),
            crate::process::Ended::Missing(missing) => log!("OTW kernel: services.exe cannot run: {missing}"),
        }
    });
}

/// OTW_BOOT_RUN (the kernel's configuration, OTW_KERNEL_ENV at its
/// build: "OTW_BOOT_RUN=C:\\HELLO.EXE;C:\\OTHER.EXE"): programs started
/// one after another as the desktop comes up, before anyone logs on, and
/// how each ended in the log. For trying programs on a machine or a VM
/// without a hand on it (#1323).
fn start_boot_program() {
    let Ok(list) = otw_vm::platform::env::var("OTW_BOOT_RUN") else { return };
    log!("OTW kernel: OTW_BOOT_RUN starts {list}");
    crate::sched::spawn(move || for line in list.split(';').filter(|p| !p.is_empty()) {
        // "C:\\SETUP.EXE /S": the program, then its arguments.
        let end = line.to_ascii_lowercase().find(".exe").map_or(line.len(), |at| at + 4);
        let path = &line[..end];
        let name = String::from(path.rsplit('\\').next().unwrap_or(path));
        match crate::process::run(path, &format!("{name}{}", &line[end..]), None) {
            crate::process::Ended::Exited(code) => log!("OTW kernel: OTW_BOOT_RUN: {name} exited with {code:#x}"),
            crate::process::Ended::Terminated(code) | crate::process::Ended::Crashed(code) => {
                log!("OTW kernel: OTW_BOOT_RUN: {name} was ended ({code:#x})")
            }
            crate::process::Ended::Failed(why) => log!("OTW kernel: OTW_BOOT_RUN: {name} failed: {why}"),
            crate::process::Ended::Missing(missing) => log!("OTW kernel: OTW_BOOT_RUN: {name} cannot run: {missing}"),
        }
    });
}

/// The processor, memory, disks and network, as Settings' About page
/// shows them.
fn facts(disks: &[String]) -> Vec<(String, String)> {
    let mut brand = Vec::new();
    for leaf in 0x8000_0002u32..=0x8000_0004 {
        for word in crate::arch::cpuid(leaf, 0) {
            brand.extend_from_slice(&word.to_le_bytes());
        }
    }
    let brand = String::from_utf8_lossy(&brand).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
    let cpus = apic::cpu_count();
    let processor = if brand.is_empty() { format!("{cpus} processors") } else { format!("{brand} ({cpus} processors)") };
    let (total, free) = crate::memory();
    let size = |b: usize| otw_vm::shell::about::size_text(b as u64);
    let mut rows = vec![
        (String::from("Processor"), processor),
        (String::from("Memory"), format!("{} ({} free)", size(total), size(free))),
        (String::from("Disks"), if disks.is_empty() { String::from("none") } else { disks.join("\n") }),
        (String::from("Network"), crate::net::summary().unwrap_or_else(|| String::from("no network card this kernel drives"))),
        (String::from("Display"), display_summary()),
        (String::from("Disk activity"), crate::disk_stats::describe(&crate::disk_stats::all())),
    ];
    rows.push((String::from("Kernel"), String::from("OTW's own, on bare metal (UEFI)")));
    rows.extend(crate::bridge::about().map(|line| (String::from("Test bridge"), line)));
    rows
}

/// Start a program the shell asked for, as a task of its own (the desktop
/// goes on; several programs run side by side).
/// `token`: who it runs as, when not the logged-on user unelevated (an
/// elevated program). `arguments` come after its name (a document it
/// opens); `start`, what its STARTUPINFO says (a shortcut's, #1845).
pub fn launch_with(path: &str, name: &str, arguments: &str, token: Option<otw_vm::win32::security::Token>, start: otw_vm::shell::launch::StartInfo) {
    // The shell names paths from drive C:'s root (`\D:\...` on another
    // drive).
    let path = match path.strip_prefix('\\') {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => String::from(rest),
        Some(_) => format!("C:{path}"),
        None => String::from(path),
    };
    let command_line = otw_vm::shell::launch::command_line(name, arguments);
    let name = String::from(name);
    log!("OTW kernel: asked to run {path}");
    // A program made for another processor (an ARM64 one on x64, #1315):
    // the shell says so, naming it, instead of starting it to fail.
    if let Some((machine, cpu)) = otw_vm::win32::spawn::other_machine_at(path.as_bytes()) {
        log!("OTW kernel: {}", otw_vm::win32::spawn::other_machine_error(path.as_bytes(), machine, cpu));
        NOTICES.lock().unwrap().push(otw_vm::win32::spawn::other_machine_notice(&name, machine, cpu));
        return;
    }
    LAUNCHES.fetch_add(1, Ordering::AcqRel);
    // The user asked the shell for it: the shell has the foreground, and
    // the program it starts may take it (as Explorer's do).
    otw_vm::win32::foreground::set_by_user(0, 0);
    if let Some(token) = &token {
        log!("OTW kernel: {path} runs elevated as {}", token.user.name);
    }
    crate::sched::spawn(move || {
        let ended = crate::process::run_started(&path, &command_line, token, start);
        let notice = match ended {
            // Ended on purpose: nothing to tell.
            crate::process::Ended::Terminated(code) => {
                log!("OTW kernel: {name} was ended ({code})");
                None
            }
            crate::process::Ended::Exited(code) => {
                log!("OTW kernel: {name} exited with {code}");
                // (Not when the user cancelled an installer, say.)
                otw_vm::win32::msi::exit_is_failure(code).then(|| (name.clone(), format!("{name} exited with code {code}.")))
            }
            // Shown already ("has stopped working").
            crate::process::Ended::Crashed(code) => {
                log!("OTW kernel: {name} stopped working ({code:#x})");
                None
            }
            crate::process::Ended::Failed(why) => {
                log!("OTW kernel: {name} failed: {why}");
                Some((String::from("Program Error"), format!("{name}: {why}")))
            }
            // Shown already (as Windows shows it).
            crate::process::Ended::Missing(_) => None,
        };
        if let Some(notice) = notice {
            NOTICES.lock().unwrap().push(notice);
        }
    });
}

/// The report of the kernel's last stop, found at this start (#28): to
/// copy to C:\OTW\CRASH.TXT and offer once the desktop is up.
static CRASH_REPORT: otw_vm::platform::sync::Mutex<Option<String>> = otw_vm::platform::sync::Mutex::new(None);

/// The kernel stopped the last time it ran: its report is offered on the
/// desktop.
pub fn crash_report_found(text: &str) {
    *CRASH_REPORT.lock().unwrap() = Some(String::from(text));
}

/// A program stopped working (an exception nobody handled, #28): the
/// dialog Windows Error Reporting shows, with its one answer, to close it.
static CRASHED: otw_vm::platform::sync::Mutex<Vec<(String, String)>> = otw_vm::platform::sync::Mutex::new(Vec::new());

pub fn program_crashed(title: String, text: String) {
    CRASHED.lock().unwrap().push((title, text));
}

/// Show a message on the desktop (title, text): a system message about a
/// program, such as a DLL it needs that is missing.
pub fn notify(title: String, text: String) {
    NOTICES.lock().unwrap().push((title, text));
}

/// What the shell's updates need from the kernel: the updater run in the
/// background, the EFI system partition, the programs running.
struct UpdateHost;

impl otw_vm::shell::updates::Host for UpdateHost {
    fn start_download(&self, program: &str, arguments: &str) -> Result<(), String> {
        if UPDATER_RUNNING.swap(true, Ordering::SeqCst) {
            return Err(String::from("The updater is running already."));
        }
        let name = String::from(program.rsplit('\\').next().unwrap_or(program));
        {
            let mut background = BACKGROUND.lock().unwrap();
            if !background.iter().any(|b| b.eq_ignore_ascii_case(&name)) {
                background.push(name.clone());
            }
        }
        let path = String::from(program);
        let command_line = format!("{name} {arguments}");
        log!("OTW kernel: updates: running {command_line}");
        crate::sched::spawn(move || {
            // (Not as the logged-on user: #1698.)
            match crate::process::run(&path, &command_line, Some(otw_vm::shell::updates::helper_token())) {
                crate::process::Ended::Exited(code) | crate::process::Ended::Terminated(code) | crate::process::Ended::Crashed(code) => {
                    log!("OTW kernel: updates: {name} exited with {code}")
                }
                crate::process::Ended::Failed(why) => log!("OTW kernel: updates: {name} failed: {why}"),
                crate::process::Ended::Missing(missing) => log!("OTW kernel: updates: {name} cannot run: {missing}"),
            }
            UPDATER_RUNNING.store(false, Ordering::SeqCst);
        });
        Ok(())
    }

    fn downloading(&self) -> bool {
        UPDATER_RUNNING.load(Ordering::SeqCst)
    }

    fn esp(&self) -> Option<otw_vm::fat32::Fat32FileSystem> {
        crate::vga::esp()
    }

    fn running(&self) -> Vec<String> {
        RUNNING.lock().unwrap().0.iter().map(|r| r.name.clone()).collect()
    }
}

/// A user logged off: their programs end (as Windows ends them at log
/// off, without asking), every process whose token is theirs.
fn end_session(user: &otw_vm::win32::security::Token) {
    // (By what the desktop knows of each without its lock: one that
    // keeps its lock is ended too, #563.)
    let ended: Vec<(u32, String)> = RUNNING.lock().unwrap().0.iter().filter(|r| r.user == user.user.sid).map(|r| (r.pid, r.name.clone())).collect();
    otw_vm::win32::kobj::with(|k| {
        for (pid, _) in &ended {
            if let Some(process) = k.processes.get_mut(pid) {
                process.terminated = true;
            }
            k.end(*pid, 0);
        }
    });
    otw_vm::win32::kobj::notify();
    for (pid, name) in &ended {
        log!("OTW kernel: {} logged off: ending {name} (process {pid:#x})", user.user.name);
    }
}

/// A program starts (call without holding its lock): it is shown on the
/// desktop and gets the input. Returns its place for `program_ended`.
pub fn program_started(program: &Program, lock: &alloc::sync::Arc<otw_vm::kernel::lock::BigLock>, name: &str) -> u64 {
    let desktop = DESKTOP.load(Ordering::SeqCst);
    if !desktop.is_null() {
        let desktop = unsafe { &*desktop };
        otw_vm::win32::virtualized::set_host_screen(&mut program.borrow_mut().gui, (desktop.width, desktop.height));
    }
    // What it reads from the screen DC is what the desktop shows (#919).
    program.borrow_mut().gdi.shown = Some(read_shown);
    let id = NEXT_RUNNING.fetch_add(1, Ordering::SeqCst);
    let background = BACKGROUND.lock().unwrap().iter().any(|b| b.eq_ignore_ascii_case(name));
    let (shown, pid, user) = {
        let state = program.borrow();
        (state.gui.shown.share(), state.pid, state.token.user.sid.clone())
    };
    RUNNING.lock().unwrap().0.push(Running {
        id,
        shared: Rc::as_ptr(program),
        lock: lock.clone(),
        name: String::from(name),
        background,
        shown,
        pid,
        user,
        answering: Default::default(),
        owed: Default::default(),
    });
    otw_vm::win32::zorder::raise(pid);
    id
}

/// A program ended (call without holding its lock).
pub fn program_ended(id: u64) {
    RUNNING.lock().unwrap().0.retain(|r| r.id != id);
    // Its windows go from the screen (and from what the pointer is over)
    // at the next frame.
    ENDED.store(true, Ordering::Release);
}

/// A program was given up in the middle of a call (#349): it leaves the
/// desktop (found by its lock: its state is no one's to look at), and the
/// user is told why (`why`; none for a program the user or another
/// program ended, which ends as asked: #572).
pub fn program_gone(lock: &alloc::sync::Arc<otw_vm::kernel::lock::BigLock>, name: &str, why: Option<&str>) {
    RUNNING.lock().unwrap().0.retain(|r| !alloc::sync::Arc::ptr_eq(&r.lock, lock));
    ENDED.store(true, Ordering::Release);
    if let Some(why) = why {
        NOTICES.lock().unwrap().push((String::from("Program Error"), format!("{name} was ended: {why}.")));
    }
}

/// A program ended since the desktop last looked (`programs_changed`).
static ENDED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// A program waits (for input, or to let time pass). The desktop runs on
/// its own: sleep, without the program's lock.
pub fn pump(block: bool) {
    if block {
        otw_vm::kernel::lock::unlocked(|| crate::sched::sleep_us(1000));
    }
}

impl Desktop {
    /// The screen changed mode (Settings, or a program's
    /// ChangeDisplaySettings): the desktop takes the new size, and so does
    /// every program (their windows are told, `user::screen_changed`).
    fn follow_screen(&mut self) {
        let generation = otw_vm::win32::adapter::generation();
        if generation == self.mode_generation {
            return;
        }
        self.mode_generation = generation;
        let Some(screen) = crate::vga::screen() else {
            return;
        };
        let (width, height) = (screen.width as i32, screen.height as i32);
        log!("OTW kernel: the desktop follows the screen to {width}x{height}");
        self.width = width;
        self.height = height;
        self.frame = Surface::new(width, height, 24);
        self.background = Surface::new(width, height, 24);
        self.screen = ScreenCopy::new(&screen);
        self.input.pointer = (self.input.pointer.0.clamp(0, width - 1), self.input.pointer.1.clamp(0, height - 1));
        self.shell.set_screen(width, height);
        let running = RUNNING.lock().unwrap();
        for r in &running.0 {
            // (A program keeping its lock hears of it once it gives it up.)
            match look_state_mut(r, Look::Other) {
                Some(mut shared) => otw_vm::win32::user::screen_changed(&mut shared.gui, width, height),
                None => r.owed.screen.store(true, Ordering::Release),
            }
        }
        drop(running);
        self.tray_moved();
        self.background_stale = true;
        self.dirty = true;
    }

    /// A program took the foreground (Windows' rules let it: a program the
    /// foreground one started, or allowed): it comes to the front, and the
    /// others' active windows become inactive.
    fn follow_foreground(&mut self) {
        // (The programs in the kernel's desktop Z order, #1846.)
        self.dirty |= stacking::follow_if_changed();
        let fg = otw_vm::win32::foreground::current();
        if fg.generation == self.foreground_generation {
            return;
        }
        self.foreground_generation = fg.generation;
        if fg.pid == 0 {
            return;
        }
        let mut running = RUNNING.lock().unwrap();
        let list = &mut running.0;
        if !list.iter().any(|r| r.pid == fg.pid) {
            return;
        }
        stacking::follow(list);
        for r in list.iter().filter(|r| r.pid != fg.pid) {
            deactivate(r);
        }
        self.dirty = true;
    }

    fn step(&mut self, block: bool) {
        let step_started = apic::now_us();
        if self.last_step != 0 {
            crate::latency::STEP_GAP.add(step_started - self.last_step);
        }
        self.last_step = step_started;
        self.follow_screen();
        self.follow_foreground();
        settle_owed((self.width, self.height));
        let pointer_before = self.input.pointer;
        let dirty_before = self.dirty;
        // What programs typed and clicked (SendInput), as the keyboard's
        // and the mouse's (#803, #831); then the input the hooks let go.
        for (event, info) in llhook::take_injected() {
            self.dirty |= self.injected(event, info);
        }
        self.dirty |= self.release_held();
        while let Some(byte) = io::ps2_poll().or_else(crate::usb::poll_input) {
            self.dirty |= self.handle(byte);
        }
        // (The hooks asked about what came at once.)
        self.dirty |= self.release_held();
        self.dirty |= self.shell.clock_changed();
        static LAST_REPORT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
        // The status and profile reports run on a task of their own
        // (`crate::report`); the windows' list is the desktop's to tell.
        let now_s = apic::now_us() / (crate::report::interval_s() * 1_000_000);
        if LAST_REPORT.swap(now_s, Ordering::Relaxed) != now_s {
            if crate::profile::on() {
                let [compose, input, other] = LOOKS.each_ref().map(|n| n.swap(0, Ordering::Relaxed));
                log!("OTW kernel: [desktop looks] compose {compose}, input {input}, other {other}");
            }
            if otw_vm::platform::env::var("OTW_TRACE_STATUS").is_ok_and(|v| v != "0") {
                each_program(Look::Other, |r, shared| {
                    let name = &r.name;
                    for w in shared.gui.windows.iter().filter(|w| w.style & WS_CHILD == 0) {
                        log!(
                            "OTW kernel: [window] {name} {:#x} {:?} {:?} visible {} min {} at {},{} {}x{} style {:#x} ex {:#x} owner {:#x} parent {:#x}",
                            w.hwnd, w.class, w.title, w.visible, w.minimized, w.x, w.y, w.width, w.height, w.style, w.ex_style, w.owner, w.parent
                        );
                    }
                    false
                });
            }
        }
        if let Some(report) = CRASH_REPORT.lock().unwrap().take() {
            let (title, text, path) = otw_vm::kernel::crash::offer(&report);
            let root = otw_vm::win32::crt::drive_root();
            let _ = otw_vm::platform::fs::create_dir_all(root.join("OTW"));
            match otw_vm::platform::fs::write(root.join("OTW").join("CRASH.TXT"), report.as_bytes()) {
                Ok(()) => self.shell.offer_to_open(&title, &text, path),
                Err(_) => self.shell.show_message(&title, &report),
            }
            self.dirty = true;
        }
        for (title, text) in core::mem::take(&mut *CRASHED.lock().unwrap()) {
            self.shell.show_stopped(&title, &text);
            self.dirty = true;
        }
        for (title, text) in core::mem::take(&mut *NOTICES.lock().unwrap()) {
            self.shell.show_message(&title, &text);
            self.dirty = true;
        }
        self.dirty |= self.shell.poll_prompts();
        // Night light (#551): what goes to the screen is warmed by the
        // shell's strength now (changing over a moment); the frame, the
        // screenshots made from it and programs' reads of the screen are
        // not.
        let strength = self.shell.night_strength(otw_vm::platform::time::Instant::now());
        if self.screen.night() != strength {
            let shape = self.pointer_shape();
            self.screen.set_night(strength, self.input.pointer, shape);
        }
        // Drags between the shell and the programs (#517): what programs
        // dropped on the folder window or the desktop, and the files the
        // folder window dropped on a program's window.
        for drop in otw_vm::win32::dragdrop::take_shell_drops() {
            self.dirty |= self.shell.drop_from_program(&drop);
        }
        // While the shell drags files, the program window under the
        // pointer hears of it, and its answer is the pointer (#665).
        if self.shell.dragging_files() {
            let (x, y) = self.input.pointer;
            let under = if self.over_program(x, y) { otw_vm::win32::published::window_at(&self.views, x, y) } else { None };
            self.shell.program_drag_step(&mut otw_vm::win32::dragdrop::Xmsg, under, apic::now_us());
        }
        for drop in self.shell.take_file_drops() {
            let under = otw_vm::win32::published::window_at(&self.views, drop.at.0, drop.at.1);
            drop.deliver(&mut otw_vm::win32::dragdrop::Xmsg, under);
        }
        self.dirty |= self.tray_step();
        // Compressing or extracting goes on a slice at a time.
        self.dirty |= self.shell.tick();
        // Programs OTW runs in the background take no focus.
        let running = RUNNING.lock().unwrap().0.iter().any(|r| !r.background);
        if running && !self.had_programs {
            self.shell.focus_program();
        } else if !running && self.had_programs {
            self.shell.program_exited(None);
            self.dirty = true;
        }
        self.had_programs = running;
        // When the shell takes the keyboard (its folder window, the
        // desktop, a dialog), the programs' windows are no longer the ones
        // in use: their frames show it, their carets go. When a dialog
        // over a program closes, that program's window is activated again
        // (#654).
        let fg = otw_vm::win32::foreground::current();
        // A program the shell is about to start counts as started: Run
        // closes in the same step as it asks for it (#698).
        let launches = LAUNCHES.load(Ordering::Acquire) + u64::from(self.shell.launch_pending());
        match self.activation.step(self.shell.has_focus(), self.shell.dialog_over_program(), running, (fg.pid, fg.hwnd), launches) {
            otw_vm::shell::activation::Change::None => {}
            otw_vm::shell::activation::Change::Deactivate => {
                deactivate_programs();
                self.dirty = true;
            }
            otw_vm::shell::activation::Change::GiveBack { pid, hwnd } => {
                self.give_back(pid, hwnd);
                self.dirty = true;
            }
        }
        // (The folder window minimized hands on to the top window, #1846.)
        if let Some((pid, hwnd)) = self.shell.take_handoff() {
            self.give_back(pid, hwnd);
        }
        // (Task Manager in use over a program closed: the window that had
        // the foreground before it gets it, #2058.)
        if self.shell.take_hand_on() {
            otw_vm::win32::foreground::shell_window_gone();
        }
        // What the shell changed (rather than the programs) repaints the
        // background.
        if self.dirty && !dirty_before && !self.shell.capturing() {
            self.background_stale = true;
        }
        // Programs draw into their windows at any time: with any running,
        // the screen follows when one changed what it shows (at the
        // display's rate while the user moves the pointer or holds a
        // button: a window dragged follows the pointer, #1770; else at most
        // 30 times a second; only the changed part of each row reaches it),
        // and once a second in any case.
        let now = apic::now_us();
        if self.input.pointer != pointer_before {
            self.pointer_moved_at = now;
        }
        let interactive = self.input.buttons != 0 || now.saturating_sub(self.pointer_moved_at) < frames::INTERACTIVE_AFTER_US;
        let caret_due = self.caret_due.is_some_and(|due| otw_vm::win32::caret::now_us() >= due);
        if running && frames::program_frame_due(now, self.last_frame, interactive, self.shell.secure_shown(), || programs_changed() || caret_due) {
            self.dirty = true;
        }
        let programs_drawn = self.dirty && running;
        if self.dirty {
            self.draw();
            self.last_frame = now;
            // A screenshot (#504): the screen just composed (without the
            // shell's capture parts or the pointer) goes to the shell,
            // whose overlay the next frame shows.
            if self.shell.wants_screen() {
                self.take_screen();
            }
            crate::latency::FRAME.add(apic::now_us() - now);
            if programs_drawn {
                if let Some(at) = self.key_at.take() {
                    crate::latency::KEY_TO_SCREEN.add(apic::now_us() - at);
                }
            }
        } else {
            // The pointer's shape, each step (the programs' SetCursor, read
            // without their locks, #270). Only the pointer moved (or
            // changed): put back what was under it, draw it again.
            let shape = self.pointer_shape();
            // The shell's text box caret blinks: only its rectangle is
            // drawn again, in the frame and on the screen (#647).
            let blinked = self.shell_caret.as_mut().and_then(|caret| caret.blink(&mut self.frame, otw_vm::win32::caret::now_us()));
            if let Some(rect) = blinked {
                self.screen.show_rect(&self.frame, rect, self.input.pointer, shape);
            } else if self.input.pointer != pointer_before || shape != self.screen.pointer_now {
                self.screen.move_pointer(self.input.pointer, shape);
            }
        }
        crate::latency::STEP_WORK.add(apic::now_us() - step_started);
        if block {
            // Sleep a millisecond (input interrupts; other tasks run), not
            // holding a program's subsystem lock meanwhile.
            otw_vm::kernel::lock::unlocked(|| crate::sched::sleep_us(1000));
        }
    }

    /// The taskbar button `index` (of `tasks`) was clicked: its program
    /// comes to the front, and its window is brought back and activated.
    fn activate_task(&self, index: usize) {
        let mut running = RUNNING.lock().unwrap();
        let list = &mut running.0;
        let mut seen = 0;
        for at in 0..list.len() {
            let r = &list[at];
            if !on_screen(r) {
                continue;
            }
            let Some(mut shared) = look_state_mut(r, Look::Input) else {
                // Busy (#563): its buttons as the taskbar shows them; its
                // windows, as they last were, come to the front.
                let count = self.kept.get(&r.id).map_or(0, |k| k.tasks.len());
                if index - seen < count {
                    otw_vm::win32::foreground::set_by_user(r.pid, 0);
                    stacking::follow(list);
                    return;
                }
                seen += count;
                continue;
            };
            let hwnd = otw_vm::win32::user::taskbar_windows(&shared.gui).nth(index - seen).map(|w| w.hwnd);
            match hwnd {
                Some(hwnd) => {
                    otw_vm::win32::foreground::set_by_user(shared.pid, hwnd);
                    otw_vm::win32::user::activate_from_taskbar(&mut shared.gui, hwnd);
                    drop(shared);
                    stacking::follow(list);
                    return;
                }
                None => seen += otw_vm::win32::user::taskbar_windows(&shared.gui).count(),
            }
        }
    }

    /// Bring window `hwnd` of process `pid` to the front and activate it
    /// (the launcher's "Switch to it"), as its taskbar button does.
    fn switch_to(&self, pid: u32, hwnd: u32) {
        let mut running = RUNNING.lock().unwrap();
        let list = &mut running.0;
        let Some(at) = list.iter().position(|r| r.pid == pid && on_screen(r)) else {
            return;
        };
        match look_state_mut(&list[at], Look::Input) {
            Some(mut shared) => {
                // No window named (the microphone's panel names a program,
                // #501): its first on the taskbar.
                let hwnd = if hwnd != 0 { hwnd } else { otw_vm::win32::user::taskbar_windows(&shared.gui).next().map_or(0, |w| w.hwnd) };
                otw_vm::win32::foreground::set_by_user(pid, hwnd);
                otw_vm::win32::user::activate_from_taskbar(&mut shared.gui, hwnd);
            }
            None => otw_vm::win32::foreground::set_by_user(pid, hwnd),
        }
        stacking::follow(list);
    }

    /// A dialog of the shell's over window `hwnd` of process `pid` closed:
    /// the window is activated again, unless it was minimized meanwhile
    /// (Windows never brings a minimized window back by activating it:
    /// the desktop keeps the foreground then, #698).
    fn give_back(&self, pid: u32, hwnd: u32) {
        let mut running = RUNNING.lock().unwrap();
        let list = &mut running.0;
        let Some(at) = list.iter().position(|r| r.pid == pid && on_screen(r)) else {
            return;
        };
        let again = look_state_mut(&list[at], Look::Input).is_some_and(|mut shared| otw_vm::win32::user::activate_again(&mut shared.gui, hwnd));
        if !again {
            return;
        }
        otw_vm::win32::foreground::set_by_user(pid, hwnd);
        stacking::follow(list);
    }

    /// Type Ctrl+V into the program that has the keyboard, as Windows'
    /// clipboard history does (SendInput): the item is on the clipboard
    /// already. Ctrl, then V (its WM_CHAR is ^V, 0x16), then both up.
    fn paste_into_program(&self) {
        const VK_CONTROL: u32 = 0x11;
        const VK_V: u32 = 0x56;
        if !self.has_programs() || self.shell.wants_keyboard() {
            return;
        }
        for (vk, down, ch) in [(VK_CONTROL, true, None), (VK_V, true, Some(0x16)), (VK_V, false, None), (VK_CONTROL, false, None)] {
            self.to_program(RawInput::Key { vk, down, ch, origin: None, given: None });
        }
    }

    /// Where the text caret of the program with the keyboard is on the
    /// screen, when it shows one (CreateCaret/SetCaretPos): clipboard
    /// history opens next to it, as on Windows.
    fn caret_anchor(&self) -> Option<Rect> {
        let foreground = otw_vm::win32::foreground::current();
        let running = RUNNING.lock().unwrap();
        let r = running.0.iter().rev().find(|r| on_screen(r) && (foreground.pid == 0 || r.pid == foreground.pid))?;
        let shared = look_state(r, Look::Input)?;
        let (hwnd, x, y, _, h, shown) = shared.gui.caret;
        if hwnd == 0 || !shown || shared.gui.window(hwnd).is_none_or(|w| !w.visible) {
            return None;
        }
        let (ox, oy) = otw_vm::win32::user::client_screen_origin(&shared.gui, hwnd);
        Some(otw_vm::win32::virtualized::host_rect(&shared.gui, Rect::sized(ox + x, oy + y, 2, h.max(1))))
    }

    /// The pointer's shape: the shell's over its own parts, else that of
    /// the program under it (or the one a held button went to), with the
    /// image of a cursor it made (#666). From the programs as the last
    /// frame showed them, without their locks.
    fn pointer_shape(&self) -> Pointer {
        use otw_vm::win32::published::pointer;
        let (x, y) = self.input.pointer;
        // A program's drag: the pointer it sets (OLE's drag cursors, or
        // its own), with the image the drag carries, over whatever it is
        // (#516, #666).
        if let Some(view) = otw_vm::win32::published::dragging(&self.views) {
            return view.shown.pointer();
        }
        // The shell's drag of files over a program.
        if let Some(shape) = self.shell.drag_cursor(x, y, self.over_program(x, y)) {
            return shape.into();
        }
        if self.program_pressed {
            if let Some(pointer) = pointer(&self.views, None) {
                return pointer;
            }
        }
        let over = self.over_program(x, y);
        if let Some(shape) = self.shell.cursor(x, y, over) {
            return shape.into();
        }
        pointer(&self.views, Some((x, y))).unwrap_or_else(|| Shape::Arrow.into())
    }

    fn draw(&mut self) {
        let _tag = crate::profile::on().then(|| crate::sched::tagged(crate::profile::tag("[desktop draw]")));
        let started = apic::now_us();
        // The screenshot overlay covers the whole screen with the frozen
        // one: nothing under it needs drawing (#504).
        if self.shell.capturing() && self.shell.paint_overlay(&mut self.frame) {
            self.shell_caret = None;
            let shape = self.pointer_shape();
            self.screen.show(&self.frame, self.input.pointer, shape);
            self.dirty = false;
            return;
        }
        // (The background has no taskbar: that is on top.)
        if self.background_stale {
            self.background.pixels.fill(0);
            self.shell.paint(&mut self.background, Layer::Background, &[]);
            self.background_stale = false;
        }
        let t1 = apic::now_us();
        // The log-on, locked and User Account Control screens hide every
        // program.
        let hidden = self.shell.secure_shown();
        // Alt+Tab's switcher shows: a small picture of each window, made
        // of the copy of its surface the frame is composed from (#854).
        let picture_room = self.shell.switcher_picture_room();
        let mut pictures: Vec<((u32, u32), otw_vm::shell::switcher::Picture)> = Vec::new();
        // The minimized windows it has no picture of yet: of what each
        // last showed, made from its surface with its program's lock,
        // once (#870).
        let pictures_wanted = self.shell.switcher_pictures_wanted();
        let mut pids: Vec<(u64, u32)> = Vec::new();
        let frame = &mut self.frame;
        let now = otw_vm::win32::procs::now();
        // The windows drawn, back to front (on the screen), and the GL
        // layers (#214) to draw over them once each program's lock is
        // given back: the 8 MB of VLC's 1080p frame, drawn with vlc.exe's
        // lock held, made the desktop its biggest holder (#219). One pass,
        // each program's lock taken once a frame: the background goes
        // where no window is after it (#256; it was a pass of its own
        // before, taking every lock a second time to learn the windows).
        let mut drawn: Vec<Rect> = Vec::new();
        let mut layers: Vec<(otw_vm::win32::gdi::LayerShot, i32, i32, usize)> = Vec::new();
        // A window washed out past its surface (a window and its surface of
        // other sizes, for a moment): the background there first, as when
        // the background went first, then washed.
        let mut ghosted: Vec<Rect> = Vec::new();
        let background = &self.background;
        // In the same hold: the taskbar's buttons, and what the pointer
        // needs of the program until the next frame (#270: they took its
        // lock again, hundreds of times a second).
        let mut tasks: Vec<Task> = Vec::new();
        let mut views: Vec<otw_vm::win32::published::View> = Vec::new();
        // With each program's lock: what its windows show, and a copy of
        // each surface that changed since the last frame (#277: VLC's
        // window surface was copied into every frame with vlc.exe's lock
        // held, though only its video's layer changed).
        let copies = &mut self.copies;
        let kept = &mut self.kept;
        let mut shots: Vec<Shot> = Vec::new();
        // What the programs drew on the screen DC, back to front (#955):
        // over everything, the taskbar too, until what is under it
        // changes.
        let mut inks: Vec<otw_vm::win32::gdi::screen::ScreenInk> = Vec::new();
        // When a caret drawn in this frame blinks next (#630; only of the
        // programs looked at now, not of those drawn as they were).
        let mut caret_due: Option<u64> = None;
        // The front program's active window covers the screen (a game, a
        // video, a presentation): do not disturb may come on (#499). The
        // front program is the last (the list is back to front), unless
        // the shell has the foreground.
        let (screen_w, screen_h) = (frame.width, frame.height);
        let mut front_full = false;
        // The front program's window in use (Alt+Print Screen, #504).
        let mut active_hwnd: Option<(u64, u32)> = None;
        if !hidden {
            let running = RUNNING.lock().unwrap();
            let front = if self.activation.held() { None } else { running.0.iter().filter(|r| on_screen(r)).last().map(|r| r.id) };
            for r in running.0.iter().filter(|r| on_screen(r)) {
                pids.push((r.id, r.pid));
                let Some(shared) = look_state(r, Look::Compose) else {
                    // Its lock is busy (#563): as the last frame showed it,
                    // washed out once it does not respond. (Given up: it
                    // leaves the list.)
                    if r.lock.abandoned() {
                        continue;
                    }
                    if let Some(last) = kept.get(&r.id) {
                        let (view, its_tasks, its_shots) = last.shown(otw_vm::win32::procs::heartbeat_of(r.pid).as_deref(), now);
                        views.push(view);
                        tasks.extend(its_tasks);
                        shots.extend(its_shots);
                        if !last.ink.is_empty() {
                            inks.push(last.ink.clone());
                        }
                        copies.keep(r.id);
                    }
                    continue;
                };
                let mut view = otw_vm::win32::published::View::of(&shared.gui, r.background);
                view.pid = shared.pid;
                let stretch = view.stretch;
                if front == Some(r.id) {
                    active_hwnd = Some((r.id, shared.gui.active_hwnd));
                    // (Its own view of the screen: logical when stretched.)
                    let (screen_w, screen_h) = otw_vm::win32::virtualized::program_screen((screen_w, screen_h), stretch);
                    front_full = shared
                        .gui
                        .windows
                        .iter()
                        .find(|w| w.hwnd == shared.gui.active_hwnd && w.visible && !w.minimized && w.style & WS_CHILD == 0)
                        .and_then(|w| shared.gdi.surfaces.get(&w.hwnd).map(|s| (w.x, w.y, s.width, s.height)))
                        .is_some_and(|(x, y, w, h)| x <= 0 && y <= 0 && x + w >= screen_w && y + h >= screen_h);
                }
                // (Where its file's icon is, for a window with no icon of
                // its own, #870.)
                let path = alloc::string::String::from_utf8_lossy(&shared.program_path).into_owned();
                let its_tasks: Vec<Task> = otw_vm::win32::user::taskbar_windows(&shared.gui)
                    .map(|w| {
                        let label = otw_vm::win32::procs::shown_title(&w.title, shared.procs.heartbeat.hung(w.thread, now));
                        Task {
                            label,
                            active: w.hwnd == shared.gui.active_hwnd,
                            flashing: shared.gui.flashing.contains(&w.hwnd),
                            program: r.name.clone(),
                            path: path.clone(),
                            icon: otw_vm::win32::icon::of_window(&shared.gui, w),
                            window: (shared.pid, w.hwnd),
                            minimized: w.minimized,
                        }
                    })
                    .collect();
                let mut its_shots: Vec<Shot> = Vec::new();
                let drawn = shared.gui.drawn();
                for window in &shared.gui.windows {
                    if !window.visible || window.style & WS_CHILD != 0 {
                        continue;
                    }
                    if window.minimized {
                        // Not drawn; Alt+Tab's picture of it is what its
                        // surface still has.
                        let wanted = picture_room.filter(|_| pictures_wanted.contains(&(shared.pid, window.hwnd)));
                        if let (Some(room), Some(surface), Some(shot)) = (wanted, shared.gdi.surfaces.get(&window.hwnd), otw_vm::win32::gdi::shoot_window(&shared, window.hwnd)) {
                            let at = |x: i32, y: i32| shot.pixel(x, y, surface.pixels.get((y * surface.width + x) as usize).copied().unwrap_or(0));
                            if let Some(picture) = otw_vm::shell::switcher::Picture::sampled(surface.width, surface.height, room, at) {
                                pictures.push(((shared.pid, window.hwnd), picture));
                            }
                        }
                        continue;
                    }
                    let Some(surface) = shared.gdi.surfaces.get(&window.hwnd) else { continue };
                    let Some(shot) = otw_vm::win32::gdi::shoot_window(&shared, window.hwnd) else { continue };
                    if let Some(due) = shot.caret_due() {
                        caret_due = Some(caret_due.map_or(due, |d: u64| d.min(due)));
                    }
                    // Not responding: washed out, and its caption says so.
                    let hung = shared.procs.heartbeat.hung(window.thread, now);
                    // (Only what the frame shows of it: not VLC's surface
                    // under its video.)
                    copies.update(r.id, window.hwnd, drawn, started, surface, &shot.reads(surface.bounds(), !hung));
                    // Where it shows: its surface, inside its window region
                    // if it has one (SetWindowRgn, #259); the desktop
                    // elsewhere. Stretched: scaled, at its physical place.
                    let place = shown_rects(window, surface.width, surface.height);
                    let mut ghost = otw_vm::shell::taskmgr::Ghost::of(window);
                    let ((x, y), place) = match stretch {
                        Some(dpi) => {
                            let r = otw_vm::win32::virtualized::rect_to_physical(Rect::sized(ghost.x, ghost.y, ghost.width, ghost.height), dpi);
                            (ghost.x, ghost.y, ghost.width, ghost.height) = (r.left, r.top, r.width(), r.height());
                            otw_vm::win32::gdi::stretched::place(window.x, window.y, &place, dpi)
                        }
                        None => ((window.x, window.y), place),
                    };
                    its_shots.push(Shot { program: r.id, hwnd: window.hwnd, x, y, place, shot, ghost, hung, stretch, band: otw_vm::win32::zorder::band(window) });
                }
                // (Its rows shared, not copied.)
                let ink = shared.gdi.ink.clone();
                let threads = kept::threads(&shared.gui);
                drop(shared);
                if !ink.is_empty() {
                    inks.push(ink.clone());
                }
                kept.insert(r.id, Kept { view: view.clone(), tasks: its_tasks.clone(), shots: its_shots.clone(), ink, threads });
                views.push(view);
                tasks.extend(its_tasks);
                shots.extend(its_shots);
            }
            // (The programs that ended.)
            kept.retain(|id, _| running.0.iter().any(|r| r.id == *id));
        }
        copies.sweep();
        otw_vm::win32::zorder::draw_order(&mut shots, |s| s.band);
        self.caret_due = caret_due;
        let t_locks = apic::now_us();
        // What a screenshot can pick: the windows, the front one first.
        let mut targets = Vec::with_capacity(shots.len());
        let mut active_target = None;
        for s in shots.iter().rev() {
            if Some((s.program, s.hwnd)) == active_hwnd {
                active_target = Some(targets.len());
            }
            targets.push(otw_vm::shell::capture::Target { rect: Rect::sized(s.x, s.y, s.ghost.width, s.ghost.height), title: s.ghost.title.clone() });
        }
        self.targets = targets;
        self.active_target = active_target;
        // Then, without the locks, the windows back to front.
        let stretched = &mut self.stretched;
        for Shot { program, hwnd, x, y, place, shot, ghost, hung, stretch, .. } in shots {
            let Some(surface) = copies.get(program, hwnd) else { continue };
            if let (Some(room), Some(&(_, pid))) = (picture_room, pids.iter().find(|(id, _)| *id == program)) {
                // (With its layer: a video's frame is not in the surface.)
                let at = |x: i32, y: i32| shot.pixel(x, y, surface.pixels.get((y * surface.width + x) as usize).copied().unwrap_or(0));
                if let Some(picture) = otw_vm::shell::switcher::Picture::sampled(surface.width, surface.height, room, at) {
                    pictures.push(((pid, hwnd), picture));
                }
            }
            if shot.shows_behind() {
                // A window that shows what is behind it (Firefox's
                // popups: their corners and shadow, #288) is blended over
                // the frame, so what is behind it goes in first: the
                // layers so far, and the background where no window is
                // yet.
                let covered: Vec<Rect> = drawn.iter().chain(&ghosted).copied().collect();
                otw_vm::win32::gdi::put_behind(frame, background, &place, &covered, &drawn, &mut layers);
            }
            let layer = match stretch {
                // (Its layer and caret in the stretched picture, #1771.)
                Some(dpi) => {
                    stretched.compose(program, hwnd, shot, surface, frame, x, y, dpi, &place);
                    None
                }
                None => shot.compose(surface, frame, x, y, !hung),
            };
            drawn.extend(place);
            if let Some(layer) = layer {
                layers.push((layer, x, y, drawn.len()));
            }
            if hung {
                let area = Rect::new(x, y, x + ghost.width, y + ghost.height).intersect(&frame.bounds());
                // (Not over the windows drawn so far, this one included.)
                for rect in Region::from_rect(area).subtract(&Region { rects: drawn.clone() }).rects {
                    for y in rect.top..rect.bottom {
                        let row = (y * frame.width) as usize;
                        frame.pixels[row + rect.left as usize..row + rect.right as usize]
                            .copy_from_slice(&background.pixels[row + rect.left as usize..row + rect.right as usize]);
                    }
                    ghosted.push(rect);
                }
                otw_vm::shell::taskmgr::ghost(frame, &ghost);
            }
        }
        stretched.sweep();
        let t2 = apic::now_us();
        // (Each under the windows drawn after it.)
        for (layer, x, y, after) in &layers {
            let front = Region { rects: drawn[*after..].to_vec() };
            layer.draw_on(frame, *x, *y, &front);
        }
        // The background, where no window is (nothing drawn so far
        // reaches out of its window).
        let covered: Vec<(i32, i32, i32, i32)> = drawn.iter().chain(&ghosted).map(|r| (r.left, r.top, r.right, r.bottom)).collect();
        copy_uncovered(frame, &self.background, &covered);
        let t3 = apic::now_us();
        self.shell.set_full_screen(front_full && !hidden);
        // Alt+Tab's switcher follows the windows and the one in use (not
        // while a screen hides them: their order is kept for after it).
        if !hidden {
            self.shell.observe_tasks(&tasks);
        }
        if picture_room.is_some() {
            self.shell.set_switcher_pictures(pictures);
        }
        self.shell.paint(&mut self.frame, Layer::Foreground, &tasks);
        self.shell.paint(&mut self.frame, Layer::Top, &tasks);
        for ink in &inks {
            let whole = self.frame.bounds();
            ink.show(&mut self.frame, whole);
        }
        // The text box caret as this frame shows it, to blink (#647).
        self.shell_caret = self.shell.caret_frame(&self.frame);
        self.tasks = tasks;
        self.views = views;
        // What a drag sees on the screen (a program's DoDragDrop finds the
        // window under the pointer by it, #516).
        otw_vm::win32::dragdrop::publish_screen(otw_vm::win32::dragdrop::Screen { views: self.views.clone(), shell: self.shell.drop_places() });
        let painted = apic::now_us();
        if self.stats.frames % 200 == 1 && crate::profile::on() {
            let (copied, kept) = self.copies.take_counts();
            log!(
                "OTW kernel: [paint] background {} us, windows {} us ({} us with the programs' locks; surfaces copied {copied}, kept {kept}), layers and background {} us, top {} us",
                t1 - started,
                t2 - t1,
                t_locks - t1,
                t3 - t2,
                painted - t3
            );
        }
        // The pointer as the programs just drawn ask for it (a click that
        // brought one to the front shows its pointer in the same frame).
        let shape = self.pointer_shape();
        let (rows, pixels) = self.screen.show(&self.frame, self.input.pointer, shape);
        if self.stats.frames == 0 {
            log!("OTW kernel: desktop on the screen ({} ms since start)", crate::ms_since_start());
        }
        let shown = apic::now_us();
        self.stats.add(painted - started, shown - painted, rows);
        // (Input: from the step's start, what it did before drawing.)
        let phases = [started.saturating_sub(self.last_step), t1 - started, t_locks - t1, t2 - t_locks, t3 - t2, painted - t3, shown - painted];
        FRAMES.lock().unwrap().frame(shown, phases, pixels);
        self.dirty = false;
    }

    /// Hand the shell the screen as the last frame showed it.
    fn take_screen(&mut self) {
        let (w, h) = (self.width, self.height);
        let frozen = otw_vm::shell::capture::Frozen {
            image: self.frame.clone(),
            pointer: self.input.pointer,
            shape: self.pointer_shape().shape,
            windows: self.targets.clone(),
            active: self.active_target,
            // One screen until there are several (#23).
            monitors: alloc::vec![Rect::sized(0, 0, w, h)],
        };
        self.shell.screen_taken(frozen);
        self.background_stale = true;
        self.dirty = true;
    }

    /// The shell has the whole screen: a secure screen, or the screenshot
    /// overlay (programs get no pointer input then).
    fn shell_owns_screen(&self) -> bool {
        self.shell.secure_shown() || self.shell.capturing()
    }

    /// Whether the pointer is over one of a program's windows.
    fn over_program(&self, x: i32, y: i32) -> bool {
        if self.shell_owns_screen() {
            return false;
        }
        otw_vm::win32::published::over(&self.views, x, y)
    }

    /// The pointer is over program `id`'s windows now (None: over the
    /// shell's): the program it was over before hears that it left
    /// (#699). Call with the running list (`list`) locked.
    fn pointer_now_over(&self, list: &[Running], id: Option<u64>) {
        let before = self.pointer_program.replace(id);
        if before == id {
            return;
        }
        if let Some(r) = before.and_then(|before| list.iter().find(|r| r.id == before)) {
            pointer_left(r);
        }
    }

    /// Input for program `id` (by the desktop's id), wherever the
    /// pointer is, once the low-level hooks let it go (#803).
    fn to_program_id(&self, id: u64, event: RawInput) {
        self.to_programs(Some(id), event, Info::default());
    }

    /// Input for the program it goes to (`route_to_program`), once the
    /// low-level hooks let it go (#803).
    fn to_program(&self, event: RawInput) {
        self.to_programs(None, event, Info::default());
    }

    /// Input for the programs: as Windows' raw input thread, the desktop
    /// asks every program's WH_KEYBOARD_LL or WH_MOUSE_LL hooks (on the
    /// threads that set them, `llhook`) before the event is anyone's,
    /// holding it (and the input after it) meanwhile; a refused one is
    /// gone for everyone. Without such a hook it goes at once, and so
    /// does what the desktop makes of an event that went past the hooks
    /// already (the keyboard's and the mouse's, #814).
    fn to_programs(&self, id: Option<u64>, event: RawInput, info: Info) {
        if self.hooks_asked.get() {
            self.route(id, event);
            return;
        }
        // (No hook and nothing held: one look at two counters.)
        if !llhook::hooked(&event) && !HOLDING.load(Ordering::Acquire) {
            self.route(id, event);
            return;
        }
        {
            let mut held = HELD.lock().unwrap();
            if !held.must_hold(Some(&event)) {
                drop(held);
                self.route(id, event);
                return;
            }
            held.push(HeldEvent::Program(id, event), Some((event, info)));
            HOLDING.store(true, Ordering::Release);
        }
        // (Let go at the desktop's next look, `release_held`.)
    }

    /// Hold an event of the keyboard's or the mouse's (`event`: what the
    /// hooks are asked about, None: nothing) while the hooks are asked,
    /// or while input is held before it. Whether it was held.
    fn hold(&self, item: HeldEvent, event: Option<(RawInput, Info)>) -> bool {
        let asked = event.as_ref().map(|(event, _)| event);
        if !HOLDING.load(Ordering::Acquire) && !asked.is_some_and(llhook::hooked) {
            return false;
        }
        let mut held = HELD.lock().unwrap();
        if !held.must_hold(asked) {
            return false;
        }
        held.push(item, event);
        HOLDING.store(true, Ordering::Release);
        true
    }

    fn route(&self, id: Option<u64>, event: RawInput) {
        match id {
            Some(id) => self.route_to_program_id(id, event),
            None => self.route_to_program(event),
        }
    }

    /// The held input the hooks have answered for (or whose time is up),
    /// in order, carried out or dropped; the first still waiting holds the
    /// rest. Whether the screen changed.
    fn release_held(&mut self) -> bool {
        if !HOLDING.load(Ordering::Acquire) {
            return false;
        }
        let mut changed = false;
        loop {
            // (What was held before it is carried out by now: a mouse
            // event's point is settled from where the pointer is, and the
            // hooks are asked about that, #832.)
            let (pointer, screen) = (self.input.pointer, (self.width, self.height));
            let next = {
                let mut held = HELD.lock().unwrap();
                let next = held.next_placed(otw_vm::win32::clock::uptime_ms(), |item, asked| {
                    if let HeldEvent::Mouse(event, by) = item {
                        llhook::place(event, *by, pointer, screen);
                        if let Some(asked) = asked {
                            *asked = *event;
                        }
                    }
                });
                if held.is_empty() {
                    HOLDING.store(false, Ordering::Release);
                }
                next
            };
            let Some((item, verdict)) = next else {
                return changed;
            };
            if trace_hooks() && verdict == llhook::Verdict::Refused {
                log!("OTW kernel: [input] {item:?} refused by a low-level hook");
            }
            if verdict != llhook::Verdict::Pass {
                continue;
            }
            self.hooks_asked.set(true);
            changed |= match item {
                HeldEvent::Program(id, event) => {
                    self.route(id, event);
                    false
                }
                HeldEvent::Key { code, extended, injected: None } => self.key_now(code, extended),
                HeldEvent::Key { code, extended, injected: Some(given) } => self.injected_key(code, extended, given),
                HeldEvent::Mouse(event, _) => self.mouse_event(event),
            };
            self.hooks_asked.set(false);
        }
    }

    /// Input for program `id` (by the desktop's id), wherever the
    /// pointer is; once it gives its lock up, if it keeps it now (#563).
    fn route_to_program_id(&self, id: u64, event: RawInput) {
        let pid = {
            let running = RUNNING.lock().unwrap();
            if !matches!(event, RawInput::Key { .. }) {
                self.pointer_now_over(&running.0, Some(id));
            }
            let Some(r) = running.0.iter().find(|r| r.id == id) else { return };
            // (Behind the input owed to it, if any: in order.)
            let looked = if r.owed.has_input() { None } else { look_state_mut(r, Look::Input) };
            let Some(mut shared) = looked else {
                if !r.lock.abandoned() {
                    r.owed.push_input(event);
                }
                return;
            };
            otw_vm::win32::virtualized::push_input(&mut shared.gui, event);
            shared.pid
        };
        otw_vm::win32::kobj::wake(pid, otw_vm::win32::kobj::KEY_MESSAGES);
    }

    /// A shortcut of the shell's, whoever has the keyboard. The program
    /// that had it saw the modifiers go down: what it gets now is
    /// `keys_after_shortcut`'s.
    fn shell_shortcut(&mut self, key: Key, mods: Mods) -> bool {
        self.shell_takes(mods, |shell| shell.key(key, mods))
    }

    /// What the shell does with a shortcut (`open`), the program that had
    /// the keyboard told as for one (`keys_after_shortcut`): nothing when
    /// a window of the shell's takes the foreground (Task Manager, the
    /// Run dialog, the security screen; the program's keys are the
    /// keyboard's when it is activated again, #2077), else a key between
    /// and the modifiers up if the shell keeps the keyboard.
    fn shell_takes(&mut self, mods: Mods, open: impl FnOnce(&mut Shell) -> bool) -> bool {
        let program_had_it = self.has_programs() && !self.shell.wants_keyboard();
        let handled = open(&mut self.shell);
        if program_had_it {
            for (vk, down) in otw_vm::shell::launcher::keys_after_shortcut(mods, self.shell.wants_keyboard(), self.shell.has_focus()) {
                self.to_program(RawInput::Key { vk, down, ch: None, origin: None, given: None });
            }
        }
        handled
    }

    fn has_programs(&self) -> bool {
        !RUNNING.lock().unwrap().0.is_empty()
    }

    /// Input for a program: the one whose window is under the pointer (a
    /// pointer event), else the front one; it becomes the front one. A
    /// program whose lock is busy is found by its windows as the last
    /// frame showed them, and gets its input once it gives the lock up
    /// (#563).
    fn route_to_program(&self, event: RawInput) {
        let at = match event {
            RawInput::Move { x, y } | RawInput::Button { x, y, .. } | RawInput::Wheel { x, y, .. } => Some((x, y)),
            RawInput::Key { .. } | RawInput::Layout { .. } => None,
        };
        let kept = &self.kept;
        let mut running = RUNNING.lock().unwrap();
        let list = &mut running.0;
        let target = at
            .and_then(|(x, y)| stacking::program_at(list, kept, x, y))
            // Keys: the foreground program's, else the front program that
            // shows a window (one started later without any, such as
            // Firefox's content processes or WiX Burn's elevated engine,
            // must not take them, #135).
            .or_else(|| {
                let shown: Vec<(usize, (u32, bool))> = list
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| on_screen(r))
                    .filter_map(|(index, r)| {
                        let has_window = match look_state(r, Look::Input) {
                            Some(shared) => has_window(&shared.gui),
                            None => kept.get(&r.id)?.view.has_window,
                        };
                        Some((index, (r.pid, has_window)))
                    })
                    .collect();
                let programs: Vec<(u32, bool)> = shown.iter().map(|&(_, p)| p).collect();
                otw_vm::win32::foreground::keyboard_program(&programs, otw_vm::win32::foreground::current()).map(|at| shown[at].0)
            });
        let Some(index) = target else {
            if at.is_some() {
                self.pointer_now_over(list, None);
            }
            return;
        };
        if at.is_some() {
            self.pointer_now_over(list, Some(list[index].id));
        }
        // A click makes the program the user chose the foreground one.
        if let (RawInput::Button { down: true, x, y, .. }, Some(r)) = (event, list.get(index)) {
            let hwnd = look_state(r, Look::Input).and_then(|shared| top_level_at(&shared.gui, x, y)).unwrap_or(0);
            otw_vm::win32::foreground::set_by_user(r.pid, hwnd);
        }
        let id = list[index].id;
        if matches!(event, RawInput::Button { down: true, .. }) {
            stacking::follow(list);
        }
        let r = list.iter().find(|r| r.id == id).unwrap();
        // (Behind the input owed to it, if any: in order.)
        let looked = if r.owed.has_input() { None } else { look_state_mut(r, Look::Input) };
        let Some(mut shared) = looked else {
            if !r.lock.abandoned() {
                r.owed.push_input(event);
            }
            return;
        };
        if matches!(event, RawInput::Wheel { .. } | RawInput::Button { .. }) && otw_vm::platform::env::var("OTW_TRACE_INPUT").is_ok() {
            log!("OTW kernel: [input] {event:?} to pid {} (program {} of {}), {} queued", shared.pid, index + 1, list.len(), shared.gui.input.len());
        }
        if let (RawInput::Move { .. }, Some(RawInput::Move { .. })) = (event, shared.gui.input.back()) {
            shared.gui.input.pop_back();
        }
        // The profiler's reports are easier to follow with Enter marked.
        if crate::profile::on() && matches!(event, RawInput::Key { vk: 0x0D, down: true, .. }) {
            log!("OTW kernel: [profile] Enter pressed");
        }
        otw_vm::win32::virtualized::push_input(&mut shared.gui, event);
        // Its threads waiting for messages sleep until woken (#176).
        let pid = shared.pid;
        drop(shared);
        otw_vm::win32::kobj::wake(pid, otw_vm::win32::kobj::KEY_MESSAGES);
    }

    fn handle(&mut self, byte: Input) -> bool {
        let (width, height) = (self.width, self.height);
        match byte {
            Input::Mouse { byte, at_us, lost_at } => {
                let trace = || otw_vm::platform::env::var("OTW_TRACE_INPUT").is_ok();
                if let Some(lost_at) = lost_at {
                    if trace() {
                        log!("OTW kernel: [input] PS/2 mouse bytes lost (the queue was full): waiting for the next packet");
                    }
                    self.input.mouse.lost(lost_at);
                }
                match self.input.mouse.push(byte, at_us) {
                    Some(r) => {
                        if (r.wheel != 0 || r.pan != 0 || r.buttons != self.input.buttons) && trace() {
                            log!("OTW kernel: [input] PS/2 mouse packet {:02x?}: {r:?}", self.input.mouse.packet());
                        }
                        self.pointer_by(r.dx, r.dy, r.buttons, r.wheel, r.pan)
                    }
                    None => false,
                }
            }
            // USB mice and tablets (`crate::usb`).
            Input::Pointer { dx, dy, wheel, pan, buttons } => {
                self.pointer_by(dx, dy, buttons, wheel, pan)
            }
            Input::Tablet { x, y, wheel, pan, buttons } => {
                let scale = |v: u16, size: i32| (v as i64 * (size as i64 - 1) / 0x7FFF) as i32;
                self.pointer(scale(x, width), scale(y, height), buttons, wheel, pan)
            }
            Input::Key(0xE0) => {
                self.input.extended = true;
                false
            }
            Input::Key(code) => self.key(code),
        }
    }

    /// A mouse's report: the pointer moved by (dx, dy), with `flags`'
    /// buttons down, the wheel turned.
    fn pointer_by(&mut self, dx: i32, dy: i32, flags: u8, wheel: i32, pan: i32) -> bool {
        self.mouse_report(Err((dx, dy)), flags, wheel, pan)
    }

    /// A tablet's report: the pointer at (x, y).
    fn pointer(&mut self, x: i32, y: i32, flags: u8, wheel: i32, pan: i32) -> bool {
        self.mouse_report(Ok((x, y)), flags, wheel, pan)
    }

    /// The mouse's report: the pointer at a point (Ok) or moved by a
    /// delta (Err), kept on the screen, with `flags`' buttons down (bit 0
    /// left, 1 right, 2 middle), the wheel turned `wheel` notches (away
    /// from the user) and `pan` to the right. With a WH_MOUSE_LL hook (or
    /// input held) each of its events is held until the hooks let it go,
    /// before the shell or a program has it (#814): a click on the
    /// taskbar goes past them too. A relative move is held as its delta
    /// and placed when its turn comes: one a hook refused does not move
    /// the ones after it (#832).
    fn mouse_report(&mut self, to: Result<(i32, i32), (i32, i32)>, flags: u8, wheel: i32, pan: i32) -> bool {
        FRAMES.lock().unwrap().pointer_report(apic::now_us());
        let (flags, width, height) = (flags & 7, self.width, self.height);
        let clamp = move |x: i32, y: i32| (x.clamp(0, width - 1), y.clamp(0, height - 1));
        let pointer = self.input.pointer;
        // The buttons this report changed, on the buttons as they are.
        let changed_buttons = flags ^ core::mem::replace(&mut self.input.reported_buttons, flags);
        otw_vm::win32::rawinput::mouse_report(to, (width, height), changed_buttons, flags, wheel, pan); // The kernel's raw input hook (#1612).
        let buttons = (self.input.buttons & !changed_buttons) | (flags & changed_buttons);
        let reported_at = self.input.reported_at.take();
        if !HOLDING.load(Ordering::Acquire) && !llhook::active(llhook::WH_MOUSE_LL) {
            let (x, y) = match to {
                Ok((x, y)) => (x, y),
                Err((dx, dy)) => (pointer.0 + dx, pointer.1 + dy),
            };
            return self.pointer_now(x, y, buttons, wheel, pan);
        }
        let (at, moved, by) = match to {
            Ok((x, y)) => {
                let at = clamp(x, y);
                self.input.reported_at = Some(at);
                // (The pointer may be behind while input is held: the
                // tablet's own last point says whether it moved.)
                (at, reported_at.map_or(at != pointer, |before| before != at), None)
            }
            Err((dx, dy)) => (clamp(pointer.0 + dx, pointer.1 + dy), (dx, dy) != (0, 0), Some((dx, dy))),
        };
        let mut changed = false;
        for mut event in llhook::report_events(at, moved, changed_buttons, flags, wheel, pan) {
            let by = by.filter(|_| matches!(event, RawInput::Move { .. }));
            if !self.hold(HeldEvent::Mouse(event, by), Some((event, Info::default()))) {
                llhook::place(&mut event, by, self.input.pointer, (self.width, self.height));
                changed |= self.mouse_event(event);
            }
        }
        changed
    }

    /// One event of the mouse's, once the hooks let it go (#814).
    fn mouse_event(&mut self, event: RawInput) -> bool {
        let buttons = self.input.buttons;
        match event {
            RawInput::Move { x, y } => self.pointer_now(x, y, buttons, 0, 0),
            RawInput::Button { x, y, button, down } => {
                let bit = 1u8 << button.min(2);
                self.pointer_now(x, y, if down { buttons | bit } else { buttons & !bit }, 0, 0)
            }
            RawInput::Wheel { x, y, delta, horizontal } => {
                // (Part of a notch, as SendInput may turn it: the
                // program's under the pointer as it is; the shell's lists
                // scroll by notches.)
                if delta % WHEEL_DELTA != 0 {
                    let changed = self.pointer_now(x, y, buttons, 0, 0);
                    if !self.shell_owns_screen() && self.over_program(x, y) {
                        self.to_program(event);
                    }
                    return changed;
                }
                let notches = delta / WHEEL_DELTA;
                if horizontal {
                    self.pointer_now(x, y, buttons, 0, notches)
                } else {
                    self.pointer_now(x, y, buttons, notches, 0)
                }
            }
            RawInput::Key { .. } | RawInput::Layout { .. } => false,
        }
    }

    /// The pointer is at (x, y) (kept on the screen) with `flags`' buttons
    /// down (bit 0 left, 1 right, 2 middle), the wheel turned `wheel`
    /// notches (away from the user) and `pan` to the right.
    fn pointer_now(&mut self, x: i32, y: i32, flags: u8, wheel: i32, pan: i32) -> bool {
        let (width, height) = (self.width, self.height);
        let input = &mut self.input;
        let (x, y) = (x.clamp(0, width - 1), y.clamp(0, height - 1));
        let moved = (x, y) != input.pointer;
        input.pointer = (x, y);
        let held = input.buttons;
        // (Ctrl and Shift held while the shell drags files decide what a
        // drop does, #517.)
        self.shell.set_modifiers(self.input.keyboard.mods);
        // A program's DoDragDrop has the mouse (as Windows' drag loop has
        // it captured): every move and button is its, wherever the
        // pointer is, until the drop (#516).
        if !self.shell_owns_screen() {
            if let Some(id) = drag_program() {
                if moved {
                    self.to_program_id(id, RawInput::Move { x, y });
                }
                for (bit, number) in [(1u8, 0u8), (2, 1), (4, 2)] {
                    if (flags ^ held) & bit != 0 {
                        self.to_program_id(id, RawInput::Button { x, y, button: number, down: flags & bit != 0 });
                    }
                }
                self.input.buttons = flags & 7;
                return moved;
            }
        }
        // A move needs a frame only if the shell changed (dragging,
        // hovering); otherwise only the pointer is drawn again.
        let mut changed = moved && self.shell.pointer_move(x, y);
        if moved && !self.shell_owns_screen() && (held != 0 || self.over_program(x, y)) {
            self.to_program(RawInput::Move { x, y });
        } else if moved {
            // Over the shell's (the taskbar, the desktop, its windows):
            // the program the pointer left hears of it (#699).
            let running = RUNNING.lock().unwrap();
            self.pointer_now_over(&running.0, None);
        }
        let tasks = core::mem::take(&mut self.tasks);
        for (bit, button, number) in [(1u8, Button::Left, 0u8), (2u8, Button::Right, 1u8)] {
            let now = flags & bit != 0;
            let before = held & bit != 0;
            if now == before {
                continue;
            }
            // A program's menu is open (TrackPopupMenu, its menu bar): the
            // click is its, wherever it is, as Windows' menu loop has the
            // mouse captured; one outside the menu closes it (a
            // notification-area icon's menu, #556).
            if !self.shell_owns_screen() {
                if let Some(id) = menu_program() {
                    self.to_program_id(id, RawInput::Button { x, y, button: number, down: now });
                    changed = true;
                    continue;
                }
            }
            // Alt+Tab's switcher shows (#854): a press on a window's cell
            // switches to it; one anywhere else puts the switcher away
            // and is whoever's it lands on.
            if now && self.shell.switcher_open() {
                use otw_vm::shell::switcher::Click;
                let click = self.shell.switcher_click(x, y, button == Button::Left);
                changed = true;
                if !self.shell.switcher_open() {
                    self.input.alt_tab.closed();
                }
                match click {
                    Click::Window(window) => {
                        if let Some((pid, hwnd)) = window {
                            self.switch_to(pid, hwnd);
                        }
                        continue;
                    }
                    Click::Inside => continue,
                    Click::Outside => {}
                }
            }
            let over = self.over_program(x, y);
            let outcome = if now {
                self.shell.set_modifiers(self.input.keyboard.mods);
                self.shell.pointer_down(x, y, button, over, &tasks)
            } else {
                self.shell.pointer_up(x, y, button, over)
            };
            if otw_vm::platform::env::var("OTW_TRACE_INPUT").is_ok() {
                log!("OTW kernel: [input] {button:?} {} at {x},{y} over {over}: {outcome:?}, menu {}, focus {}", if now { "down" } else { "up" }, self.shell.menu_open(), self.shell.has_focus());
            }
            if let (PointerOutcome::Task(index), true) = (outcome, now) {
                self.activate_task(index);
            }
            if let PointerOutcome::Tray(index, event) = outcome {
                self.tray_click(index, event, (x, y));
            }
            // A window that does not respond: the program may be closed.
            if matches!(outcome, PointerOutcome::Unhandled) && now && button == Button::Left {
                if let Some(pid) = self.hung_at(x, y) {
                    self.shell.program_not_responding(pid);
                    changed = true;
                    continue;
                }
            }
            if matches!(outcome, PointerOutcome::Unhandled) && self.has_programs() {
                if now {
                    self.shell.focus_program();
                    self.program_pressed = true;
                }
                self.to_program(RawInput::Button { x, y, button: number, down: now });
            }
            changed = true;
        }
        // The middle button is the programs' (the shell has no use for it).
        if (flags ^ held) & 4 != 0 && self.has_programs() && !self.shell_owns_screen() && (self.program_pressed || self.over_program(x, y)) {
            self.to_program(RawInput::Button { x, y, button: 2, down: flags & 4 != 0 });
        }
        // The wheel: the program under the pointer's, else the shell's
        // (its lists scroll).
        for (notches, horizontal) in [(wheel, false), (pan, true)] {
            if notches == 0 {
                continue;
            }
            // (Alt+Tab's switcher, over the programs' windows too: on to
            // the next window.)
            if self.shell.switcher_drawn() {
                changed |= !horizontal && self.shell.wheel(x, y, notches);
            } else if !self.shell_owns_screen() && self.over_program(x, y) && !self.shell.top_window_at(x, y) {
                // (The shell's windows on top of the programs', the
                // picture viewer and the markup window, take it there.)
                self.to_program(RawInput::Wheel { x, y, delta: notches * WHEEL_DELTA, horizontal });
            } else if !horizontal {
                changed |= self.shell.wheel(x, y, notches);
            }
        }
        self.input.buttons = flags & 7;
        if flags & 7 == 0 {
            self.program_pressed = false;
        }
        self.tasks = tasks;
        changed
    }

    /// The keyboard layout the keys type in now: that of the program
    /// with the keyboard (its own, else the system's), or the system's
    /// when the shell has it (#505). Read without any program's lock.
    fn typing_layout(&self) -> u32 {
        use otw_vm::win32::kbdlayout;
        if self.shell.wants_keyboard() {
            return kbdlayout::current();
        }
        let running = RUNNING.lock().unwrap();
        let shown: Vec<&Running> = running.0.iter().filter(|r| on_screen(r) && !r.background).collect();
        let programs: Vec<(u32, bool)> = shown.iter().map(|r| (r.pid, self.kept.get(&r.id).is_some_and(|k| k.view.has_window))).collect();
        match otw_vm::win32::foreground::keyboard_program(&programs, otw_vm::win32::foreground::current()).map(|at| shown[at].shown.layout()) {
            Some(hkl) if hkl != 0 => hkl,
            _ => kbdlayout::current(),
        }
    }

    /// The program with the keyboard (the desktop's id), if one has it.
    fn keyboard_program_id(&self) -> Option<u64> {
        if self.shell.wants_keyboard() {
            return None;
        }
        let running = RUNNING.lock().unwrap();
        let shown: Vec<&Running> = running.0.iter().filter(|r| on_screen(r) && !r.background).collect();
        let programs: Vec<(u32, bool)> = shown.iter().map(|r| (r.pid, self.kept.get(&r.id).is_some_and(|k| k.view.has_window))).collect();
        otw_vm::win32::foreground::keyboard_program(&programs, otw_vm::win32::foreground::current()).map(|at| shown[at].id)
    }

    /// Carry out the layout switch the shell asked for, if any: every
    /// program (the same layout everywhere) or the one with the keyboard
    /// (one each) is told, WM_INPUTLANGCHANGEREQUEST in order with its
    /// keys, and types in it at once; the system's (the shell's, new
    /// programs') follows too unless a program alone switched. A program
    /// whose window refuses the request puts its own layout back when it
    /// has answered (`kbdapi::request_answered`, #692), and its keys type
    /// in that one again.
    fn apply_layout_switch(&mut self) -> bool {
        use otw_vm::shell::layouts::Scope;
        let Some(switch) = self.shell.take_layout_switch() else {
            return false;
        };
        let flags = otw_vm::win32::kbdapi::request_flags(switch.hkl, switch.back);
        let targets: Vec<u64> = match switch.scope {
            Scope::Everywhere => RUNNING.lock().unwrap().0.iter().filter(|r| !r.background).map(|r| r.id).collect(),
            Scope::Keyboard => self.keyboard_program_id().into_iter().collect(),
        };
        let system = otw_vm::win32::kbdlayout::current();
        if switch.scope == Scope::Everywhere || targets.is_empty() {
            otw_vm::win32::kbdlayout::set_current(switch.hkl);
        }
        for id in targets {
            let mut from = system;
            if let Some(r) = RUNNING.lock().unwrap().0.iter().find(|r| r.id == id) {
                from = otw_vm::win32::kbdapi::switched_from(r.shown.layout(), system);
                r.shown.set_layout(switch.hkl);
            }
            self.to_program_id(id, RawInput::Layout { hkl: switch.hkl, flags, from });
        }
        if otw_vm::platform::env::var("OTW_TRACE_INPUT").is_ok() {
            log!("OTW kernel: [input] keyboard layout {:#010x} ({:?})", switch.hkl, switch.scope);
        }
        self.input.keyboard.set_layout(switch.hkl);
        self.dirty = true;
        true
    }

    /// A scan code byte (set 1) from a keyboard. With a WH_KEYBOARD_LL
    /// hook (or input held) it is held until the hooks let it go, before
    /// the desktop decides anything about it (#814): a hook sees the Win
    /// key and the shell's shortcuts, and may swallow them. Ctrl+Alt+Del
    /// is the system's at once, past every hook, as on Windows.
    fn key(&mut self, code: u8) -> bool {
        let extended = core::mem::take(&mut self.input.extended);
        // The PS/2 keyboard's answers to the lights' command, not keys.
        if !extended && matches!(code, 0xFA | 0xFE) {
            return false;
        }
        // Sticky keys (#553): a modifier let go alone stays down for the
        // next key (`keymap::Sticky`); only the keyboard's keys, as on
        // Windows.
        let sticky = otw_vm::win32::access::sticky_keys();
        if !sticky && !self.input.sticky.active() {
            return self.keyboard_key(code, extended);
        }
        let step = self.input.sticky.key(code & 0x7F, extended, code & 0x80 != 0, sticky);
        if step.off {
            self.shell.sticky_keys_off();
        }
        let mut changed = false;
        for (code, extended) in step.keys {
            changed |= self.keyboard_key(code, extended);
        }
        changed
    }

    /// A key from the keyboard (after sticky keys).
    fn keyboard_key(&mut self, code: u8, extended: bool) -> bool {
        let released = code & 0x80 != 0;
        let scan = code & 0x7F;
        if self.input.secure.key(scan, extended, released) {
            if !released {
                let mods = self.input.keyboard.mods;
                self.shell_takes(mods, |shell| {
                    shell.security_options();
                    true
                });
            }
            return !released;
        }
        otw_vm::win32::rawinput::key_report(scan, extended, released, self.input.keyboard.sided_key(scan, extended)); // The raw input hook (#1612).
        // (The hooks get the left or right Shift, Ctrl, Alt and logo key and the key's own scan code, #830.)
        let event = self.input.keyboard.sided_key(scan, extended).map(|vk| (RawInput::Key { vk, down: !released, ch: None, origin: None, given: None }, Info { key: Some((u16::from(scan), extended)), ..Info::default() }));
        if self.hold(HeldEvent::Key { code, extended, injected: None }, event) {
            return false;
        }
        self.key_now(code, extended)
    }

    /// An event a program made (SendInput, keybd_event, mouse_event),
    /// #831: as on Windows it is the keyboard's or the mouse's from here
    /// on. The low-level hooks are asked first (they see it marked
    /// injected, with its time and dwExtraInfo), then the desktop
    /// carries it out as it does the hardware's: the Win key opens Start,
    /// the shell's shortcuts are the shell's, a click over the taskbar
    /// presses its button, and the rest reaches the program in front
    /// (`keymap::injected` says which). Whether the screen changed.
    fn injected(&mut self, event: RawInput, info: Info) -> bool {
        match self.input.keyboard.injected(&event) {
            crate::keymap::Injected::Key { code, extended } => {
                let given = match event {
                    RawInput::Key { given, .. } => given,
                    _ => None,
                };
                if self.hold(HeldEvent::Key { code, extended, injected: Some(given) }, Some((event, info))) {
                    return false;
                }
                self.injected_key(code, extended, given)
            }
            crate::keymap::Injected::Mouse => {
                let mut event = event;
                // (A move to its point, or by its delta from where the
                // pointer is then; a click or the wheel where the pointer
                // is, as the mouse's own.)
                if self.hold(HeldEvent::Mouse(event, info.by), Some((event, info))) {
                    return false;
                }
                llhook::place(&mut event, info.by, self.input.pointer, (self.width, self.height));
                self.mouse_event(event)
            }
            crate::keymap::Injected::Program => {
                self.to_programs(None, event, info);
                false
            }
        }
    }

    /// A key a program typed, carried out as the keyboard's. Ctrl+Alt+Del
    /// is the keyboard's alone (no program can type Windows' secure
    /// attention sequence): typed, its Del is a key for the program with
    /// the keyboard. The program that gets it gets it with the scan code
    /// and extended flag `given` (its message's lParam, #848).
    fn injected_key(&mut self, code: u8, extended: bool, given: Given) -> bool {
        let mods = self.input.keyboard.mods;
        if code & 0x7F == 0x53 && mods.ctrl && mods.alt {
            self.to_program(RawInput::Key { vk: 0x2E, down: code & 0x80 == 0, ch: None, origin: None, given });
            return false;
        }
        self.input.given = given;
        let changed = self.key_now(code, extended);
        self.input.given = None;
        changed
    }

    /// A key, carried out; then the layout switch it asked for, if it
    /// did, before the next key.
    fn key_now(&mut self, code: u8, extended: bool) -> bool {
        let changed = self.key_event(code, extended);
        self.apply_layout_switch() || changed
    }

    fn key_event(&mut self, code: u8, extended: bool) -> bool {
        let released = code & 0x80 != 0;
        let scan = code & 0x7F;
        // Keys type in the layout of what has the keyboard.
        if !released {
            let layout = self.typing_layout();
            self.input.keyboard.set_layout(layout);
        }
        if self.input.keyboard.key(scan, extended, released) {
            set_lights(self.input.keyboard.locks);
        }
        // (The keyboard's keys, whoever gets this one: a program handed
        // the foreground takes them, #2077.)
        if let Some(vk) = self.input.keyboard.sided_key(scan, extended) {
            otw_vm::win32::keystate::held::pressed(vk, !released);
        }
        let mods = self.input.keyboard.mods;
        // Left Alt+Shift, Ctrl+Shift: the next layout, on their release,
        // whoever has the keyboard (they reach the program too, as on
        // Windows). (E0 2A, E0 36: a PS/2 keyboard's pretend shifts.)
        {
            use otw_vm::shell::layouts::ChordKey;
            let chord = match (scan, extended) {
                (0x2A | 0x36, true) => None,
                (0x2A | 0x36, false) => Some(ChordKey::Shift),
                (0x1D, _) => Some(ChordKey::Ctrl),
                (0x38, false) => Some(ChordKey::Alt),
                _ => Some(ChordKey::Other),
            };
            if let Some(chord) = chord {
                self.shell.layout_chord(chord, !released);
            }
        }
        // The logo key let go: Win+Space's list of layouts goes.
        if extended && matches!(scan, 0x5B | 0x5C) && released && self.shell.logo_released() {
            self.dirty = true;
        }
        // Shift down or up while a shape is drawn in the markup window
        // (#615) constrains it at once.
        if self.shell.modifiers(mods) && matches!(scan, 0x2A | 0x36) {
            return true;
        }
        // Ctrl+Alt+Del is the system's, never a program's: the security
        // screen (lock, log off, restart, shut down).
        if scan == 0x53 && mods.ctrl && mods.alt {
            if !released {
                self.shell_takes(mods, |shell| {
                    shell.security_options();
                    true
                });
            }
            return !released;
        }
        // The logo key opens (or closes) the Menu button's menu when let
        // go alone, and with a key is the shell's shortcut (Win+A, Win+B,
        // Win+Alt+D), whoever has the keyboard; programs see neither.
        match self.input.logo.key(&self.input.keyboard, scan, extended, released) {
            crate::keymap::Logo::Pass => {}
            crate::keymap::Logo::Swallow => return false,
            crate::keymap::Logo::Start => return self.shell.key(Key::Logo, mods),
            crate::keymap::Logo::Shortcut(key) => {
                // Win+V opens clipboard history by the text caret.
                if matches!(key, Key::Char('v' | 'V')) && !mods.shift && !self.shell.clip_open() {
                    self.shell.set_clip_anchor(self.caret_anchor());
                }
                return self.shell_shortcut(key, mods);
            }
        }
        // Print Screen (Alt+Print Screen: SysRq) is the shell's, whoever
        // has the keyboard: screenshots (#504). (Win+Print Screen came as
        // the logo key's shortcut above.)
        if crate::keymap::is_print_screen(scan, extended) {
            return !released && self.shell_shortcut(Key::PrintScreen, mods);
        }
        // Ctrl+Shift+Esc opens Task Manager, whoever has the keyboard.
        if scan == 0x01 && mods.ctrl && mods.shift {
            return !released && self.shell_shortcut(Key::Escape, mods);
        }
        // Alt+Tab is the system's, whoever has the keyboard (#841): the
        // switcher shows while Alt is held and takes every key; letting
        // Alt go brings the window picked to the front.
        match self.input.alt_tab.key(&self.input.keyboard, scan, extended, released, self.shell.switcher_allowed()) {
            crate::keymap::Switch::Pass => {}
            crate::keymap::Switch::Swallow => return false,
            crate::keymap::Switch::Tab { back, stay } => {
                // The program that had the keyboard saw Alt (and Shift)
                // go down: they come up for it now, with a key between
                // so Alt alone does not open its menu bar.
                if !self.shell.switcher_open() && self.has_programs() && !self.shell.wants_keyboard() {
                    for (vk, down) in otw_vm::shell::launcher::keys_for_program(mods) {
                        self.to_program(RawInput::Key { vk, down, ch: None, origin: None, given: None });
                    }
                }
                let mut changed = self.shell.switcher_tab(back);
                // (Ctrl+Alt+Tab: it stays with the keys let go, #854.)
                if stay {
                    changed |= self.shell.switcher_stay();
                }
                if !self.shell.switcher_open() {
                    self.input.alt_tab.closed();
                }
                return changed;
            }
            // Alt+Esc, Alt+Shift+Esc: the next window at once (#854).
            crate::keymap::Switch::Cycle { back, first } => {
                if first && self.has_programs() && !self.shell.wants_keyboard() {
                    for (vk, down) in otw_vm::shell::launcher::keys_for_program(mods) {
                        self.to_program(RawInput::Key { vk, down, ch: None, origin: None, given: None });
                    }
                }
                let (changed, window) = self.shell.switcher_cycle(back);
                if let Some((pid, hwnd)) = window {
                    self.switch_to(pid, hwnd);
                }
                return changed;
            }
            crate::keymap::Switch::Move(key) => return self.shell.switcher_key(key),
            crate::keymap::Switch::Cancel => return self.shell.switcher_cancel(),
            crate::keymap::Switch::Commit => {
                let shown = self.shell.switcher_open();
                if let Some((pid, hwnd)) = self.shell.switcher_commit() {
                    self.switch_to(pid, hwnd);
                }
                return shown;
            }
        }
        // The launcher's shortcut (Alt+Space unless the user chose other
        // keys, #589) is the shell's, whoever has the keyboard. The program
        // that had it saw the modifiers go down: they come up for it now,
        // with a key between so Alt alone does not open its menu bar.
        let launcher_key = if released { None } else { self.input.keyboard.shell_key(scan, extended).filter(|&key| self.shell.is_launcher_key(key, mods)) };
        if let Some(key) = launcher_key {
            if self.has_programs() && !self.shell.wants_keyboard() {
                for (vk, down) in otw_vm::shell::launcher::keys_for_program(mods) {
                    self.to_program(RawInput::Key { vk, down, ch: None, origin: None, given: None });
                }
            }
            return self.shell.key(key, mods);
        }
        // A program's drag hears Esc, Ctrl, Shift and Alt (#516).
        if let Some(id) = drag_program() {
            if let Some(vk) = self.input.keyboard.virtual_key(scan, extended) {
                self.to_program_id(id, RawInput::Key { vk, down: !released, ch: None, origin: None, given: None });
            }
            return false;
        }
        // The shell's drag of files hears Ctrl, Shift and Alt (what a drop
        // does: move, copy or a shortcut, #663); programs are not told of
        // them going down (Alt would open a menu bar), only of them coming
        // up, so none stays down for a program that saw it pressed before.
        if matches!(scan, 0x2A | 0x36 | 0x1D | 0x38) && self.shell.drag_modifiers(mods) && !released {
            return true;
        }
        // Esc ends it, nothing dropped, as in Explorer (#704): the program
        // it was over hears DragLeave, the one with the keyboard nothing.
        if scan == 0x01 && !released && !mods.ctrl && self.shell.cancel_file_drag() {
            return true;
        }
        let to_program = self.has_programs() && !self.shell.wants_keyboard();
        // Alt+F4 with a window in front that does not respond (#872): its
        // program would never hear the keys, so the shell asks whether to
        // close it, as for a click on the window. The program saw Alt go
        // down: it comes up for it, with a key between so Alt alone does
        // not open its menu bar once it answers again.
        if to_program && crate::keymap::is_close_window(scan, extended, released, mods) {
            if let Some(pid) = self.hung_in_front() {
                if self.shell.close_not_responding(pid) {
                    for (vk, down) in otw_vm::shell::launcher::keys_for_program(mods) {
                        self.to_program(RawInput::Key { vk, down, ch: None, origin: None, given: None });
                    }
                    return true;
                }
            }
        }
        if otw_vm::platform::env::var("OTW_TRACE_INPUT").is_ok() {
            log!("OTW kernel: [input] key {scan:#x} {} extended {extended}: to the program {to_program}, menu {}", if released { "up" } else { "down" }, self.shell.menu_open());
        }
        if to_program {
            // (Shift, Ctrl and Alt with their side: the program's key
            // message has none, GetKeyState and GetAsyncKeyState do, #830.)
            if let Some(vk) = self.input.keyboard.sided_key(scan, extended).map(|vk| if vk == 0x5C { 0x5B } else { vk }) {
                // AltGr: the left Ctrl and the right Alt for programs, as
                // Windows makes it.
                let altgr_key = scan == 0x38 && extended;
                if altgr_key && !released && self.input.keyboard.right_alt_is_altgr() {
                    self.input.altgr_ctrl = true;
                    self.to_program(RawInput::Key { vk: 0xA2, down: true, ch: None, origin: None, given: None });
                }
                // A dead key types nothing yet; one the next key does not
                // go with types before it (VK_PACKET, as SendInput's
                // characters come).
                let typing = if released { crate::keymap::Typing::default() } else { self.input.keyboard.typing(scan, extended) };
                // (In the layout of the dead key: a program that refused
                // it typed the dead key again in its own and drops this,
                // #715.)
                if let Some(before) = typing.before {
                    let origin = Some(KeyOrigin { hkl: self.input.keyboard.layout().hkl(), ..KeyOrigin::default() });
                    self.to_program(RawInput::Key { vk: 0xE7, down: true, ch: Some(before), origin, given: None });
                    self.to_program(RawInput::Key { vk: 0xE7, down: false, ch: None, origin, given: None });
                }
                // Where it came from: a program that refused a switch and
                // has another layout when it takes it types it in its own
                // (#702).
                let origin = self.input.keyboard.origin(scan, extended);
                self.to_program(RawInput::Key { vk, down: !released, ch: typing.ch, origin, given: self.input.given });
                if altgr_key && released && core::mem::take(&mut self.input.altgr_ctrl) {
                    self.to_program(RawInput::Key { vk: 0xA2, down: false, ch: None, origin: None, given: None });
                }
                if !released && crate::profile::on() {
                    self.key_at.get_or_insert(apic::now_us());
                }
            }
            return false;
        }
        if released || matches!(scan, 0x2A | 0x36 | 0x1D | 0x38) {
            return false;
        }
        let key = self.input.keyboard.shell_key(scan, extended);
        // AltGr's characters are characters, not Ctrl+Alt shortcuts.
        let typed_mods = if self.input.keyboard.altgr() { Mods { ctrl: false, alt: false, ..mods } } else { mods };
        // A dead key, or the key after one: what they type together.
        if !extended && (key.is_none() || self.input.keyboard.dead_pending()) {
            let typing = self.input.keyboard.typing(scan, extended);
            let mut handled = false;
            if let Some(before) = typing.before.and_then(char::from_u32) {
                handled |= self.shell.key(Key::Char(before), typed_mods);
            }
            return match typing.ch.and_then(char::from_u32).filter(|c| !c.is_control()) {
                Some(c) => self.shell.key(Key::Char(c), typed_mods) || handled,
                None => key.is_some_and(|key| self.shell.key(key, mods)) || handled,
            };
        }
        match key {
            Some(key @ Key::Char(_)) => self.shell.key(key, typed_mods),
            Some(key) => self.shell.key(key, mods),
            None => false,
        }
    }
}

/// The lock keys changed: every keyboard's lights, and what programs see
/// (GetKeyState's toggle bits).
fn set_lights(locks: crate::keymap::Locks) {
    io::ps2_set_lights(locks.ps2_lights());
    crate::usb::hid::set_lights(locks.usb_lights());
    otw_vm::win32::user::set_lock_toggles(locks.caps, locks.num, locks.scroll);
}

/// Make every program's active window inactive (each program's own thread
/// sends the messages).
fn deactivate_programs() {
    // The shell (OTW's own) has the foreground now.
    otw_vm::win32::foreground::set_by_user(0, 0);
    let running = RUNNING.lock().unwrap();
    for r in &running.0 {
        deactivate(r);
    }
}

/// Make a program's active window inactive (once it gives its lock up,
/// if it keeps it now: #563).
fn deactivate(r: &Running) {
    match look_state_mut(r, Look::Other) {
        Some(mut shared) => {
            if shared.gui.active_hwnd != 0 {
                shared.gui.pending_deactivate = true;
                drop(shared);
                // Its active window's thread hears it, even waiting in
                // MsgWaitForMultipleObjects (#713).
                otw_vm::win32::kobj::wake(r.pid, otw_vm::win32::kobj::KEY_MESSAGES);
            }
        }
        None => r.owed.deactivate.store(true, Ordering::Release),
    }
}

/// The pointer left program `r`'s windows for the shell or another
/// program: its watched windows get WM_MOUSELEAVE (#699), now or once it
/// gives its lock up.
fn pointer_left(r: &Running) {
    match look_state_mut(r, Look::Input) {
        Some(mut shared) => {
            let posted = otw_vm::win32::user::pointer_left_program(&mut shared.gui);
            let pid = shared.pid;
            drop(shared);
            if posted {
                otw_vm::win32::kobj::wake(pid, otw_vm::win32::kobj::KEY_MESSAGES);
            }
        }
        None => r.owed.pointer_left(),
    }
}

/// Whether a program's windows are on the desktop shown: a program put on
/// another desktop (a sandboxed one's, `sandbox::desktop`) is neither
/// drawn nor given input.
fn on_screen(r: &Running) -> bool {
    otw_vm::win32::sandbox::desktop::shown(r.pid)
}

/// Run `f` on each program's Win32 state (back to front) that is on the
/// desktop shown, under its lock (one whose lock is busy is left out);
/// `f` returning true stops.
fn each_program(why: Look, mut f: impl FnMut(&Running, &SharedState) -> bool) {
    let running = RUNNING.lock().unwrap();
    for r in &running.0 {
        if !on_screen(r) {
            continue;
        }
        let Some(shared) = look_state(r, why) else { continue };
        if f(r, &shared) {
            break;
        }
    }
}

/// The program one of whose threads is in DoDragDrop's loop, if any (read
/// without its lock, `published`).
fn drag_program() -> Option<u64> {
    RUNNING.lock().unwrap().0.iter().find(|r| r.shown.in_drag()).map(|r| r.id)
}

/// The program one of whose threads is in a menu's modal loop, if any
/// (read without its lock, `published`).
fn menu_program() -> Option<u64> {
    RUNNING.lock().unwrap().0.iter().find(|r| r.shown.in_menu()).map(|r| r.id)
}

impl Desktop {
    /// The process with the keyboard, if its window in front does not
    /// respond (#872): its lock busy for five seconds (#563), or the
    /// window's thread stopped looking for messages.
    fn hung_in_front(&self) -> Option<u32> {
        let id = self.keyboard_program_id()?;
        let now = otw_vm::win32::procs::now();
        let front = otw_vm::win32::foreground::current().hwnd;
        let running = RUNNING.lock().unwrap();
        let r = running.0.iter().find(|r| r.id == id)?;
        let hung = match look_state(r, Look::Input) {
            Some(shared) => otw_vm::win32::procs::front_window_hung(&shared, front, now).then_some(shared.pid),
            None => self.kept.get(&r.id).is_some_and(|k| k.hung(otw_vm::win32::procs::heartbeat_of(r.pid).as_deref(), Some(front), None, now)).then_some(r.pid),
        };
        hung
    }

    /// The process whose window at (x, y) does not respond, if it does
    /// not: one whose windows are drawn as they last were, its lock busy
    /// for five seconds (#563), or one that stopped looking for messages.
    fn hung_at(&self, x: i32, y: i32) -> Option<u32> {
        let now = otw_vm::win32::procs::now();
        let running = RUNNING.lock().unwrap();
        for r in running.0.iter().rev() {
            if !on_screen(r) {
                continue;
            }
            let Some(shared) = look_state(r, Look::Input) else {
                if let Some(k) = self.kept.get(&r.id).filter(|k| k.view.contains(x, y)) {
                    return k.hung(otw_vm::win32::procs::heartbeat_of(r.pid).as_deref(), None, Some((x, y)), now).then_some(r.pid);
                }
                continue;
            };
            if let Some(hwnd) = top_level_at(&shared.gui, x, y) {
                let thread = shared.gui.window(hwnd).map_or(0, |w| w.thread);
                return shared.procs.heartbeat.hung(thread, now).then_some(shared.pid);
            }
        }
        None
    }
}

/// Whether a program changed what it shows since the last look (set by
/// drawing in a window and by changes to windows, `GuiState::mark_dirty`;
/// cleared here). Asked every step until one did, without the programs'
/// locks: taking them (even only when free, #176) to read the flag was
/// most of the desktop's holds of VLC's lock, once a millisecond between
/// its frames (#270).
fn programs_changed() -> bool {
    let running = RUNNING.lock().unwrap();
    let mut changed = ENDED.swap(false, Ordering::AcqRel);
    for r in &running.0 {
        changed |= r.shown.take_changed();
    }
    changed
}

/// Copy `background` into `frame` outside the rectangles (x0, y0, x1, y1)
/// windows will cover.
fn copy_uncovered(frame: &mut Surface, background: &Surface, covered: &[(i32, i32, i32, i32)]) {
    let width = frame.width;
    let mut spans: Vec<(i32, i32)> = Vec::new();
    for y in 0..frame.height {
        spans.clear();
        spans.extend(covered.iter().filter(|c| y >= c.1 && y < c.3).map(|c| (c.0.max(0), c.2.min(width))));
        spans.sort_unstable();
        let row = (y * width) as usize;
        let mut x = 0;
        for &(start, end) in spans.iter().chain(core::iter::once(&(width, width))) {
            if start > x {
                frame.pixels[row + x as usize..row + start as usize].copy_from_slice(&background.pixels[row + x as usize..row + start as usize]);
            }
            x = x.max(end);
        }
    }
}

/// The pixels on the screen (without the pointer) as the framebuffer has
/// them, `width` to a row: the desktop's [`ScreenCopy`] writes them, and a
/// program reading from the screen DC reads them ([`read_shown`], #919).
/// Never held while waiting for a program's lock.
struct Shown {
    width: usize,
    height: usize,
    bgr: bool,
    pixels: Vec<u32>,
    /// Where the framebuffer is mapped (the About page reads its
    /// mapping's memory type, #1770).
    framebuffer: usize,
}

static SHOWN: otw_vm::platform::sync::Mutex<Shown> = otw_vm::platform::sync::Mutex::new(Shown { width: 0, height: 0, bgr: true, pixels: Vec::new(), framebuffer: 0 });

/// The screen as shown, for a program's reads from the screen DC
/// (`GdiState::shown`): `surface` becomes the screen's size and gets its
/// pixels of `rows` as 0x00RRGGBB. Called on the program's thread, with
/// its lock.
fn read_shown(surface: &mut Surface, rows: core::ops::Range<i32>) {
    let shown = SHOWN.lock().unwrap();
    // (0xFF00_0000 before the first frame: black.)
    otw_vm::win32::gdi::screen::shown_rows(surface, rows, (shown.width, shown.height), shown.bgr, &shown.pixels);
}

/// What is on the screen (without the pointer), so that a frame writes only
/// the rows that changed, and the pointer moves without a frame. Its copy
/// of the pixels is [`SHOWN`]'s.
struct ScreenCopy {
    framebuffer: *mut u32,
    width: usize,
    height: usize,
    stride: usize,
    bgr: bool,
    row: Vec<u32>,
    pointer: (i32, i32),
    pointer_now: Pointer,
    /// Night light's warming at scan-out (#551): None when off.
    tint: Option<otw_vm::shell::night::Tint>,
}

impl ScreenCopy {
    fn new(info: &crate::vga::Screen) -> Self {
        // Nothing matches: the first frame is written whole.
        *SHOWN.lock().unwrap() = Shown { width: info.width, height: info.height, bgr: info.bgr, pixels: vec![0xFF00_0000; info.width * info.height], framebuffer: info.framebuffer as usize };
        Self {
            framebuffer: info.framebuffer,
            width: info.width,
            height: info.height,
            stride: info.stride,
            bgr: info.bgr,
            row: vec![0; info.width],
            pointer: (-100, -100),
            pointer_now: Shape::Arrow.into(),
            tint: None,
        }
    }

    /// Night light at `strength` (0: off): when it changed, the whole
    /// screen is sent again through the new warming, from the untinted
    /// copy ([`SHOWN`], which stays as it is).
    /// Night light's strength on the screen (0: off).
    fn night(&self) -> u8 {
        self.tint.as_ref().map_or(0, |t| t.strength)
    }

    fn set_night(&mut self, strength: u8, pointer: (i32, i32), shape: Pointer) {
        if self.night() == strength {
            return;
        }
        self.tint = (strength > 0).then(|| otw_vm::shell::night::Tint::new(strength));
        let shown = SHOWN.lock().unwrap();
        for y in 0..self.height {
            self.write_row(&shown.pixels, y, 0, self.width);
        }
        self.move_pointer_over(&shown.pixels, pointer, shape);
    }

    /// Show `frame`; returns how many rows and pixels changed.
    fn show(&mut self, frame: &Surface, pointer: (i32, i32), shape: Pointer) -> (usize, usize) {
        let _tag = crate::profile::on().then(|| crate::sched::tagged(crate::profile::tag("[desktop show]")));
        let width = self.width.min(frame.width as usize);
        let (mut changed, mut pixels) = (0, 0);
        let mut shown = SHOWN.lock().unwrap();
        for y in 0..self.height.min(frame.height as usize) {
            let source = &frame.pixels[y * frame.width as usize..][..width];
            // The frame is 0x00RRGGBB: as it is for a BGR screen, swapped
            // for RGB.
            let copy = &mut shown.pixels[y * self.width..][..width];
            if !self.bgr {
                for (target, &p) in self.row.iter_mut().zip(source) {
                    *target = (p & 0xFF) << 16 | (p & 0xFF00) | (p >> 16 & 0xFF);
                }
            }
            let new = if self.bgr { source } else { &self.row[..width] };
            // Only the part of the row that changed goes to the
            // framebuffer (a window dragged: its width, not the screen's,
            // #1770).
            let Some((x0, x1)) = frames::changed_span(new, copy) else { continue };
            copy[x0..x1].copy_from_slice(&new[x0..x1]);
            self.write_row(&shown.pixels, y, x0, x1);
            changed += 1;
            pixels += x1 - x0;
        }
        // The rows under the old pointer may not have changed: restore them.
        self.move_pointer_over(&shown.pixels, pointer, shape);
        (changed, pixels)
    }

    /// Show only `rect` of `frame` (a caret's blink, #647), and the
    /// pointer over it.
    fn show_rect(&mut self, frame: &Surface, rect: Rect, pointer: (i32, i32), shape: Pointer) {
        let x0 = rect.left.clamp(0, self.width.min(frame.width as usize) as i32) as usize;
        let x1 = rect.right.clamp(0, self.width.min(frame.width as usize) as i32) as usize;
        let mut shown = SHOWN.lock().unwrap();
        if x1 > x0 {
            for y in rect.top.max(0) as usize..(rect.bottom.max(0) as usize).min(self.height).min(frame.height as usize) {
                let source = &frame.pixels[y * frame.width as usize + x0..][..x1 - x0];
                let copy = &mut shown.pixels[y * self.width + x0..][..x1 - x0];
                if self.bgr {
                    copy.copy_from_slice(source);
                } else {
                    for (target, &p) in copy.iter_mut().zip(source) {
                        *target = (p & 0xFF) << 16 | (p & 0xFF00) | (p >> 16 & 0xFF);
                    }
                }
                self.write_row(&shown.pixels, y, x0, x1);
            }
        }
        self.move_pointer_over(&shown.pixels, pointer, shape);
    }

    /// Put back what was under the pointer and draw it at `pointer` with
    /// `shape`.
    fn move_pointer(&mut self, pointer: (i32, i32), shape: Pointer) {
        let shown = SHOWN.lock().unwrap();
        self.move_pointer_over(&shown.pixels, pointer, shape);
    }

    /// [`move_pointer`](Self::move_pointer) over the screen's `pixels`
    /// ([`SHOWN`]'s, which the caller holds).
    fn move_pointer_over(&mut self, pixels: &[u32], pointer: (i32, i32), shape: Pointer) {
        self.restore_pointer_area(pixels);
        self.pointer = pointer;
        self.pointer_now = shape;
        self.draw_pointer(pixels);
    }

    fn write_row(&self, pixels: &[u32], y: usize, x0: usize, x1: usize) {
        debug_assert!(y * self.width + x1 <= pixels.len());
        if let Some(tint) = &self.tint {
            // Warmed on the way: the pixels themselves stay untinted.
            let source = &pixels[y * self.width + x0..y * self.width + x1];
            for (i, &p) in source.iter().enumerate() {
                unsafe { *self.framebuffer.add(y * self.stride + x0 + i) = tint.pixel(p, self.bgr) };
            }
            return;
        }
        unsafe {
            core::ptr::copy_nonoverlapping(
                pixels.as_ptr().add(y * self.width + x0),
                self.framebuffer.add(y * self.stride + x0),
                x1 - x0,
            );
        }
    }

    fn restore_pointer_area(&self, pixels: &[u32]) {
        let (x0, y0, x1, y1) = self.pointer_now.bounds(self.pointer);
        let x0 = x0.clamp(0, self.width as i32) as usize;
        let x1 = x1.clamp(0, self.width as i32) as usize;
        for y in y0.max(0)..y1.min(self.height as i32) {
            if x1 > x0 {
                self.write_row(pixels, y as usize, x0, x1);
            }
        }
    }

    fn draw_pointer(&self, pixels: &[u32]) {
        let (width, height) = (self.width as i32, self.height as i32);
        // The screen's pixels are 0x00RRGGBB on a BGR screen, swapped on
        // an RGB one: the pointer's images (a drag image's colours, a
        // program's cursor) are drawn over them as 0x00RRGGBB.
        let swap = |p: u32| if self.bgr { p } else { (p & 0xFF) << 16 | (p & 0xFF00) | (p >> 16 & 0xFF) };
        let below = |x: i32, y: i32| {
            if x >= 0 && x < width && y >= 0 && y < height {
                swap(pixels[y as usize * self.width + x as usize])
            } else {
                0
            }
        };
        self.pointer_now.draw(self.pointer, below, |x, y, colour| {
            if x >= 0 && x < width && y >= 0 && y < height {
                let pixel = match &self.tint {
                    Some(tint) => tint.pixel(swap(colour), self.bgr),
                    None => swap(colour),
                };
                unsafe { *self.framebuffer.add(y as usize * self.stride + x as usize) = pixel };
            }
        });
    }
}

/// How long frames take, reported now and then.
#[derive(Default)]
struct FrameStats {
    frames: u64,
    paint_us: u64,
    show_us: u64,
    rows: u64,
}

impl FrameStats {
    fn add(&mut self, paint_us: u64, show_us: u64, rows: usize) {
        self.frames += 1;
        self.paint_us += paint_us;
        self.show_us += show_us;
        self.rows += rows as u64;
        if self.frames % 200 == 1 && crate::profile::on() {
            log!(
                "OTW kernel: frames: {} so far; on average {} us painting, {} us showing, {} rows changed",
                self.frames,
                self.paint_us / self.frames,
                self.show_us / self.frames,
                self.rows / self.frames
            );
        }
    }
}

/// Whether a program shows a top-level window the user can see (WiX
/// Burn's elevated engine has only a WS_VISIBLE window of size 0 x 0, #135).
fn has_window(gui: &otw_vm::win32::GuiState) -> bool {
    otw_vm::win32::published::shows_a_window(gui)
}
