//! GetQueuedCompletionStatus's error for a ConnectEx that ended with each
//! status `bind1246.c ra1575` saw (#1549, #1575): `gqcs=0/ERROR/1
//! internal=STATUS` in its `ra-unreach` lines, and tf1547's
//! `ex-tf-reuse-connect` (ERROR_DUP_NAME).

use super::socket_error;

const WINDOWS: &str = include_str!("../../../../otw-win32-net/src/win32/winsock/testdata/ra1575-windows.txt");

#[test]
fn a_connectex_that_failed_is_given_windows_error() {
    let mut seen = 0;
    for line in WINDOWS.lines().filter(|line| line.starts_with("ra-unreach ") && line.contains(" gqcs=")) {
        let field = |key: &str| line.split_whitespace().find_map(|w| w.strip_prefix(key)).unwrap();
        let error: u32 = field("gqcs=0/").split('/').next().unwrap().parse().unwrap();
        let status = u64::from_str_radix(field("internal=0x"), 16).unwrap();
        assert_eq!(socket_error(status), Some(error), "{line}");
        seen += 1;
    }
    assert_eq!(seen, 9);
    assert_eq!(socket_error(0xC000_020A), Some(52), "tf1547 ex-tf-reuse-connect");
}
