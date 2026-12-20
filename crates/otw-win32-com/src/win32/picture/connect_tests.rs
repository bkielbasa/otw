//! Tests of the sinks advised on the connection point.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::gfx::Surface;
use crate::win32::nt6::testing::Sparse;
use super::test_helpers::{DESC, GIF4, IID, OUT, VALUE, pictdesc};

// A program's IPropertyNotifySink, called through its vtable.
const SINK: u64 = 0x5000;
const SINK_VTABLE: u64 = 0x5100;
const SINK_CODE: u64 = 0x5200;

/// Memory whose guest code is one IPropertyNotifySink (QueryInterface
/// gives itself, OnChanged's DISPIDs are kept).
struct Program {
    memory: Sparse,
    calls: Vec<(u64, Vec<u64>)>,
}

impl GuestMemory for Program {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.calls.push((func, args.to_vec()));
        if func == SINK_CODE {
            // QueryInterface(this, riid, out)
            let ptr = self.memory.ptr_size();
            let _ = self.memory.write_bytes(args[2] as u32, &args[0].to_le_bytes()[..ptr as usize]);
        }
        Some(0)
    }
}

#[test]
fn sinks_advised_on_the_connection_point_hear_of_changes() {
    // PictureChanged: DISPID_PICT_HANDLE; set_hPal: DISPID_PICT_HPAL;
    // a Load: DISPID_PICT_TYPE (Wine's OLEPicture_SendNotify).
    for ptr in [4u32, 8] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        let mut m = Program { memory: Sparse::new(ptr), calls: Vec::new() };
        for slot in 0..5u64 {
            m.memory.write_ptr(SINK_VTABLE as u32 + slot as u32 * ptr, SINK_CODE + slot * 0x10).unwrap();
        }
        m.memory.write_ptr(SINK as u32, SINK_VTABLE).unwrap();
        let bitmap = gdi::insert_bitmap(&ctx, Surface::new(2, 2, 24));
        pictdesc(&mut m.memory, PICTYPE_BITMAP, u64::from(bitmap), 0, (0, 0));
        m.memory.write_bytes(IID as u32, &IID_IPICTURE).unwrap();
        assert_eq!(super::call(&ctx, &mut m, "OleCreatePictureIndirect", &[DESC, IID, 1, OUT]), Some(S_OK));
        let picture = m.memory.read_ptr(OUT as u32).unwrap();
        let call = |m: &mut Program, name: &str, args: &[u64]| super::call(&ctx, m, name, args).unwrap();
        // The container, its one connection point.
        m.memory.write_bytes(IID as u32, &IID_ICONNECTIONPOINTCONTAINER).unwrap();
        assert_eq!(call(&mut m, "Picture_QueryInterface", &[picture, IID, OUT]), S_OK);
        let container = m.memory.read_ptr(OUT as u32).unwrap();
        assert_eq!(call(&mut m, "PictureCPC_FindConnectionPoint", &[container, IID, OUT]), CONNECT_E_NOCONNECTION);
        assert_eq!(m.memory.read_ptr(OUT as u32).unwrap(), 0);
        m.memory.write_bytes(IID as u32, &IID_IPROPERTYNOTIFYSINK).unwrap();
        assert_eq!(call(&mut m, "PictureCPC_FindConnectionPoint", &[container, IID, OUT]), S_OK);
        let point = m.memory.read_ptr(OUT as u32).unwrap();
        assert_eq!(call(&mut m, "PictureCP_GetConnectionInterface", &[point, VALUE]), S_OK);
        assert_eq!(m.memory.read_bytes(VALUE as u32, 16).unwrap(), IID_IPROPERTYNOTIFYSINK);
        assert_eq!(call(&mut m, "PictureCP_Advise", &[point, SINK, VALUE]), S_OK);
        let cookie = m.memory.read_u32(VALUE as u32).unwrap();
        assert_eq!(cookie, 1);
        m.calls.clear();
        assert_eq!(call(&mut m, "Picture_PictureChanged", &[picture]), S_OK);
        assert_eq!(call(&mut m, "Picture_set_hPal", &[picture, 0x77]), S_OK);
        let stream = crate::win32::storage::stream_on_bytes(&ctx, &mut m, GIF4.to_vec());
        m.memory.write_bytes(IID as u32, &IID_IPERSISTSTREAM).unwrap();
        assert_eq!(call(&mut m, "Picture_QueryInterface", &[picture, IID, OUT]), S_OK);
        let persist = m.memory.read_ptr(OUT as u32).unwrap();
        assert_eq!(call(&mut m, "PicturePersist_Load", &[persist, u64::from(stream)]), S_OK);
        let changed: Vec<(u64, u64)> = m.calls.iter().map(|(f, a)| (*f, a[1])).collect();
        assert_eq!(changed, [(SINK_CODE + 0x30, 0), (SINK_CODE + 0x30, 2), (SINK_CODE + 0x30, 3)], "OnChanged(HANDLE), (HPAL), (TYPE)");
        // Unadvised: told nothing more, the sink released.
        assert_eq!(call(&mut m, "PictureCP_Unadvise", &[point, 2]), CONNECT_E_NOCONNECTION);
        m.calls.clear();
        assert_eq!(call(&mut m, "PictureCP_Unadvise", &[point, u64::from(cookie)]), S_OK);
        assert_eq!(m.calls, [(SINK_CODE + 0x20, vec![SINK])], "Release");
        m.calls.clear();
        call(&mut m, "Picture_PictureChanged", &[picture]);
        assert!(m.calls.is_empty());
        for interface in [(point, "PictureCP_Release"), (container, "PictureCPC_Release"), (persist, "PicturePersist_Release")] {
            call(&mut m, interface.1, &[interface.0]);
        }
        assert_eq!(call(&mut m, "Picture_Release", &[picture]), 0);
    }
}
