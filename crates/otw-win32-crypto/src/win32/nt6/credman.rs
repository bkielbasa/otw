//! ADVAPI32's Credential Manager functions (#1053): CredWriteW/A,
//! CredReadW/A, CredEnumerateW/A, CredDeleteW/A, CredFree and
//! CredGetSessionTypes, for 32- and 64-bit programs, over the core's
//! store (`security::credman`, which says where entries are kept and
//! what Windows does with them).
//!
//! CREDENTIAL (measured, `scripts/windows-oracle/cred1053.c`):
//!
//! ```text
//!                      32-bit  64-bit
//! Flags                     0       0
//! Type                      4       4
//! TargetName                8       8
//! Comment                  12      16
//! LastWritten (FILETIME)   16      24
//! CredentialBlobSize       24      32
//! CredentialBlob           28      40
//! Persist                  32      48
//! AttributeCount           36      52
//! Attributes               40      56
//! TargetAlias              44      64
//! UserName                 48      72
//! size                     52      80
//! ```
//!
//! and CREDENTIAL_ATTRIBUTE: Keyword 0, Flags 4/8, ValueSize 8/12,
//! Value 12/16, 16/24 bytes. CredRead gives one block (the structure,
//! then its attributes, strings and secret), CredEnumerate one block of
//! the pointers and the structures; CredFree frees either. The A
//! functions' strings are in the ANSI code page.
//!
//! Bad input (measured): a NULL credential, target, out pointer, an
//! attribute array or value missing for its count or size, a secret
//! pointer missing for its size: ERROR_INVALID_PARAMETER.
//! CredGetSessionTypes with no array: RPC_X_NULL_REF_POINTER. Windows
//! faults on CredEnumerate's NULL count or list (an access violation);
//! OTW answers ERROR_INVALID_PARAMETER.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{fail, set_error};
use crate::win32::security::credman::{self, Attribute, Credential, ERROR_INVALID_PARAMETER, RPC_X_NULL_REF_POINTER};
use crate::win32::{unicode, ApiContext, GuestMemory, GuestMemoryAt};

/// A pointer-sized value at a whole address: every address of the
/// program's here is whole, a 64-bit program's above 4 GiB too (#2028).
fn pointer(memory: &mut dyn GuestMemory, va: u64) -> u64 {
    memory.read_ptr_at(va).unwrap_or(0)
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CredFree" => 1,
        "CredWriteW" | "CredWriteA" | "CredGetSessionTypes" => 2,
        "CredDeleteW" | "CredDeleteA" => 3,
        "CredReadW" | "CredReadA" | "CredEnumerateW" | "CredEnumerateA" => 4,
        _ => return None,
    })
}

/// The offsets of CREDENTIAL and CREDENTIAL_ATTRIBUTE for a pointer
/// width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub wide: bool,
}

impl Layout {
    pub fn of(memory: &dyn GuestMemory) -> Self {
        Self { wide: memory.ptr_size() == 8 }
    }

    pub fn pointer(self) -> u32 {
        if self.wide { 8 } else { 4 }
    }

    /// (TargetName, Comment, LastWritten, CredentialBlobSize,
    /// CredentialBlob, Persist, AttributeCount, Attributes, TargetAlias,
    /// UserName), and the size.
    pub fn credential(self) -> ([u32; 10], u32) {
        if self.wide {
            ([8, 16, 24, 32, 40, 48, 52, 56, 64, 72], 80)
        } else {
            ([8, 12, 16, 24, 28, 32, 36, 40, 44, 48], 52)
        }
    }

    /// (Flags, ValueSize, Value), and the size; Keyword is at 0.
    pub fn attribute(self) -> ([u32; 3], u32) {
        if self.wide {
            ([8, 12, 16], 24)
        } else {
            ([4, 8, 12], 16)
        }
    }
}

const TARGET: usize = 0;
const COMMENT: usize = 1;
const LAST_WRITTEN: usize = 2;
const BLOB_SIZE: usize = 3;
const BLOB: usize = 4;
const PERSIST: usize = 5;
const ATTRIBUTE_COUNT: usize = 6;
const ATTRIBUTES: usize = 7;
const ALIAS: usize = 8;
const USER: usize = 9;

fn read_string(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Option<String> {
    if va == 0 {
        return None;
    }
    Some(if wide {
        String::from_utf16_lossy(&unicode::read_wstr_at(memory, va))
    } else {
        String::from_utf16_lossy(&unicode::cp_to_wide(unicode::ACP, &crate::win32::read_cstr_at(memory, va)))
    })
}

fn string_bytes(text: &str, wide: bool) -> Vec<u8> {
    if wide {
        text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    } else {
        let mut bytes = unicode::string_to_cp(text);
        bytes.push(0);
        bytes
    }
}

/// A CREDENTIAL from the program; Err for a pointer missing.
pub fn read_credential(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Result<Credential, u32> {
    if va == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let layout = Layout::of(memory);
    let (at, _) = layout.credential();
    let u32_at = |memory: &mut dyn GuestMemory, offset: u32| memory.read_u32_at(va + u64::from(offset)).unwrap_or(0);
    let ptr_at = |memory: &mut dyn GuestMemory, offset: u32| pointer(memory, va + u64::from(offset));
    let target_va = ptr_at(memory, at[TARGET]);
    let target = read_string(memory, target_va, wide).ok_or(ERROR_INVALID_PARAMETER)?;
    let blob_size = u32_at(memory, at[BLOB_SIZE]);
    let blob_va = ptr_at(memory, at[BLOB]);
    if blob_size != 0 && blob_va == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    // Past the limit, read only what the check needs to see it is.
    let blob = if blob_size == 0 {
        Vec::new()
    } else if blob_size as usize > credman::MAX_CREDENTIAL_BLOB_SIZE {
        vec![0; blob_size as usize]
    } else {
        memory.read_bytes_at(blob_va, blob_size as usize).ok_or(ERROR_INVALID_PARAMETER)?
    };
    let count = u32_at(memory, at[ATTRIBUTE_COUNT]);
    let list = ptr_at(memory, at[ATTRIBUTES]);
    if count != 0 && list == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let (field, size) = layout.attribute();
    let mut attributes = Vec::new();
    for i in 0..count.min(credman::MAX_ATTRIBUTES as u32 + 1) {
        let entry = list + u64::from(i * size);
        let keyword_va = pointer(memory, entry);
        let keyword = read_string(memory, keyword_va, wide).ok_or(ERROR_INVALID_PARAMETER)?;
        let flags = memory.read_u32_at(entry + u64::from(field[0])).unwrap_or(0);
        let value_size = memory.read_u32_at(entry + u64::from(field[1])).unwrap_or(0);
        let value_va = pointer(memory, entry + u64::from(field[2]));
        if value_size != 0 && value_va == 0 {
            return Err(ERROR_INVALID_PARAMETER);
        }
        let value = if value_size == 0 {
            Vec::new()
        } else if value_size as usize > credman::MAX_VALUE_SIZE {
            vec![0; value_size as usize]
        } else {
            memory.read_bytes_at(value_va, value_size as usize).ok_or(ERROR_INVALID_PARAMETER)?
        };
        attributes.push(Attribute { keyword, flags, value });
    }
    let (comment_va, alias_va, user_va) = (ptr_at(memory, at[COMMENT]), ptr_at(memory, at[ALIAS]), ptr_at(memory, at[USER]));
    Ok(Credential {
        flags: u32_at(memory, 0),
        kind: u32_at(memory, 4),
        target,
        comment: read_string(memory, comment_va, wide),
        last_written: 0,
        blob,
        persist: u32_at(memory, at[PERSIST]),
        attributes,
        alias: read_string(memory, alias_va, wide),
        user: read_string(memory, user_va, wide),
    })
}

/// Bytes laid out in one block: pieces at aligned offsets.
struct Block {
    bytes: Vec<u8>,
    align: usize,
}

impl Block {
    fn new(align: usize) -> Self {
        Self { bytes: Vec::new(), align }
    }

    /// Room for `size` bytes, aligned: their offset.
    fn reserve(&mut self, size: usize) -> u32 {
        let at = self.bytes.len().next_multiple_of(self.align);
        self.bytes.resize(at + size, 0);
        at as u32
    }

    fn put(&mut self, data: &[u8]) -> u32 {
        let at = self.reserve(data.len());
        self.bytes[at as usize..at as usize + data.len()].copy_from_slice(data);
        at
    }

    fn set_u32(&mut self, at: u32, value: u32) {
        self.bytes[at as usize..at as usize + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn set_u64(&mut self, at: u32, value: u64) {
        self.bytes[at as usize..at as usize + 8].copy_from_slice(&value.to_le_bytes());
    }
}

/// Where pointers inside a block go: (offset of the pointer, offset of
/// what it points to); made addresses once the block has its place.
type Fixups = Vec<(u32, u32)>;

/// Lay `credential` out in `block` at `at` (its structure reserved).
fn lay_out(block: &mut Block, fixups: &mut Fixups, layout: Layout, at: u32, c: &Credential, wide: bool) {
    let (field, _) = layout.credential();
    block.set_u32(at, c.flags);
    block.set_u32(at + 4, c.kind);
    block.set_u64(at + field[LAST_WRITTEN], c.last_written);
    block.set_u32(at + field[BLOB_SIZE], c.blob.len() as u32);
    block.set_u32(at + field[PERSIST], c.persist);
    block.set_u32(at + field[ATTRIBUTE_COUNT], c.attributes.len() as u32);
    if !c.attributes.is_empty() {
        let (afield, asize) = layout.attribute();
        let list = block.reserve(asize as usize * c.attributes.len());
        fixups.push((at + field[ATTRIBUTES], list));
        for (i, a) in c.attributes.iter().enumerate() {
            let entry = list + i as u32 * asize;
            block.set_u32(entry + afield[0], a.flags);
            block.set_u32(entry + afield[1], a.value.len() as u32);
            let keyword = block.put(&string_bytes(&a.keyword, wide));
            fixups.push((entry, keyword));
            if !a.value.is_empty() {
                let value = block.put(&a.value);
                fixups.push((entry + afield[2], value));
            }
        }
    }
    let target = block.put(&string_bytes(&c.target, wide));
    fixups.push((at + field[TARGET], target));
    for (text, index) in [(&c.comment, COMMENT), (&c.alias, ALIAS), (&c.user, USER)] {
        if let Some(text) = text {
            let place = block.put(&string_bytes(text, wide));
            fixups.push((at + field[index], place));
        }
    }
    if !c.blob.is_empty() {
        let place = block.put(&c.blob);
        fixups.push((at + field[BLOB], place));
    }
}

/// Copy `block` into the program's heap with its pointers made
/// addresses: where it is.
fn place(ctx: &ApiContext, memory: &mut dyn GuestMemory, layout: Layout, mut block: Block, fixups: &Fixups) -> u32 {
    let base = super::alloc(ctx, block.bytes.len() as u32);
    if base == 0 {
        return 0;
    }
    for &(at, target) in fixups {
        let address = base + target;
        if layout.wide {
            block.set_u64(at, u64::from(address));
        } else {
            block.set_u32(at, address);
        }
    }
    let _ = memory.write_bytes(base, &block.bytes);
    base
}

/// CredRead's block for `credential`.
pub fn credential_block(ctx: &ApiContext, memory: &mut dyn GuestMemory, credential: &Credential, wide: bool) -> u32 {
    let layout = Layout::of(memory);
    let mut block = Block::new(layout.pointer() as usize);
    let mut fixups = Vec::new();
    let at = block.reserve(layout.credential().1 as usize);
    lay_out(&mut block, &mut fixups, layout, at, credential, wide);
    place(ctx, memory, layout, block, &fixups)
}

/// CredEnumerate's block: the pointers, then each structure.
pub fn list_block(ctx: &ApiContext, memory: &mut dyn GuestMemory, credentials: &[Credential], wide: bool) -> u32 {
    let layout = Layout::of(memory);
    let mut block = Block::new(layout.pointer() as usize);
    let mut fixups = Vec::new();
    let list = block.reserve(layout.pointer() as usize * credentials.len());
    for (i, c) in credentials.iter().enumerate() {
        let at = block.reserve(layout.credential().1 as usize);
        fixups.push((list + i as u32 * layout.pointer(), at));
        lay_out(&mut block, &mut fixups, layout, at, c, wide);
    }
    place(ctx, memory, layout, block, &fixups)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    let wide = name.ends_with('W');
    let token = || ctx.shared.borrow().token.clone();
    let done = |result: Result<(), u32>| match result {
        Ok(()) => {
            set_error(ctx, 0);
            1
        }
        Err(code) => fail(ctx, code),
    };
    Some(match name {
        // (credential, flags)
        "CredWriteW" | "CredWriteA" => done(read_credential(memory, a[0], wide).and_then(|c| credman::write(&token(), c, p(1)))),
        // (target, type, flags, out): the block OTW's, below 4 GiB, its
        // pointer written whole.
        "CredReadW" | "CredReadA" => {
            if a[0] == 0 || a[3] == 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let target = read_string(memory, a[0], wide).unwrap_or_default();
            match credman::read(&token(), &target, p(1)) {
                Ok(credential) => {
                    let block = credential_block(ctx, memory, &credman::as_read(credential), wide);
                    let _ = memory.write_ptr_at(a[3], u64::from(block));
                    done(Ok(()))
                }
                Err(code) => fail(ctx, code),
            }
        }
        // (filter, flags, count out, list out)
        "CredEnumerateW" | "CredEnumerateA" => {
            if a[2] == 0 || a[3] == 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let filter = read_string(memory, a[0], wide);
            match credman::enumerate(&token(), filter.as_deref(), p(1)) {
                Ok(list) => {
                    let list: Vec<Credential> = list.into_iter().map(credman::as_read).collect();
                    let block = list_block(ctx, memory, &list, wide);
                    let _ = memory.write_u32_at(a[2], list.len() as u32);
                    let _ = memory.write_ptr_at(a[3], u64::from(block));
                    done(Ok(()))
                }
                Err(code) => fail(ctx, code),
            }
        }
        // (target, type, flags)
        "CredDeleteW" | "CredDeleteA" => {
            let target = read_string(memory, a[0], wide).unwrap_or_default();
            done(credman::delete(&token(), &target, p(1)))
        }
        // (buffer): nothing for NULL. OTW's blocks are below 4 GiB: a
        // pointer above is none of them, though its low half may be one,
        // which stays (OTW's choice: Windows documents only its own
        // buffers, #2028).
        "CredFree" => {
            if let Some(block) = u32::try_from(a[0]).ok().filter(|&b| b != 0) {
                ctx.shared.borrow().heap.free(block);
            }
            0
        }
        // (count, persists out)
        "CredGetSessionTypes" => {
            if a[1] == 0 {
                return Some(fail(ctx, RPC_X_NULL_REF_POINTER));
            }
            // (Up to 1024: a count past what any type needs writes nothing
            // more a program could use.)
            for (i, persist) in credman::session_types(p(0).min(1024) as usize).into_iter().enumerate() {
                let _ = memory.write_u32_at(a[1] + 4 * i as u64, persist);
            }
            done(Ok(()))
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "credman_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "credman_high_tests.rs"]
mod high_tests;
