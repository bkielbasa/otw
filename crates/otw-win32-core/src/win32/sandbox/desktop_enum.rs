//! EnumWindowStations and EnumDesktops (#2261), as Windows answered
//! `gui2261.c` (smallapi/testdata/gui2261-windows-x64.txt): the
//! procedure is called with each name ("WinSta0"; "Default" and the
//! station's other desktops) and the caller's data until it answers
//! FALSE, which is then the function's answer with the last error as the
//! procedure left it; TRUE after the last name. EnumDesktops of no
//! station (NULL) names the window stations; of what is no station's
//! handle: FALSE, ERROR_INVALID_HANDLE. (With no procedure Windows
//! faults; OTW answers FALSE, ERROR_INVALID_PARAMETER.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::Registry;
use crate::win32::{unicode, ApiContext, GuestMemory};

/// The window stations' names (`station`: None), or the names of the
/// desktops of `station`, in the order they were made.
pub(super) fn names_of(r: &Registry, station: Option<u32>) -> Vec<String> {
    let mut named: Vec<(u32, String)> = match station {
        None => r.objects.stations.iter().map(|(&id, s)| (id, s.name.clone())).collect(),
        Some(station) => r.objects.desktops.iter().filter(|(_, d)| d.station == station).map(|(&id, d)| (id, d.name.clone())).collect(),
    };
    named.sort();
    named.into_iter().map(|(_, name)| name).collect()
}

/// `procedure(name, data)` for each of `names` until one answers FALSE:
/// whether none did.
pub(super) fn enumerate(ctx: &ApiContext, memory: &mut dyn GuestMemory, names: &[String], wide: bool, procedure: u64, data: u64) -> bool {
    let longest = names.iter().map(|n| n.encode_utf16().count()).max().unwrap_or(0) as u32;
    let scratch = crate::win32::user::scratch(ctx, (longest + 1) * 2);
    if scratch == 0 {
        return false;
    }
    let mut all = true;
    for name in names {
        let units: Vec<u16> = name.encode_utf16().collect();
        if wide {
            unicode::write_wide_at(memory, u64::from(scratch), &units, true);
        } else {
            let mut bytes = unicode::wide_to_cp(unicode::ACP, &units);
            bytes.push(0);
            let _ = memory.write_bytes(scratch, &bytes);
        }
        if memory.call_guest_at(procedure, &[u64::from(scratch), data]).unwrap_or(0) as u32 == 0 {
            all = false;
            break;
        }
    }
    crate::win32::user::free_scratch(ctx, scratch);
    all
}
