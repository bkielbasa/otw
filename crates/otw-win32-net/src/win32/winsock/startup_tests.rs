//! WSAStartup and WSACleanup are counted (#2265), as Microsoft documents
//! them: a library's own pair leaves the program's sockets.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::ws2265_tests::{both, Probe, NONE};

#[test]
fn only_the_last_cleanup_ends_the_sockets() {
    both(|x64| {
        let mut p = Probe::listening(x64);
        let unix = p.ws2("socket", &[1, 1, 0]);
        assert_ne!(unix, NONE);
        // A library's pair.
        assert_eq!(p.ws2("WSAStartup", &[0x0202, 0x500]), 0);
        assert_eq!(p.ws2("WSACleanup", &[]), 0);
        let port = p.port;
        assert_eq!(p.name_of(p.listener).1, port, "the listener is there");
        assert_ne!(p.tcp(), NONE, "and sockets are made");
        assert_eq!(p.ws2("closesocket", &[unix]), 0, "an AF_UNIX one is there too");
        // The program's own.
        assert_eq!(p.ws2("WSACleanup", &[]), 0);
        assert_eq!(p.tcp(), NONE);
        assert_eq!(p.error(), 10093);
        assert_eq!(p.ws2("WSACleanup", &[]), NONE);
        assert_eq!(p.error(), 10093);
        // A version refused is no startup to clean up after.
        assert_eq!(p.ws2("WSAStartup", &[0x0202, 0x500]), 0);
        assert_eq!(p.ws2("WSAStartup", &[0, 0x500]), 10092);
        assert_eq!(p.ws2("WSACleanup", &[]), 0);
        assert_eq!(p.ws2("WSACleanup", &[]), NONE);
    });
}
