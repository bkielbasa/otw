//! The STGM modes a storage or an element is made and opened with, refused as ole32 refuses them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const STGM_CONVERT: u32 = 0x2_0000;
const STGM_PRIORITY: u32 = 0x4_0000;
const STGM_NOSCRATCH: u32 = 0x10_0000;
const STGM_NOSNAPSHOT: u32 = 0x20_0000;
const STGM_DIRECT_SWMR: u32 = 0x40_0000;
const STGM_DELETEONRELEASE: u32 = 0x400_0000;
const STGM_SIMPLE: u32 = 0x800_0000;
pub(super) const STGM_SHARE_DENY_WRITE: u32 = 0x20;
pub(super) const STG_E_INVALIDPARAMETER: u32 = 0x8003_0057;

/// Whether ole32 takes `mode` at all (Wine's validateSTGM): flags it
/// knows, one access, one share mode (none only transacted), one create
/// mode, and none of the pairs it refuses.
fn valid_mode(mode: u32) -> bool {
    let known = 0xF0FF | STGM_TRANSACTED | STGM_CONVERT | STGM_PRIORITY | STGM_NOSCRATCH | STGM_NOSNAPSHOT | STGM_DIRECT_SWMR | STGM_DELETEONRELEASE | STGM_SIMPLE;
    let (access, share, create) = (mode & 0xF, mode & 0xF0, mode & 0xF000);
    let transacted = mode & STGM_TRANSACTED != 0;
    mode & !known == 0
        && access <= STGM_READWRITE
        && (share != 0 || transacted)
        && share <= 0x40
        && (create == STGM_CREATE || create == STGM_FAILIFTHERE)
        && !(transacted && mode & STGM_SIMPLE != 0)
        && !(create == STGM_CREATE && mode & STGM_CONVERT != 0)
        && !(mode & STGM_NOSCRATCH != 0 && !transacted)
        && !(mode & STGM_NOSNAPSHOT != 0 && (!transacted || share == STGM_SHARE_EXCLUSIVE || share == STGM_SHARE_DENY_WRITE))
}

/// What ole32 answers when a storage opened with `parent` mode is asked
/// to open or make an element with `mode` (#737), before it looks for
/// the element; None if it goes on. As Wine's StorageBaseImpl_OpenStream,
/// OpenStorage, CreateStream and CreateStorage, whose tests native
/// Windows passes: an element needs STGM_SHARE_EXCLUSIVE (a storage made
/// does not); a stream is neither deleted on release nor transacted; a
/// storage not transacted gives no element more access than its own
/// (STGM_READ < STGM_WRITE < STGM_READWRITE), and makes none if it was
/// opened only to read.
pub(super) fn refused_mode(call: &str, parent: u32, mode: u32) -> Option<u32> {
    let share_exclusive = mode & 0xF0 == STGM_SHARE_EXCLUSIVE;
    let wider = parent & STGM_TRANSACTED == 0 && mode & 0xF > parent & 0xF;
    let read_only = parent & STGM_TRANSACTED == 0 && parent & 0xF == 0;
    match call {
        "Stg_OpenStream" => {
            if !valid_mode(mode) || !share_exclusive {
                Some(STG_E_INVALIDFLAG)
            } else if mode & (STGM_DELETEONRELEASE | STGM_TRANSACTED) != 0 {
                Some(STG_E_INVALIDFUNCTION)
            } else if wider {
                Some(STG_E_INVALIDFLAG)
            } else {
                None
            }
        }
        "Stg_OpenStorage" => {
            if parent & STGM_SIMPLE != 0 {
                Some(STG_E_INVALIDFUNCTION)
            } else if !valid_mode(mode) {
                Some(STG_E_INVALIDFLAG)
            } else if !share_exclusive || mode & (STGM_DELETEONRELEASE | STGM_PRIORITY) != 0 {
                Some(STG_E_INVALIDFUNCTION)
            } else if wider {
                Some(STG_E_ACCESSDENIED)
            } else {
                None
            }
        }
        "Stg_CreateStream" => {
            if !valid_mode(mode) || !share_exclusive {
                Some(STG_E_INVALIDFLAG)
            } else if mode & (STGM_DELETEONRELEASE | STGM_TRANSACTED) != 0 {
                Some(STG_E_INVALIDFUNCTION)
            } else if read_only || wider {
                Some(STG_E_ACCESSDENIED)
            } else if parent & STGM_SIMPLE != 0 && mode & STGM_CREATE != 0 {
                Some(STG_E_INVALIDFLAG)
            } else {
                None
            }
        }
        _ => {
            if parent & STGM_SIMPLE != 0 {
                Some(STG_E_INVALIDFUNCTION)
            } else if !valid_mode(mode) || mode & STGM_DELETEONRELEASE != 0 {
                Some(STG_E_INVALIDFLAG)
            } else if wider {
                Some(STG_E_ACCESSDENIED)
            } else {
                None
            }
        }
    }
}
