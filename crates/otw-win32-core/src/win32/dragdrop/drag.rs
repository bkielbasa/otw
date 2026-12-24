//! DoDragDrop: the drag's state and its loop.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── DoDragDrop ───────────────────────────────────────────────────────────

/// The window under the pointer, as the drag tells one from another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Under {
    None,
    /// A window of the dragging program.
    Local(u32),
    /// Another program's top-level window (that program finds the window
    /// in it, and its target).
    Remote { pid: u32, hwnd: u32 },
    Shell,
}

/// The target the drag is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Current {
    None,
    Local(Local),
    Remote { pid: u32, hwnd: u32 },
    Shell,
}

pub(super) struct Drag {
    /// The program's data object and IDropSource, whole (a 64-bit
    /// program's may be above 4 GiB, #1652).
    pub(super) data: u64,
    /// The program's IDropSource; none: the shell's default one
    /// (SHDoDragDrop without one).
    pub(super) source: Option<u64>,
    pub(super) allowed: u32,
    pub(super) effect: u32,
    pub(super) calls: Calls,
    pub(super) escape: bool,
    pub(super) keys: u32,
    pub(super) at: (i32, i32),
    pub(super) under: Under,
    pub(super) current: Current,
    /// What the source offers, copied the first time the drag leaves its
    /// program.
    pub(super) copy: Option<Vec<(ClipFormat, Vec<u8>)>>,
    pub(super) session: u64,
    pub(super) result: u32,
    pub(super) done: bool,
    /// The drag image the source gave (or the default one a target's
    /// helper asked for), without a description.
    pub(super) image: Option<std::sync::Arc<crate::win32::cursor::PointerImage>>,
    /// Whether the source lets targets describe the drop
    /// (DSH_ALLOWDROPDESCRIPTIONTEXT), and the description shown (#710).
    pub(super) describes: bool,
    pub(super) described: Option<DropDescription>,
    /// The program's pointer before the drag, given back when it ends.
    pub(super) cursor: u32,
    /// Whether the source was given its feedback yet (#1696).
    pub(super) fed: bool,
}

pub(super) static SESSIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Drag {
    fn query_continue(&self, memory: &mut dyn GuestMemory) -> u32 {
        match self.source {
            Some(source) => com_call(memory, source, 3, &[self.escape as u32, self.keys]).unwrap_or(DRAGDROP_S_CANCEL),
            // The shell's: Esc cancels, letting go of the button drops.
            None if self.escape => DRAGDROP_S_CANCEL,
            None if self.keys & (MK_LBUTTON | MK_RBUTTON) == 0 => DRAGDROP_S_DROP,
            None => S_OK,
        }
    }

    fn under_at(&self, ctx: &ApiContext) -> Under {
        let me = ctx.shared.borrow().pid;
        // (The screen's point: the drag's is the program's own, #1771.)
        let (x, y) = crate::win32::virtualized::host_point(&ctx.shared.borrow().gui, self.at);
        match over_at(x, y) {
            Some(Over::Nothing) => Under::None,
            Some(Over::Shell) => Under::Shell,
            Some(Over::Program { pid, hwnd }) if pid != me => Under::Remote { pid, hwnd },
            Some(Over::Program { hwnd, .. }) => match local_at(ctx, Some(hwnd), self.at, false).0 {
                0 => Under::None,
                under => Under::Local(under),
            },
            None => match local_at(ctx, None, self.at, false).0 {
                0 => Under::None,
                under => Under::Local(under),
            },
        }
    }

    /// What the source offers, copied (once).
    fn copy(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<(ClipFormat, Vec<u8>)> {
        if self.copy.is_none() {
            let entries = clipboard::read_object(ctx, memory, self.data);
            if trace() {
                for (format, bytes) in &entries {
                    eprintln!("[dragdrop] the source offers {format:?}: {} bytes", bytes.len());
                }
            }
            self.copy = Some(entries);
        }
        self.copy.clone().unwrap_or_default()
    }

    pub(super) fn payload(&self, entries: Vec<(ClipFormat, Vec<u8>)>) -> Payload {
        Payload { session: self.session, at: self.at, keys: self.keys, allowed: self.allowed, entries }
    }

    /// Send another program's window a drag message and wait for its
    /// target's answer, answering meanwhile what its target asks of the
    /// source (each file's FileContents, #680). A drop is waited for as
    /// long as the shell's (Windows' Drop is done when it returns).
    fn remote(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, pid: u32, hwnd: u32, message: u32, entries: Vec<(ClipFormat, Vec<u8>)>) -> Option<u32> {
        let mut payload = self.payload(entries);
        // (At the screen's point; the target maps it to its own, #1771.)
        payload.at = crate::win32::virtualized::host_point(&ctx.shared.borrow().gui, payload.at);
        let (session, data) = (self.session, self.data);
        let files = virtual_files(self.copy.as_deref().unwrap_or_default());
        let wait = if message == DRAG_DROP { SHELL_WAIT_MS } else { REMOTE_WAIT_MS };
        send_remote(ctx, memory, pid, hwnd, message, &payload, wait, &mut |ctx, memory| answer_asks(ctx, memory, session, data, &files))
    }

    pub(super) fn enter(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, under: Under) {
        self.under = under;
        self.current = Current::None;
        match under {
            Under::None => {}
            Under::Local(hwnd) => {
                let top = ctx.shared.borrow().gui.top_level_for(hwnd).unwrap_or(hwnd);
                let files = object_has_files(ctx, memory, self.data);
                let (_, local) = local_at(ctx, Some(top), self.at, files);
                if local == Local::None {
                    self.current = Current::Local(Local::None);
                    return;
                }
                match self.calls.enter(ctx, memory, local, self.data, self.keys, self.at, self.allowed) {
                    Some(effect) => {
                        self.effect = effect;
                        self.current = Current::Local(local);
                    }
                    // A target that refuses the drag: none, and it is
                    // asked again when the pointer moves to another window.
                    None => self.under = Under::None,
                }
            }
            Under::Remote { pid, hwnd } => {
                let entries = self.copy(ctx, memory);
                let effect = self.remote(ctx, memory, pid, hwnd, DRAG_ENTER, entries);
                self.current = Current::Remote { pid, hwnd };
                self.effect = effect.filter(|&e| e != NO_TARGET).unwrap_or(0) & self.allowed;
            }
            // The shell takes files, files that are not on a disk, a
            // picture or text (#662).
            Under::Shell => {
                let entries = self.copy(ctx, memory);
                let takes = shell_takes(&entries);
                self.current = if takes == ShellTakes::Nothing { Current::None } else { Current::Shell };
                self.effect = shell_drop_effect(&takes, self.keys, self.allowed);
            }
        }
    }

    pub(super) fn over(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        match self.current {
            Current::None | Current::Local(Local::None) => {}
            Current::Local(local) => self.effect = self.calls.over(memory, local, self.keys, self.at, self.allowed),
            Current::Remote { pid, hwnd } => {
                let effect = self.remote(ctx, memory, pid, hwnd, DRAG_OVER, Vec::new());
                self.effect = effect.filter(|&e| e != NO_TARGET).unwrap_or(0) & self.allowed;
            }
            Current::Shell => self.effect = shell_drop_effect(&shell_takes(self.copy.as_deref().unwrap_or_default()), self.keys, self.allowed),
        }
    }

    pub(super) fn leave(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        match std::mem::replace(&mut self.current, Current::None) {
            Current::Local(local) => self.calls.leave(memory, local),
            Current::Remote { pid, hwnd } => {
                self.remote(ctx, memory, pid, hwnd, DRAG_LEAVE, Vec::new());
            }
            Current::None | Current::Shell => {}
        }
        // What the target it left said is not said any more.
        set_description(self.session, None);
        self.under = Under::None;
    }

    fn has_target(&self) -> bool {
        !matches!(self.current, Current::None | Current::Local(Local::None))
    }

    /// GiveFeedback, and OLE's pointer for the effect when the source
    /// asks for the default ones.
    fn feedback(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        self.fed = true;
        if !self.has_target() {
            self.effect = DROPEFFECT_NONE;
        }
        let hr = match self.source {
            Some(source) => com_call(memory, source, 4, &[self.effect]).unwrap_or(DRAGDROP_S_USEDEFAULTCURSORS),
            None => DRAGDROP_S_USEDEFAULTCURSORS,
        };
        if hr == DRAGDROP_S_USEDEFAULTCURSORS {
            let shared = ctx.shared.borrow();
            shared.gui.shown.set_cursor_handle(cursor_for(self.effect).handle());
            shared.gui.shown.mark_layer_changed();
        }
    }

    /// The drag is over for the pointer (as ole32's drag_end releases the
    /// capture before it calls Drop, and the target helper's Drop hides
    /// the image): no drag image, the program's own pointer, the mouse
    /// and keyboard the desktop's again. Done before a drop, so that a
    /// target that asks something meanwhile (the shell's Replace or Skip,
    /// #722) is asked without the image under the pointer.
    fn release(&self, ctx: &ApiContext) {
        let shared = ctx.shared.borrow();
        shared.gui.shown.set_in_drag(false);
        shared.gui.shown.set_drag_image(None);
        shared.gui.shown.set_cursor_handle(self.cursor);
        shared.gui.shown.mark_layer_changed();
    }

    /// The drag ends with the source's answer `result`: a drop the target
    /// would take is dropped, anything else left.
    fn end(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, result: u32) {
        self.done = true;
        self.result = result;
        self.release(ctx);
        if !self.has_target() {
            self.leave(ctx, memory);
            self.effect = DROPEFFECT_NONE;
            return;
        }
        if result != DRAGDROP_S_DROP || self.effect == DROPEFFECT_NONE {
            self.leave(ctx, memory);
            self.effect = DROPEFFECT_NONE;
            return;
        }
        match std::mem::replace(&mut self.current, Current::None) {
            Current::Local(local) => {
                let data = self.data;
                let files = move |memory: &mut dyn GuestMemory| object_files(ctx, memory, data);
                let (hr, effect) = self.calls.drop(ctx, memory, local, data, &files, self.keys, self.at, self.allowed);
                self.effect = effect;
                if hr & 0x8000_0000 != 0 {
                    self.result = hr;
                }
            }
            Current::Remote { pid, hwnd } => {
                let effect = self.remote(ctx, memory, pid, hwnd, DRAG_DROP, Vec::new());
                self.effect = effect.filter(|&e| e != NO_TARGET).unwrap_or(0) & self.allowed;
            }
            Current::Shell => {
                // The bytes of files that are not on a disk, asked for now
                // that they are dropped (as Explorer asks).
                let entries = self.copy(ctx, memory);
                let effect = shell_drop_effect(&shell_takes(&entries), self.keys, self.allowed);
                let entries = with_contents(ctx, memory, self.data, entries);
                let id = SESSIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if trace() {
                    eprintln!("[dragdrop] dropped on the shell: {:?}, effect {effect:#x}", files_of(&entries));
                }
                let at = crate::win32::virtualized::host_point(&ctx.shared.borrow().gui, self.at);
                with_shell_drops(|drops| drops.push(ShellDrop { id, at, keys: self.keys, effect, entries }));
                self.effect = effect;
                wait_for_shell(ctx, memory, id);
            }
            Current::None => {}
        }
    }

    /// The drop description the target under the pointer gives (#710):
    /// one in another program sets it on its copy of the data object, one
    /// here on the source's own; over the desktop, the shell's ("Copy to
    /// Desktop", as Explorer's).
    fn description(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<DropDescription> {
        let described = match self.current {
            Current::Remote { .. } => description_of(self.session),
            Current::Local(_) if self.has_target() => object_bytes(ctx, memory, self.data, DROP_DESCRIPTION).and_then(|b| DropDescription::parse(&b)),
            Current::Shell => shell_description(self.effect),
            _ => None,
        };
        described.filter(DropDescription::shows)
    }

    /// The image under the pointer, kept up: the default one a target's
    /// helper asked for when the source gave none, and the drop
    /// description, if the source lets targets give one (#710).
    pub(super) fn show_image(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        let mut changed = false;
        if self.image.is_none() && image_wanted(self.session) {
            let entries = self.copy(ctx, memory);
            self.image = default_image(&entries).map(std::sync::Arc::new);
            changed = self.image.is_some();
        }
        let described = if self.describes { self.description(ctx, memory) } else { None };
        if described == self.described && !changed {
            return;
        }
        if trace() {
            eprintln!("[dragdrop] drop description {described:?}");
        }
        self.described = described;
        let image = match &self.described {
            Some(description) => Some(std::sync::Arc::new(description.image(self.image.as_deref()))),
            None => self.image.clone(),
        };
        ctx.shared.borrow().gui.shown.replace_drag_image(image);
    }

    /// One step of the drag (ole32's OLEDD_TrackStateChange).
    pub(super) fn step(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        let under = self.under_at(ctx);
        let result = self.query_continue(memory);
        if trace() {
            eprintln!("[dragdrop] at {:?} keys {:#x} escape {} under {under:?}: QueryContinueDrag {result:#x}", self.at, self.keys, self.escape);
        }
        if under != self.under && (result == S_OK || result == DRAGDROP_S_DROP) {
            if self.current != Current::None {
                self.leave(ctx, memory);
            }
            if under != Under::None {
                self.enter(ctx, memory, under);
            } else {
                self.under = Under::None;
            }
            self.feedback(ctx, memory);
        }
        if result == S_OK {
            self.over(ctx, memory);
            // (With no target under the pointer GiveFeedback comes once,
            // after the first QueryContinueDrag, not after each one: #1696,
            // ncmouse1600.c round r1696, run 51351884421.)
            if self.has_target() || !self.fed {
                self.feedback(ctx, memory);
            }
        } else {
            self.end(ctx, memory, result);
        }
    }
}

pub(super) fn trace() -> bool {
    std::env::var_os("OTW_TRACE_DRAG").is_some()
}

/// Wait until the shell is done with drop `id` (with a desktop to do it:
/// not in the headless runner), answering what is sent meanwhile.
pub(super) fn wait_for_shell(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u64) {
    if !memory.has_host() {
        return;
    }
    let since = crate::win32::clock::uptime_us();
    while !take_shell_done(id) {
        let waited = crate::win32::clock::uptime_us().saturating_sub(since) / 1000;
        if memory.stopping() || waited >= SHELL_WAIT_MS {
            if trace() {
                eprintln!("[dragdrop] the shell did not take drop {id} in {waited} ms");
            }
            return;
        }
        crate::win32::user::deliver_sent(ctx, memory);
        // (What another process asked of this one, #1533.)
        crate::win32::remote::serve(ctx, memory);
        memory.pump(true);
    }
}

/// DoDragDrop(data, source, allowed effects, &effect); `source` None for
/// the shell's default drop source (SHDoDragDrop without one). The
/// objects and `&effect` at their whole addresses (a 64-bit program's may
/// be above 4 GiB, #1652).
pub fn do_drag_drop(ctx: &ApiContext, memory: &mut dyn GuestMemory, data: impl Into<u64>, source: Option<impl Into<u64>>, allowed: u32, effect_out: u64) -> u32 {
    let (data, source): (u64, Option<u64>) = (data.into(), source.map(Into::into));
    if data == 0 || source == Some(0) || effect_out == 0 {
        return E_INVALIDARG;
    }
    let Some(cell) = ctx.shared.borrow_mut().heap.alloc(4) else { return E_OUTOFMEMORY };
    let (at, keys) = {
        let shared = ctx.shared.borrow();
        (shared.gui.cursor, key_state(&shared.gui.keys))
    };
    let cursor = ctx.shared.borrow().gui.shown.cursor_handle();
    let mut drag = Drag {
        data,
        source,
        allowed,
        effect: DROPEFFECT_NONE,
        calls: Calls { cell },
        escape: false,
        keys,
        at,
        under: Under::None,
        current: Current::None,
        copy: None,
        session: SESSIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        result: DRAGDROP_S_CANCEL,
        done: false,
        image: drag_image_of(ctx, data),
        describes: ctx.shared.borrow_mut().ext.get_mut::<Describable>().0.contains(&data),
        described: None,
        cursor,
        fed: false,
    };
    // Targets in other programs may ask for its files meanwhile (#680).
    let me = ctx.shared.borrow().pid;
    with_asks(|asks| asks.live.push((drag.session, me)));
    // As ole32's drag loop has the mouse captured: every input is the
    // drag's (the desktop gives the program all of it meanwhile).
    // The image the source helper was given for the data object goes
    // along under the pointer (#666).
    {
        let shared = ctx.shared.borrow();
        shared.gui.shown.set_drag_image(drag.image.clone());
        shared.gui.shown.set_in_drag(true);
    }
    let mut quiet = 0;
    // Keys typed at once are all the drag's before the source is asked
    // again: Escape typed (down and up) cancels it and the program's loop
    // gets no WM_KEYUP (#1696, ncmouse1600.c round r1696, run 51351884421).
    let mut keys_waiting = false;
    while !drag.done {
        if !keys_waiting {
            drag.step(ctx, memory);
            if drag.done {
                break;
            }
            drag.show_image(ctx, memory);
        }
        keys_waiting = false;
        use crate::win32::user::{HandedOut, Waited};
        match crate::win32::user::next_drag_input(ctx, memory, DRAG_TICK_US) {
            Waited::Input(RawInput::Key { vk, down, .. }) => {
                drag.escape |= vk == 0x1B && down;
                keys_waiting = matches!(ctx.shared.borrow().gui.input.front(), Some(RawInput::Key { .. }));
            }
            Waited::Input(_) => {}
            // The pointer rests: the target hears DragOver again (it may
            // scroll, or change its mind), as ole32's timer has it.
            Waited::Tick => {}
            // WM_QUIT posted to the thread: the drag ends, E_FAIL, and it
            // is posted again for the program's loop (#1696, ncmouse1600.c
            // round r1696, run 51351884421).
            Waited::Handed(HandedOut::Quit(code)) => {
                let thread = memory.current_thread();
                ctx.shared.borrow_mut().gui.thread_posted.push_front((thread, crate::win32::GuestMessage { hwnd: 0, message: crate::win32::user::WM_QUIT, wparam: code, lparam: 0 }));
                drag.end(ctx, memory, E_FAIL);
                break;
            }
            // Another of the thread's messages handed out: the source is
            // asked again (Windows, the same run).
            Waited::Handed(_) => {}
            // No more input (the program is ending, or a script ran out):
            // as if Esc were pressed; a source that goes on is cancelled.
            Waited::Stopped => {
                quiet += 1;
                drag.escape = true;
                if quiet > 1 || memory.stopping() {
                    drag.end(ctx, memory, DRAGDROP_S_CANCEL);
                    break;
                }
            }
        }
        // A key posted to one of the thread's windows is the drag's input:
        // WM_KEYDOWN Escape cancels it (the same run).
        if let Some(key) = crate::win32::user::take_posted_key(ctx, memory.current_thread()) {
            if key.message == crate::win32::user::WM_KEYDOWN && key.wparam == 0x1B {
                drag.escape = true;
            }
        }
        let files = virtual_files(drag.copy.as_deref().unwrap_or_default());
        answer_asks(ctx, memory, drag.session, drag.data, &files);
        let shared = ctx.shared.borrow();
        drag.at = shared.gui.cursor;
        drag.keys = key_state(&shared.gui.keys);
    }
    // Asked no more: what is still asked is answered with nothing.
    drag_over(drag.session);
    drag.release(ctx);
    ctx.shared.borrow_mut().heap.free(cell);
    ctx.shared.borrow_mut().ext.get_mut::<DragImages>().0.remove(&data);
    ctx.shared.borrow_mut().ext.get_mut::<Describable>().0.remove(&data);
    let _ = memory.write_bytes_at(effect_out, &drag.effect.to_le_bytes());
    if trace() {
        eprintln!("[dragdrop] DoDragDrop ends {:#x}, effect {:#x}", drag.result, drag.effect);
    }
    drag.result
}

/// Send a drag message to process `pid`'s window `hwnd` and wait (here:
/// a modal loop cannot come off the CPU) for its target's answer, at most
/// `wait_ms` since it last heard from it (`serve` answers what the target
/// asks meanwhile: true when it asked). None when it did not answer.
#[allow(clippy::too_many_arguments)]
fn send_remote(ctx: &ApiContext, memory: &mut dyn GuestMemory, pid: u32, hwnd: u32, message: u32, payload: &Payload, wait_ms: u64, serve: &mut dyn FnMut(&ApiContext, &mut dyn GuestMemory) -> bool) -> Option<u32> {
    use crate::win32::xmsg::{abandon, deliver_to, take_answer, Kind, Message};
    let me = ctx.shared.borrow().pid;
    let thread = memory.current_thread();
    let bytes = payload.encode();
    if !crate::win32::kobj::with(|k| k.answers(pid)) {
        return None;
    }
    let id = deliver_to(pid, Message { id: 0, high: (0, 0), from: me, thread, hwnd, message, wparam: bytes.len() as u32, lparam: 1, wide: true, kind: Kind::Sent, data: Some(bytes) });
    let mut since = crate::win32::clock::uptime_us();
    loop {
        crate::win32::user::deliver_sent(ctx, memory);
        if serve(ctx, memory) {
            since = crate::win32::clock::uptime_us();
        }
        if let Some(reply) = take_answer(id) {
            return Some(reply.result);
        }
        let waited = crate::win32::clock::uptime_us().saturating_sub(since) / 1000;
        if memory.stopping() || !crate::win32::kobj::with(|k| k.answers(pid)) || waited >= wait_ms {
            abandon(pid, id);
            return None;
        }
        // (What the target, or another, asked of this process's memory
        // meanwhile, #1533.)
        crate::win32::remote::serve(ctx, memory);
        memory.pump(true);
    }
}
