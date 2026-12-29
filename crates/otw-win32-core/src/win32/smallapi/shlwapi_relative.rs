//! SHLWAPI's PathRelativePathTo and PathUnExpandEnvStrings (#2540). As
//! Windows answered `shl2540.c` (testdata/shl2540-windows.txt, run
//! 52635282185, the same in both widths and on both servers):
//!
//! PathRelativePathTo(out, from, fromAttr, to, toAttr):
//! - an empty path, and a NULL argument, give FALSE and write nothing;
//! - from is read as its first 259 units; a to of more than 259 is FALSE;
//! - a path that is not a directory (attribute 0x10 not set) has its last
//!   name left out of its folders; a to that is a file keeps its name
//!   apart, so `C:\a` as a file is in `C:\` and `..\a` from `C:\a\`;
//! - the folders the two share (case aside) are kept, each one more of
//!   from's is "..\"; with none to go up "." or ".\" ; the rest is to's
//!   text after the shared folders, its leading backslash dropped;
//! - the two must share their first folder ("C:" and "C:", a UNC share's
//!   parts), else FALSE: other drives, a relative path and a rooted one,
//!   and "/" (not a separator) too;
//! - a result of more than 259 units is FALSE.
//!
//! PathUnExpandEnvStrings(path, out, cch):
//! - the first of APPDATA, USERPROFILE, ALLUSERSPROFILE, ProgramFiles,
//!   SystemRoot and SystemDrive whose value begins the path (case aside,
//!   with no word boundary after it, its trailing backslash taken with
//!   it) is replaced by "%NAME%" and the rest of the path follows; the
//!   measured order is APPDATA before USERPROFILE and every one before
//!   SystemDrive, the order of the rest is not measured;
//! - no variable matches, an empty path: FALSE and nothing written;
//! - a result that does not fit in cch: FALSE and nothing written (cch 0,
//!   1, 5, 8, 13 measured; the room needed is taken as the result and its
//!   NUL).
//!
//! The lists of names that Windows reads are the probe's, measured with
//! values the probe set (run 52635282185; the environment's own values
//! for USERPROFILE and the rest).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{unicode, ApiContext, GuestMemory};

use super::{api, is_wide, read_text_at, release, scratch, scratch_wide, write_text_at};

const K32: &str = "KERNEL32.dll";
const MAX_PATH_UNITS: usize = 259;
const MAX_ENV_UNITS: usize = 1024;
const DIRECTORY: u32 = 0x10;
const BACKSLASH: u16 = b'\\' as u16;
const DOT: u16 = b'.' as u16;
/// The variables PathUnExpandEnvStrings replaces, in the order it tries them.
const VARIABLES: [&str; 6] = ["APPDATA", "USERPROFILE", "ALLUSERSPROFILE", "ProgramFiles", "SystemRoot", "SystemDrive"];

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "PathRelativePathToA" | "PathRelativePathToW" => 5,
        "PathUnExpandEnvStringsA" | "PathUnExpandEnvStringsW" => 3,
        _ => return None,
    })
}

fn lower(unit: u16) -> u16 {
    if (u16::from(b'A')..=u16::from(b'Z')).contains(&unit) {
        unit + 32
    } else {
        unit
    }
}

/// Whether two texts are the same, case aside.
fn same(a: &[u16], b: &[u16]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(&x, &y)| lower(x) == lower(y))
}

/// The folders of `path` as the ranges of their names: a directory's are
/// all its names (a last one left empty by a trailing backslash is not
/// one), a file's are all but its own name.
fn folders(path: &[u16], directory: bool) -> Vec<(usize, usize)> {
    let mut parts = Vec::new();
    let mut start = 0;
    for (i, &unit) in path.iter().enumerate() {
        if unit == BACKSLASH {
            parts.push((start, i));
            start = i + 1;
        }
    }
    parts.push((start, path.len()));
    if directory {
        if parts.len() > 1 && parts.last().is_some_and(|&(a, b)| a == b) {
            parts.pop();
        }
    } else {
        parts.pop();
    }
    parts
}

/// PathRelativePathTo's text for `from` (attribute `from_attr`) and `to`.
fn relative(from: &[u16], from_attr: u32, to: &[u16], to_attr: u32) -> Option<Vec<u16>> {
    if from.is_empty() || to.is_empty() || to.len() > MAX_PATH_UNITS {
        return None;
    }
    let from = &from[..from.len().min(MAX_PATH_UNITS)];
    let from_folders = folders(from, from_attr & DIRECTORY != 0);
    let to_folders = folders(to, to_attr & DIRECTORY != 0);
    let shared = from_folders.iter().zip(&to_folders).take_while(|(a, b)| same(&from[a.0..a.1], &to[b.0..b.1])).count();
    if shared == 0 && (!from_folders.is_empty() || !to_folders.is_empty()) {
        return None;
    }
    let ups = from_folders.len() - shared;
    let position = if shared == 0 { 0 } else { to_folders[shared - 1].1 };
    let rest = &to[position..];
    if rest.is_empty() {
        if ups == 0 {
            return Some(vec![DOT]);
        }
        // "..\..\" is "..\.." here.
        let mut text: Vec<u16> = [DOT, DOT, BACKSLASH].repeat(ups);
        text.pop();
        return Some(text);
    }
    let tail = if rest[0] == BACKSLASH { &rest[1..] } else { rest };
    let mut text: Vec<u16> = if ups == 0 { vec![DOT, BACKSLASH] } else { [DOT, DOT, BACKSLASH].repeat(ups) };
    text.extend_from_slice(tail);
    (text.len() <= MAX_PATH_UNITS).then_some(text)
}

/// The variable `path` begins with, replaced as PathUnExpandEnvStrings
/// writes it; `value` reads a variable (empty when it is not set).
fn unexpand(path: &[u16], mut value: impl FnMut(&str) -> Vec<u16>) -> Option<Vec<u16>> {
    if path.is_empty() {
        return None;
    }
    for name in VARIABLES {
        let text = value(name);
        if text.is_empty() || text.len() > path.len() || !same(&path[..text.len()], &text) {
            continue;
        }
        let mut made: Vec<u16> = vec![u16::from(b'%')];
        made.extend(name.encode_utf16());
        made.push(u16::from(b'%'));
        made.extend_from_slice(&path[text.len()..]);
        return Some(made);
    }
    None
}

/// A variable's value (empty when it is not set or longer than the
/// scratch the probe's answer is read from).
fn environment(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str) -> Vec<u16> {
    let name_units: Vec<u16> = name.encode_utf16().collect();
    let name_at = scratch_wide(ctx, memory, &name_units, 0);
    let buffer = scratch(ctx, memory, MAX_ENV_UNITS * 2);
    let got = api(ctx, memory, K32, "GetEnvironmentVariableW", &[name_at, buffer, MAX_ENV_UNITS as u32]);
    let text = if got == 0 || got as usize >= MAX_ENV_UNITS { Vec::new() } else { unicode::read_wstr(memory, buffer) };
    release(ctx, name_at);
    release(ctx, buffer);
    text
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let wide = is_wide(name);
    let whole = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    if name.starts_with("PathRelativePathTo") {
        // (out, from, from's attributes, to, to's attributes)
        let (out, from, to) = (whole(0), whole(1), whole(3));
        if out == 0 || from == 0 || to == 0 {
            return Some(0);
        }
        let from_text = read_text_at(memory, from, wide);
        let to_text = read_text_at(memory, to, wide);
        return Some(match relative(&from_text, args[2], &to_text, args[4]) {
            Some(text) => {
                write_text_at(memory, out, &text, wide, true);
                1
            }
            None => 0,
        });
    }
    // (path, out, cch)
    let (path, out) = (whole(0), whole(1));
    if path == 0 || out == 0 {
        return Some(0);
    }
    let text = read_text_at(memory, path, wide);
    let cch = args[2] as usize;
    let made = unexpand(&text, |variable| environment(ctx, memory, variable));
    Some(match made {
        Some(made) if cch > made.len() => {
            write_text_at(memory, out, &made, wide, true);
            1
        }
        _ => 0,
    })
}

#[cfg(test)]
#[path = "shlwapi_relative_tests.rs"]
mod tests;
