//! Consoles: the text windows console programs read from and write to,
//! shared by every process attached to one (a shell and the programs it
//! starts), and the console API (`AllocConsole`, `WriteConsole`,
//! `ReadConsoleInput`, `GetConsoleScreenBufferInfo`, `SetConsoleMode`,
//! `SetConsoleCtrlHandler`, ConPTY's `CreatePseudoConsole`, ...).
//!
//! A console is its input (the keys typed, and the line a read in line
//! mode is editing) and its screen buffers (`screen`). It lives here, for
//! all processes, behind a lock; the window that shows it belongs to a
//! process of its own, OTW's console host (`host`), as on Windows.
//!
//! A process is attached to at most one console. Its standard handles
//! then mean the console's input and active screen buffer: OTW names them
//! inside by the standard values (`STD_INPUT`..), and GetStdHandle gives
//! the program handles of their own (`STD_HANDLES`), as Windows does
//! (`std1231.c`, #1244): the handle calls (WriteFile, GetFileType, ...)
//! take either, the console calls (GetConsoleMode, WriteConsole, ...)
//! refuse the values with ERROR_INVALID_HANDLE. A process attached to
//! none writes them to OTW's own output (the headless runner's standard
//! output, the kernel's log), as before consoles existed, and its
//! GetStdHandle answers the values.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod calls;
mod cancel;
pub mod cmdhost;
pub mod codepage;
pub mod condrv;
pub mod conio;
mod groups;
pub use groups::group_of;
pub mod host;
pub mod input;
pub mod pseudo;
pub mod reads;
pub mod screen;
mod unusable;
pub mod vt;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

pub use cancel::cancel_reads;
use cancel::Zombie;
use input::{Edit, Key, LineEditor, Record};
use reads::{input_came, reading, Stop, Waited, Wants};
use screen::{Cell, Screen};

pub const STD_INPUT: u32 = -10i32 as u32;
pub const STD_OUTPUT: u32 = -11i32 as u32;
pub const STD_ERROR: u32 = -12i32 as u32;

/// Handles to consoles beyond the standard ones (`CONOUT$`, new screen
/// buffers) are numbered from here (after `STD_HANDLES`).
const FIRST_HANDLE: u32 = 0x0CC0_0000;

/// The handles GetStdHandle answers for a console's input, output and
/// error (#1244): the same as the values -10, -11, -12 to every call but
/// the console calls, which refuse the values as Windows does.
pub const STD_HANDLES: [u32; 3] = [FIRST_HANDLE + 4, FIRST_HANDLE + 8, FIRST_HANDLE + 0xC];

/// Which of `STD_HANDLES` `handle` is.
pub fn std_handle_index(handle: u32) -> Option<usize> {
    STD_HANDLES.iter().position(|&h| h == handle)
}

pub const CTRL_C_EVENT: u32 = 0;
pub const CTRL_BREAK_EVENT: u32 = 1;
pub const CTRL_CLOSE_EVENT: u32 = 2;
/// The user logs off (#559): console programs get it as the session ends.
pub const CTRL_LOGOFF_EVENT: u32 = 5;
/// The computer shuts down.
pub const CTRL_SHUTDOWN_EVENT: u32 = 6;

/// Whether ctrl event `event` ends the process whatever it does (its
/// console closes, its user logs off, the computer shuts down), as
/// opposed to Ctrl+C and Ctrl+Break, which a program may take.
pub fn ends_process(event: u32) -> bool {
    matches!(event, CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT | CTRL_SHUTDOWN_EVENT)
}
/// How a process Ctrl+C ends ends (`STATUS_CONTROL_C_EXIT`).
pub const STATUS_CONTROL_C_EXIT: u32 = 0xC000_013A;

const DETACHED_PROCESS: u32 = 0x8;
const CREATE_NEW_CONSOLE: u32 = 0x10;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_GEN_FAILURE: u32 = 31;
pub(in crate::win32) const ERROR_OPERATION_ABORTED: u32 = 995;

/// The size of a new console: its buffer and its window (as Windows 10).
pub const DEFAULT_COLUMNS: i32 = 120;
pub const DEFAULT_LINES: i32 = 30;
pub const DEFAULT_HEIGHT: i32 = 3000;

#[derive(Debug)]
pub struct Console {
    pub id: u32,
    pub title: Vec<u16>,
    pub original_title: Vec<u16>,
    pub input: VecDeque<Record>,
    pub input_mode: u32,
    pub editor: LineEditor,
    /// What was typed and not yet read (the rest of a line a short read
    /// left).
    pub ready: VecDeque<u16>,
    pub screens: BTreeMap<u32, Screen>,
    pub active: u32,
    next_screen: u32,
    pub input_cp: u32,
    pub output_cp: u32,
    /// The start of a UTF-8 character a write cut short.
    utf8: Vec<u8>,
    /// WriteConsoleInputA's lead byte of a double-byte code page, waiting
    /// for the record with the character's second byte (#935).
    input_lead: Option<u8>,
    /// The bytes of a character ReadConsoleInputA or PeekConsoleInputA
    /// had no room for: the records the next A read or peek begins with
    /// (#935, #951; [`Console::narrow_records`]).
    input_rest: VecDeque<Record>,
    /// The bytes of characters ReadConsoleA or ReadFile had no room for:
    /// what the next such read begins with (#951).
    read_rest: VecDeque<u8>,
    /// The window showing it (in the host's process), when there is one.
    pub window: u32,
    /// The host process, once started; whether one was asked for.
    pub host: Option<u32>,
    pub wants_host: bool,
    /// ConPTY's: it has no window, and a terminal shows it through pipes.
    pub pseudo: Option<pseudo::Pseudo>,
    /// Ctrl+C was pressed: the read under way ends.
    pub interrupted: bool,
    /// How many reads of text are under way, also those whose thread is off
    /// the CPU (Ctrl+C ends only those; `cancel`).
    pub readers: u32,
    /// The process whose read has the line in `editor` half typed (0:
    /// none has).
    line_of: u32,
    /// Processes that were attached (it closes when the last one goes).
    pub ever_attached: bool,
    pub closed: bool,
    /// The read a cancelled call left, which takes what comes next, and
    /// the process that made it (`cancel`, #1579).
    zombie: Option<(Zombie, u32)>,
}

impl Console {
    fn new(id: u32, title: &str) -> Self {
        let mut screens = BTreeMap::new();
        screens.insert(1, Screen::new(DEFAULT_COLUMNS, DEFAULT_HEIGHT, DEFAULT_COLUMNS, DEFAULT_LINES));
        let title: Vec<u16> = title.encode_utf16().collect();
        Self {
            id,
            original_title: title.clone(),
            title,
            input: VecDeque::new(),
            input_mode: input::ENABLE_PROCESSED_INPUT
                | input::ENABLE_LINE_INPUT
                | input::ENABLE_ECHO_INPUT
                | input::ENABLE_MOUSE_INPUT
                | input::ENABLE_INSERT_MODE
                | input::ENABLE_QUICK_EDIT_MODE
                | input::ENABLE_EXTENDED_FLAGS,
            editor: LineEditor::default(),
            ready: VecDeque::new(),
            screens,
            active: 1,
            next_screen: 2,
            input_cp: codepage::OEM,
            output_cp: codepage::OEM,
            utf8: Vec::new(),
            input_lead: None,
            input_rest: VecDeque::new(),
            read_rest: VecDeque::new(),
            window: 0,
            host: None,
            wants_host: false,
            pseudo: None,
            interrupted: false,
            readers: 0,
            line_of: 0,
            ever_attached: false,
            closed: false,
            zombie: None,
        }
    }

    pub fn screen(&self) -> &Screen {
        &self.screens[&self.active]
    }

    pub fn screen_mut(&mut self) -> &mut Screen {
        self.screens.get_mut(&self.active).expect("the active screen buffer")
    }

    /// Text written to screen buffer `screen` (in UTF-16), and what the
    /// program asked the terminal to answer, typed into the input.
    pub fn write(&mut self, screen: u32, text: &[u16]) {
        let Some(buffer) = self.screens.get_mut(&screen) else { return };
        buffer.write(text);
        let replies = std::mem::take(&mut buffer.replies);
        if let Some(title) = buffer.title.take() {
            self.title = title.encode_utf16().collect();
        }
        for unit in replies {
            self.input.push_back(Record::Key(Key::char(unit)));
        }
    }

    /// Bytes in the output code page as UTF-16.
    pub fn decode_output(&mut self, bytes: &[u8]) -> Vec<u16> {
        codepage::decode(self.output_cp, bytes, &mut self.utf8)
    }

    /// A record WriteConsoleInputA was given, its character a byte of
    /// the input code page, as the record the console keeps; None for a
    /// double-byte code page's lead byte, which waits for the record
    /// after it (in another call too, and through
    /// FlushConsoleInputBuffer): the two are one record. As Windows
    /// Server 2025's console did it (oemfit.py's N lines, windows-oracle
    /// run 50482772179; #935):
    /// - only the low byte of the record's character counts ("N 65001
    ///   high-word wcia 1 | peekw 1 : 0041" of 0x1141, "N 932 pair-word
    ///   ... f8f0" of 0x82A0);
    /// - in code page 65001 a byte outside ASCII is U+FFFD, the bytes of
    ///   a character's UTF-8 form each ("N 65001 utf8 wcia 2 | peekw 2 :
    ///   fffd fffd");
    /// - any other code page: the byte's character ("N 437 82 ... 00e9",
    ///   "N 437 01 ... 0001", "N 932 kana ... ff71"), and of a lead byte
    ///   and the byte after it the two bytes' ("N 932 pair wcia 1 | peekw
    ///   1 : 3042", "N 932 lead wcia 0 | peekw 0 :", then "N 932 lead
    ///   wcia 1 | peeka 2 : 0082 0082"), the default character when they
    ///   are none ("N 932 lead-letter ... 30fb").
    fn wide_record(&mut self, record: Record) -> Option<Record> {
        let Record::Key(mut key) = record else { return Some(record) };
        let byte = key.ch as u8;
        let cp = self.input_cp;
        key.ch = match (crate::win32::unicode::dbcs(cp), self.input_lead.take()) {
            (Some(table), Some(lead)) => table.next(&[lead, byte]).unit,
            (Some(table), None) if table.is_lead(byte) => {
                self.input_lead = Some(byte);
                return None;
            }
            _ => codepage::decode_cell(cp, byte),
        };
        Some(Record::Key(key))
    }

    /// Up to `length` records for ReadConsoleInputA (PeekConsoleInputA
    /// with `keep`: they stay): a key's character as its byte in the
    /// input code page, and a record for each byte when it has more than
    /// one ("N 932 w-kana wciw 1 | peeka 2 : 0082 00a0", "N 65001 w-han
    /// wciw 1 | peeka 3 : 00e4 00b8 00ad"); a character the code page
    /// lacks is its best fit or '?' ("N 932 w-e9 ... 0065", "N 437 w-kana
    /// ... 003f"), half a surrogate pair as well (in 65001 U+FFFD's three
    /// bytes: "N 65001 w-pair wciw 2 | peeka 6 : 00ef 00bf 00bd 00ef 00bf
    /// 00bd"), oemfit.py's N lines, #935.
    ///
    /// With no room for all of a character's bytes (#951, the M lines,
    /// testdata/console-input-cuts-windows.txt), as Windows Server 2025's
    /// console does it: the bytes left over from an earlier A read or
    /// peek come first (a read takes them, a peek leaves them), then
    /// records are converted while there is room, and the bytes past the
    /// room go to the end of those left over: a peek's too ("pa1 1 : 0092
    /// | pa2 2 : 0086 0092"), though its records stay. They are not
    /// events (GetNumberOfConsoleInputEvents), FlushConsoleInputBuffer
    /// leaves them, and a W read or peek, or a read of text, drops them.
    fn narrow_records(&mut self, length: usize, keep: bool) -> Vec<Record> {
        let cp = self.input_cp;
        let mut out: Vec<Record> = match keep {
            true => self.input_rest.iter().take(length).copied().collect(),
            false => {
                let served = self.input_rest.len().min(length);
                self.input_rest.drain(..served).collect()
            }
        };
        let mut taken = 0;
        for record in &self.input {
            if out.len() >= length {
                break;
            }
            taken += 1;
            let Record::Key(key) = *record else {
                out.push(*record);
                continue;
            };
            for byte in codepage::encode(cp, &[key.ch]) {
                out.push(Record::Key(input::Key { ch: u16::from(byte), ..key }));
            }
        }
        if out.len() > length {
            self.input_rest.extend(out.drain(length..));
        }
        if !keep {
            self.input.drain(..taken);
        }
        out
    }

    /// The same, with what WriteConsoleA says it wrote
    /// (`codepage::decode_written`).
    pub fn decode_written(&mut self, bytes: &[u8]) -> (Vec<u16>, usize) {
        codepage::decode_written(self.output_cp, bytes, &mut self.utf8)
    }

    /// A key typed into the console: Ctrl+C and Ctrl+Break (in processed
    /// mode) go to the attached processes instead.
    pub fn type_key(&mut self, key: Key) -> Option<u32> {
        if key.down && key.ctrl() && key.vk == 0x03 {
            self.interrupted = self.readers > 0;
            return Some(CTRL_BREAK_EVENT);
        }
        let ctrl_c = key.ctrl() && (key.vk == b'C' as u16 || key.ch == 3);
        if ctrl_c && self.input_mode & input::ENABLE_PROCESSED_INPUT != 0 {
            if key.down {
                self.interrupted = self.readers > 0;
                return Some(CTRL_C_EVENT);
            }
            return None;
        }
        self.input.push_back(Record::Key(key));
        None
    }

    /// Typed text (a paste): each character as a key going down and up.
    pub fn type_text(&mut self, text: &[u16]) {
        for &unit in text {
            let unit = if unit == 0x0A { 0x0D } else { unit };
            let key = Key::char(unit);
            self.input.push_back(Record::Key(key));
            self.input.push_back(Record::Key(Key { down: false, ..key }));
        }
    }
}

/// What a process has to do with consoles.
#[derive(Debug, Default)]
struct Process {
    console: Option<u32>,
    /// Its `SetConsoleCtrlHandler` routines, the last one first called.
    handlers: Vec<u64>,
    /// `SetConsoleCtrlHandler(NULL, TRUE)`: Ctrl+C is ignored.
    ignore_ctrl_c: bool,
    /// Ctrl events for it, not yet handled.
    events: VecDeque<u32>,
    /// Exit code produced by `OTW_CtrlRoutine` when unhandled.
    exit_code: Option<u32>,
    /// Handled in Rust (OTW's own programs): events only wake its reads.
    internal: bool,
    /// The process that made it, and the process group it is in (0: its
    /// maker's is not known), `groups`.
    parent: u32,
    group: u32,
}

/// What a console handle names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Input(u32),
    Screen(u32, u32),
}

/// What a new process does about a console, decided when its parent
/// created it.
#[derive(Clone, Debug)]
struct Starting {
    parent_console: Option<u32>,
    flags: u32,
    hidden: bool,
    /// STARTUPINFO's lpTitle, for a console the program gets.
    title: Option<String>,
    /// PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE: the console it starts in
    /// (#2230).
    pseudo: Option<u32>,
}

#[derive(Debug, Default)]
pub struct State {
    pub consoles: BTreeMap<u32, Console>,
    processes: HashMap<u32, Process>,
    handles: HashMap<(u32, u32), Target>,
    /// The handles of `handles` that are inherited (DuplicateHandle with
    /// bInheritHandle, SetHandleInformation).
    inheritable: HashSet<(u32, u32)>,
    /// The handles of `handles` CreateFile opened without
    /// FILE_FLAG_OVERLAPPED (`CONIN$`, `CONOUT$`), and their duplicates:
    /// CreateIoCompletionPort refuses them (#1251). The standard handles
    /// and the rest bind, as before.
    synchronous: HashSet<(u32, u32)>,
    /// The open console each handle is: a handle and its duplicates share
    /// one (made when first needed).
    opens: HashMap<(u32, u32), u32>,
    next_open: u32,
    /// Opens bound to a completion port: binding one again, through any of
    /// its handles, is refused (`eof1191.c share1258`, #1258).
    bound: HashSet<u32>,
    starting: HashMap<u32, Starting>,
    /// The C library calls of several reads under way, by process and
    /// thread (`calls`, #2633).
    calls: HashMap<(u32, u32), calls::Call>,
    next_console: u32,
    next_handle: u32,
}

fn state() -> MutexGuard<'static, State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(State::default())).lock().unwrap_or_else(|p| p.into_inner())
}

/// Work on the consoles.
pub fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    f(&mut state())
}

/// How many ctrl events wait to be handled, in all processes (so that a
/// call can tell at once there are none).
static PENDING: AtomicUsize = AtomicUsize::new(0);
/// Consoles get windows (the desktop is there to show them).
static WINDOWS: AtomicBool = AtomicBool::new(false);

/// Consoles get windows from now on: the kernel's desktop says so.
pub fn enable_windows() {
    WINDOWS.store(true, Ordering::SeqCst);
}

pub fn windows_enabled() -> bool {
    WINDOWS.load(Ordering::SeqCst) || std::env::var_os("OTW_CONSOLE_WINDOWS").is_some()
}

fn trace() -> bool {
    std::env::var_os("OTW_TRACE_CONSOLE").is_some()
}

impl State {
    /// A new console, with no process yet.
    pub fn create(&mut self, title: &str) -> u32 {
        self.next_console += 1;
        let id = self.next_console;
        self.consoles.insert(id, Console::new(id, title));
        id
    }

    pub fn attach(&mut self, pid: u32, console: u32) {
        let process = self.processes.entry(pid).or_default();
        process.console = Some(console);
        if let Some(c) = self.consoles.get_mut(&console) {
            c.ever_attached = true;
        }
    }

    pub fn detach(&mut self, pid: u32) {
        if let Some(process) = self.processes.get_mut(&pid) {
            process.console = None;
        }
        self.consoles.values_mut().for_each(|c| c.left_by(pid));
        self.handles.retain(|&(owner, _), _| owner != pid);
        self.inheritable.retain(|&(owner, _)| owner != pid);
        self.synchronous.retain(|&(owner, _)| owner != pid);
        let handles: Vec<u32> = self.opens.keys().filter(|&&(owner, _)| owner == pid).map(|&(_, handle)| handle).collect();
        for handle in handles {
            self.forget_open(pid, handle);
        }
    }

    /// The open console `pid`'s `handle` is (one of its own until it is
    /// duplicated).
    fn open_of(&mut self, pid: u32, handle: u32) -> u32 {
        if let Some(&open) = self.opens.get(&(pid, handle)) {
            return open;
        }
        self.next_open += 1;
        self.opens.insert((pid, handle), self.next_open);
        self.next_open
    }

    /// `pid`'s `handle` is closed: its open console's binding goes with
    /// its last handle.
    fn forget_open(&mut self, pid: u32, handle: u32) {
        if let Some(open) = self.opens.remove(&(pid, handle)) {
            if !self.opens.values().any(|&other| other == open) {
                self.bound.remove(&open);
            }
        }
    }

    pub fn console_of(&self, pid: u32) -> Option<u32> {
        self.processes.get(&pid).and_then(|p| p.console).filter(|c| self.consoles.get(c).is_some_and(|c| !c.closed))
    }

    /// The live processes attached to a console.
    pub fn processes_of(&self, console: u32) -> Vec<u32> {
        let mut pids: Vec<u32> = self.processes.iter().filter(|(_, p)| p.console == Some(console)).map(|(&pid, _)| pid).collect();
        pids.sort_unstable();
        pids
    }

    /// What handle `handle` of process `pid` names, if a console.
    pub fn target(&self, pid: u32, handle: u32) -> Option<Target> {
        let console = self.console_of(pid);
        let handle = std_handle_index(handle).map_or(handle, |i| [STD_INPUT, STD_OUTPUT, STD_ERROR][i]);
        match handle {
            STD_INPUT => console.map(Target::Input),
            STD_OUTPUT | STD_ERROR => console.map(|c| Target::Screen(c, self.consoles[&c].active)),
            _ => self.handles.get(&(pid, handle)).copied().filter(|t| {
                let id = match t {
                    Target::Input(c) | Target::Screen(c, _) => *c,
                };
                self.consoles.get(&id).is_some_and(|c| !c.closed)
            }),
        }
    }

    fn new_handle(&mut self, pid: u32, target: Target) -> u32 {
        self.next_handle += 4;
        let handle = FIRST_HANDLE + 0xC + self.next_handle;
        self.handles.insert((pid, handle), target);
        handle
    }

    /// Queue ctrl event `event` for every process of `console` (or the one
    /// `only`), returning the guest PIDs that should be interrupted.
    fn raise_targets(&mut self, console: u32, event: u32, only: Option<u32>) -> Vec<u32> {
        let pids = self.processes_of(console);
        let mut targets = Vec::new();
        for pid in pids {
            if only.is_some_and(|o| o != pid) {
                continue;
            }
            let process = self.processes.get_mut(&pid).expect("attached");
            if event == CTRL_C_EVENT && process.ignore_ctrl_c {
                continue;
            }
            process.events.push_back(event);
            PENDING.fetch_add(1, Ordering::SeqCst);
            if !process.internal {
                targets.push(pid);
            }
        }
        targets
    }

    #[cfg(test)]
    fn raise(&mut self, console: u32, event: u32, only: Option<u32>) {
        let _ = self.raise_targets(console, event, only);
    }
}

fn raise_for(console: u32, event: u32, only: Option<u32>) {
    woken(console, with(|s| s.raise_targets(console, event, only)));
}

/// Ctrl events were queued for the processes `targets` of `console`: they
/// are interrupted, and what waits looks again (the console's reads too:
/// the event ends them).
fn woken(console: u32, targets: Vec<u32>) {
    for pid in targets {
        crate::kernel::memory::interrupt_process(pid);
    }
    crate::win32::kobj::TERMINATIONS.fetch_add(1, Ordering::SeqCst);
    input_came(console);
}

/// Raise a ctrl event in the processes of a console (the host's Ctrl+C).
pub fn raise(console: u32, event: u32) {
    raise_for(console, event, None);
}

/// Raise ctrl event `event` in process `pid` alone (the session ending:
/// CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT). False when it has no console
/// (open) to get one through.
pub fn raise_to(pid: u32, event: u32) -> bool {
    let Some(console) = console_of(pid) else { return false };
    raise_for(console, event, Some(pid));
    true
}

/// Whether any process has a ctrl event queued.
pub fn has_pending() -> bool {
    PENDING.load(Ordering::Relaxed) != 0
}

/// The console process `pid` is attached to.
pub fn console_of(pid: u32) -> Option<u32> {
    with(|s| s.console_of(pid))
}

/// The console whose input handle `handle` of process `pid` names, if one.
pub fn input_of(pid: u32, handle: u32) -> Option<u32> {
    with(|s| match s.target(pid, handle) {
        Some(Target::Input(console)) => Some(console),
        _ => None,
    })
}

/// Whether `handle` of process `pid` names a console screen buffer (its
/// output): never signalled for a wait (#1373).
pub fn is_screen(pid: u32, handle: u32) -> bool {
    with(|s| matches!(s.target(pid, handle), Some(Target::Screen(..))))
}

/// Whether input waits in console `console` (a record, or a character put
/// back): what its input handle being signalled means.
pub fn input_waiting(console: u32) -> bool {
    with(|s| s.consoles.get(&console).is_some_and(|c| !c.input.is_empty() || !c.ready.is_empty()))
}

fn pid(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().pid
}

/// Process `pid` ended: it leaves its console.
pub fn process_ended(pid: u32) {
    pseudo::close_made_by(pid);
    with(|s| {
        s.detach(pid);
        s.calls.retain(|&(owner, _), _| owner != pid);
        if let Some(p) = s.processes.remove(&pid) {
            PENDING.fetch_sub(p.events.len().min(PENDING.load(Ordering::SeqCst)), Ordering::SeqCst);
        }
    });
    cancel::process_ended(pid);
    condrv::process_ended(pid);
}

/// Whether a console still has a live process attached (one that ended
/// without saying so counts as gone).
pub fn has_processes(console: u32) -> bool {
    let pids = with(|s| s.processes_of(console));
    let alive: Vec<u32> = pids.iter().copied().filter(|&pid| crate::win32::kobj::exit_code(pid).is_none()).collect();
    if alive.len() != pids.len() {
        for pid in pids.iter().filter(|p| !alive.contains(p)) {
            process_ended(*pid);
        }
    }
    !alive.is_empty()
}

/// Mark process `pid` as one of OTW's own programs: ctrl events do not end
/// it (it sees them in its reads).
pub fn set_internal(pid: u32) {
    with(|s| s.processes.entry(pid).or_default().internal = true);
}

/// Whether ctrl events came for process `ctx` (one of OTW's own) since
/// it last asked; they are handled.
pub fn take_events(ctx: &ApiContext) -> bool {
    !take_event_list(ctx).is_empty()
}

/// The ctrl events that came for process `ctx` (one of OTW's own) since
/// it last asked, oldest first; they are handled.
pub fn take_event_list(ctx: &ApiContext) -> Vec<u32> {
    let me = pid(ctx);
    with(|s| {
        let Some(p) = s.processes.get_mut(&me) else { return Vec::new() };
        let events: Vec<u32> = p.events.drain(..).collect();
        PENDING.fetch_sub(events.len().min(PENDING.load(Ordering::SeqCst)), Ordering::SeqCst);
        events
    })
}

/// Whether ctrl events came for process `ctx` that [`take_events`] has
/// not taken yet (they stay).
pub fn events_pending(ctx: &ApiContext) -> bool {
    let me = pid(ctx);
    with(|s| s.processes.get(&me).is_some_and(|p| !p.events.is_empty()))
}

/// `cls`: the screen buffer `handle` names is cleared.
pub fn clear(ctx: &ApiContext, handle: u32) {
    let me = pid(ctx);
    with(|s| {
        if let Some(Target::Screen(console, screen)) = s.target(me, handle) {
            if let Some(sc) = s.consoles.get_mut(&console).and_then(|c| c.screens.get_mut(&screen)) {
                sc.clear();
            }
        }
    });
}

/// The title of process `ctx`'s console.
pub fn set_title(ctx: &ApiContext, title: &str) {
    let me = pid(ctx);
    with(|s| {
        if let Some(c) = s.console_of(me).and_then(|c| s.consoles.get_mut(&c)) {
            c.title = title.encode_utf16().collect();
            c.screen_mut().generation += 1;
        }
    });
}

// ── Processes starting ──

/// A process `parent` creates: what it gets of a console follows its
/// creation flags (`DETACHED_PROCESS`, `CREATE_NEW_CONSOLE`,
/// `CREATE_NO_WINDOW`) and whether its window would be hidden.
pub fn child_created(parent: u32, child: u32, flags: u32, hidden: bool, title: Option<String>) {
    let host = with(|s| {
        let parent_console = s.console_of(parent);
        s.child_group(parent, child, flags);
        s.starting.insert(child, Starting { parent_console, flags, hidden, title, pseudo: None });
        s.consoles.get(&parent_console?)?.host
    });
    // (A window program that a program in a console started has no
    // console: what it starts comes from that console all the same,
    // #3081, fgpass3081.c `c-grandchild-key-between`.)
    let host = host.or_else(|| {
        let ancestors = crate::win32::kobj::with(|k| crate::win32::foreground::ancestors(k, parent));
        with(|s| ancestors.iter().find_map(|&ancestor| s.consoles.get(&s.console_of(ancestor)?)?.host))
    });
    // The console's window is its host's: with the foreground, the child's
    // window may take it, as if its parent had it (#2552).
    if let Some(host) = host {
        crate::win32::foreground::started_from_console(host, child);
    }
}

/// The process `child`, just created, starts in the pseudoconsole `hpcon`
/// (PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE), when there is one.
pub fn child_in_pseudo_console(child: u32, hpcon: u64) {
    let id = hpcon as u32 & 0xFFFF;
    with(|s| {
        let there = s.consoles.get(&id).is_some_and(|c| c.pseudo.is_some());
        if let Some(start) = s.starting.get_mut(&child).filter(|_| there) {
            start.pseudo = Some(id);
        }
    });
}

/// A process is about to run: it attaches to its parent's console, or a
/// console program started from the desktop (or with `CREATE_NEW_CONSOLE`,
/// or by a program with none) gets a new one with a window.
pub fn process_starting(ctx: &ApiContext, console_program: bool, title: &str) {
    let me = pid(ctx);
    let duplicated = std::mem::take(&mut ctx.shared.borrow_mut().std_handles_duplicated);
    let start = with(|s| s.starting.remove(&me));
    // Its parent's standard handles, duplicated for it because it inherits
    // none: a window program has none (`std1209.c`, #1209); nor has a
    // console program that gets a console of its own, but the console's.
    let replaced = !console_program || own_console(ctx, start.as_ref()) == Some(true);
    if duplicated && replaced {
        let handles = std::mem::take(&mut ctx.shared.borrow_mut().std_handles);
        ctx.shared.borrow_mut().std_none = [true; 3];
        crate::win32::kobj::with(|k| {
            for handle in handles.into_iter().filter(|&h| h != 0) {
                k.close(me, handle);
            }
        });
    }
    starting_std_handles(ctx, console_program, start.as_ref());
    process_starting_console(ctx, console_program, title, start);
}

/// Whether a console program gets a console of its own at its start
/// (CREATE_NEW_CONSOLE, CREATE_NO_WINDOW, or a parent with none; not
/// DETACHED_PROCESS): Some(true) when its standard handles were not given
/// (STARTF_USESTDHANDLES), Some(false) when they were; None when it gets
/// none.
fn own_console(ctx: &ApiContext, start: Option<&Starting>) -> Option<bool> {
    match start? {
        Starting { flags, .. } if flags & DETACHED_PROCESS != 0 => None,
        // (In a pseudoconsole it keeps its parent's, `pcon2230.c`.)
        Starting { pseudo: Some(_), .. } => None,
        Starting { flags, parent_console, .. } if flags & (CREATE_NEW_CONSOLE | CREATE_NO_WINDOW) != 0 || parent_console.is_none() => {
            Some(!ctx.shared.borrow().std_given)
        }
        _ => None,
    }
}

/// The standard handles a process has at its start, beyond those its
/// parent gave it (#1224): a window program OTW starts itself (from the
/// desktop) has none; a console program that gets a console of its own
/// (CREATE_NEW_CONSOLE, CREATE_NO_WINDOW, or a parent with none) has the
/// console's in place of the NULL ones STARTF_USESTDHANDLES gave, and
/// without it all three are the console's, none of its parent's
/// (`std1209.c`). Even where OTW makes that console no window (its
/// headless runner), they stand for it, as OTW's own output. What the C
/// runtime starts with (`crt_no_std`).
fn starting_std_handles(ctx: &ApiContext, console_program: bool, start: Option<&Starting>) {
    let own = if console_program { own_console(ctx, start) } else { None };
    let mut shared = ctx.shared.borrow_mut();
    match (start, own) {
        // A pseudoconsole's program: that console's in place of each NULL
        // one, given or its parent's.
        (Some(Starting { pseudo: Some(_), flags, .. }), _) if console_program && flags & DETACHED_PROCESS == 0 => {
            for i in 0..3 {
                shared.std_none[i] &= shared.std_handles[i] != 0;
            }
        }
        (None, _) if !console_program => shared.std_none = [true; 3],
        // (A handle it was given stays.)
        (_, Some(false)) => shared.std_none = [false; 3],
        (_, Some(true)) => {
            shared.std_none = [false; 3];
            shared.std_handles = [0; 3];
        }
        _ => {}
    }
    shared.crt_no_std = shared.std_none;
}

/// What [`process_starting`] does about its console.
fn process_starting_console(ctx: &ApiContext, console_program: bool, title: &str, start: Option<Starting>) {
    let me = pid(ctx);
    // The title the program's STARTUPINFO gave, else the program's own.
    let title = start.as_ref().and_then(|s| s.title.clone()).unwrap_or_else(|| title.to_string());
    if trace() {
        eprintln!("[console] process {me:#x} starts ({}a console program): {start:?}", if console_program { "" } else { "not " });
    }
    if with(|s| s.console_of(me)).is_some() {
        return;
    }
    let (new, hidden) = match start {
        Some(Starting { flags, .. }) if flags & DETACHED_PROCESS != 0 => return,
        Some(Starting { pseudo: Some(console), .. }) if console_program => {
            with(|s| s.attach(me, console));
            return pseudo::begun(console, &title);
        }
        // A window program gets no console from CREATE_NEW_CONSOLE: no
        // console window, all three standard handles NULL (msys1894b:
        // git-bash.exe starts mintty.exe so).
        Some(Starting { flags, hidden, .. }) if console_program && flags & CREATE_NEW_CONSOLE != 0 => (true, hidden),
        // CREATE_NO_WINDOW: a console of its own too, without a window
        // (no event of its parent's console reaches it, `ctrl2404.c grp`).
        Some(Starting { flags, parent_console: Some(_), .. }) if console_program && flags & CREATE_NO_WINDOW != 0 => (true, true),
        Some(Starting { parent_console: Some(console), .. }) if console_program => {
            with(|s| s.attach(me, console));
            return;
        }
        Some(Starting { flags, hidden, .. }) if console_program => (windows_enabled(), hidden || flags & CREATE_NO_WINDOW != 0),
        Some(_) => return,
        None => (console_program && windows_enabled(), false),
    };
    if !new {
        return;
    }
    let console = with(|s| {
        let id = s.create(&title);
        s.attach(me, id);
        id
    });
    if trace() {
        eprintln!("[console] process {me:#x} gets console {console}");
    }
    if !hidden {
        host::start(ctx, console);
    }
}

/// A new console for process `ctx` (AllocConsole), with a window when the
/// desktop can show one. False when it has one already.
pub fn alloc(ctx: &ApiContext, title: &str) -> bool {
    let me = pid(ctx);
    let made = with(|s| {
        if s.console_of(me).is_some() {
            return None;
        }
        let id = s.create(title);
        s.attach(me, id);
        Some(id)
    });
    match made {
        Some(console) => {
            if windows_enabled() {
                host::start(ctx, console);
            }
            true
        }
        None => false,
    }
}

// ── Reading and writing, for the rest of the subsystem ──

/// Whether `handle` is a console handle of this process.
pub fn is_console(ctx: &ApiContext, handle: u32) -> bool {
    target_of(ctx, handle).is_some()
}

/// Whether `handle` is a console handle CreateFile opened without
/// FILE_FLAG_OVERLAPPED (or a duplicate of one), which
/// CreateIoCompletionPort refuses (#1251).
pub fn is_synchronous_console(ctx: &ApiContext, handle: u32) -> bool {
    let me = pid(ctx);
    is_console(ctx, handle) && with(|s| s.synchronous.contains(&(me, handle)))
}

/// Whether the open console `handle` is was bound to a completion port
/// (through it or a duplicate of it, #1258).
pub fn is_port_bound(ctx: &ApiContext, handle: u32) -> bool {
    let me = pid(ctx);
    with(|s| s.opens.get(&(me, handle)).is_some_and(|open| s.bound.contains(open)))
}

/// The open console `handle` is was bound to a completion port.
pub fn set_port_bound(ctx: &ApiContext, handle: u32) {
    let me = pid(ctx);
    with(|s| {
        let open = s.open_of(me, handle);
        s.bound.insert(open);
    });
}

/// What `handle` of process `ctx` names, if a console: no standard value
/// whose handle CloseHandle closed or that is redirected (#1231), nor a
/// standard handle of the console's that was closed (#1244).
fn target_of(ctx: &ApiContext, handle: u32) -> Option<Target> {
    // (A redirected one is its pipe or file, `no_handle::standard`.)
    if let Some(i) = crate::win32::no_handle::std_index(handle) {
        if ctx.shared.borrow().std_handles[i] != 0 {
            return None;
        }
    }
    if crate::win32::no_handle::is_closed_std(ctx, handle) {
        return None;
    }
    let me = pid(ctx);
    with(|s| s.target(me, handle))
}

/// CloseHandle of the console's standard handle `index`
/// (`STD_HANDLES`): the handle is gone, and the value with it when it
/// stood for it, but GetStdHandle still answers the handle
/// (`no_handle::is_closed_std`; `std1231.c`'s `closereal`, #1244).
fn close_std_handle(ctx: &ApiContext, index: usize) {
    ctx.shared.borrow_mut().console_std_closed[index] = true;
}

/// The process got a console (AllocConsole, AttachConsole): it is the
/// standard handles that were none (closed, #1231; none at its start, a
/// handle its parent gave staying: `std1209.c`, #1224).
fn reopen_std(ctx: &ApiContext) {
    let mut shared = ctx.shared.borrow_mut();
    for i in 0..3 {
        if shared.std_handles[i] == 0 {
            shared.std_none[i] = false;
        }
        // (Its new console's handles are open.)
        shared.console_std_closed[i] = false;
    }
}

/// Write bytes (in the console's output code page) to a console handle:
/// what WriteFile does with one. `None` when it is not one.
pub fn write_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, bytes: &[u8]) -> Option<usize> {
    let target = target_of(ctx, handle)?;
    let Target::Screen(console, screen) = target else { return Some(0) };
    let units = with(|s| s.consoles.get_mut(&console).map(|c| c.decode_output(bytes)))?;
    write_units(ctx, memory, console, screen, &units);
    Some(bytes.len())
}

/// Write UTF-16 text to a console's screen buffer (or its pseudo-console
/// pipe: written as WriteFile writes, so that a terminal that does not
/// read holds the writer up once the pipe's buffer is full, as conhost's
/// output does on Windows, #1581).
fn write_units(ctx: &ApiContext, memory: &mut dyn GuestMemory, console: u32, screen: u32, units: &[u16]) {
    let (pseudo, mirror, answered) = with(|s| {
        let Some(c) = s.consoles.get_mut(&console) else { return (false, false, false) };
        let pseudo = c.pseudo.is_some();
        let before = c.input.len();
        match pseudo {
            true => pseudo::written(c, screen, units),
            false => c.write(screen, units),
        }
        (pseudo, c.host.is_none() && !c.wants_host, c.input.len() > before)
    });
    // (A question the console answered: where its cursor is.)
    if answered {
        input_came(console);
    }
    if pseudo {
        return pseudo::send(ctx, memory, console);
    }
    if mirror {
        // No window shows it (the headless runner): the text also goes to
        // OTW's output.
        use std::io::Write;
        let text = String::from_utf16_lossy(units);
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(text.as_bytes());
        let _ = out.flush();
    }
    let _ = ctx;
}

/// Write to the console as standard output or error (`which` 1 or 2) of
/// process `ctx`: false when it has no console (the caller writes to OTW's
/// own output then).
pub fn write_std(ctx: &ApiContext, memory: &mut dyn GuestMemory, which: u32, bytes: &[u8]) -> bool {
    let handle = if which == 2 { STD_ERROR } else { STD_OUTPUT };
    write_bytes(ctx, memory, handle, bytes).is_some()
}

/// Read from a console input handle as ReadFile does (bytes in the input
/// code page; a line in line mode). `None` when not a console handle.
/// CancelSynchronousIo and CancelIoEx end it with ERROR_OPERATION_ABORTED
/// (`cancel`, #1579).
fn read_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, len: usize) -> Option<Result<Vec<u8>, Stop>> {
    let target = target_of(ctx, handle)?;
    let Target::Input(console) = target else { return Some(Err(Stop::Failed(ERROR_INVALID_HANDLE))) };
    let thread = memory.current_thread();
    // (Its waits in NtReadFile's stub as on Windows, #1602; so too while
    // it is off the CPU.)
    crate::win32::sync::asleep::reads(ctx, thread);
    let read = reading(ctx, memory, console, handle, Wants::Bytes, &[u64::from(handle), len as u64], |memory| read_narrow(ctx, memory, console, len, true));
    if read != Err(Stop::OffCpu) {
        crate::win32::sync::asleep::read_over(ctx, thread);
    }
    Some(read)
}

/// What an A read of `len` bytes gives (ReadConsoleA, ReadFile, the C
/// library's standard input): the bytes an earlier one had no room for,
/// then characters read as [`read_units`] reads them, in the input code
/// page, no more than `len` bytes; the rest wait for the next read. A
/// character's bytes go one at a time to reads of one ("M 932
/// ReadConsoleA-line-ones wciw 4 | 1> 1 : 92 | 1> 1 : 86 | ..."; #951,
/// testdata/console-input-cuts-windows.txt).
fn read_narrow(ctx: &ApiContext, memory: &mut dyn GuestMemory, console: u32, len: usize, eof: bool) -> Result<Vec<u8>, Stop> {
    let len = len.max(1);
    let (me, thread) = (pid(ctx), memory.current_thread());
    let aborted = Stop::Failed(ERROR_OPERATION_ABORTED);
    while !cancel::may_take(console, me, thread) {
        if ended_by_ctrl_c(console, me, thread) {
            return Err(aborted);
        }
        if with(|s| s.processes.get(&me).is_some_and(|p| p.events.iter().any(|&e| !p.internal || ends_process(e)))) {
            return Err(aborted);
        }
        match reads::wait(ctx, memory, console, Wants::Bytes) {
            Waited::Look => {}
            Waited::GiveUp => return Err(aborted),
            Waited::OffCpu => return Err(Stop::OffCpu),
        }
    }
    // What was left; more only when nothing was or more is ready
    // without waiting.
    let (mut out, more, cp) = with(|s| {
        let Some(c) = s.consoles.get_mut(&console) else { return (Vec::new(), true, codepage::OEM) };
        let n = len.min(c.read_rest.len());
        let out: Vec<u8> = c.read_rest.drain(..n).collect();
        let more = out.len() < len && (out.is_empty() || !c.ready.is_empty());
        (out, more, c.input_cp)
    });
    if !more {
        return Ok(out);
    }
    // (With some to give it never waits: a thread that came off the CPU
    // would lose them.)
    let none = out.is_empty();
    let units = match read_units_with(ctx, console, thread, len - out.len(), eof, &mut || if none { reads::wait(ctx, memory, console, Wants::Bytes) } else { Waited::GiveUp }) {
        Ok(units) => units,
        Err(_) if !out.is_empty() => return Ok(out),
        Err(code) => return Err(code),
    };
    let mut bytes = codepage::encode(cp, &units);
    let room = len - out.len();
    if bytes.len() > room {
        let rest = bytes.split_off(room);
        with(|s| {
            if let Some(c) = s.consoles.get_mut(&console) {
                c.read_rest.extend(rest);
            }
        });
    }
    out.extend(bytes);
    Ok(out)
}

/// Whether process `ctx` reads its standard input from a console (as
/// opposed to a pipe or file, or nothing).
pub fn reads_console(ctx: &ApiContext) -> bool {
    ctx.shared.borrow().std_handles[0] == 0 && is_console(ctx, STD_INPUT)
}

/// Whether a read of the process's console would give more without
/// waiting: the rest of a line, or keys already read.
pub fn has_ready(ctx: &ApiContext) -> bool {
    with(|s| {
        let Some(console) = s.console_of(pid(ctx)) else { return false };
        s.consoles.get(&console).is_some_and(|c| !c.ready.is_empty() || !c.read_rest.is_empty())
    })
}

/// Read characters from a console's input as ReadConsole does: in line
/// mode, a whole line (edited and echoed as typed), then the rest of it
/// on the next reads; else the characters typed so far (at least one).
/// `eof`: a line that starts with Ctrl+Z reads as nothing (ReadFile's end
/// of file).
fn read_units(ctx: &ApiContext, memory: &mut dyn GuestMemory, console: u32, max: usize, eof: bool) -> Result<Vec<u16>, Stop> {
    let thread = memory.current_thread();
    read_units_with(ctx, console, thread, max, eof, &mut || reads::wait(ctx, memory, console, Wants::Text))
}

/// Whether Ctrl+C ends the text read thread `thread` of `me` makes of
/// `console`: taken, with the line typed so far.
fn ended_by_ctrl_c(console: u32, me: u32, thread: u32) -> bool {
    cancel::takes_ctrl_c(console, me, thread)
        && with(|s| {
            s.consoles.get_mut(&console).is_some_and(|c| {
                c.editor.cancel();
                std::mem::take(&mut c.interrupted)
            })
        })
}

/// [`read_units`], waiting for keys with `wait`. When that takes the
/// thread off the CPU, the half-typed line is the console's until the
/// call is made again.
fn read_units_with(ctx: &ApiContext, console: u32, thread: u32, max: usize, eof: bool, wait: &mut dyn FnMut() -> Waited) -> Result<Vec<u16>, Stop> {
    let me = pid(ctx);
    let aborted = Stop::Failed(ERROR_OPERATION_ABORTED);
    loop {
        if ended_by_ctrl_c(console, me, thread) {
            return Err(aborted);
        }
        let outcome = if cancel::may_take(console, me, thread) {
            with(|s| {
                let Some(c) = s.consoles.get_mut(&console) else { return Some(Err(Stop::Failed(ERROR_INVALID_HANDLE))) };
                let mode = c.input_mode;
                let line_mode = mode & input::ENABLE_LINE_INPUT != 0;
                // A cancelled read takes what is its own first (`cancel`).
                c.zombie_takes();
                if c.ready.is_empty() {
                    while let Some(record) = c.input.pop_front() {
                        let Record::Key(key) = record else { continue };
                        if !key.down {
                            continue;
                        }
                        if line_mode {
                            let echo = mode & input::ENABLE_ECHO_INPUT != 0;
                            let processed = mode & input::ENABLE_PROCESSED_INPUT != 0;
                            let active = c.active;
                            let screen = c.screens.get_mut(&active).expect("active screen");
                            // (A cancelled read's line is its own.)
                            let cancelled = c.zombie.filter(|&(kept, _)| kept == Zombie::Text);
                            c.line_of = cancelled.map_or(me, |(_, owner)| owner);
                            match c.editor.key(&key, screen, echo, processed) {
                                Edit::Done(_) if cancelled.is_some() => c.zombie = None,
                                Edit::Done(line) => {
                                    c.ready.extend(line);
                                    break;
                                }
                                Edit::Interrupted => return Some(Err(aborted)),
                                Edit::Pending => {}
                            }
                        } else if key.ch != 0 {
                            for _ in 0..key.repeat.max(1) {
                                c.ready.push_back(key.ch);
                            }
                            // The rest stays in the input for later reads.
                            if c.ready.len() >= max {
                                break;
                            }
                        }
                    }
                }
                // (What a cancelled read waited for in raw mode is its own.)
                if c.keeps(Zombie::Text) && !line_mode && !c.ready.is_empty() {
                    c.ready.clear();
                    c.zombie = None;
                }
                if c.ready.is_empty() {
                    return None;
                }
                if eof && line_mode && c.ready.front() == Some(&0x1A) {
                    c.ready.clear();
                    return Some(Ok(Vec::new()));
                }
                let n = max.min(c.ready.len());
                Some(Ok(c.ready.drain(..n).collect()))
            })
        } else {
            None
        };
        if let Some(result) = outcome {
            return result;
        }
        // A ctrl event ends the read (OTW's own programs get theirs on
        // their own, `take_event_list`: only those that end the process
        // end their reads; Ctrl+C reaches them as `interrupted`).
        if with(|s| s.processes.get(&me).is_some_and(|p| p.events.iter().any(|&e| !p.internal || ends_process(e)))) {
            return Err(aborted);
        }
        match wait() {
            Waited::Look => {}
            Waited::GiveUp => return Err(aborted),
            Waited::OffCpu => return Err(Stop::OffCpu),
        }
    }
}

/// Read standard input from the console (the C library's `read` of
/// descriptor 0): `None` when the process has no console to read,
/// `Some(None)` when the read was cancelled (`cancel`). While it waits it
/// serves what other processes ask of this one (`memory`: its own, #1533),
/// and the process's other threads run: this one may come off the CPU,
/// which reads as the end of the input, and the call is made again
/// (`calls::whole`, for one that reads more than once).
pub fn read_std(ctx: &ApiContext, memory: &mut dyn GuestMemory, len: usize) -> Option<Option<Vec<u8>>> {
    if !reads_console(ctx) {
        return None;
    }
    let console = with(|s| s.console_of(pid(ctx)))?;
    let thread = memory.current_thread();
    if ctx.shared.borrow().sync.waits_for_thread(thread) {
        // (Off the CPU since a read before it in the same call.)
        return Some(Some(Vec::new()));
    }
    if let Some(calls::Got::Bytes(bytes)) = calls::again(ctx, thread) {
        return Some(bytes);
    }
    let read = reading(ctx, memory, console, STD_HANDLES[0], Wants::Bytes, &[u64::from(STD_INPUT), len as u64], |memory| read_narrow(ctx, memory, console, len, true));
    if read == Err(Stop::OffCpu) {
        return Some(Some(Vec::new()));
    }
    pseudo::show(ctx, memory);
    let bytes = match read {
        Err(Stop::Cancelled) => None,
        read => Some(read.unwrap_or_default()),
    };
    calls::took(ctx, thread, calls::Got::Bytes(bytes.clone()));
    Some(bytes)
}

// ── Ctrl events ──

const CTRL_ROUTINE_FALLBACK_VA: u32 = 0x6F00_0C00;

/// What a ctrl event's handler chain does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CtrlStep {
    /// Call `function(argument)`; `called` is the chain's state after it.
    Call { function: u64, argument: u32, called: u64 },
    /// The event is handled: the thread ends.
    Handled,
    /// Nothing took it: the process ends with this code.
    Exit(u32),
}

/// `called` once the C library's signal handler was called.
const CALLED_SIGNAL: u64 = u64::MAX;

/// The next step of one ctrl event's handler chain: last registered
/// handler first until one returns `TRUE`, then UCRT's signal handler,
/// then default exit with `STATUS_CONTROL_C_EXIT`. `called`: how many
/// handlers were called so far (`CALLED_SIGNAL`: the signal handler was);
/// `returned`: what the last one returned (None: none called yet).
fn ctrl_step(ctx: &ApiContext, event: u32, called: u64, returned: Option<u64>) -> CtrlStep {
    let step = ctrl_next(ctx, event, called, returned);
    if let CtrlStep::Exit(_) = step {
        if trace() {
            eprintln!("[console] process {:#x} ends on ctrl event {event}", pid(ctx));
        }
        crate::win32::registry::flush();
    }
    step
}

/// [`ctrl_step`]'s step, nothing done about it.
fn ctrl_next(ctx: &ApiContext, event: u32, called: u64, returned: Option<u64>) -> CtrlStep {
    let me = pid(ctx);
    let Some((handlers, ignore_ctrl_c, internal)) = with(|s| {
        let p = s.processes.get(&me)?;
        Some((p.handlers.clone(), p.ignore_ctrl_c, p.internal))
    }) else {
        return CtrlStep::Handled;
    };
    if internal || (event == CTRL_C_EVENT && ignore_ctrl_c) || called == CALLED_SIGNAL {
        return CtrlStep::Handled;
    }
    if returned.is_some_and(|value| value as u32 != 0) {
        // A console that closes ends its programs whatever their handler
        // answers (`ctrl2404.c close`, #2404).
        return if event == CTRL_CLOSE_EVENT { CtrlStep::Exit(STATUS_CONTROL_C_EXIT) } else { CtrlStep::Handled };
    }
    // The last registered first.
    let next = handlers.len().checked_sub(called as usize + 1).and_then(|i| handlers.get(i));
    if let Some(&function) = next {
        if trace() {
            eprintln!("[console] process {me:#x}: ctrl event {event} to handler {function:#x}");
        }
        return CtrlStep::Call { function, argument: event, called: called + 1 };
    }
    if event <= CTRL_BREAK_EVENT {
        // The C library's handler (`signal(SIGINT, ...)`; SIGBREAK for
        // Ctrl+Break), as its own console handler would call it.
        let number = if event == CTRL_C_EVENT { 2 } else { 21 };
        if let Some(handler) = crate::win32::ucrt::runtime::take_signal_handler(ctx, number) {
            if handler == 1 {
                return CtrlStep::Handled; // SIG_IGN
            }
            return CtrlStep::Call { function: handler, argument: number, called: CALLED_SIGNAL };
        }
    }
    CtrlStep::Exit(STATUS_CONTROL_C_EXIT)
}

/// Run one ctrl event's handler chain from here, each handler called into
/// from OTW's code: where the runner cannot say where the thread is, or no
/// thread could be made for it; from the step after `called` handlers
/// (the last of them returned `returned`). Returns the code the process ends with, if
/// nothing took the event.
fn ctrl_routine(ctx: &ApiContext, memory: &mut dyn GuestMemory, event: u32, mut called: u64, mut returned: Option<u64>) -> Option<u32> {
    loop {
        match ctrl_step(ctx, event, called, returned) {
            CtrlStep::Call { function, argument, called: next } => {
                returned = Some(memory.call_guest_at(function, &[u64::from(argument)]).unwrap_or(0));
                if memory.stopping() {
                    return None;
                }
                called = next;
            }
            CtrlStep::Handled => return None,
            CtrlStep::Exit(code) => return Some(code),
        }
    }
}

/// The `OTW_CtrlRoutine` thread, at its start (`event`) and each time a
/// handler returns into it: it goes on in the next handler as its own
/// code, with nothing of OTW's under it, so that a handler that waits for
/// the main thread (which may be below it on the host stack, letting it
/// run) comes off the CPU (#245). Returns the code the process ends with,
/// if nothing took the event.
fn ctrl_thread(ctx: &ApiContext, memory: &mut dyn GuestMemory, event: u32) -> Option<u32> {
    use crate::win32::own_code;
    let thread = memory.current_thread();
    let (start, event, called, returned) = match own_code::running(ctx, thread) {
        Some(running) => (running.start, running.state[0] as u32, running.state[1], Some(own_code::returned(memory))),
        None => match own_code::start(memory) {
            Some(start) => (start, event, 0, None),
            None => return ctrl_routine(ctx, memory, event, 0, None),
        },
    };
    match ctrl_step(ctx, event, called, returned) {
        CtrlStep::Call { function, argument, called: next } => {
            let back = match ctx.builtin_proc("OTW_CtrlRoutine") {
                0 => CTRL_ROUTINE_FALLBACK_VA,
                va => va,
            };
            own_code::keep(ctx, thread, own_code::Running { start, state: [u64::from(event), next] });
            if !own_code::enter(memory, start, function, &[u64::from(argument)], u64::from(back)) {
                own_code::forget(ctx, thread);
                return ctrl_routine(ctx, memory, event, called, returned);
            }
            None
        }
        CtrlStep::Handled => {
            own_code::forget(ctx, thread);
            own_code::finish(memory, start, 0);
            None
        }
        CtrlStep::Exit(code) => {
            own_code::forget(ctx, thread);
            Some(code)
        }
    }
}

/// Service any ctrl events waiting for this process by spawning a fresh
/// guest thread (`OTW_CtrlRoutine`) per event, as Windows' `CtrlRoutine`
/// does. Returns `Some(STATUS_CONTROL_C_EXIT)` if unhandled.
pub fn poll(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<u32> {
    if PENDING.load(Ordering::Relaxed) == 0 {
        return None;
    }
    let me = pid(ctx);
    let events = with(|s| {
        let p = s.processes.get_mut(&me)?;
        // OTW's own programs take theirs themselves (`take_events`).
        if p.events.is_empty() || p.internal {
            return None;
        }
        let events: Vec<u32> = p.events.drain(..).collect();
        PENDING.fetch_sub(events.len().min(PENDING.load(Ordering::SeqCst)), Ordering::SeqCst);
        Some(events)
    })?;
    let start = match ctx.builtin_proc("OTW_CtrlRoutine") {
        0 => CTRL_ROUTINE_FALLBACK_VA,
        va => va,
    };
    for event in events {
        if memory.stopping() {
            break;
        }
        if with(|s| s.processes.get(&me).is_some_and(|p| event == CTRL_C_EVENT && p.ignore_ctrl_c)) {
            continue;
        }
        match crate::win32::callback_stacks::thread(ctx, memory, start, event) {
            Some(tid) => {
                crate::win32::sync::run_new_thread(ctx, memory, tid);
                if let Some(code) = with(|s| s.processes.get_mut(&me).and_then(|p| p.exit_code.take())) {
                    return Some(code);
                }
            }
            None => {
                if let Some(code) = ctrl_routine(ctx, memory, event, 0, None) {
                    return Some(code);
                }
            }
        }
    }
    None
}

/// Handle the ctrl events waiting for this process: its handlers run (the
/// last one set first) on a new guest thread; when none of them takes one,
/// the process ends as Windows ends it. Returns the outcome that ends it.
fn deliver(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<ApiOutcome> {
    let code = poll(ctx, memory)?;
    Some(ApiOutcome { value: 0, wide: None, arg_count: 0, exit_code: Some(code) })
}

// ── The API ──

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "AllocConsole" | "FreeConsole" | "GetConsoleWindow" | "GetConsoleInputWaitHandle" | "GetConsoleCP" | "GetConsoleOutputCP" | "OTW_ConHost" | "OTW_Cmd" => 0,
        "AttachConsole" | "SetConsoleCP" | "SetConsoleOutputCP" | "FlushConsoleInputBuffer" | "SetConsoleActiveScreenBuffer"
        | "SetConsoleTitleA" | "SetConsoleTitleW" | "GetLargestConsoleWindowSize" | "GetConsoleDisplayMode"
        | "GetConsoleSelectionInfo" | "GetNumberOfConsoleMouseButtons" | "VerifyConsoleIoHandle" | "ClosePseudoConsole"
        | "GetConsoleHistoryInfo" | "SetConsoleHistoryInfo" | "GetConsoleKeyboardLayoutNameA" | "GetConsoleKeyboardLayoutNameW"
        | "OTW_CtrlRoutine" => 1,
        "GetConsoleMode" | "SetConsoleMode" | "GetNumberOfConsoleInputEvents" | "GetConsoleScreenBufferInfo"
        | "GetConsoleScreenBufferInfoEx" | "SetConsoleScreenBufferInfoEx" | "SetConsoleScreenBufferSize"
        | "SetConsoleCursorPosition" | "GetConsoleCursorInfo" | "SetConsoleCursorInfo" | "SetConsoleTextAttribute"
        | "GetConsoleTitleA" | "GetConsoleTitleW" | "GetConsoleOriginalTitleA" | "GetConsoleOriginalTitleW"
        | "SetConsoleCtrlHandler" | "GenerateConsoleCtrlEvent" | "GetConsoleProcessList" | "GetConsoleFontSize"
        | "ResizePseudoConsole" => 2,
        "SetConsoleWindowInfo" | "GetCurrentConsoleFont" | "GetCurrentConsoleFontEx" | "SetCurrentConsoleFontEx"
        | "SetConsoleDisplayMode" => 3,
        "ReadConsoleInputA" | "ReadConsoleInputW" | "PeekConsoleInputA" | "PeekConsoleInputW" | "WriteConsoleInputA"
        | "WriteConsoleInputW" => 4,
        "WriteConsoleA" | "WriteConsoleW" | "ReadConsoleA" | "ReadConsoleW" | "FillConsoleOutputCharacterA"
        | "FillConsoleOutputCharacterW" | "FillConsoleOutputAttribute" | "WriteConsoleOutputA" | "WriteConsoleOutputW"
        | "ReadConsoleOutputA" | "ReadConsoleOutputW" | "WriteConsoleOutputCharacterA" | "WriteConsoleOutputCharacterW"
        | "WriteConsoleOutputAttribute" | "ReadConsoleOutputCharacterA" | "ReadConsoleOutputCharacterW"
        | "ReadConsoleOutputAttribute" | "ScrollConsoleScreenBufferA" | "ScrollConsoleScreenBufferW"
        | "CreateConsoleScreenBuffer" | "CreatePseudoConsole" | "ReadConsoleInputExA" | "ReadConsoleInputExW" => 5,
        _ => return None,
    })
}

/// Functions of other families that console handles reach (files,
/// handles, waits): how many arguments each takes.
fn handle_arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CloseHandle" | "GetFileType" | "FlushFileBuffers" | "SetEndOfFile" => 1,
        "GetHandleInformation" | "GetFileInformationByHandle" => 2,
        "SetHandleInformation" => 3,
        "WaitForSingleObject" | "WaitForSingleObjectEx" => if name.ends_with("Ex") { 3 } else { 2 },
        "ReadFile" | "WriteFile" | "LockFile" => 5,
        "CreateFileA" | "CreateFileW" | "DuplicateHandle" => 7,
        // (The console driver's device, #2307.)
        "DeviceIoControl" => 8,
        "NtDeviceIoControlFile" => 10,
        _ => return None,
    })
}

/// A COORD passed by value: X in the low half, Y in the high half.
fn coord(value: u64) -> (i32, i32) {
    ((value as u32 & 0xFFFF) as i16 as i32, (value as u32 >> 16) as i16 as i32)
}

fn pack_coord(x: i32, y: i32) -> u32 {
    (x as u16 as u32) | ((y as u16 as u32) << 16)
}

/// A SMALL_RECT at `va`, whole: a 64-bit program's may be above 4 GiB
/// (#2028).
fn read_rect(memory: &mut dyn GuestMemory, va: u64) -> Option<(i32, i32, i32, i32)> {
    let bytes = memory.read_bytes_at(va, 8)?;
    let get = |i: usize| i16::from_le_bytes([bytes[i], bytes[i + 1]]) as i32;
    Some((get(0), get(2), get(4), get(6)))
}

fn write_rect(memory: &mut dyn GuestMemory, va: u64, rect: (i32, i32, i32, i32)) {
    let mut bytes = Vec::with_capacity(8);
    for v in [rect.0, rect.1, rect.2, rect.3] {
        bytes.extend_from_slice(&(v as i16).to_le_bytes());
    }
    let _ = memory.write_bytes_at(va, &bytes);
}

/// A string at `va`, whole (#2028).
fn read_string(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u16> {
    if va == 0 {
        return Vec::new();
    }
    if wide {
        crate::win32::unicode::read_wstr_at(memory, va)
    } else {
        crate::win32::unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, va))
    }
}

/// The name a CreateFile call opens, if it is the console's (`CONIN$`,
/// `CONOUT$`, `CON`): true for the input.
fn console_device(name: &[u16], access: u32) -> Option<bool> {
    let text = String::from_utf16_lossy(name).to_ascii_uppercase();
    let text = text.trim_start_matches("\\\\.\\");
    match text {
        "CONIN$" => Some(true),
        "CONOUT$" => Some(false),
        // CON: the input when opened only for reading.
        "CON" => Some(access & 0x4000_0000 == 0 && access & 0x8000_0000 != 0),
        _ => None,
    }
}

/// Whether calls to `name` may be the console's.
pub fn intercepts(name: &str) -> bool {
    arg_count(name).is_some() || handle_arg_count(name).is_some()
}

/// Any call a program makes: the ctrl events waiting for its process are
/// handled first; then a console call is answered here.
pub fn call_any(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    if PENDING.load(Ordering::Relaxed) == 0 && !intercepts(name) {
        return None;
    }
    let outcome = call(ctx, memory, name, a);
    pseudo::show(ctx, memory);
    outcome
}

/// The same for a 32-bit program's call.
pub fn call32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &crate::kernel::syscall::Args) -> Option<ApiOutcome> {
    if PENDING.load(Ordering::Relaxed) == 0 && !intercepts(name) {
        return None;
    }
    let outcome = call(ctx, memory, name, args.all_wide());
    pseudo::show(ctx, memory);
    outcome
}

/// A console API call, or a file or handle call that names a console
/// handle. `None` when it is not one of these (the rest of the subsystem
/// answers).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    if name != "OTW_CtrlRoutine" && PENDING.load(Ordering::Relaxed) > 0 {
        if let Some(exit) = deliver(ctx, memory) {
            return Some(exit);
        }
    }
    let count = match arg_count(name) {
        Some(count) => count,
        None => {
            let count = handle_arg_count(name)?;
            return handle_call(ctx, memory, name, a, count);
        }
    };
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let fail = |code: u32| {
        ctx.shared.borrow_mut().last_error = code;
        Some(ApiOutcome::wide(0, count))
    };
    let me = pid(ctx);
    let wide = name.ends_with('W');
    // The console calls take no standard value for a handle (#1244).
    let target = |handle: u32| if crate::win32::no_handle::std_index(handle).is_some() { None } else { target_of(ctx, handle) };
    let screen_of = |handle: u32| match target(handle) {
        Some(Target::Screen(c, s)) => Some((c, s)),
        _ => None,
    };
    let input_of = |handle: u32| match target(handle) {
        Some(Target::Input(c)) => Some(c),
        _ => None,
    };
    if trace() {
        eprintln!("[console] {me:#x} {name} {:x?}", &a[..count.min(a.len())]);
    }
    match name {
        // OTW's own console programs.
        "OTW_ConHost" => Some(host::program(ctx, memory, count)),
        "OTW_Cmd" => Some(cmdhost::program(ctx, memory, count)),
        // ── Consoles and processes ──
        "AllocConsole" => {
            // (stderr goes to it now, not to the kernel's log.)
            crate::win32::ucrt::forget_log_stream(ctx);
            let title = String::from_utf8_lossy(&ctx.shared.borrow().program_path).into_owned();
            if alloc(ctx, &title) {
                reopen_std(ctx);
                ok(1)
            } else {
                fail(ERROR_ACCESS_DENIED)
            }
        }
        "FreeConsole" => {
            with(|s| s.detach(me));
            ok(1)
        }
        "AttachConsole" => {
            crate::win32::ucrt::forget_log_stream(ctx);
            if with(|s| s.console_of(me)).is_some() {
                return fail(ERROR_ACCESS_DENIED);
            }
            let other = if p(0) == u32::MAX { crate::win32::kobj::with(|k| k.processes.get(&me).map(|p| p.parent)).unwrap_or(0) } else { p(0) };
            match with(|s| s.console_of(other)) {
                Some(console) => {
                    with(|s| s.attach(me, console));
                    reopen_std(ctx);
                    ok(1)
                }
                None => fail(ERROR_INVALID_HANDLE),
            }
        }
        // The console's input, signalled while input waits; also without a
        // console a handle, and the same one each time (`kern2260.c`,
        // section `misc`, #2260).
        "GetConsoleInputWaitHandle" => ok(u64::from(STD_HANDLES[0])),
        "GetConsoleWindow" => ok(with(|s| s.console_of(me).and_then(|c| s.consoles.get(&c)).map(|c| c.window).unwrap_or(0)) as u64),
        "GetConsoleProcessList" => {
            let pids = with(|s| s.console_of(me).map(|c| s.processes_of(c))).unwrap_or_default();
            for (i, pid) in pids.iter().take(p(1) as usize).enumerate() {
                let _ = memory.write_u32_at(arg(0) + 4 * i as u64, *pid);
            }
            ok(pids.len() as u64)
        }
        // ── Modes and code pages ──
        "GetConsoleMode" => {
            let mode = match target(p(0)) {
                Some(Target::Input(c)) => with(|s| s.consoles.get(&c).map(|c| c.input_mode)),
                Some(Target::Screen(c, sc)) => with(|s| s.consoles.get(&c).and_then(|c| c.screens.get(&sc)).map(|s| s.mode)),
                None => None,
            };
            match mode {
                Some(mode) => {
                    let _ = memory.write_u32_at(arg(1), mode);
                    ok(1)
                }
                None => fail(ERROR_INVALID_HANDLE),
            }
        }
        "SetConsoleMode" => match target(p(0)) {
            Some(Target::Input(c)) => {
                with(|s| {
                    if let Some(c) = s.consoles.get_mut(&c) {
                        c.input_mode = p(1);
                    }
                });
                condrv::modes(c);
                ok(1)
            }
            Some(Target::Screen(c, sc)) => {
                if p(1) & !0x1F != 0 {
                    return fail(ERROR_INVALID_PARAMETER);
                }
                with(|s| {
                    if let Some(screen) = s.consoles.get_mut(&c).and_then(|c| c.screens.get_mut(&sc)) {
                        screen.mode = p(1);
                    }
                });
                ok(1)
            }
            None => fail(ERROR_INVALID_HANDLE),
        },
        "GetConsoleCP" | "GetConsoleOutputCP" => {
            let cp = with(|s| {
                s.console_of(me).and_then(|c| s.consoles.get(&c)).map(|c| if name == "GetConsoleCP" { c.input_cp } else { c.output_cp })
            });
            // Without a console Windows says 0; OTW has always said the
            // OEM code page, which programs take as a console's.
            ok(cp.unwrap_or(codepage::OEM) as u64)
        }
        "SetConsoleCP" | "SetConsoleOutputCP" => {
            if !codepage::supported(p(0)) {
                return fail(ERROR_INVALID_PARAMETER);
            }
            let done = with(|s| {
                let c = s.console_of(me)?;
                let c = s.consoles.get_mut(&c)?;
                if name == "SetConsoleCP" {
                    c.input_cp = p(0);
                } else {
                    c.output_cp = p(0);
                    c.utf8.clear();
                }
                Some(())
            });
            if done.is_some() {
                ok(1)
            } else {
                fail(ERROR_INVALID_HANDLE)
            }
        }
        // ── Writing and reading text ──
        "WriteConsoleA" | "WriteConsoleW" => {
            // (handle, buffer, characters, &written, reserved)
            let Some((console, screen)) = screen_of(p(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let (units, written): (Vec<u16>, u32) = if wide {
                let bytes = memory.read_bytes_at(arg(1), p(2) as usize * 2).unwrap_or_default();
                (bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect(), p(2))
            } else {
                // (In a double-byte code page the count is not always
                // the bytes given: `codepage::decode_written`, #934.)
                let bytes = memory.read_bytes_at(arg(1), p(2) as usize).unwrap_or_default();
                let (units, written) = with(|s| s.consoles.get_mut(&console).map(|c| c.decode_written(&bytes))).unwrap_or_default();
                (units, written as u32)
            };
            write_units(ctx, memory, console, screen, &units);
            if arg(3) != 0 {
                let _ = memory.write_u32_at(arg(3), written);
            }
            ok(1)
        }
        "ReadConsoleA" | "ReadConsoleW" if input_of(p(0)).is_some() && unusable::refused(ctx, memory, name, a) => ok(0),
        "ReadConsoleA" | "ReadConsoleW" => {
            // (handle, buffer, characters, &read, control)
            let Some(console) = input_of(p(0)) else { return fail(ERROR_INVALID_HANDLE) };
            // (Bytes: the A read's own, `read_narrow`, #951.)
            let wants = if wide { Wants::Text } else { Wants::Bytes };
            let result = reading(ctx, memory, console, p(0), wants, &[u64::from(wide), arg(1), arg(2)], |memory| match wide {
                true => read_units(ctx, memory, console, p(2).max(1) as usize, false),
                false => read_narrow(ctx, memory, console, p(2) as usize, false)
                    .map(|bytes| bytes.into_iter().map(u16::from).collect()),
            });
            let units = match result {
                Ok(units) => units,
                // (The call is made again.)
                Err(Stop::OffCpu) => return ok(1),
                // Cancelled (#1579): TRUE, ERROR_OPERATION_ABORTED, the
                // count as it was (`pipe1518.c x-con-line-readconsolew-csi`).
                Err(Stop::Cancelled) => {
                    ctx.shared.borrow_mut().last_error = ERROR_OPERATION_ABORTED;
                    return ok(1);
                }
                Err(Stop::Failed(ERROR_OPERATION_ABORTED)) => {
                    if arg(3) != 0 {
                        let _ = memory.write_u32_at(arg(3), 0);
                    }
                    ctx.shared.borrow_mut().last_error = ERROR_OPERATION_ABORTED;
                    return ok(1);
                }
                Err(Stop::Failed(code) | Stop::Ended(code)) => return fail(code),
            };
            let written = if wide {
                let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
                let _ = memory.write_bytes_at(arg(1), &bytes);
                units.len()
            } else {
                let bytes: Vec<u8> = units.iter().map(|&b| b as u8).collect();
                let _ = memory.write_bytes_at(arg(1), &bytes);
                bytes.len()
            };
            if arg(3) != 0 {
                let _ = memory.write_u32_at(arg(3), written as u32);
            }
            ok(1)
        }
        "ReadConsoleInputA" | "ReadConsoleInputW" | "PeekConsoleInputA" | "PeekConsoleInputW" | "ReadConsoleInputExA"
        | "ReadConsoleInputExW" => {
            // (handle, records, length, &read[, flags])
            let Some(console) = input_of(p(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let peek = name.starts_with("Peek");
            // CONSOLE_READ_NOWAIT
            let no_wait = name.contains("Ex") && p(4) & 2 != 0;
            let length = p(2) as usize;
            let keep = peek || (name.contains("Ex") && p(4) & 1 != 0);
            let look = || {
                with(|s| {
                    let Some(c) = s.consoles.get_mut(&console) else { return Vec::new() };
                    // A cancelled read's record is its own (#1579).
                    if !peek {
                        c.zombie_takes();
                    }
                    if !wide {
                        return c.narrow_records(length, keep);
                    }
                    c.input_rest.clear();
                    let n = length.min(c.input.len());
                    match keep {
                        true => c.input.iter().take(n).copied().collect(),
                        false => c.input.drain(..n).collect(),
                    }
                })
            };
            let records: Result<Vec<Record>, Stop> = if peek || no_wait || length == 0 {
                Ok(look())
            } else {
                reading(ctx, memory, console, p(0), Wants::Record, &[u64::from(wide), arg(1), arg(2)], |memory| loop {
                    if cancel::may_take(console, me, memory.current_thread()) {
                        let records = look();
                        if !records.is_empty() {
                            return Ok(records);
                        }
                    }
                    // (A ctrl event nothing takes ends the process.)
                    if with(|s| s.processes.get(&me).is_some_and(|p| !p.events.is_empty())) {
                        if let Some(exit) = deliver(ctx, memory) {
                            return Err(Stop::Ended(exit.exit_code.unwrap_or(STATUS_CONTROL_C_EXIT)));
                        }
                    }
                    match reads::wait(ctx, memory, console, Wants::Record) {
                        Waited::Look => {}
                        Waited::GiveUp => return Err(Stop::Failed(ERROR_OPERATION_ABORTED)),
                        Waited::OffCpu => return Err(Stop::OffCpu),
                    }
                })
            };
            let records = match records {
                Ok(records) => records,
                // (The call is made again.)
                Err(Stop::OffCpu) => return ok(1),
                Err(Stop::Ended(code)) => return Some(ApiOutcome { value: 0, wide: None, arg_count: 0, exit_code: Some(code) }),
                Err(Stop::Failed(code)) => return fail(code),
                // Cancelled (#1579): FALSE, ERROR_OPERATION_ABORTED, 0
                // read (`pipe1518.c x-con-line-readinput-csi`).
                Err(Stop::Cancelled) => {
                    if arg(3) != 0 {
                        let _ = memory.write_u32_at(arg(3), 0);
                    }
                    return fail(ERROR_OPERATION_ABORTED);
                }
            };
            for (i, record) in records.iter().enumerate() {
                let _ = memory.write_bytes_at(arg(1) + 20 * i as u64, &record.to_bytes(|unit| unit));
            }
            if arg(3) != 0 {
                let _ = memory.write_u32_at(arg(3), records.len() as u32);
            }
            ok(1)
        }
        "WriteConsoleInputA" | "WriteConsoleInputW" => {
            let Some(console) = input_of(p(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let bytes = memory.read_bytes_at(arg(1), 20 * p(2) as usize).unwrap_or_default();
            let n = with(|s| {
                let Some(c) = s.consoles.get_mut(&console) else { return 0 };
                let mut n = 0;
                for chunk in bytes.chunks_exact(20) {
                    let Some(record) = Record::from_bytes(chunk, |unit| unit) else { continue };
                    let record = match wide {
                        true => Some(record),
                        false => c.wide_record(record),
                    };
                    if let Some(record) = record {
                        c.input.push_back(record);
                        n += 1;
                    }
                }
                n
            });
            input_came(console);
            if arg(3) != 0 {
                let _ = memory.write_u32_at(arg(3), n);
            }
            ok(1)
        }
        "GetNumberOfConsoleInputEvents" => {
            let Some(console) = input_of(p(0)) else { return fail(ERROR_INVALID_HANDLE) };
            // (Records: not the bytes an A read left, #951.)
            let n = with(|s| s.consoles.get(&console).map(|c| c.input.len())).unwrap_or(0);
            let _ = memory.write_u32_at(arg(1), n as u32);
            ok(1)
        }
        "FlushConsoleInputBuffer" => {
            let Some(console) = input_of(p(0)) else { return fail(ERROR_INVALID_HANDLE) };
            with(|s| {
                // (Only the records: what reads left of a line and of a
                // character's bytes stays, #951.)
                if let Some(c) = s.consoles.get_mut(&console) {
                    c.input.clear();
                }
            });
            ok(1)
        }
        "GetNumberOfConsoleMouseButtons" => {
            let _ = memory.write_u32_at(arg(0), 3);
            ok(1)
        }
        // ── The screen buffer ──
        "GetConsoleScreenBufferInfo" | "GetConsoleScreenBufferInfoEx" => {
            let Some((console, screen)) = screen_of(p(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let info = with(|s| s.consoles.get(&console).and_then(|c| c.screens.get(&screen)).map(|s| (s.size(), s.cursor, s.attr, s.window)));
            let Some(((w, h), (cx, cy), attr, (left, top, columns, lines))) = info else { return fail(ERROR_INVALID_HANDLE) };
            let ex = name.ends_with("Ex");
            // (The CONSOLE_SCREEN_BUFFER_INFO(EX) whole, #2028.)
            let base = if ex { arg(1) + 4 } else { arg(1) };
            let mut bytes = Vec::with_capacity(22);
            for v in [w, h, cx, cy] {
                bytes.extend_from_slice(&(v as i16).to_le_bytes());
            }
            bytes.extend_from_slice(&attr.to_le_bytes());
            for v in [left, top, left + columns - 1, top + lines - 1] {
                bytes.extend_from_slice(&(v as i16).to_le_bytes());
            }
            let (max_w, max_h) = (w.min(240), h.min(80));
            bytes.extend_from_slice(&(max_w as i16).to_le_bytes());
            bytes.extend_from_slice(&(max_h as i16).to_le_bytes());
            let _ = memory.write_bytes_at(base, &bytes);
            if ex {
                // Popup attributes, full screen, and the colour table.
                let _ = memory.write_bytes_at(arg(1) + 26, &[0xF5, 0x00, 0, 0, 0, 0]);
                for (i, (r, g, b)) in screen::PALETTE.iter().enumerate() {
                    let _ = memory.write_u32_at(arg(1) + 32 + 4 * i as u64, *r as u32 | (*g as u32) << 8 | (*b as u32) << 16);
                }
            }
            ok(1)
        }
        "SetConsoleScreenBufferInfoEx" => {
            let Some((console, screen)) = screen_of(p(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let bytes = memory.read_bytes_at(arg(1), 32).unwrap_or_default();
            if bytes.len() < 32 {
                return fail(ERROR_INVALID_PARAMETER);
            }
            let get = |i: usize| i16::from_le_bytes([bytes[i], bytes[i + 1]]) as i32;
            let attr = u16::from_le_bytes([bytes[12], bytes[13]]);
            with(|s| {
                if let Some(sc) = s.consoles.get_mut(&console).and_then(|c| c.screens.get_mut(&screen)) {
                    sc.resize(get(4).max(1), get(6).max(1));
                    sc.attr = attr;
                    sc.set_cursor(get(8), get(10));
                }
            });
            ok(1)
        }
        "SetConsoleScreenBufferSize" => {
            let Some((console, screen)) = screen_of(p(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let (w, h) = coord(arg(1));
            let done = with(|s| s.consoles.get_mut(&console).and_then(|c| c.screens.get_mut(&screen)).map(|s| s.resize(w, h)));
            if done == Some(true) {
                ok(1)
            } else {
                fail(ERROR_INVALID_PARAMETER)
            }
        }
        "SetConsoleCursorPosition" => {
            let Some((console, screen)) = screen_of(p(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let (x, y) = coord(arg(1));
            let done = with(|s| s.consoles.get_mut(&console).and_then(|c| c.screens.get_mut(&screen)).map(|s| s.set_cursor(x, y)));
            if done == Some(true) {
                ok(1)
            } else {
                fail(ERROR_INVALID_PARAMETER)
            }
        }
        "GetConsoleCursorInfo" => {
            let Some((console, screen)) = screen_of(p(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let info = with(|s| s.consoles.get(&console).and_then(|c| c.screens.get(&screen)).map(|s| (s.cursor_size, s.cursor_visible)));
            let (size, visible) = info.unwrap_or((25, true));
            let _ = memory.write_u32_at(arg(1), size);
            let _ = memory.write_u32_at(arg(1) + 4, u32::from(visible));
            ok(1)
        }
        "SetConsoleCursorInfo" => {
            let Some((console, screen)) = screen_of(p(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let size = memory.read_u32_at(arg(1)).unwrap_or(25);
            let visible = memory.read_u32_at(arg(1) + 4).unwrap_or(1) != 0;
            if !(1..=100).contains(&size) {
                return fail(ERROR_INVALID_PARAMETER);
            }
            with(|s| {
                if let Some(sc) = s.consoles.get_mut(&console).and_then(|c| c.screens.get_mut(&screen)) {
                    sc.cursor_size = size;
                    sc.cursor_visible = visible;
                    sc.generation += 1;
                }
            });
            ok(1)
        }
        "SetConsoleTextAttribute" => {
            let Some((console, screen)) = screen_of(p(0)) else { return fail(ERROR_INVALID_HANDLE) };
            with(|s| {
                if let Some(sc) = s.consoles.get_mut(&console).and_then(|c| c.screens.get_mut(&screen)) {
                    sc.attr = p(1) as u16;
                }
            });
            ok(1)
        }
        "SetConsoleWindowInfo" => {
            // (handle, absolute, SMALL_RECT*)
            let Some((console, screen)) = screen_of(p(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let Some(rect) = read_rect(memory, arg(2)) else { return fail(ERROR_INVALID_PARAMETER) };
            let done = with(|s| {
                let sc = s.consoles.get_mut(&console)?.screens.get_mut(&screen)?;
                let (left, top, columns, lines) = sc.window;
                let rect = if p(1) != 0 {
                    rect
                } else {
                    (left + rect.0, top + rect.1, left + columns - 1 + rect.2, top + lines - 1 + rect.3)
                };
                Some(sc.set_window(rect.0, rect.1, rect.2, rect.3))
            });
            if done == Some(true) {
                ok(1)
            } else {
                fail(ERROR_INVALID_PARAMETER)
            }
        }
        "GetLargestConsoleWindowSize" => {
            if screen_of(p(0)).is_none() {
                return fail(ERROR_INVALID_HANDLE);
            }
            ok(pack_coord(240, 80) as u64)
        }
        "FillConsoleOutputCharacterA" | "FillConsoleOutputCharacterW" | "FillConsoleOutputAttribute" => {
            // (handle, character or attribute, length, COORD, &written)
            let Some((console, screen)) = screen_of(p(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let (x, y) = coord(arg(3));
            let n = with(|s| {
                let c = s.consoles.get_mut(&console)?;
                let cp = c.output_cp;
                let sc = c.screens.get_mut(&screen)?;
                Some(match name {
                    "FillConsoleOutputAttribute" => sc.fill_attrs(x, y, p(1) as u16, p(2) as usize),
                    "FillConsoleOutputCharacterW" => sc.fill_chars(x, y, p(1) as u16, p(2) as usize),
                    _ => sc.fill_chars(x, y, codepage::decode_cell(cp, p(1) as u8), p(2) as usize),
                })
            });
            if arg(4) != 0 {
                let _ = memory.write_u32_at(arg(4), n.unwrap_or(0) as u32);
            }
            ok(1)
        }
        "WriteConsoleOutputCharacterA" | "WriteConsoleOutputCharacterW" | "WriteConsoleOutputAttribute" => {
            // (handle, characters or attributes, length, COORD, &written)
            let Some((console, screen)) = screen_of(p(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let (x, y) = coord(arg(3));
            let units: Vec<u16> = if name.ends_with('A') {
                memory.read_bytes_at(arg(1), p(2) as usize).unwrap_or_default().into_iter().map(u16::from).collect()
            } else {
                let bytes = memory.read_bytes_at(arg(1), p(2) as usize * 2).unwrap_or_default();
                bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
            };
            let n = with(|s| {
                let c = s.consoles.get_mut(&console)?;
                let cp = c.output_cp;
                let sc = c.screens.get_mut(&screen)?;
                Some(match name {
                    "WriteConsoleOutputAttribute" => sc.write_attrs_at(x, y, &units),
                    "WriteConsoleOutputCharacterW" => sc.write_chars_at(x, y, &units),
                    _ => {
                        let bytes: Vec<u8> = units.iter().map(|&b| b as u8).collect();
                        sc.write_codes_at(x, y, &codepage::decode_counted(cp, &bytes))
                    }
                })
            });
            if arg(4) != 0 {
                let _ = memory.write_u32_at(arg(4), n.unwrap_or(0) as u32);
            }
            ok(1)
        }
        "ReadConsoleOutputCharacterA" | "ReadConsoleOutputCharacterW" | "ReadConsoleOutputAttribute" => {
            // (handle, buffer, length, COORD, &read)
            let Some((console, screen)) = screen_of(p(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let (x, y) = coord(arg(3));
            let (units, cp, cells) = with(|s| {
                let Some(c) = s.consoles.get(&console) else { return (Vec::new(), codepage::OEM, 0) };
                let Some(sc) = c.screens.get(&screen) else { return (Vec::new(), c.output_cp, 0) };
                let attrs = sc.read_attrs(x, y, p(2) as usize);
                let cells = attrs.len();
                let units = if name == "ReadConsoleOutputAttribute" { attrs } else { sc.read_chars(x, y, p(2) as usize) };
                (units, c.output_cp, cells)
            });
            let (bytes, read): (Vec<u8>, usize) = if name.ends_with('A') {
                let bytes = codepage::encode_cells(cp, &units, cells);
                let read = bytes.len();
                (bytes, read)
            } else {
                (units.iter().flat_map(|u| u.to_le_bytes()).collect(), units.len())
            };
            let _ = memory.write_bytes_at(arg(1), &bytes);
            if arg(4) != 0 {
                let _ = memory.write_u32_at(arg(4), read as u32);
            }
            ok(1)
        }
        "WriteConsoleOutputA" | "WriteConsoleOutputW" | "ReadConsoleOutputA" | "ReadConsoleOutputW" => {
            // (handle, CHAR_INFO*, COORD size, COORD from, SMALL_RECT* region)
            let Some((console, screen)) = screen_of(p(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let (w, h) = coord(arg(2));
            let (fx, fy) = coord(arg(3));
            let Some(region) = read_rect(memory, arg(4)) else { return fail(ERROR_INVALID_PARAMETER) };
            if w <= 0 || h <= 0 || fx >= w || fy >= h {
                return fail(ERROR_INVALID_PARAMETER);
            }
            let narrow = name.ends_with('A');
            if name.starts_with("Write") {
                let bytes = memory.read_bytes_at(arg(1), (w * h * 4) as usize).unwrap_or_default();
                let written = with(|s| {
                    let c = s.consoles.get_mut(&console)?;
                    let cp = c.output_cp;
                    let given: Vec<(u16, u16)> = bytes.chunks_exact(4).map(|b| (u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]]))).collect();
                    // (The A function's bytes row by row: in a
                    // double-byte code page two cells can be one
                    // character, #934.)
                    let cells: Vec<Cell> = match narrow {
                        true => given.chunks(w as usize).flat_map(|row| codepage::decode_rect_row(cp, &row.iter().map(|&(ch, attr)| (ch as u8, attr)).collect::<Vec<_>>())).collect(),
                        false => given.iter().map(|&(ch, attr)| Cell::new(ch, attr)).collect(),
                    };
                    c.screens.get_mut(&screen)?.write_rect(&cells, (w, h), (fx, fy), region)
                });
                write_rect(memory, arg(4), written.unwrap_or((region.0, region.1, region.0 - 1, region.1 - 1)));
            } else {
                let read = with(|s| {
                    let c = s.consoles.get(&console)?;
                    let cp = c.output_cp;
                    let (rect, cells) = c.screens.get(&screen)?.read_rect(region)?;
                    Some((rect, cells, cp))
                });
                if let Some((rect, cells, cp)) = read {
                    let rw = rect.2 - rect.0 + 1;
                    let rh = rect.3 - rect.1 + 1;
                    let rw = rw.min(w - fx);
                    let rh = rh.min(h - fy);
                    for row in 0..rh {
                        let mut bytes = Vec::with_capacity(rw as usize * 4);
                        let start = (row * (rect.2 - rect.0 + 1)) as usize;
                        let row_cells = &cells[start..start + rw as usize];
                        // (The A function's bytes, a row at a time: none
                        // for the second cell of a double-width
                        // character, #827, nor, in code page 65001, for
                        // any character outside ASCII, #836; two for one
                        // in a double-byte code page, #934:
                        // `encode_rect_row`.)
                        let given: Vec<(u16, u16)> = match narrow {
                            true => codepage::encode_rect_row(cp, row_cells).into_iter().map(|(byte, attr)| (u16::from(byte), attr)).collect(),
                            false => row_cells.iter().map(|cell| (cell.unit(), cell.attr)).collect(),
                        };
                        for (ch, attr) in given {
                            bytes.extend_from_slice(&ch.to_le_bytes());
                            bytes.extend_from_slice(&attr.to_le_bytes());
                        }
                        let _ = memory.write_bytes_at(arg(1) + (((fy + row) * w + fx) * 4) as u64, &bytes);
                    }
                    write_rect(memory, arg(4), (rect.0, rect.1, rect.0 + rw - 1, rect.1 + rh - 1));
                }
            }
            ok(1)
        }
        "ScrollConsoleScreenBufferA" | "ScrollConsoleScreenBufferW" => {
            // (handle, SMALL_RECT* scroll, SMALL_RECT* clip, COORD dest, CHAR_INFO* fill)
            let Some((console, screen)) = screen_of(p(0)) else { return fail(ERROR_INVALID_HANDLE) };
            let Some(source) = read_rect(memory, arg(1)) else { return fail(ERROR_INVALID_PARAMETER) };
            let clip = if arg(2) != 0 { read_rect(memory, arg(2)) } else { None };
            let dest = coord(arg(3));
            let fill = memory.read_bytes_at(arg(4), 4).unwrap_or_else(|| vec![b' ', 0, 7, 0]);
            let ch = u16::from_le_bytes([fill[0], fill[1]]);
            let attr = u16::from_le_bytes([fill[2], fill[3]]);
            let done = with(|s| {
                let c = s.consoles.get_mut(&console)?;
                let ch = if name.ends_with('A') { codepage::decode_fill(c.output_cp, ch as u8) } else { ch };
                Some(c.screens.get_mut(&screen)?.scroll_rect(source, clip, dest, Cell::new(ch, attr)))
            });
            if done == Some(true) {
                ok(1)
            } else {
                fail(ERROR_INVALID_PARAMETER)
            }
        }
        "CreateConsoleScreenBuffer" => {
            // (access, share, security, flags, reserved)
            let handle = with(|s| {
                let console = s.console_of(me)?;
                let c = s.consoles.get_mut(&console)?;
                let id = c.next_screen;
                c.next_screen += 1;
                let (w, h) = c.screen().size();
                let (_, _, columns, lines) = c.screen().window;
                c.screens.insert(id, Screen::new(w, h, columns, lines));
                Some(s.new_handle(me, Target::Screen(console, id)))
            });
            match handle {
                Some(handle) => ok(handle as u64),
                None => {
                    ctx.shared.borrow_mut().last_error = ERROR_INVALID_HANDLE;
                    Some(ApiOutcome::wide(u64::MAX, count))
                }
            }
        }
        "SetConsoleActiveScreenBuffer" => {
            let Some((console, screen)) = screen_of(p(0)) else { return fail(ERROR_INVALID_HANDLE) };
            with(|s| {
                if let Some(c) = s.consoles.get_mut(&console) {
                    c.active = screen;
                    if let Some(sc) = c.screens.get_mut(&screen) {
                        sc.generation += 1;
                    }
                }
            });
            ok(1)
        }
        // ── The title, fonts, display ──
        "GetConsoleTitleA" | "GetConsoleTitleW" | "GetConsoleOriginalTitleA" | "GetConsoleOriginalTitleW" => {
            let title = with(|s| {
                let c = s.consoles.get(&s.console_of(me)?)?;
                Some(if name.contains("Original") { c.original_title.clone() } else { c.title.clone() })
            });
            let Some(title) = title else { return fail(ERROR_INVALID_HANDLE) };
            let size = p(1) as usize;
            if size == 0 {
                return ok(0);
            }
            if wide {
                let n = title.len().min(size - 1);
                crate::win32::unicode::write_wide_at(memory, arg(0), &title[..n], true);
                ok(n as u64)
            } else {
                // In the console's code page, as conhost converts it
                // (`gci.CP`), not the ANSI one (#777).
                let cp = with(|s| s.console_of(me).and_then(|c| s.consoles.get(&c)).map(|c| c.input_cp)).unwrap_or(codepage::OEM);
                let bytes = codepage::encode(cp, &title);
                let n = bytes.len().min(size - 1);
                let _ = crate::win32::write_cstr_at(memory, arg(0), &bytes[..n]);
                ok(n as u64)
            }
        }
        "SetConsoleTitleA" | "SetConsoleTitleW" => {
            let title = read_string(memory, arg(0), wide);
            let done = with(|s| {
                let c = s.console_of(me)?;
                let c = s.consoles.get_mut(&c)?;
                c.title = title;
                c.screen_mut().generation += 1;
                Some(())
            });
            if done.is_some() {
                ok(1)
            } else {
                fail(ERROR_INVALID_HANDLE)
            }
        }
        "GetCurrentConsoleFont" | "GetCurrentConsoleFontEx" | "GetConsoleFontSize" => {
            if screen_of(p(0)).is_none() {
                return fail(ERROR_INVALID_HANDLE);
            }
            let (cw, ch) = host::cell_size();
            match name {
                "GetConsoleFontSize" => ok(pack_coord(cw, ch) as u64),
                "GetCurrentConsoleFont" => {
                    let _ = memory.write_u32_at(arg(2), 0);
                    let _ = memory.write_u32_at(arg(2) + 4, pack_coord(cw, ch));
                    ok(1)
                }
                _ => {
                    // CONSOLE_FONT_INFOEX: size, index, size, family, weight, face.
                    let base = arg(2);
                    let _ = memory.write_u32_at(base + 4, 0);
                    let _ = memory.write_u32_at(base + 8, pack_coord(cw, ch));
                    let _ = memory.write_u32_at(base + 12, 0x36);
                    let _ = memory.write_u32_at(base + 16, 400);
                    let face: Vec<u16> = "Consolas".encode_utf16().collect();
                    crate::win32::unicode::write_wide_at(memory, base + 20, &face, true);
                    ok(1)
                }
            }
        }
        "SetCurrentConsoleFontEx" | "SetConsoleDisplayMode" => {
            if screen_of(p(0)).is_none() {
                return fail(ERROR_INVALID_HANDLE);
            }
            ok(1)
        }
        "GetConsoleDisplayMode" => {
            let _ = memory.write_u32_at(arg(0), 0);
            ok(1)
        }
        "GetConsoleSelectionInfo" => {
            let _ = memory.write_bytes_at(arg(0), &[0u8; 16]);
            ok(1)
        }
        "GetConsoleHistoryInfo" => {
            // CONSOLE_HISTORY_INFO: size, buffer size, buffers, flags.
            for (i, v) in [16u32, 50, 4, 0].iter().enumerate() {
                let _ = memory.write_u32_at(arg(0) + 4 * i as u64, *v);
            }
            ok(1)
        }
        "SetConsoleHistoryInfo" => ok(1),
        "GetConsoleKeyboardLayoutNameA" | "GetConsoleKeyboardLayoutNameW" => {
            if wide {
                crate::win32::unicode::write_wide_at(memory, arg(0), &"00000409".encode_utf16().collect::<Vec<_>>(), true);
            } else {
                let _ = crate::win32::write_cstr_at(memory, arg(0), b"00000409");
            }
            ok(1)
        }
        "VerifyConsoleIoHandle" => ok(u64::from(target(p(0)).is_some())),
        // ── Ctrl+C ──
        "SetConsoleCtrlHandler" => {
            with(|s| {
                let process = s.processes.entry(me).or_default();
                match (arg(0), p(1) != 0) {
                    (0, ignore) => process.ignore_ctrl_c = ignore,
                    (handler, true) => process.handlers.push(handler),
                    (handler, false) => {
                        if let Some(i) = process.handlers.iter().rposition(|&h| h == handler) {
                            process.handlers.remove(i);
                        }
                    }
                }
            });
            ok(1)
        }
        "GenerateConsoleCtrlEvent" => {
            // (event, process group: 0 for all of the console's; `groups`)
            let Some(console) = with(|s| s.console_of(me)) else { return fail(ERROR_INVALID_HANDLE) };
            match groups::generate(console, p(0), p(1)) {
                Ok(()) => ok(1),
                Err(code) => fail(code),
            }
        }
        "OTW_CtrlRoutine" => match ctrl_thread(ctx, memory, p(0)) {
            Some(code) => {
                with(|s| {
                    if let Some(process) = s.processes.get_mut(&me) {
                        process.exit_code = Some(code);
                    }
                });
                Some(ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(code) })
            }
            None => ok(0),
        },
        // ── ConPTY ──
        "CreatePseudoConsole" => {
            // (COORD size, input pipe, output pipe, flags, HPCON*)
            let (w, h) = coord(arg(0));
            if w <= 0 || h <= 0 {
                return Some(ApiOutcome::wide(0x8007_0057, count)); // E_INVALIDARG
            }
            // The console keeps its own handles to the pipes.
            let (input, output) = crate::win32::kobj::with(|k| (k.duplicate(me, p(1), me, None), k.duplicate(me, p(2), me, None)));
            let (Some(input), Some(output)) = (input, output) else { return Some(ApiOutcome::wide(0x8007_0006, count)) };
            let end = crate::win32::kobj::with(|k| match k.get(me, input) {
                Some(crate::win32::kobj::Object::PipeEnd { pipe, side }) => Some((*pipe, *side)),
                _ => None,
            });
            let id = with(|s| {
                let id = s.create("");
                let c = s.consoles.get_mut(&id).expect("new console");
                pseudo::made(c, (w, h), me, (input, output), end);
                id
            });
            let _ = memory.write_ptr_at(arg(4), 0x7C00_0000 | id as u64);
            // (What was typed before it was there.)
            if let Some((pipe, side)) = end {
                pseudo::pipe_written(pipe, side);
            }
            Some(ApiOutcome::wide(0, count))
        }
        "ResizePseudoConsole" => {
            let id = p(0) & 0xFFFF;
            let (w, h) = coord(arg(1));
            with(|s| {
                if let Some(c) = s.consoles.get_mut(&id) {
                    pseudo::resized(c, (w, h));
                }
            });
            pseudo::send(ctx, memory, id);
            input_came(id);
            Some(ApiOutcome::wide(0, count))
        }
        "ClosePseudoConsole" => {
            pseudo::close(p(0) & 0xFFFF);
            Some(ApiOutcome::wide(0, 1))
        }
        _ => None,
    }
}

/// File and handle calls on console handles (ReadFile, WriteFile,
/// CloseHandle, opening `CONOUT$`, ...); `None` for other handles.
fn handle_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64], count: usize) -> Option<ApiOutcome> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let me = pid(ctx);
    match name {
        "CreateFileA" | "CreateFileW" => {
            let path = read_string(memory, arg(0), name.ends_with('W'));
            let input = console_device(&path, p(1))?;
            let handle = with(|s| {
                let console = s.console_of(me)?;
                let target = if input { Target::Input(console) } else { Target::Screen(console, s.consoles[&console].active) };
                let handle = s.new_handle(me, target);
                // Without FILE_FLAG_OVERLAPPED (#1251).
                if p(5) & 0x4000_0000 == 0 {
                    s.synchronous.insert((me, handle));
                }
                Some(handle)
            });
            match handle {
                Some(handle) => {
                    ctx.shared.borrow_mut().last_error = 0;
                    ok(handle as u64)
                }
                None => {
                    ctx.shared.borrow_mut().last_error = ERROR_INVALID_HANDLE;
                    ok(u64::MAX)
                }
            }
        }
        "DeviceIoControl" | "NtDeviceIoControlFile" => condrv::call(ctx, memory, name, a),
        "GetFileType" if condrv::serves(ctx, p(0)) => condrv::call(ctx, memory, name, a),
        _ => {
            let handle = p(0);
            // Only console handles, and only when attached (the standard
            // handles of a process with none go on as before).
            let target = target_of(ctx, if name == "DuplicateHandle" { p(1) } else { handle })?;
            match name {
                // (The buffer and the count whole: a 64-bit program's may
                // be above 4 GiB, #1919.)
                "WriteFile" => {
                    let bytes = memory.read_bytes_at(arg(1), p(2) as usize).unwrap_or_default();
                    match target {
                        Target::Screen(..) => {
                            write_bytes(ctx, memory, handle, &bytes);
                            if arg(3) != 0 {
                                let _ = memory.write_u32_at(arg(3), p(2));
                            }
                            ok(1)
                        }
                        // ERROR_INVALID_HANDLE, as Windows answers
                        // (`std1231.c`, #1231), the count 0.
                        Target::Input(_) => ok(unusable::fails(ctx, memory, arg(3), ERROR_INVALID_HANDLE)),
                    }
                }
                "ReadFile" if matches!(target, Target::Screen(..)) => ok(unusable::fails(ctx, memory, arg(3), ERROR_INVALID_HANDLE)),
                "ReadFile" if unusable::refused(ctx, memory, name, a) => ok(0),
                // Not the console's (`hang2300.c con`, #2350).
                "SetEndOfFile" | "GetFileInformationByHandle" | "LockFile" => ok(unusable::fails(ctx, memory, 0, unusable::ERROR_INVALID_FUNCTION)),
                "ReadFile" => match read_bytes(ctx, memory, handle, p(2) as usize)? {
                    Ok(bytes) => {
                        let _ = memory.write_bytes_at(arg(1), &bytes);
                        if arg(3) != 0 {
                            let _ = memory.write_u32_at(arg(3), bytes.len() as u32);
                        }
                        ok(1)
                    }
                    // (The call is made again.)
                    Err(Stop::OffCpu) => ok(0),
                    Err(Stop::Cancelled | Stop::Failed(ERROR_OPERATION_ABORTED)) => {
                        if arg(3) != 0 {
                            let _ = memory.write_u32_at(arg(3), 0);
                        }
                        ctx.shared.borrow_mut().last_error = ERROR_OPERATION_ABORTED;
                        ok(0)
                    }
                    Err(Stop::Failed(code) | Stop::Ended(code)) => {
                        ctx.shared.borrow_mut().last_error = code;
                        ok(0)
                    }
                },
                // FILE_TYPE_CHAR.
                "GetFileType" => ok(2),
                // The input's is flushed; a screen buffer's is
                // ERROR_INVALID_HANDLE on Windows (`std1231.c`, #1231).
                "FlushFileBuffers" => match target {
                    Target::Input(console) => {
                        with(|s| s.consoles.get_mut(&console).map(|c| c.input.clear()));
                        ok(1)
                    }
                    Target::Screen(..) => {
                        ctx.shared.borrow_mut().last_error = ERROR_INVALID_HANDLE;
                        ok(0)
                    }
                },
                "CloseHandle" => {
                    if let Some(i) = std_handle_index(handle) {
                        close_std_handle(ctx, i);
                    } else if handle >= FIRST_HANDLE {
                        with(|s| {
                            s.handles.remove(&(me, handle));
                            s.inheritable.remove(&(me, handle));
                            s.synchronous.remove(&(me, handle));
                            s.forget_open(me, handle);
                        });
                    }
                    ok(1)
                }
                "DuplicateHandle" => {
                    // (source process, handle, target process, &new, access, inherit, options)
                    let new = with(|s| {
                        let new = s.new_handle(me, target);
                        // An inheritable copy (`std1231.c`, #1244).
                        if p(5) != 0 {
                            s.inheritable.insert((me, new));
                        }
                        // The same open console, synchronous or not (#1251).
                        if s.synchronous.contains(&(me, p(1))) {
                            s.synchronous.insert((me, new));
                        }
                        // And its completion port binding (#1258).
                        let open = s.open_of(me, p(1));
                        s.opens.insert((me, new), open);
                        new
                    });
                    if arg(3) != 0 {
                        let _ = memory.write_ptr_at(arg(3), new as u64);
                    }
                    if p(6) & 1 != 0 {
                        if let Some(i) = std_handle_index(p(1)) {
                            close_std_handle(ctx, i);
                        } else if p(1) >= FIRST_HANDLE {
                            with(|s| {
                                s.handles.remove(&(me, p(1)));
                                s.inheritable.remove(&(me, p(1)));
                                s.synchronous.remove(&(me, p(1)));
                                s.forget_open(me, p(1));
                            });
                        }
                    }
                    ok(1)
                }
                // (The standard ones' are `no_handle::standard`'s.)
                "GetHandleInformation" | "SetHandleInformation" if crate::win32::no_handle::std_index(handle).is_some() || std_handle_index(handle).is_some() => None,
                "GetHandleInformation" => {
                    let inherit = with(|s| s.inheritable.contains(&(me, handle)));
                    let _ = memory.write_u32_at(arg(1), u32::from(inherit));
                    ok(1)
                }
                "SetHandleInformation" => {
                    // (handle, mask, flags): HANDLE_FLAG_INHERIT is all it keeps.
                    if p(1) & 1 != 0 {
                        with(|s| {
                            if p(2) & 1 != 0 {
                                s.inheritable.insert((me, handle));
                            } else {
                                s.inheritable.remove(&(me, handle));
                            }
                        });
                    }
                    ok(1)
                }
                "WaitForSingleObject" | "WaitForSingleObjectEx" => {
                    // Signalled while input waits to be read.
                    let Target::Input(console) = target else { return ok(0) };
                    let timeout = p(1);
                    let args = [u64::from(handle), u64::from(timeout)];
                    ok(crate::win32::sync::limits::limited(ctx, memory, "a wait for console input", &args, |_| timeout, |memory, limit| loop {
                        let waiting = with(|s| s.consoles.get(&console).map(|c| !c.input.is_empty() || !c.ready.is_empty())).unwrap_or(true);
                        if waiting {
                            return 0;
                        }
                        if limit.over() || crate::win32::sync::ending(ctx, memory) {
                            return 0x102;
                        }
                        pseudo::show(ctx, memory);
                        // (Until something is typed, not every 10 ms, #2633.)
                        let waiting = reads::Waiting { console, wants: Wants::Signal };
                        if crate::win32::sync::nap_for_console(ctx, memory, waiting, limit.ms()) == crate::win32::sync::Nap::OffCpu {
                            return 0x102; // (The call is made again.)
                        }
                    }))
                }
                _ => {
                    let _ = ERROR_GEN_FAILURE;
                    None
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod dots_tests;
#[cfg(test)]
mod high_tests;
#[cfg(test)]
mod exits_tests;
#[cfg(test)]
mod made_again_tests;
#[cfg(test)]
mod order_tests;
