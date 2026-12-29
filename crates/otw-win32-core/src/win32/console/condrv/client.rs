//! The one client a console's host program has (#2307): OTW, for all the
//! programs in the console. What it asks of the server, and what it does
//! with the answers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::input::Record;
use super::super::{pseudo, raise};
use super::{wire, Names, Request, Stage, What};
use crate::win32::kobj;
use crate::win32::{ApiContext, GuestMemory};

/// The server's output mode: ENABLE_PROCESSED_OUTPUT,
/// ENABLE_WRAP_AT_EOL_OUTPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING and
/// DISABLE_NEWLINE_AUTO_RETURN. What it is written is what a
/// pseudoconsole's output pipe gets: text and sequences, a line feed only
/// a line feed.
const OUTPUT_MODE: u32 = 0xF;
/// ENABLE_PROCESSED_INPUT, ENABLE_LINE_INPUT and ENABLE_ECHO_INPUT: what
/// OTW's console does itself with the records it is given (Ctrl+C, the
/// line being typed, its echo), so the server's input has none of them.
const COOKED: u32 = 0x7;
/// How many input records one read asks for.
const RECORDS: usize = 64;
/// A program's write waits while more text than this is unanswered.
const ROOM: usize = 0x1_0000;

/// The server's input mode for a console whose own is `mode`.
fn input_mode(mode: u32) -> u32 {
    mode & !COOKED
}

fn ask_mode(d: &mut super::Driver, names: Names, mode: u32) {
    d.ask(What::Mode, names, wire::message(wire::API_SET_MODE, &wire::mode_msg(mode), &[]), 4);
}

fn ask_input(d: &mut super::Driver) {
    d.ask(What::Input, Names::Input, wire::message(wire::API_GET_INPUT, &wire::input_msg(), &[]), 8 + RECORDS * wire::RECORD);
}

/// Whether `d` takes requests: connected or about to be, its programs not
/// all gone.
fn open(d: &super::Driver) -> bool {
    matches!(d.stage, Stage::Connecting | Stage::Connected(_)) && !d.left
}

/// A program starts in console `console`, titled `title`. When the
/// console is served and it is its first, OTW connects to the server,
/// sets its modes, asks for its window's size and begins to read its
/// input; the program starts once the server has answered (as on Windows,
/// where a program's start waits for its console's host), or is gone.
/// False: not a served console.
pub(in crate::win32::console) fn begin(console: u32, title: &str) -> bool {
    // (After its programs all left, the next is its first again.)
    let again = |d: &mut super::Driver| {
        d.started += 1;
        let first = d.stage == Stage::Idle || (d.stage == Stage::Over && d.left);
        if first {
            d.left = false;
            d.ready = false;
        }
        first
    };
    let Some(first) = super::with(console, again) else { return false };
    if first {
        let (group, mode) = super::super::with(|s| (s.processes_of(console).first().copied().unwrap_or(0), s.consoles.get(&console).map_or(0, |c| c.input_mode)));
        // (Its title is its path unless it was started with another; the
        // application is the file's name.)
        let application: Vec<u16> = title.rsplit(['\\', '/']).next().unwrap_or("").encode_utf16().collect();
        let title: Vec<u16> = title.encode_utf16().collect();
        super::with(console, |d| {
            d.stage = Stage::Connecting;
            d.ask(What::Connect(group), Names::Nothing, wire::server_msg(group, &title, &application), 0);
            ask_mode(d, Names::Output, OUTPUT_MODE);
            ask_mode(d, Names::Input, input_mode(mode));
            d.mode = Some(input_mode(mode));
            d.ask(What::Window, Names::Output, wire::message(wire::API_GET_BUFFER_INFO, &[0; wire::BUFFER_INFO], &[]), wire::BUFFER_INFO);
            ask_input(d);
        });
        kobj::notify();
    }
    loop {
        // (Taken before the look: an answer after it changes it.)
        let since = kobj::generation();
        let waits = super::with(console, |d| !d.ready && d.stage != Stage::Over && d.server.strong_count() > 0).unwrap_or(false);
        if !waits {
            return true;
        }
        crate::kernel::lock::unlocked(|| kobj::wait_change(since, std::time::Duration::from_secs(1)));
    }
}

/// Text for the terminal of console `console` (what a pseudoconsole
/// writes into its output pipe) goes to its server as console text.
/// False: not a served console.
pub(in crate::win32::console) fn write(console: u32, text: &str) -> bool {
    let asked = super::with(console, |d| {
        if !open(d) {
            return false;
        }
        let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        d.backlog += units.len();
        d.ask(What::Text(units.len()), Names::Output, wire::message(wire::API_WRITE, &wire::write_msg(), &units), 8);
        true
    });
    if asked == Some(true) {
        kobj::notify();
    }
    asked.is_some()
}

/// The server of console `console` is told the console's input mode when
/// it changed (ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_MOUSE_INPUT: how it
/// reads its terminal).
pub(in crate::win32::console) fn modes(console: u32) {
    if super::with(console, |_| ()).is_none() {
        return;
    }
    let Some(mode) = super::super::with(|s| s.consoles.get(&console).map(|c| input_mode(c.input_mode))) else { return };
    let asked = super::with(console, |d| {
        if !open(d) || d.mode == Some(mode) {
            return false;
        }
        d.mode = Some(mode);
        ask_mode(d, Names::Input, mode);
        true
    });
    if asked == Some(true) {
        kobj::notify();
    }
}

/// A program's write to console `console` waits here while its server
/// has more text unanswered than [`ROOM`], as its WriteConsole waits for
/// the host on Windows. (Not the host's own: it is the one to answer.)
pub(in crate::win32::console) fn settle(ctx: &ApiContext, memory: &mut dyn GuestMemory, console: u32) {
    let me = ctx.shared.borrow().pid;
    loop {
        let since = kobj::generation();
        let full = super::with(console, |d| d.backlog > ROOM && d.host != Some(me) && d.stage != Stage::Over && d.server.strong_count() > 0).unwrap_or(false);
        if !full || memory.stopping() || kobj::terminated(me) {
            return;
        }
        crate::win32::remote::wait_change(ctx, memory, since, std::time::Duration::from_millis(20));
    }
}

/// The server answered `request` with `status`, `information` bytes
/// written after its message.
pub(super) fn answered(ctx: &ApiContext, memory: &mut dyn GuestMemory, console: u32, request: Request, status: u32, information: u64) {
    let ok = status < 0x8000_0000;
    match request.what {
        What::Connect(_) => {
            let connection = wire::Connection::from_bytes(&request.output, memory.ptr_size()).filter(|_| ok);
            super::with(console, |d| match connection {
                Some(connection) => d.stage = Stage::Connected(connection),
                None => {
                    d.stage = Stage::Over;
                    d.queue.clear();
                }
            });
        }
        What::Disconnect => {
            super::with(console, |d| d.stage = Stage::Over);
        }
        What::Text(bytes) => {
            super::with(console, |d| d.backlog = d.backlog.saturating_sub(bytes));
        }
        What::Mode => {}
        What::Window => {
            if let Some(size) = wire::window_of(&request.output).filter(|_| ok) {
                super::super::with(|s| {
                    if let Some(c) = s.consoles.get_mut(&console) {
                        // (Its first size: no program was there to be told.)
                        let before = c.input.len();
                        pseudo::resized(c, size);
                        c.input.truncate(before);
                    }
                });
            }
            super::with(console, |d| d.ready = true);
        }
        What::Input => {
            if !ok {
                return;
            }
            let count = (information as usize / wire::RECORD).min(RECORDS);
            let records: Vec<Record> = request.output[8..].chunks_exact(wire::RECORD).take(count).filter_map(|bytes| Record::from_bytes(bytes, |unit| unit)).collect();
            let events = super::super::with(|s| {
                let Some(c) = s.consoles.get_mut(&console) else { return Vec::new() };
                let mut events = Vec::new();
                for record in records {
                    match record {
                        Record::Key(key) => events.extend(pseudo::keyed(c, key)),
                        Record::Size(columns, lines) => pseudo::resized(c, (i32::from(columns), i32::from(lines))),
                        other => c.input.push_back(other),
                    }
                }
                events
            });
            for event in events {
                raise(console, event);
            }
            super::super::input_came(console);
            pseudo::send(ctx, memory, console);
            super::with(console, |d| {
                if open(d) {
                    ask_input(d);
                }
            });
        }
    }
}

/// Process `pid` ended. A served console whose server has no handle left
/// (its host ended) closes: its programs are told, as ClosePseudoConsole
/// tells them. One whose last program is gone disconnects, which ends its
/// host.
pub(in crate::win32::console) fn process_ended(_pid: u32) {
    close_dead(|_| {});
    let mut left = false;
    for console in super::served() {
        left |= leave(console, || {});
    }
    if left {
        kobj::notify();
    }
}

/// Close the served consoles whose host is gone, and serve them no more.
/// One is forgotten only once closed, so that another process's end, under
/// way at once, does not return before it is (#2524). (`closing` is where a
/// test has that other one come in.)
pub(super) fn close_dead(mut closing: impl FnMut(u32)) {
    for console in super::dead() {
        closing(console);
        pseudo::close(console);
        super::forget(console);
    }
}

/// Disconnect console `console` when its last program is gone: whether
/// that was asked of its server. A program may start between the look at
/// the console's programs and the asking; then nothing is asked (#2524).
/// (`looked` is where a test has one start.)
pub(super) fn leave(console: u32, looked: impl FnOnce()) -> bool {
    let Some(started) = super::with(console, |d| d.started) else { return false };
    if !super::super::with(|s| s.processes_of(console).is_empty()) {
        return false;
    }
    looked();
    super::with(console, |d| {
        if d.started != started || !open(d) {
            return false;
        }
        d.left = true;
        d.ask(What::Disconnect, Names::Nothing, Vec::new(), 0);
        true
    }) == Some(true)
}
