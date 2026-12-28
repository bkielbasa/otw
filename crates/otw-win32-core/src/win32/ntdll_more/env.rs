//! The run-time library's environments (a block of `name=value` strings,
//! each with its terminator, an empty string last), as Windows answered
//! `conf2255 env`. No block means the process's own environment.
//!
//! - RtlQueryEnvironmentVariable_U(block, &name, &value): the name in any
//!   case; the value with its terminator, Length without it. No room for
//!   both: STATUS_BUFFER_TOO_SMALL, Length the bytes of the value. No
//!   such variable (an empty name too): STATUS_VARIABLE_NOT_FOUND, Length 0.
//! - RtlSetEnvironmentVariable(&block, &name, &value): the block made
//!   anew, kept sorted by name without regard to case; a variable there
//!   already keeps its name's case; no value takes it out (also when it
//!   is not there). An empty name, or '=' in it after its first character,
//!   is STATUS_INVALID_PARAMETER.
//! - RtlCreateEnvironment(copy, &block): an empty block, or a copy of the
//!   process's. RtlDestroyEnvironment frees one.
//! - RtlExpandEnvironmentStrings_U(block, &source, &destination, &bytes
//!   needed): `%name%` becomes the value, a name that is no variable
//!   stays as it is; the bytes needed count the terminator; too little
//!   room is STATUS_BUFFER_TOO_SMALL with the destination's Length as it
//!   was.
//! - RtlQueryEnvironmentVariable and RtlExpandEnvironmentStrings take
//!   pointers and counts of characters instead (`ntdll2255 obj`): the
//!   first gives the value's length, or with too little room the length
//!   with the terminator and an empty string; the second always the
//!   length with the terminator.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const K32: &str = "KERNEL32.dll";
const PERCENT: u16 = b'%' as u16;
const EQUALS: u16 = b'=' as u16;

type Variable = (Vec<u16>, Vec<u16>);

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "RtlDestroyEnvironment" => 1,
        "RtlCreateEnvironment" => 2,
        "RtlQueryEnvironmentVariable_U" | "RtlSetEnvironmentVariable" => 3,
        "RtlExpandEnvironmentStrings_U" => 4,
        "RtlQueryEnvironmentVariable" | "RtlExpandEnvironmentStrings" => 6,
        _ => return None,
    })
}

/// A name as names are compared: upper case, a character at a time.
fn fold(name: &[u16]) -> Vec<u16> {
    name.iter()
        .map(|&unit| {
            let upper = char::from_u32(u32::from(unit)).map(|c| c.to_uppercase());
            match upper {
                Some(mut upper) if upper.len() == 1 => upper.next().and_then(|c| u16::try_from(u32::from(c)).ok()).unwrap_or(unit),
                _ => unit,
            }
        })
        .collect()
}

/// The variables of the block at `va`.
fn read_block(memory: &mut dyn GuestMemory, va: u64) -> Vec<Variable> {
    let mut variables = Vec::new();
    let mut at = va;
    // (A block of 32,767 variables at most: one that never ends is not read on.)
    while variables.len() < 0x7FFF {
        let entry = crate::win32::unicode::read_wstr_at(memory, at);
        if entry.is_empty() {
            break;
        }
        at += (entry.len() as u64 + 1) * 2;
        // (A name may start with '=': the drives' directories, `=C:`.)
        if let Some(split) = entry.iter().skip(1).position(|&unit| unit == EQUALS) {
            variables.push((entry[..split + 1].to_vec(), entry[split + 2..].to_vec()));
        }
    }
    variables
}

/// The variables as a block.
pub fn block_bytes(variables: &[Variable]) -> Vec<u8> {
    let mut units = Vec::new();
    for (name, value) in variables {
        units.extend_from_slice(name);
        units.push(EQUALS);
        units.extend_from_slice(value);
        units.push(0);
    }
    units.push(0);
    if variables.is_empty() {
        units.push(0);
    }
    wide_bytes(&units)
}

/// The process's own variables.
fn process_variables(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<Variable> {
    let block = win32(ctx, memory, K32, "GetEnvironmentStringsW", &[]);
    if block == 0 {
        return Vec::new();
    }
    let variables = read_block(memory, block);
    win32(ctx, memory, K32, "FreeEnvironmentStringsW", &[block]);
    variables
}

/// `count` characters at `va`.
fn characters(memory: &mut dyn GuestMemory, va: u64, count: u64) -> Vec<u16> {
    let bytes = memory.read_bytes_at(va, 2 * count.min(0x10_0000) as usize).unwrap_or_default();
    bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

pub(super) fn variables_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u64) -> Vec<Variable> {
    if block == 0 { process_variables(ctx, memory) } else { read_block(memory, block) }
}

pub fn lookup<'a>(variables: &'a [Variable], name: &[u16]) -> Option<&'a [u16]> {
    let wanted = fold(name);
    variables.iter().find(|(known, _)| fold(known) == wanted).map(|(_, value)| value.as_slice())
}

/// RtlSetEnvironmentVariable on a list: `false` for a name that is none.
pub fn set(variables: &mut Vec<Variable>, name: &[u16], value: Option<&[u16]>) -> bool {
    if name.is_empty() || name.iter().skip(1).any(|&unit| unit == EQUALS) {
        return false;
    }
    let wanted = fold(name);
    let at = variables.iter().position(|(known, _)| fold(known) == wanted);
    match (at, value) {
        (Some(at), Some(value)) => variables[at].1 = value.to_vec(),
        (Some(at), None) => {
            variables.remove(at);
        }
        (None, Some(value)) => {
            let before = variables.iter().position(|(known, _)| fold(known) > wanted).unwrap_or(variables.len());
            variables.insert(before, (name.to_vec(), value.to_vec()));
        }
        (None, None) => {}
    }
    true
}

/// `text` with each `%name%` that is a variable replaced by its value,
/// in the pieces it is written in: a character, or a whole value.
pub fn expand(variables: &[Variable], text: &[u16]) -> Vec<Vec<u16>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < text.len() {
        if text[at] == PERCENT {
            if let Some(length) = text[at + 1..].iter().position(|&unit| unit == PERCENT) {
                if let Some(value) = lookup(variables, &text[at + 1..at + 1 + length]) {
                    out.push(value.to_vec());
                    at += length + 2;
                    continue;
                }
            }
        }
        out.push(vec![text[at]]);
        at += 1;
    }
    out
}

/// A new block of the heap's holding `variables`.
fn new_block(ctx: &ApiContext, memory: &mut dyn GuestMemory, variables: &[Variable]) -> u32 {
    let bytes = block_bytes(variables);
    let va = alloc(ctx, bytes.len());
    if va != 0 {
        let _ = memory.write_bytes(va, &bytes);
    }
    va
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| super::arg(a, i);
    let status = |s: u32| Some(u64::from(s));
    match name {
        "RtlCreateEnvironment" => {
            let variables = if arg(0) as u8 != 0 { process_variables(ctx, memory) } else { Vec::new() };
            let block = new_block(ctx, memory, &variables);
            if block == 0 {
                return status(STATUS_NO_MEMORY);
            }
            let _ = memory.write_ptr_at(arg(1), u64::from(block));
            status(STATUS_SUCCESS)
        }
        "RtlDestroyEnvironment" => {
            if let Ok(block) = u32::try_from(arg(0)) {
                free(ctx, block);
            }
            status(STATUS_SUCCESS)
        }
        "RtlQueryEnvironmentVariable_U" => {
            let variables = variables_of(ctx, memory, arg(0));
            let wanted = counted_wide(memory, arg(1));
            let (_, maximum, buffer) = counted(memory, arg(2));
            let Some(value) = lookup(&variables, &wanted).filter(|_| !wanted.is_empty()) else {
                write_u16(memory, arg(2), 0);
                return status(STATUS_VARIABLE_NOT_FOUND);
            };
            write_u16(memory, arg(2), (value.len() * 2) as u16);
            if value.len() * 2 + 2 > maximum as usize {
                if maximum >= 2 {
                    let _ = memory.write_bytes_at(buffer, &[0, 0]);
                }
                return status(STATUS_BUFFER_TOO_SMALL);
            }
            let mut bytes = wide_bytes(value);
            bytes.extend_from_slice(&[0, 0]);
            let _ = memory.write_bytes_at(buffer, &bytes);
            status(STATUS_SUCCESS)
        }
        "RtlSetEnvironmentVariable" => {
            let wanted = counted_wide(memory, arg(1));
            let value = (arg(2) != 0).then(|| counted_wide(memory, arg(2)));
            let block = if arg(0) == 0 { 0 } else { memory.read_ptr_at(arg(0)).unwrap_or(0) };
            if block == 0 {
                // The process's own: KERNEL32 keeps it.
                if wanted.is_empty() || wanted.iter().skip(1).any(|&unit| unit == EQUALS) {
                    return status(STATUS_INVALID_PARAMETER);
                }
                let name_at = alloc_wide(ctx, memory, &wanted);
                let value_at = value.as_ref().map_or(0, |value| alloc_wide(ctx, memory, value));
                win32(ctx, memory, K32, "SetEnvironmentVariableW", &[u64::from(name_at), u64::from(value_at)]);
                free(ctx, name_at);
                free(ctx, value_at);
                return status(STATUS_SUCCESS);
            }
            let mut variables = read_block(memory, block);
            if !set(&mut variables, &wanted, value.as_deref()) {
                return status(STATUS_INVALID_PARAMETER);
            }
            let made = new_block(ctx, memory, &variables);
            if made == 0 {
                return status(STATUS_NO_MEMORY);
            }
            if let Ok(old) = u32::try_from(block) {
                free(ctx, old);
            }
            let _ = memory.write_ptr_at(arg(0), u64::from(made));
            status(STATUS_SUCCESS)
        }
        // (block, name, its characters, buffer, its characters, &length)
        "RtlQueryEnvironmentVariable" => {
            let variables = variables_of(ctx, memory, arg(0));
            let wanted = characters(memory, arg(1), arg(2));
            let answer = |memory: &mut dyn GuestMemory, text: &[u16], length: usize, result: u32| {
                let _ = memory.write_bytes_at(arg(3), &wide_bytes(text));
                let _ = memory.write_ptr_at(arg(5), length as u64);
                status(result)
            };
            let Some(value) = lookup(&variables, &wanted).filter(|_| !wanted.is_empty()) else {
                return answer(memory, &[], 0, STATUS_VARIABLE_NOT_FOUND);
            };
            let whole = [value, &[0]].concat();
            if whole.len() as u64 > arg(4) {
                return answer(memory, if arg(4) == 0 { &[] } else { &[0] }, whole.len(), STATUS_BUFFER_TOO_SMALL);
            }
            answer(memory, &whole, value.len(), STATUS_SUCCESS)
        }
        // (block, source, its characters, buffer, its characters, &needed)
        "RtlExpandEnvironmentStrings" => {
            let variables = variables_of(ctx, memory, arg(0));
            let pieces = expand(&variables, &characters(memory, arg(1), arg(2)));
            let text = [pieces.concat(), vec![0]].concat();
            if arg(5) != 0 {
                let _ = memory.write_ptr_at(arg(5), text.len() as u64);
            }
            if text.len() as u64 > arg(4) {
                return status(STATUS_BUFFER_TOO_SMALL);
            }
            let _ = memory.write_bytes_at(arg(3), &wide_bytes(&text));
            status(STATUS_SUCCESS)
        }
        "RtlExpandEnvironmentStrings_U" => {
            let variables = variables_of(ctx, memory, arg(0));
            let pieces = expand(&variables, &counted_wide(memory, arg(1)));
            let text: Vec<u16> = pieces.concat();
            let needed = (text.len() + 1) * 2;
            if arg(3) != 0 {
                let _ = memory.write_u32_at(arg(3), needed as u32);
            }
            let (_, maximum, buffer) = counted(memory, arg(2));
            if needed > maximum as usize {
                // The pieces that fit whole are there, then a terminator;
                // the Length stays as it was.
                let room = usize::from(maximum) / 2;
                let mut written: Vec<u16> = Vec::new();
                for piece in &pieces {
                    if written.len() + piece.len() >= room {
                        break;
                    }
                    written.extend_from_slice(piece);
                }
                if room > 0 {
                    written.push(0);
                    let _ = memory.write_bytes_at(buffer, &wide_bytes(&written));
                }
                return status(STATUS_BUFFER_TOO_SMALL);
            }
            let mut bytes = wide_bytes(&text);
            bytes.extend_from_slice(&[0, 0]);
            let _ = memory.write_bytes_at(buffer, &bytes);
            write_u16(memory, arg(2), (text.len() * 2) as u16);
            status(STATUS_SUCCESS)
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "env_tests.rs"]
mod tests;
