//! DHCPCSVC's client API (#637): DhcpCApiInitialize, DhcpRequestParams and
//! DhcpCApiCleanup, with which a program reads the options the DHCP server
//! gave a network card: Firefox's WPAD over DHCP
//! (`network.proxy.enable_wpad_over_dhcp`) asks each adapter for option
//! 252, the proxy auto-config script's address, as WinHTTP does inside
//! Windows.
//!
//! The answers are the options of the server's last answer for the card
//! (`CardStatus::dhcp_options`): the lease's ACK, or with an address set by
//! hand the ACK to the kernel's DHCPINFORM (#638), as sent.
//!
//! DhcpRequestParams takes its two DHCPCAPI_PARAMS_ARRAYs (a count and a
//! pointer) by value: a 32-bit program pushes both fields of each on the
//! stack (eleven arguments in all), a 64-bit one passes each by reference
//! to a copy (nine).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::netcfg::{self, CardStatus};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const NO_ERROR: u64 = 0;
const ERROR_FILE_NOT_FOUND: u64 = 2;
const ERROR_INVALID_PARAMETER: u64 = 87;
const ERROR_MORE_DATA: u64 = 234;

/// The API's version DhcpCApiInitialize gives (Windows 2000 and later's).
pub const DHCPCAPI_VERSION: u32 = 2;

/// DhcpRequestParams' stack arguments for a 32-bit program: Flags,
/// Reserved, AdapterName, ClassId, SendParams (2), RecdParams (2),
/// Buffer, pSize, RequestIdStr. A 64-bit one passes nine; its caller
/// clears its own stack, so reading past them does no harm.
const REQUEST_PARAMS_ARGS32: usize = 11;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "DhcpCApiCleanup" => 0,
        "DhcpCApiInitialize" => 1,
        "DhcpRequestParams" => REQUEST_PARAMS_ARGS32,
        _ => return None,
    })
}

/// DHCPCAPI_PARAMS' size and the offsets of `Data` and `nBytesData` in a
/// process of pointers of `ptr_size` bytes: { ULONG Flags; ULONG OptionId;
/// BOOL IsVendor; LPBYTE Data; DWORD nBytesData; }.
pub fn params_layout(ptr_size: u32) -> (u32, u32, u32) {
    if ptr_size == 8 { (32, 16, 24) } else { (20, 12, 16) }
}

/// The card named `name` (its interface GUID, as GetAdaptersAddresses'
/// AdapterName and GetAdaptersInfo's give it; braces and case as they
/// come).
fn card_named(cards: Vec<CardStatus>, name: &str) -> Option<CardStatus> {
    let bare = |text: &str| text.trim().trim_start_matches('{').trim_end_matches('}').to_ascii_uppercase();
    let wanted = bare(name);
    if wanted.is_empty() {
        return None;
    }
    cards.into_iter().find(|card| bare(&netcfg::guid(&card.mac)) == wanted)
}

/// One entry asked for: where it is, its option, and whether it is a
/// vendor-specific one (inside option 43, which OTW does not split).
struct Asked {
    at: u64,
    option: u8,
    vendor: bool,
}

/// What `card` gives for the entries asked: each entry's data, or None
/// for an option the server did not send.
fn answers<'a>(card: &'a CardStatus, asked: &[Asked]) -> Vec<Option<&'a [u8]>> {
    asked.iter().map(|entry| if entry.vendor { None } else { card.dhcp_option(entry.option) }).collect()
}

/// DhcpRequestParams(Flags, Reserved, AdapterName, ClassId, SendParams,
/// RecdParams, Buffer, pSize, RequestIdStr), its arrays already read as
/// (count, pointer): each RecdParams entry gets its option's bytes in
/// `Buffer` (Data pointing at them, nBytesData their length; NULL and 0
/// when the server sent none); ERROR_MORE_DATA with the size needed in
/// *pSize when they do not fit. Every address whole: a 64-bit program's
/// name, array, entries, buffer and size may be above 4 GiB, and the Data
/// pointers into its buffer are written whole (#2028).
fn request_params(memory: &mut dyn GuestMemory, adapter: u64, recd: (u32, u64), buffer: u64, size_ptr: u64) -> u64 {
    if adapter == 0 || size_ptr == 0 || (recd.0 != 0 && recd.1 == 0) {
        return ERROR_INVALID_PARAMETER;
    }
    let name = super::read_text_at(memory, adapter, true);
    let Some(card) = card_named(netcfg::cards(), &name) else {
        return ERROR_FILE_NOT_FOUND;
    };
    let ptr_size = memory.ptr_size();
    let (entry_size, data_at, length_at) = params_layout(ptr_size);
    let asked: Vec<Asked> = (0..recd.0.min(256))
        .map(|i| {
            let at = recd.1 + u64::from(i * entry_size);
            let option = memory.read_u32_at(at + 4).unwrap_or(0);
            let vendor = memory.read_u32_at(at + 8).unwrap_or(0) != 0;
            Asked { at, option: option as u8, vendor: vendor || option > 255 }
        })
        .collect();
    let found = answers(&card, &asked);
    let needed: u32 = found.iter().flatten().map(|data| data.len() as u32).sum();
    let room = memory.read_u32_at(size_ptr).unwrap_or(0);
    if needed > room || (needed > 0 && buffer == 0) {
        let _ = memory.write_u32_at(size_ptr, needed);
        return ERROR_MORE_DATA;
    }
    let mut next = buffer;
    for (entry, data) in asked.iter().zip(&found) {
        let (pointer, length) = match data {
            Some(data) => {
                let _ = memory.write_bytes_at(next, data);
                let at = next;
                next += data.len() as u64;
                (at, data.len() as u32)
            }
            None => (0, 0),
        };
        let _ = memory.write_ptr_at(entry.at + u64::from(data_at), pointer);
        let _ = memory.write_u32_at(entry.at + u64::from(length_at), length);
    }
    let _ = memory.write_u32_at(size_ptr, needed);
    NO_ERROR
}

pub fn call(_ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    // An address argument whole (#2028).
    let at = |i: usize| a.get(i).copied().unwrap_or(0);
    Some(match name {
        "DhcpCApiInitialize" => {
            if at(0) != 0 {
                let _ = memory.write_u32_at(at(0), DHCPCAPI_VERSION);
            }
            NO_ERROR
        }
        "DhcpCApiCleanup" => NO_ERROR,
        "DhcpRequestParams" => {
            if memory.ptr_size() == 8 {
                // SendParams and RecdParams by reference: { ULONG
                // nParams; LPDHCPCAPI_PARAMS Params; } (16 bytes), the
                // pointer whole.
                let array = |memory: &mut dyn GuestMemory, va: u64| {
                    if va == 0 {
                        return (0, 0);
                    }
                    (memory.read_u32_at(va).unwrap_or(0), memory.read_u64_at(va + 8).unwrap_or(0))
                };
                let recd = array(memory, at(5));
                request_params(memory, at(2), recd, at(6), at(7))
            } else {
                request_params(memory, at(2), (p(6), at(7)), at(8), at(9))
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "dhcpcsvc_high_tests.rs"]
mod high_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::testing::{call, call32, wide, x64, x86, Sparse};
    use super::*;
    use crate::win32::netcfg::tests::{qemu_card, Drive};

    const WPAD: &[u8] = b"http://10.0.2.2:8123/wpad.dat\0";

    fn leased() -> CardStatus {
        CardStatus {
            dhcp_domain: Some("corp.example".into()),
            wpad: Some("http://10.0.2.2:8123/wpad.dat".into()),
            dhcp_options: vec![(1, vec![255, 255, 255, 0]), (252, WPAD.to_vec()), (15, b"corp.example".to_vec())],
            ..qemu_card()
        }
    }

    const NAME: u32 = 0x1000;
    const RECD: u32 = 0x2000;
    const BUFFER: u32 = 0x3000;
    const SIZE: u32 = 0x4000;
    const ARRAYS: u32 = 0x5000;

    /// RecdParams entries for `options` at RECD, in the layout of
    /// `ptr_size`.
    fn ask(m: &mut Sparse, options: &[(u32, bool)]) {
        let (entry, _, _) = params_layout(m.1);
        for (i, (option, vendor)) in options.iter().enumerate() {
            let at = RECD + i as u32 * entry;
            let _ = m.write_bytes(at, &vec![0xAA; entry as usize]);
            let _ = m.write_u32(at, 0);
            let _ = m.write_u32(at + 4, *option);
            let _ = m.write_u32(at + 8, u32::from(*vendor));
        }
    }

    /// Entry `i`'s Data and nBytesData.
    fn answer(m: &mut Sparse, i: u32) -> (u64, u32) {
        let (entry, data, length) = params_layout(m.1);
        let at = RECD + i * entry;
        let pointer = if m.1 == 8 { m.read_u64(at + data).unwrap() } else { u64::from(m.read_u32(at + data).unwrap()) };
        (pointer, m.read_u32(at + length).unwrap())
    }

    #[test]
    fn the_params_layouts_are_windows() {
        // DHCPCAPI_PARAMS: Flags 0, OptionId 4, IsVendor 8, Data (a
        // pointer, aligned), nBytesData after it.
        assert_eq!(params_layout(4), (20, 12, 16));
        assert_eq!(params_layout(8), (32, 16, 24));
        assert_eq!(arg_count("DhcpRequestParams"), Some(11));
        assert_eq!(arg_count("DhcpCApiInitialize"), Some(1));
        assert_eq!(arg_count("DhcpCApiCleanup"), Some(0));
    }

    #[test]
    fn a_64_bit_program_gets_option_252_and_15_from_the_lease() {
        let _drive = Drive::new("dhcpcsvc64");
        netcfg::set_test_cards(Some(vec![leased()]));
        let (ctx, mut m) = x64();
        let _ = m.write_u32(0x100, 0);
        assert_eq!(call(&ctx, &mut m, "DhcpCApiInitialize", &[0x100]), NO_ERROR);
        assert_eq!(m.read_u32(0x100), Some(2));
        // The adapter as GetAdaptersAddresses names it.
        let _ = m.write_bytes(NAME, &wide(&netcfg::guid(&qemu_card().mac)));
        ask(&mut m, &[(252, false), (15, false), (44, false)]);
        // SendParams empty, RecdParams three entries; both by reference.
        let _ = m.write_u32(ARRAYS, 0);
        let _ = m.write_bytes(ARRAYS + 8, &0u64.to_le_bytes());
        let _ = m.write_u32(ARRAYS + 16, 3);
        let _ = m.write_bytes(ARRAYS + 24, &u64::from(RECD).to_le_bytes());
        let args = |buffer: u64| [2, 0, u64::from(NAME), 0, u64::from(ARRAYS), u64::from(ARRAYS + 16), buffer, u64::from(SIZE), 0];
        // Too small: ERROR_MORE_DATA and the size needed.
        let _ = m.write_u32(SIZE, 4);
        assert_eq!(call(&ctx, &mut m, "DhcpRequestParams", &args(u64::from(BUFFER))), ERROR_MORE_DATA);
        let needed = (WPAD.len() + "corp.example".len()) as u32;
        assert_eq!(m.read_u32(SIZE), Some(needed));
        let _ = m.write_u32(SIZE, 0);
        assert_eq!(call(&ctx, &mut m, "DhcpRequestParams", &args(0)), ERROR_MORE_DATA, "no buffer: sized");
        // Room: the options as sent, in the buffer.
        let _ = m.write_u32(SIZE, 1024);
        assert_eq!(call(&ctx, &mut m, "DhcpRequestParams", &args(u64::from(BUFFER))), NO_ERROR);
        let (data, length) = answer(&mut m, 0);
        assert_eq!((data, length), (u64::from(BUFFER), WPAD.len() as u32));
        assert_eq!(m.read_bytes(BUFFER, WPAD.len()).unwrap(), WPAD);
        let (data, length) = answer(&mut m, 1);
        assert_eq!(m.read_bytes(data as u32, length as usize).unwrap(), b"corp.example");
        assert_eq!(answer(&mut m, 2), (0, 0), "not sent: NULL and 0");
        assert_eq!(call(&ctx, &mut m, "DhcpCApiCleanup", &[]), NO_ERROR);
    }

    #[test]
    fn a_32_bit_program_pushes_the_arrays_on_its_stack() {
        let _drive = Drive::new("dhcpcsvc32");
        netcfg::set_test_cards(Some(vec![leased()]));
        let (ctx, mut m) = x86();
        assert_eq!(call32(&ctx, &mut m, "dhcpcsvc.dll", "DhcpCApiInitialize", &[0x100]), NO_ERROR);
        assert_eq!(m.read_u32(0x100), Some(2));
        // Lower case, no braces: still the card.
        let name = netcfg::guid(&qemu_card().mac).to_ascii_lowercase();
        let _ = m.write_bytes(NAME, &wide(name.trim_matches(|c| c == '{' || c == '}')));
        ask(&mut m, &[(252, false), (43, true)]);
        let _ = m.write_u32(SIZE, 1);
        let args = |buffer: u32| [2, 0, NAME, 0, 0, 0, 2, RECD, buffer, SIZE, 0];
        assert_eq!(call32(&ctx, &mut m, "dhcpcsvc.dll", "DhcpRequestParams", &args(BUFFER)), ERROR_MORE_DATA);
        assert_eq!(m.read_u32(SIZE), Some(WPAD.len() as u32));
        assert_eq!(call32(&ctx, &mut m, "dhcpcsvc.dll", "DhcpRequestParams", &args(BUFFER)), NO_ERROR);
        assert_eq!(answer(&mut m, 0), (u64::from(BUFFER), WPAD.len() as u32));
        assert_eq!(m.read_bytes(BUFFER, WPAD.len()).unwrap(), WPAD);
        assert_eq!(answer(&mut m, 1), (0, 0), "a vendor option: not split out");
        // The fields around them are left alone.
        assert_eq!(m.read_u32(RECD + 4), Some(252));
        assert_eq!(call32(&ctx, &mut m, "dhcpcsvc.dll", "DhcpCApiCleanup", &[]), NO_ERROR);
    }

    #[test]
    fn unknown_adapters_and_bad_arguments_are_refused() {
        let _drive = Drive::new("dhcpcsvc-bad");
        netcfg::set_test_cards(Some(vec![leased()]));
        let (ctx, mut m) = x86();
        let _ = m.write_bytes(NAME, &wide("{00000000-0000-0000-0000-000000000000}"));
        ask(&mut m, &[(252, false)]);
        let _ = m.write_u32(SIZE, 1024);
        assert_eq!(call32(&ctx, &mut m, "dhcpcsvc.dll", "DhcpRequestParams", &[2, 0, NAME, 0, 0, 0, 1, RECD, BUFFER, SIZE, 0]), ERROR_FILE_NOT_FOUND);
        assert_eq!(call32(&ctx, &mut m, "dhcpcsvc.dll", "DhcpRequestParams", &[2, 0, 0, 0, 0, 0, 1, RECD, BUFFER, SIZE, 0]), ERROR_INVALID_PARAMETER);
        assert_eq!(call32(&ctx, &mut m, "dhcpcsvc.dll", "DhcpRequestParams", &[2, 0, NAME, 0, 0, 0, 1, RECD, BUFFER, 0, 0]), ERROR_INVALID_PARAMETER);
        // A card without the option (a lease without 252, or set by hand
        // with no answer to its DHCPINFORM): success, nothing in it.
        netcfg::set_test_cards(Some(vec![CardStatus { dhcp: false, ..qemu_card() }]));
        let _ = m.write_bytes(NAME, &wide(&netcfg::guid(&qemu_card().mac)));
        assert_eq!(call32(&ctx, &mut m, "dhcpcsvc.dll", "DhcpRequestParams", &[2, 0, NAME, 0, 0, 0, 1, RECD, BUFFER, SIZE, 0]), NO_ERROR);
        assert_eq!(answer(&mut m, 0), (0, 0));
        assert_eq!(m.read_u32(SIZE), Some(0));
    }
}
