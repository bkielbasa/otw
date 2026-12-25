//! Every block of guest memory alive on the host, for OTW_MEM_REPORT
//! (#2208): memory no address space maps any more but something keeps
//! alive shows here and in no process's report.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{collections::BTreeMap, sync::Mutex};

static LIVE: Mutex<BTreeMap<usize, usize>> = Mutex::new(BTreeMap::new());

/// Whether blocks are kept count of (OTW_MEM_REPORT set).
pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("OTW_MEM_REPORT").is_some())
}

pub fn add(pointer: *mut u8, size: usize) {
    if enabled() {
        LIVE.lock().unwrap_or_else(|p| p.into_inner()).insert(pointer as usize, size);
    }
}

pub fn remove(pointer: *mut u8) {
    if enabled() {
        LIVE.lock().unwrap_or_else(|p| p.into_inner()).remove(&(pointer as usize));
    }
}

/// The blocks alive: host address and size.
pub fn blocks() -> Vec<(usize, usize)> {
    LIVE.lock().unwrap_or_else(|p| p.into_inner()).iter().map(|(&a, &s)| (a, s)).collect()
}
