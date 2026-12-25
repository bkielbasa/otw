//! DHCPCSVC's calls of a 64-bit program whose version out, adapter name,
//! RecdParams array and entries, buffer and size are above 4 GiB (#2028):
//! read and written at their whole addresses, each entry's Data pointer
//! into the buffer 8 bytes and whole, through the real dispatch; nothing
//! written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{pe::ImportName, syscall::Args};
use crate::win32::netcfg::tests::{qemu_card, Drive};
use crate::win32::nt6::testing::{wide, High};

const H: u64 = 0x8_0000_0000;
const VERSION: u64 = H;
const NAME: u64 = H + 0x100;
const ARRAYS: u64 = H + 0x200;
const RECD: u64 = H + 0x300;
const BUFFER: u64 = H + 0x400;
const SIZE: u64 = H + 0x800;
const WPAD: &[u8] = b"http://10.0.2.2:8123/wpad.dat\0";

fn dhcp(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = crate::win32::x64::call(ctx, m, "dhcpcsvc.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

#[test]
fn a_64_bit_programs_params_above_4_gib_are_read_and_written_whole() {
    let _drive = Drive::new("dhcpcsvc-high");
    let leased = CardStatus { wpad: Some("http://10.0.2.2:8123/wpad.dat".into()), dhcp_options: vec![(252, WPAD.to_vec()), (15, b"corp.example".to_vec())], ..qemu_card() };
    netcfg::set_test_cards(Some(vec![leased]));
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    m.write_u32_at(VERSION, 0).unwrap();
    assert_eq!(dhcp(&ctx, &mut m, "DhcpCApiInitialize", &[VERSION]), NO_ERROR);
    assert_eq!(m.read_u32_at(VERSION), Some(DHCPCAPI_VERSION));
    m.write_bytes_at(NAME, &wide(&netcfg::guid(&qemu_card().mac))).unwrap();
    // Three entries (32 bytes each): 252, 15 and 44, which was not sent.
    let (entry, data_at, length_at) = params_layout(8);
    for (i, option) in [252u32, 15, 44].into_iter().enumerate() {
        let at = RECD + u64::from(i as u32 * entry);
        m.write_bytes_at(at, &vec![0xAA; entry as usize]).unwrap();
        m.write_u32_at(at, 0).unwrap();
        m.write_u32_at(at + 4, option).unwrap();
        m.write_u32_at(at + 8, 0).unwrap();
    }
    // SendParams empty, RecdParams { 3, RECD }: both by reference.
    m.write_bytes_at(ARRAYS, &[0; 16]).unwrap();
    m.write_u32_at(ARRAYS + 16, 3).unwrap();
    m.write_u64_at(ARRAYS + 24, RECD).unwrap();
    let args = [2, 0, NAME, 0, ARRAYS, ARRAYS + 16, BUFFER, SIZE, 0];
    m.write_u32_at(SIZE, 4).unwrap();
    assert_eq!(dhcp(&ctx, &mut m, "DhcpRequestParams", &args), ERROR_MORE_DATA);
    let needed = (WPAD.len() + "corp.example".len()) as u32;
    assert_eq!(m.read_u32_at(SIZE), Some(needed));
    m.write_u32_at(SIZE, 1024).unwrap();
    assert_eq!(dhcp(&ctx, &mut m, "DhcpRequestParams", &args), NO_ERROR);
    let answer = |m: &mut High, i: u32| {
        let at = RECD + u64::from(i * entry);
        (m.read_u64_at(at + u64::from(data_at)).unwrap(), m.read_u32_at(at + u64::from(length_at)).unwrap())
    };
    assert_eq!(answer(&mut m, 0), (BUFFER, WPAD.len() as u32), "Data whole");
    assert_eq!(m.read_bytes_at(BUFFER, WPAD.len()).unwrap(), WPAD);
    let (data, length) = answer(&mut m, 1);
    assert_eq!(data, BUFFER + WPAD.len() as u64);
    assert_eq!(m.read_bytes_at(data, length as usize).unwrap(), b"corp.example");
    assert_eq!(answer(&mut m, 2), (0, 0), "not sent: NULL and 0");
    assert_eq!(m.read_u32_at(SIZE), Some(needed));
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
