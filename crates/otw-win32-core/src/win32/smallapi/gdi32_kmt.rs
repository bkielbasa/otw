//! GDI32's D3DKMT functions about an adapter named by its LUID and about
//! a process's place in the GPU's scheduler (#2696: OBS Studio asks both
//! before it makes its device), as Windows without a GPU answered
//! `kmt2696.c` (testdata/kmt2696-windows.txt):
//!
//! - D3DKMTOpenAdapterFromLuid: STATUS_SUCCESS with a new handle each time
//!   for an adapter DXGI lists; else STATUS_INVALID_PARAMETER, the handle
//!   left as it was.
//! - D3DKMTQueryAdapterInfo: the buffer must be exactly the type's size.
//!   Another size, no buffer, a type the adapter does not serve and a
//!   handle that is not open: STATUS_INVALID_PARAMETER, nothing written.
//!   Windows serves more types than OTW ([`info`]); those OTW has nothing
//!   true to say to are refused as an unknown type is, never answered with
//!   success and an empty buffer.
//! - D3DKMTSetProcessSchedulingPriorityClass: the handle is looked at
//!   first (none: STATUS_INVALID_HANDLE; not a process's:
//!   STATUS_OBJECT_TYPE_MISMATCH; without PROCESS_SET_INFORMATION:
//!   STATUS_ACCESS_DENIED), then the class: idle (0) to real time (5) are
//!   taken, with no privilege asked for; others are
//!   STATUS_INVALID_PARAMETER. OTW's adapters draw on the processor: no
//!   GPU queue is there for the class to order.
//!
//! The adapters' handles D3DKMTOpenAdapterFromGdiDisplayName gives and
//! D3DKMTCloseAdapter closes (`gdi32_icm`) are the same ones.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{gpu, sync::access, xview, ApiContext, GuestMemory, GuestMemoryAt};

use super::whole_all;

const STATUS_SUCCESS: u32 = 0;
const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
const STATUS_OBJECT_TYPE_MISMATCH: u32 = 0xC000_0024;
const PROCESS_SET_INFORMATION: u32 = 0x200;
/// GetCurrentThread's pseudo handle.
const CURRENT_THREAD: u32 = 0xFFFF_FFFE;
const FIRST_ADAPTER: u32 = 0x4000_0000;

/// The KMTQUERYADAPTERINFOTYPEs OTW answers.
const GETSEGMENTSIZE: u32 = 3;
const DRIVERVERSION: u32 = 13;
const ADAPTERTYPE: u32 = 15;
const PHYSICALADAPTERCOUNT: u32 = 30;
const PHYSICALADAPTERDEVICEIDS: u32 = 31;
const DRIVERVERSION_RENDER: u32 = 56;
const ADAPTERTYPE_RENDER: u32 = 57;
const WDDM_2_7_CAPS: u32 = 70;
const WDDM_2_9_CAPS: u32 = 75;

/// The Basic Display Driver's model, WDDM 1.3 (Server 2022 and 2025
/// alike).
const DISPLAY_MODEL: u32 = 1300;
/// The Basic Render Driver's model is its Windows': WDDM 2.7 for the
/// Windows 10 driver OTW names (`gpu::DRIVER_VERSION`); Server 2022
/// answered 2900 and Server 2025 3200.
const RENDER_MODEL: u32 = 2700;
/// D3DKMT_ADAPTERTYPE: the display adapter shows, is the one the machine
/// started on, and takes programs that allow no dynamic code.
const DISPLAY_TYPE: u32 = 0x10A;
/// D3DKMT_ADAPTERTYPE: the software renderer.
const RENDER_TYPE: u32 = 0x105;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "D3DKMTOpenAdapterFromLuid" | "D3DKMTQueryAdapterInfo" => 1,
        "D3DKMTSetProcessSchedulingPriorityClass" => 2,
        _ => return None,
    })
}

/// A new handle to the adapter DXGI lists as `index`.
pub(super) fn open(ctx: &ApiContext, index: u32) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let more = &mut shared.gdi.more;
    more.adapters_made += 1;
    let handle = FIRST_ADAPTER + more.adapters_made * 0x40;
    more.adapters.push((handle, index));
    handle
}

/// What the adapter DXGI lists as `index` (0 the display's, 1 the
/// software one) answers to a query of type `kind` whose buffer holds
/// `given` now; `shared` is the adapters' shared memory. None: a type it
/// does not serve, a buffer of another size than the type's, or a physical
/// adapter it does not have.
pub fn info(index: u32, kind: u32, given: &[u8], shared: u64) -> Option<Vec<u8>> {
    let display = index == 0;
    let words = match kind {
        // D3DKMT_SEGMENTSIZEINFO: dedicated video, dedicated system and
        // shared system memory, 8 bytes each: DXGI's three.
        GETSEGMENTSIZE => vec![0, 0, 0, 0, shared as u32, (shared >> 32) as u32],
        DRIVERVERSION => vec![if display { DISPLAY_MODEL } else { RENDER_MODEL }],
        ADAPTERTYPE => vec![if display { DISPLAY_TYPE } else { RENDER_TYPE }],
        // (What draws for either adapter is the software renderer.)
        DRIVERVERSION_RENDER => vec![RENDER_MODEL],
        ADAPTERTYPE_RENDER => vec![RENDER_TYPE],
        PHYSICALADAPTERCOUNT => vec![1],
        // D3DKMT_QUERY_DEVICE_IDS: which physical adapter, in; its vendor,
        // device, subsystem's two, revision and bus.
        PHYSICALADAPTERDEVICEIDS => {
            if given.get(..4) != Some(&[0; 4][..]) {
                return None;
            }
            vec![0, gpu::VENDOR, gpu::DEVICE, 0, 0, 0, 3]
        }
        // Hardware scheduling: not supported, not on, not on by default.
        WDDM_2_7_CAPS | WDDM_2_9_CAPS => vec![0],
        _ => return None,
    };
    (given.len() == 4 * words.len()).then(|| words.iter().flat_map(|word| word.to_le_bytes()).collect())
}

/// D3DKMTQueryAdapterInfo of the D3DKMT_QUERYADAPTERINFO at `at`: the
/// adapter's handle, the type, the buffer (a pointer, at 8), its size.
/// None: refused.
fn query(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64) -> Option<()> {
    if at == 0 {
        return None;
    }
    let (handle, kind) = (memory.read_u32_at(at)?, memory.read_u32_at(at + 4)?);
    let (data, size) = (memory.read_ptr_at(at + 8)?, memory.read_u32_at(at + 8 + u64::from(memory.ptr_size()))?);
    let index = ctx.shared.borrow().gdi.more.adapters.iter().find(|(open, _)| *open == handle)?.1;
    // (No type OTW answers is longer: a size out of the blue is not read.)
    if data == 0 || size > 64 {
        return None;
    }
    let given = memory.read_bytes_at(data, size as usize)?;
    let total = crate::platform::load::memory().map(|(total, _)| total);
    let answer = info(index, kind, &given, gpu::shared_memory(total))?;
    memory.write_bytes_at(data, &answer)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let a = whole_all(ctx, args);
    Some(match name {
        // (D3DKMT_OPENADAPTERFROMLUID: the LUID, then out: the handle)
        "D3DKMTOpenAdapterFromLuid" => {
            let luid = if a[0] == 0 { None } else { memory.read_u64_at(a[0]) };
            let Some(index) = luid.and_then(gpu::adapter_of) else { return Some(STATUS_INVALID_PARAMETER) };
            let handle = open(ctx, index);
            let _ = memory.write_u32_at(a[0] + 8, handle);
            STATUS_SUCCESS
        }
        "D3DKMTQueryAdapterInfo" => query(ctx, memory, a[0]).map_or(STATUS_INVALID_PARAMETER, |()| STATUS_SUCCESS),
        // (process, class)
        "D3DKMTSetProcessSchedulingPriorityClass" => {
            if args[0] == CURRENT_THREAD {
                return Some(STATUS_OBJECT_TYPE_MISMATCH);
            }
            if let Err(status) = xview::target(ctx, args[0], false) {
                return Some(status);
            }
            if args[0] != u32::MAX && access::denies(ctx, args[0], PROCESS_SET_INFORMATION) {
                return Some(STATUS_ACCESS_DENIED);
            }
            if args[1] <= 5 { STATUS_SUCCESS } else { STATUS_INVALID_PARAMETER }
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "gdi32_kmt_tests.rs"]
mod tests;
