//! A lookup call's name is asked for once, without the process's lock,
//! and that answer is the call's: also when the name servers said not to
//! keep it (a TTL of 0), the call does not ask again with the lock held
//! (#1735). The name servers are the test's, counting the questions.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::cell::Cell;
use std::rc::Rc;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::netcfg::resolver::Asked;
use crate::win32::nt6::testing::Sparse;

const NAME: &str = "zero-ttl.otw.test";
const ADDRESS: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 35);

/// Name servers answering `asked` for every name, counting the questions;
/// set for this thread until the guard goes.
struct Servers(Rc<Cell<u32>>);

impl Servers {
    fn answering(asked: Asked) -> Self {
        let questions = Rc::new(Cell::new(0));
        let counted = questions.clone();
        set_test_servers(Some(Rc::new(move |_: &str| {
            counted.set(counted.get() + 1);
            asked.clone()
        })));
        Servers(questions)
    }
    fn questions(&self) -> u32 {
        self.0.get()
    }
}

impl Drop for Servers {
    fn drop(&mut self) {
        set_test_servers(None);
    }
}

fn zero_ttl() -> Asked {
    Asked { addresses: vec![ADDRESS], ttl: Some(0), failed: false }
}

fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    super::super::dispatch(ctx, memory, &ImportName::ByName(name.into()), args).unwrap().value
}

#[test]
fn getaddrinfo_asks_a_name_not_kept_once_and_without_the_lock() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let _ = memory.write_bytes(0x1000, format!("{NAME}\0").as_bytes());
    let _ = memory.write_bytes(0x1100, b"80\0");
    let servers = Servers::answering(zero_ttl());
    let (_hold, _scope) = crate::win32::slow::testing::enter(&ctx, "getaddrinfo");
    assert_eq!(call(&ctx, &mut memory, "getaddrinfo", &[0x1000, 0x1100, 0, 0x1300]), 0);
    assert_eq!(servers.questions(), 1, "asked once");
    assert_eq!(crate::win32::slow::take_released(), [true], "without the lock");
    let info = memory.read_u32(0x1300).unwrap();
    let addr = memory.read_u32(info + 24).unwrap();
    assert_eq!(memory.read_bytes(addr + 4, 4), Some(ADDRESS.octets().to_vec()));
    // Not kept: the next call asks again (once).
    assert_eq!(crate::win32::netcfg::resolver::kept_until(NAME), None);
    assert_eq!(call(&ctx, &mut memory, "getaddrinfo", &[0x1000, 0x1100, 0, 0x1300]), 0);
    assert_eq!(servers.questions(), 2);
}

#[test]
fn get_addr_info_w_asks_a_name_not_kept_once() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(8);
    let wide: Vec<u8> = NAME.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let _ = memory.write_bytes(0x1000, &wide);
    let servers = Servers::answering(zero_ttl());
    let (_hold, _scope) = crate::win32::slow::testing::enter(&ctx, "GetAddrInfoW");
    assert_eq!(call(&ctx, &mut memory, "GetAddrInfoW", &[0x1000, 0, 0, 0x1300]), 0);
    assert_eq!((servers.questions(), crate::win32::slow::take_released()), (1, vec![true]));
    assert_ne!(memory.read_u64(0x1300), Some(0), "an ADDRINFOW");
}

#[test]
fn gethostbyname_asks_a_name_not_kept_once() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let _ = memory.write_bytes(0x1000, format!("{NAME}\0").as_bytes());
    let servers = Servers::answering(zero_ttl());
    let (_hold, _scope) = crate::win32::slow::testing::enter(&ctx, "gethostbyname");
    let hostent = call(&ctx, &mut memory, "gethostbyname", &[0x1000]);
    assert_eq!((servers.questions(), crate::win32::slow::take_released()), (1, vec![true]));
    let list = memory.read_u32(hostent + 12).unwrap();
    let first = memory.read_u32(list).unwrap();
    assert_eq!(memory.read_bytes(first, 4), Some(ADDRESS.octets().to_vec()));
}

#[test]
fn a_name_servers_failure_is_the_calls_answer_too() {
    // DoH required and not reached: WSATRY_AGAIN, the servers asked once.
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let _ = memory.write_bytes(0x1000, format!("{NAME}\0").as_bytes());
    let servers = Servers::answering(Asked { failed: true, ..Asked::default() });
    let (_hold, _scope) = crate::win32::slow::testing::enter(&ctx, "getaddrinfo");
    assert_eq!(call(&ctx, &mut memory, "getaddrinfo", &[0x1000, 0, 0, 0x1300]), WSATRY_AGAIN);
    assert_eq!((servers.questions(), crate::win32::slow::take_released()), (1, vec![true]));
}

#[test]
fn an_answer_is_the_calls_only_for_its_own_name() {
    let looked = Looked { host: NAME.into(), answer: Ok(vec![ADDRESS]) };
    let servers = Servers::answering(Asked::from(vec![Ipv4Addr::new(198, 51, 100, 1)]));
    assert_eq!(lookup_handed(Some(&looked), NAME), Ok(vec![ADDRESS]));
    assert_eq!(servers.questions(), 0);
    assert_eq!(lookup_handed(Some(&looked), "other.otw.test"), Ok(vec![Ipv4Addr::new(198, 51, 100, 1)]));
    assert_eq!(servers.questions(), 1);
}
