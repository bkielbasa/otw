//! Access control lists and the security descriptors shown for objects.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Add an ACE (type, flags, mask, the SID at `sid`) after the ACL's
/// entries: ERROR_ALLOTTED_SPACE_EXCEEDED when it has no room,
/// ERROR_INVALID_ACL / ERROR_INVALID_SID for what is not one.
/// The ACL and the SID at whole addresses (#1919).
pub fn append_ace(memory: &mut dyn GuestMemory, acl: u64, kind: u8, flags: u8, mask: u32, sid: u64) -> Result<(), u32> {
    let head = memory.read_bytes_at(acl, 8).ok_or(1336u32)?;
    if !matches!(head[0], 2 | 4) {
        return Err(1336);
    }
    let size = u16::from_le_bytes([head[2], head[3]]) as u32;
    let count = u16::from_le_bytes([head[4], head[5]]);
    let mut used = 8u32;
    for _ in 0..count {
        let ace = memory.read_bytes_at(acl + u64::from(used), 4).ok_or(1336u32)?;
        let length = u16::from_le_bytes([ace[2], ace[3]]) as u32;
        if length < 4 || used + length > size {
            return Err(1336);
        }
        used += length;
    }
    let sub = memory.read_bytes_at(sid + 1, 1).ok_or(1337u32)?[0] as usize;
    if sub > 15 {
        return Err(1337);
    }
    let sid_bytes = memory.read_bytes_at(sid, 8 + 4 * sub).ok_or(1337u32)?;
    let length = 8 + sid_bytes.len() as u32;
    if used + length > size {
        return Err(1344);
    }
    let mut ace = vec![kind, flags];
    ace.extend_from_slice(&(length as u16).to_le_bytes());
    ace.extend_from_slice(&mask.to_le_bytes());
    ace.extend_from_slice(&sid_bytes);
    memory.write_bytes_at(acl + u64::from(used), &ace).ok_or(998u32)?;
    // A mandatory label needs revision 2 at least; an object ACE 4.
    memory.write_bytes_at(acl + 4, &(count + 1).to_le_bytes()).ok_or(998u32)?;
    Ok(())
}

/// GetSecurityInfo and GetNamedSecurityInfo: the descriptor Windows would
/// show for `object` (`security::api::shown_descriptor`, #452), the
/// parts `information` asks for, in a LocalAlloc'd block. `out` are where
/// the owner, group, DACL, SACL and the self-relative descriptor holding
/// them go (each optional). ERROR_SUCCESS.
pub(crate) fn security_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: Option<&crate::win32::security::object_acl::Object>, information: u32, out: [u64; 5]) -> u32 {
    let bytes = crate::win32::security::api::shown_descriptor(ctx, object, information);
    let block = alloc(ctx, bytes.len() as u32);
    let _ = memory.write_bytes(block, &bytes);
    let parts = crate::win32::security::descriptor::parts(&bytes, block as u64, false).unwrap_or_default();
    for (at, value) in out.into_iter().zip([parts.owner, parts.group, parts.dacl, parts.sacl, block as u64]) {
        // (Each out whole: a 64-bit program's may be above 4 GiB, #2007.)
        if at != 0 {
            let _ = memory.write_ptr_at(at, value);
        }
    }
    0
}
