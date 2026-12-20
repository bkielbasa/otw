//! The picture's connection point: IPropertyNotifySink sinks advised and unadvised.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// IConnectionPointContainer's and IConnectionPoint's methods (this,
/// ...): the one connection point, IPropertyNotifySink's.
pub(super) fn connection_method(memory: &mut dyn GuestMemory, ctx: &ApiContext, object: u64, method: &str, a: &[u64], point: bool) -> u64 {
    match method {
        "QueryInterface" if point => {
            let iid = iid_at(memory, a[1]);
            if a[2] == 0 {
                return E_POINTER;
            }
            if iid == IID_IUNKNOWN || iid == IID_ICONNECTIONPOINT {
                return interface_out(memory, object, CP, a[2]);
            }
            write_ptr(memory, a[2], 0);
            E_NOINTERFACE
        }
        "QueryInterface" => {
            let iid = iid_at(memory, a[1]);
            query_interface(memory, object, &iid, a[2])
        }
        "AddRef" => u64::from(add_ref(memory, object)),
        "Release" => u64::from(release(ctx, memory, object)),
        // (this, riid, &point)
        "FindConnectionPoint" => {
            if a[2] == 0 {
                return E_POINTER;
            }
            write_ptr(memory, a[2], 0);
            if iid_at(memory, a[1]) != IID_IPROPERTYNOTIFYSINK {
                return CONNECT_E_NOCONNECTION;
            }
            interface_out(memory, object, CP, a[2])
        }
        "GetConnectionInterface" => {
            if a[1] == 0 {
                return E_POINTER;
            }
            let _ = memory.write_bytes_at(a[1], &IID_IPROPERTYNOTIFYSINK);
            S_OK
        }
        "GetConnectionPointContainer" => {
            if a[1] == 0 {
                return E_POINTER;
            }
            interface_out(memory, object, CPC, a[1])
        }
        // (this, sink, &cookie): the sink's IPropertyNotifySink kept.
        "Advise" => {
            if a[1] == 0 || a[2] == 0 {
                return E_POINTER;
            }
            let _ = memory.write_bytes_at(a[2], &0u32.to_le_bytes());
            let ptr = memory.ptr_size();
            let Some(index) = (0..SINKS).find(|&i| read_u64(memory, sink_at(ptr, object, i)) == 0) else { return CONNECT_E_ADVISELIMIT };
            let scratch = alloc(ctx, 32);
            if scratch == 0 {
                return E_OUTOFMEMORY;
            }
            let (iid, out) = (u64::from(scratch), u64::from(scratch) + 16);
            let _ = memory.write_bytes_at(iid, &IID_IPROPERTYNOTIFYSINK);
            write_ptr(memory, out, 0);
            let hr = call_method(memory, a[1], 0, &[iid, out]);
            let sink = read_ptr(memory, out);
            ctx.shared.borrow_mut().heap.free(scratch);
            if hr != Some(S_OK) || sink == 0 {
                return CONNECT_E_CANNOTCONNECT;
            }
            let _ = memory.write_bytes_at(sink_at(ptr, object, index), &sink.to_le_bytes());
            let _ = memory.write_bytes_at(a[2], &(index + 1).to_le_bytes());
            S_OK
        }
        // (this, cookie)
        "Unadvise" => {
            let cookie = a[1] as u32;
            let ptr = memory.ptr_size();
            let sink = if (1..=SINKS).contains(&cookie) { read_u64(memory, sink_at(ptr, object, cookie - 1)) } else { 0 };
            if sink == 0 {
                return CONNECT_E_NOCONNECTION;
            }
            let _ = memory.write_bytes_at(sink_at(ptr, object, cookie - 1), &[0; 8]);
            call_method(memory, sink, 2, &[]);
            S_OK
        }
        // EnumConnectionPoints, EnumConnections (Wine's too).
        _ => E_NOTIMPL,
    }
}
