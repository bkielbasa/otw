//! A blocking connect before the machine has an address waits for it
//! without the process's lock, a bounded while, then fails with
//! WSAENETUNREACH (#1706). The clock and the cards are the test's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::cell::Cell;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::netcfg::CardStatus;

/// A machine whose clock moves a second at each pause, and whose address
/// comes after `comes_after` pauses (never: None).
struct Fake {
    pauses: Cell<u32>,
    address: Cell<bool>,
    comes_after: Option<u32>,
}

impl Fake {
    fn new(coming: bool, comes_after: Option<u32>) -> Self {
        Self { pauses: Cell::new(0), address: Cell::new(coming), comes_after }
    }
}

impl Machine for Fake {
    fn elapsed(&self) -> Duration {
        Duration::from_secs(u64::from(self.pauses.get()))
    }
    fn address_coming(&self) -> bool {
        self.address.get()
    }
    fn pause(&self, ctx: &ApiContext) {
        crate::win32::slow::blocking(ctx, || ());
        self.pauses.set(self.pauses.get() + 1);
    }
}

fn socket(ctx: &ApiContext, memory: &mut Sparse, nonblocking: bool) -> u32 {
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| super::super::dispatch(ctx, memory, &ImportName::ByName(name.into()), args).unwrap().value;
    assert_eq!(call(memory, "WSAStartup", &[0x0202, 0x400]), 0);
    let socket = call(memory, "socket", &[2, 1, 0]);
    assert_ne!(socket, u32::MAX);
    let _ = memory.write_u32(0x100, u32::from(nonblocking));
    assert_eq!(call(memory, "ioctlsocket", &[socket, 0x8004_667E, 0x100]), 0);
    socket
}

/// A connect that fails for want of an address until the machine has
/// one (`Fake::comes_after` pauses), then succeeds; how often it ran.
fn connect_until(ctx: &ApiContext, memory: &mut Sparse, socket: u32, machine: &Fake) -> (ApiOutcome, u32) {
    let tries = Cell::new(0);
    let outcome = connect(ctx, memory, socket, 3, machine, |ctx, _| {
        tries.set(tries.get() + 1);
        if machine.comes_after.is_some_and(|n| machine.pauses.get() >= n) {
            return Some(ApiOutcome::new(0, 3));
        }
        Some(fail(ctx.shared.borrow_mut().ext.get_mut::<WinSockState>(), WSAENETUNREACH, 3))
    });
    (outcome.unwrap(), tries.get())
}

fn last_error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().ext.find::<WinSockState>().map_or(0, |s| s.last_error)
}

#[test]
fn a_blocking_connect_waits_for_the_address_without_the_lock() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let socket = socket(&ctx, &mut memory, false);
    let (_hold, _scope) = crate::win32::slow::testing::enter(&ctx, "connect");
    let machine = Fake::new(true, Some(3));
    let (outcome, tries) = connect_until(&ctx, &mut memory, socket, &machine);
    assert_eq!((outcome.value, tries), (0, 4), "connected once the address came");
    assert_eq!(crate::win32::slow::take_released(), [true; 3], "each pause without the lock");
}

#[test]
fn a_connect_that_waits_for_the_address_answers_other_processes() {
    let ctx = ApiContext::default();
    let pid = crate::win32::remote::testing::a_process(&ctx);
    let mut memory = Sparse::new(4);
    let socket = socket(&ctx, &mut memory, false);
    let asked = crate::win32::remote::testing::ask_from_another(pid);
    // One pause: the request waited before it.
    let (outcome, tries) = connect_until(&ctx, &mut memory, socket, &Fake::new(true, Some(1)));
    assert_eq!((outcome.value, tries), (0, 2));
    assert!(asked.wait());
    crate::win32::remote::close(pid);
}

#[test]
fn a_blocking_connect_gives_up_after_the_wait_with_wsaenetunreach() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let socket = socket(&ctx, &mut memory, false);
    let (_hold, _scope) = crate::win32::slow::testing::enter(&ctx, "connect");
    let machine = Fake::new(true, None);
    let (outcome, tries) = connect_until(&ctx, &mut memory, socket, &machine);
    assert_eq!(outcome.value, SOCKET_ERROR);
    assert_eq!(last_error(&ctx), WSAENETUNREACH);
    let pauses = ADDRESS_WAIT.as_secs() as u32;
    assert_eq!((machine.pauses.get(), tries), (pauses, pauses + 1), "bounded");
    assert!(crate::win32::slow::take_released().iter().all(|&released| released));
}

#[test]
fn a_connect_fails_at_once_when_no_address_is_coming_or_it_does_not_block() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    // No card with a link asking DHCP.
    let blocking = socket(&ctx, &mut memory, false);
    let machine = Fake::new(false, None);
    let (outcome, tries) = connect_until(&ctx, &mut memory, blocking, &machine);
    assert_eq!((outcome.value, tries, machine.pauses.get()), (SOCKET_ERROR, 1, 0));
    assert_eq!(last_error(&ctx), WSAENETUNREACH);
    // A non-blocking socket.
    let nonblocking = socket(&ctx, &mut memory, true);
    let machine = Fake::new(true, None);
    let (_, tries) = connect_until(&ctx, &mut memory, nonblocking, &machine);
    assert_eq!((tries, machine.pauses.get()), (1, 0));
    // Another failure is not waited on.
    let machine = Fake::new(true, None);
    let outcome = connect(&ctx, &mut memory, blocking, 3, &machine, |ctx, _| Some(fail(ctx.shared.borrow_mut().ext.get_mut::<WinSockState>(), 10061, 3)));
    assert_eq!((outcome.unwrap().value, machine.pauses.get()), (SOCKET_ERROR, 0));
}

#[test]
fn an_address_is_coming_while_a_card_with_a_link_asks_dhcp() {
    let card = |link: bool, dhcp: bool, address: bool| CardStatus { link, dhcp, address: address.then_some((std::net::Ipv4Addr::new(10, 0, 2, 15), 24)), ..CardStatus::default() };
    assert!(address_coming(&[card(true, true, false)]));
    assert!(!address_coming(&[]), "no card");
    assert!(!address_coming(&[card(false, true, false)]), "no cable");
    assert!(!address_coming(&[card(true, true, true)]), "it has one");
    assert!(!address_coming(&[card(true, false, false)]), "set by hand, none");
    assert!(address_coming(&[card(true, true, true), card(true, true, false)]));
}

#[test]
fn an_unreachable_network_is_wsaenetunreach() {
    let error = std::io::Error::from(std::io::ErrorKind::NetworkUnreachable);
    assert_eq!(super::super::io_error_code(&error), WSAENETUNREACH);
}
