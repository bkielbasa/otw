//! Files a target in another program asks the source for (#680).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Files a target in another program asks the source for (#680) ────────

/// What targets in other programs ask of the sources of the drags going
/// on: as on Windows a target's `GetData(FileContents, lindex)` reaches
/// the source's own data object (cross-process COM), the source's drag
/// loop reads file `lindex` from it when asked, while the drag goes on
/// (during DragOver, at the Drop), not only a copy taken at its start.
pub(super) struct Asks {
    /// The drags going on: their session and the source's process.
    pub(super) live: Vec<(u64, u32)>,
    pub(super) next: u64,
    /// Asked, not answered yet: (ask, session, file index).
    pub(super) asked: Vec<(u64, u64, u32)>,
    /// Answered: (ask, the file's bytes; None, the source has none).
    pub(super) answered: Vec<(u64, Option<Vec<u8>>)>,
    /// The drop description a target in another program set (#710).
    pub(super) described: Vec<(u64, DropDescription)>,
    /// The drags a target's IDropTargetHelper wants an image of (#710).
    wanted: Vec<u64>,
}

impl Asks {
    pub(super) const fn new() -> Self {
        Asks { live: Vec::new(), next: 0, asked: Vec::new(), answered: Vec::new(), described: Vec::new(), wanted: Vec::new() }
    }
}

/// Drag `session`'s target set (or, None, took back) its drop description.
pub(super) fn set_description(session: u64, description: Option<DropDescription>) {
    with_asks(|asks| {
        asks.described.retain(|d| d.0 != session);
        if let Some(description) = description {
            asks.described.push((session, description));
        }
    });
}

pub(super) fn description_of(session: u64) -> Option<DropDescription> {
    with_asks(|asks| asks.described.iter().find(|d| d.0 == session).map(|d| d.1.clone()))
}

/// A target's IDropTargetHelper::DragEnter of drag `session`: the drag
/// shows an image, the default one if its source gave none.
pub(super) fn want_image(session: u64) {
    with_asks(|asks| {
        if !asks.wanted.contains(&session) {
            asks.wanted.push(session);
        }
    });
}

pub(super) fn image_wanted(session: u64) -> bool {
    with_asks(|asks| asks.wanted.contains(&session))
}

static ASKS: Mutex<Asks> = Mutex::new(Asks::new());
#[cfg(any(test, feature = "testing"))]
thread_local! {
    static TEST_ASKS: Mutex<Asks> = const { Mutex::new(Asks::new()) };
    /// A unit test's source process: run while a target waits for it.
    pub(super) static TEST_SOURCE: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
}

pub(super) fn with_asks<T>(f: impl FnOnce(&mut Asks) -> T) -> T {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_ASKS.with(|a| f(&mut a.lock().unwrap_or_else(PoisonError::into_inner)));
    }
    f(&mut ASKS.lock().unwrap_or_else(PoisonError::into_inner))
}

/// How long a target waits for the source to read a file it asked for:
/// a source that hangs does not hang the target for good.
const ASK_WAIT_MS: u64 = 30_000;

/// Drag `session` is over: what its targets still ask is answered with
/// nothing, and they ask no more.
pub(super) fn drag_over(session: u64) {
    with_asks(|asks| {
        asks.live.retain(|&(s, _)| s != session);
        asks.described.retain(|d| d.0 != session);
        asks.wanted.retain(|&s| s != session);
        let gone: Vec<u64> = asks.asked.iter().filter(|a| a.1 == session).map(|a| a.0).collect();
        asks.asked.retain(|a| a.1 != session);
        asks.answered.extend(gone.into_iter().map(|id| (id, None)));
    });
}

/// The source's side: read each file the targets asked for of drag
/// `session` from its data object `data` (`files`, what its descriptor
/// names: a folder has no bytes). The target gets every byte the source
/// gives, as cross-process COM hands it the source's stream: the size a
/// descriptor names is only what the source expects (Firefox names 0 for
/// a picture it has shown before, and gives all of it). Whether any was
/// asked.
pub(super) fn answer_asks(ctx: &ApiContext, memory: &mut dyn GuestMemory, session: u64, data: impl Into<u64>, files: &[Virtual]) -> bool {
    let data = data.into();
    let asked: Vec<(u64, u32)> = with_asks(|asks| {
        let mine = asks.asked.iter().filter(|a| a.1 == session).map(|a| (a.0, a.2)).collect();
        asks.asked.retain(|a| a.1 != session);
        mine
    });
    for &(id, index) in &asked {
        let file = files.get(index as usize);
        let bytes = if file.is_some_and(|f| f.dir) { None } else { object_file_contents(ctx, memory, data, index, None) };
        if trace() {
            eprintln!("[dragdrop] a target asked for FileContents {index} (its descriptor's size {:?}): {:?} bytes", file.and_then(|f| f.size), bytes.as_ref().map(Vec::len));
        }
        with_asks(|asks| asks.answered.push((id, bytes)));
    }
    !asked.is_empty()
}

/// The target's side: ask the source of drag `session` for file `index`
/// and wait for its bytes. None when the drag is not going on any more,
/// the source has no such file, or it did not answer.
pub(super) fn ask_source(ctx: &ApiContext, memory: &mut dyn GuestMemory, session: u64, index: u32) -> Option<Vec<u8>> {
    let pid = with_asks(|asks| asks.live.iter().find(|l| l.0 == session).map(|l| l.1))?;
    let id = with_asks(|asks| {
        asks.next += 1;
        asks.asked.push((asks.next, session, index));
        asks.next
    });
    let since = crate::win32::clock::uptime_us();
    loop {
        if let Some(bytes) = with_asks(|asks| asks.answered.iter().position(|a| a.0 == id).map(|at| asks.answered.remove(at).1)) {
            return bytes;
        }
        let waited = crate::win32::clock::uptime_us().saturating_sub(since) / 1000;
        if !drag_going_on(session) || memory.stopping() || waited >= ASK_WAIT_MS || !source_alive(pid) {
            with_asks(|asks| {
                asks.asked.retain(|a| a.0 != id);
                asks.answered.retain(|a| a.0 != id);
            });
            return None;
        }
        #[cfg(any(test, feature = "testing"))]
        if crate::unit_tests() {
            let source = TEST_SOURCE.with(|s| s.borrow_mut().take());
            let Some(mut source) = source else { continue };
            source();
            TEST_SOURCE.with(|s| *s.borrow_mut() = Some(source));
            continue;
        }
        // (What is sent to this program meanwhile is answered.)
        crate::win32::user::deliver_sent(ctx, memory);
        // (And what another process asked of its memory, #1533.)
        crate::win32::remote::serve(ctx, memory);
        memory.pump(true);
    }
}

/// Whether drag `session` of a program goes on (its source answers).
pub(super) fn drag_going_on(session: u64) -> bool {
    with_asks(|asks| asks.live.iter().any(|l| l.0 == session))
}

fn source_alive(pid: u32) -> bool {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return true;
    }
    crate::win32::kobj::with(|k| k.answers(pid))
}
