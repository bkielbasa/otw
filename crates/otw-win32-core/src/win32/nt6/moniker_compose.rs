//! Putting monikers together and apart (#1623): IMoniker::ComposeWith,
//! CreateGenericComposite, Inverse, Enum, CommonPrefixWith and
//! RelativePathTo, as measured on Windows (`ole1624.c`, the `mkcompose`,
//! `mkgeneric`, `mkprefix` and `mkrelative` lines).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::moniker::*;
use super::typeinfo::{read_ptr, write_ptr};
use crate::win32::{ApiContext, GuestMemory};

/// What `left.ComposeWith(right, TRUE)` gives: Ok(the moniker, 0 for
/// none) or Err(MK_E_NEEDGENERIC or another failure). The program's
/// monikers are asked through their vtables.
fn compose_only(ctx: &ApiContext, memory: &mut dyn GuestMemory, left: u64, right: u64) -> Result<u64, u64> {
    let Some(kind) = kind_of(ctx, left) else {
        let Some(at) = ctx.shared.borrow_mut().heap.alloc(8) else { return Err(E_OUTOFMEMORY) };
        let at = u64::from(at);
        write_ptr(memory, at, 0);
        let hr = method_or_ours(ctx, memory, left, 11, &[right, 1, at]);
        let out = read_ptr(memory, at);
        free(ctx, at);
        return if hr == S_OK || hr == MK_S_REDUCED_TO_SELF { Ok(out) } else { Err(hr) };
    };
    let right_kind = kind_of(ctx, right);
    match (&kind, &right_kind) {
        // An anti moniker takes away what it follows (but another anti
        // moniker, a new moniker or a composite).
        (Kind::File { .. } | Kind::Item { .. } | Kind::Class(_) | Kind::Pointer(_), Some(Kind::Anti(count))) => {
            if *count == 1 {
                Ok(0)
            } else {
                Ok(new(ctx, memory, Kind::Anti(count - 1)))
            }
        }
        // A relative path after a file's: one path.
        (Kind::File { path, .. }, Some(Kind::File { path: more, .. })) if relative(more) && split_anti(more).0 == 0 => {
            let mut joined = path.clone();
            if !joined.is_empty() && joined.last() != Some(&u16::from(b'\\')) {
                joined.push(u16::from(b'\\'));
            }
            joined.extend_from_slice(more);
            Ok(new(ctx, memory, Kind::File { path: joined, saved: None }))
        }
        _ => Err(MK_E_NEEDGENERIC),
    }
}

/// Whether a path is relative (no drive, no leading `\`).
fn relative(path: &[u16]) -> bool {
    !(path.first() == Some(&u16::from(b'\\')) || path.get(1) == Some(&u16::from(b':')))
}

/// IMoniker::ComposeWith(right, only if not generic, &out).
pub(super) fn compose_with(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, right: u64, only: bool, out: u64) -> u64 {
    if out == 0 {
        return E_INVALIDARG;
    }
    write_ptr(memory, out, 0);
    if right == 0 {
        return E_INVALIDARG;
    }
    let composite = matches!(kind_of(ctx, this), Some(Kind::Composite(_)));
    let result = if composite { Err(MK_E_NEEDGENERIC) } else { compose_only(ctx, memory, this, right) };
    let result = match result {
        Err(MK_E_NEEDGENERIC) if !only => generic(ctx, memory, this, right),
        other => other,
    };
    match result {
        Ok(moniker) => {
            write_ptr(memory, out, moniker);
            S_OK
        }
        Err(hr) => hr,
    }
}

/// A composite of `parts` (each AddRef'd here), the one part itself, or
/// 0 for none.
fn of_parts(ctx: &ApiContext, memory: &mut dyn GuestMemory, parts: Vec<u64>) -> Result<u64, u64> {
    match parts.len() {
        0 => Ok(0),
        1 => {
            add_ref(ctx, memory, parts[0]);
            Ok(parts[0])
        }
        _ => {
            for &part in &parts {
                add_ref(ctx, memory, part);
            }
            let moniker = new(ctx, memory, Kind::Composite(parts.clone()));
            if moniker == 0 {
                for part in parts {
                    release(ctx, memory, part);
                }
                return Err(E_OUTOFMEMORY);
            }
            Ok(moniker)
        }
    }
}

/// CreateGenericComposite(left, right): one of them if the other is NULL;
/// else the parts of both, the last of the left composed with the first
/// of the right (ComposeWith, only if not generic) while they compose.
pub(super) fn generic(ctx: &ApiContext, memory: &mut dyn GuestMemory, left: u64, right: u64) -> Result<u64, u64> {
    if left == 0 || right == 0 {
        let one = left | right;
        add_ref(ctx, memory, one);
        return Ok(one);
    }
    let mut l = parts(ctx, left);
    let mut r = parts(ctx, right);
    r.reverse();
    // The monikers composing made: released once the composite holds them.
    let mut made = Vec::new();
    while let (Some(&a), Some(&b)) = (l.last(), r.last()) {
        match compose_only(ctx, memory, a, b) {
            Err(MK_E_NEEDGENERIC) => break,
            Err(hr) => {
                for m in made {
                    release(ctx, memory, m);
                }
                return Err(hr);
            }
            Ok(x) => {
                l.pop();
                r.pop();
                if x != 0 {
                    made.push(x);
                    l.push(x);
                }
            }
        }
    }
    r.reverse();
    l.extend(r);
    let result = of_parts(ctx, memory, l);
    for m in made {
        release(ctx, memory, m);
    }
    result
}

/// IMoniker::Enum(forward, &enum): a composite's parts; none of the
/// others (S_OK, NULL; a pointer moniker E_NOTIMPL).
pub(super) fn enumerate(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, forward: bool, out: u64) -> u64 {
    if out == 0 {
        return E_INVALIDARG;
    }
    write_ptr(memory, out, 0);
    match kind_of(ctx, this) {
        Some(Kind::Composite(mut parts)) => {
            if !forward {
                parts.reverse();
            }
            let e = new_enum(ctx, memory, parts, 0);
            write_ptr(memory, out, e);
            if e == 0 {
                E_OUTOFMEMORY
            } else {
                S_OK
            }
        }
        Some(Kind::Pointer(_)) => E_NOTIMPL,
        _ => S_OK,
    }
}

/// A moniker's inverse: an anti moniker; a composite's parts' inverses in
/// reverse order; none of an anti moniker (MK_E_NOINVERSE).
pub(super) fn inverse(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64) -> Result<u64, u64> {
    let Some(kind) = kind_of(ctx, this) else {
        let Some(at) = ctx.shared.borrow_mut().heap.alloc(8) else { return Err(E_OUTOFMEMORY) };
        let at = u64::from(at);
        write_ptr(memory, at, 0);
        let hr = method_or_ours(ctx, memory, this, 17, &[at]);
        let out = read_ptr(memory, at);
        free(ctx, at);
        return if hr == S_OK { Ok(out) } else { Err(hr) };
    };
    match kind {
        Kind::Anti(_) => Err(MK_E_NOINVERSE),
        Kind::Composite(parts) => {
            let mut whole = 0;
            for &part in parts.iter().rev() {
                let one = match inverse(ctx, memory, part) {
                    Ok(one) => one,
                    Err(hr) => {
                        release(ctx, memory, whole);
                        return Err(hr);
                    }
                };
                let next = generic(ctx, memory, whole, one);
                release(ctx, memory, whole);
                release(ctx, memory, one);
                whole = next?;
            }
            Ok(whole)
        }
        _ => {
            let anti = new(ctx, memory, Kind::Anti(1));
            if anti == 0 {
                Err(E_OUTOFMEMORY)
            } else {
                Ok(anti)
            }
        }
    }
}

pub(super) fn inverse_out(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, out: u64) -> u64 {
    if out == 0 {
        return E_INVALIDARG;
    }
    match inverse(ctx, memory, this) {
        Ok(moniker) => {
            write_ptr(memory, out, moniker);
            S_OK
        }
        Err(hr) => {
            write_ptr(memory, out, 0);
            hr
        }
    }
}

/// IMoniker::CommonPrefixWith(other, &prefix): an equal moniker MK_S_US
/// (this one; a composite a new one of its parts), a composite starting
/// with this one MK_S_ME, nothing shared MK_E_NOPREFIX (NULL).
pub(super) fn common_prefix(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, other: u64, out: u64) -> u64 {
    if out == 0 {
        return E_INVALIDARG;
    }
    write_ptr(memory, out, 0);
    if other == 0 {
        return E_INVALIDARG;
    }
    let mine = parts(ctx, this);
    let theirs = parts(ctx, other);
    let shared = mine.iter().zip(&theirs).take_while(|(&a, &b)| equal(ctx, memory, a, b)).count();
    if shared == 0 {
        return MK_E_NOPREFIX;
    }
    let composite = matches!(kind_of(ctx, this), Some(Kind::Composite(_)));
    let hr = match (shared == mine.len(), shared == theirs.len()) {
        (true, true) => MK_S_US,
        (true, false) => MK_S_ME,
        (false, true) => MK_S_HIM,
        (false, false) => S_OK,
    };
    let prefix = if !composite {
        add_ref(ctx, memory, this);
        this
    } else {
        // (A composite's prefix is a new moniker, even all of it.)
        let common = mine[..shared].to_vec();
        if common.len() == 1 {
            add_ref(ctx, memory, common[0]);
            common[0]
        } else {
            match of_parts(ctx, memory, common) {
                Ok(m) => m,
                Err(hr) => return hr,
            }
        }
    };
    write_ptr(memory, out, prefix);
    hr
}

/// IMoniker::RelativePathTo(other, &relative): a file moniker's path from
/// it to another file's (`nt6::mkparse`); an item moniker has none
/// (MK_E_NOTBINDABLE), a pointer moniker E_NOTIMPL; the others give the
/// other one (MK_S_HIM).
pub(super) fn relative_path_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, other: u64, out: u64) -> u64 {
    if out == 0 {
        return E_INVALIDARG;
    }
    write_ptr(memory, out, 0);
    if other == 0 {
        return E_INVALIDARG;
    }
    let him = |memory: &mut dyn GuestMemory| {
        add_ref(ctx, memory, other);
        write_ptr(memory, out, other);
        MK_S_HIM
    };
    match kind_of(ctx, this) {
        Some(Kind::Item { .. }) => MK_E_NOTBINDABLE,
        Some(Kind::Pointer(_)) => E_NOTIMPL,
        Some(Kind::File { path, .. }) => {
            // To another file, or a composite starting with one: the
            // relative path (and the rest of the composite after it).
            let theirs = parts(ctx, other);
            let Some(Kind::File { path: to, .. }) = theirs.first().and_then(|&first| kind_of(ctx, first)) else { return him(memory) };
            let Some(relative) = super::mkparse::relative_path(&path, &to) else { return him(memory) };
            let file = new(ctx, memory, Kind::File { path: relative, saved: None });
            if file == 0 {
                return E_OUTOFMEMORY;
            }
            let mut all = vec![file];
            all.extend_from_slice(&theirs[1..]);
            let result = of_parts(ctx, memory, all);
            release(ctx, memory, file);
            match result {
                Ok(moniker) => {
                    write_ptr(memory, out, moniker);
                    S_OK
                }
                Err(hr) => hr,
            }
        }
        _ => him(memory),
    }
}
