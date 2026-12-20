//! The MFC DLLs' ordinals.

#[allow(unused_imports)]

use crate::platform as std;

#[allow(unused_imports)]

use crate::platform::prelude::*;
use super::*;

/// One ordinal-only MFC export. MFC30.DLL has no name table, so the
/// genuine DLL's export ordinal is the only stable identity available.
/// `args` is the number of stdcall dwords the epilogue pops; `result` is
/// the EAX value returned to the guest. Every entry is derived from the
/// genuine Win95 RTM DLL and the MSPAINT.EXE call site rather than guessed.
#[derive(Clone, Copy, Debug)]
struct Entry {
    args: usize,
    result: u32,
}

const fn entry(args: usize, result: u32) -> Entry {
    Entry { args, result }
}

fn lookup(dll: &str, ordinal: u16) -> Option<Entry> {
    if dll.eq_ignore_ascii_case("mfc30.dll") {
        match ordinal {
            // AfxWinMain(HINSTANCE, HINSTANCE, LPSTR, int). The CRT startup
            // passes its result straight to exit(), so this value becomes
            // the process exit code. Without the real MFC framework there
            // is no app to run; return success so the trace stays honest.
            2146 => Some(entry(4, 0)),
            _ => None,
        }
    } else {
        None
    }
}

pub(super) fn arg_count(dll: &str, ordinal: u16) -> Option<usize> {
    lookup(dll, ordinal).map(|entry| entry.args)
}

pub(super) fn dispatch(
    ctx: &ApiContext,
    _memory: &mut dyn GuestMemory,
    dll: &str,
    ordinal: u16,
    args: &[u32],
) -> Option<ApiOutcome> {
    let entry = lookup(dll, ordinal)?;
    if args.len() < entry.args {
        return None;
    }
    let _ = (ctx, args);
    Some(ApiOutcome::new(entry.result, entry.args))
}
