//! The provider catalogue's calls of a 64-bit program whose GUID,
//! buffers, lengths and error outs are above 4 GiB (#2028): read and
//! written at their whole addresses, nothing in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::{MSAFD, PROTOCOL_INFO_A, PROTOCOL_INFO_W, PROVIDERS, PROVIDER_PATH};
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::High;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt, ImportName};

const H: u64 = 0x8_0000_0000;

fn ws2(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u32 {
    let import = ImportName::ByName(name.into());
    SystemCalls::call(ctx, m, "WS2_32.dll", &import, &Args::new(args.to_vec(), true), 0).unwrap_or_else(|| panic!("{name}")).value
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn the_provider_catalogue_takes_its_places_above_4_gib_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let (guid, path, length, error) = (H, H + 0x100, H + 0x40, H + 0x44);
    m.write_bytes_at(guid, &MSAFD).unwrap();
    // WSCGetProviderPath: too small a length (the error out), then the path.
    m.write_u32_at(length, 4).unwrap();
    assert_eq!(ws2(&ctx, &mut m, "WSCGetProviderPath", &[guid, path, length, error]), u32::MAX);
    assert_eq!(m.read_u32_at(error), Some(10014)); // WSAEFAULT
    let units = PROVIDER_PATH.encode_utf16().count() as u32;
    assert_eq!(m.read_u32_at(length), Some(units + 1));
    assert_eq!(ws2(&ctx, &mut m, "WSCGetProviderPath", &[guid, path, length, error]), 0);
    assert_eq!(String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(&mut m, path)), PROVIDER_PATH);
    // WSCGetProviderInfo(ProviderInfoLspCategories): 0 in 4 bytes.
    let (info, size) = (H + 0x200, H + 0x210);
    m.write_u32_at(info, 0xEEEE).unwrap();
    m.write_u32_at(size, 4).unwrap();
    assert_eq!(ws2(&ctx, &mut m, "WSCGetProviderInfo", &[guid, 0, info, size, 0, error]), 0);
    assert_eq!((m.read_u32_at(info), m.read_u32_at(size)), (Some(0), Some(4)));
    // WSAEnumProtocolsW of TCP alone (the list above 4 GiB), its room
    // asked for, then the entry; WSCEnumProtocols' error out.
    let (protocols, buffer) = (H + 0x300, H + 0x1000);
    m.write_u32_at(protocols, 6).unwrap();
    m.write_u32_at(protocols + 4, 0).unwrap();
    m.write_u32_at(length, 0).unwrap();
    assert_eq!(ws2(&ctx, &mut m, "WSCEnumProtocols", &[protocols, buffer, length, error]), u32::MAX);
    assert_eq!(m.read_u32_at(error), Some(10055)); // WSAENOBUFS
    let tcp = PROVIDERS.iter().filter(|p| p.protocol == 6).count() as u32;
    assert_eq!(m.read_u32_at(length), Some(PROTOCOL_INFO_W * tcp));
    assert_eq!(ws2(&ctx, &mut m, "WSAEnumProtocolsW", &[protocols, buffer, length]), tcp);
    let first = PROVIDERS.iter().find(|p| p.protocol == 6).unwrap();
    assert_eq!(m.read_bytes_at(buffer, PROTOCOL_INFO_W as usize), Some(first.info(true)));
    m.write_u32_at(length, 0x1000).unwrap();
    // (And AF_UNIX's entry, #2175.)
    assert_eq!(ws2(&ctx, &mut m, "WSAEnumProtocolsA", &[0, buffer, length]), PROVIDERS.len() as u32 + 1);
    let last = PROVIDERS.last().unwrap();
    let at = buffer + u64::from(PROTOCOL_INFO_A) * PROVIDERS.len() as u64;
    assert_eq!(m.read_bytes_at(at, PROTOCOL_INFO_A as usize), Some(last.info(false)));
    low_half_untouched(&m);
}
