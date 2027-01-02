---
program: ipchg2615.c
issues: [2615]
prints: "NotifyIpInterfaceChange, NotifyUnicastIpAddressChange and NotifyRouteChange2 initial notification thread, timing, arguments, NotificationHandle write order, BOOLEAN InitialNotification byte check, invalid argument checks and CancelMibChangeNotify2(NULL)"
kept_as:
  - crates/otw-win32-net/src/win32/nt6/testdata/ipchg2615-windows.txt
---

# ipchg2615: `ipchg2615.c`

`cl /nologo /W3 /MT ipchg2615.c iphlpapi.lib` (x86 and x64), workflow
`ipchg2615.yml`, from the throwaway branch `ci-2615`. Follows up on
`pool2595.c`'s finding that `NotifyIpInterfaceChange` delivers its initial
notification on the calling thread before returning (#2615).

## Runs

- 53296284848 (2027-01-02): Windows Server 2025 and 2022, x86 and x64. All
  four outputs are byte-for-byte identical (`testdata/ipchg2615-windows.txt`).

## What Windows does

- `NotifyIpInterfaceChange`, `NotifyUnicastIpAddressChange` and
  `NotifyRouteChange2` behave identically on every check.
- With `InitialNotification` `TRUE` (`1`), the initial callback runs
  synchronously on the calling thread (`same_tid=1`) before the function
  returns (`in_call=1`), with `(CallerContext, NULL, MibInitialNotification = 3)`.
- While the initial callback runs, `*NotificationHandle` is still untouched
  (`cb_h=sentinel`), and `*NotificationHandle` is written only after the
  initial callback returns (`final_h=set`).
- `InitialNotification` is checked as `(BOOLEAN)InitialNotification == TRUE`
  (`(u8) == 1`): `0`, `0x100` (low byte `0`) and `0x2` (low byte `2`) all
  make zero initial callbacks.
- On Windows, `AF_INET` and `AF_INET6` each invoke the initial callback once,
  while `AF_UNSPEC` registers with both the IPv4 and IPv6 NSI modules and
  invokes it twice; OTW's network is IPv4 only and invokes it once.
- An unsupported `Family` (`6` = `AF_IPX`) writes `*NotificationHandle = NULL`
  and returns `ERROR_INVALID_PARAMETER` (`87`) without changing
  `GetLastError()`. `CancelMibChangeNotify2(NULL)` returns
  `ERROR_INVALID_HANDLE` (`6`) without changing `GetLastError()`.
- On Windows, a `NULL` `NotificationHandle` faults (`0xC0000005`, after the
  initial callback when `InitialNotification == TRUE`) and a `NULL`
  `Callback` faults when `InitialNotification == TRUE`; OTW returns
  `ERROR_INVALID_PARAMETER` (`87`) for both.

## Tests

`crates/otw-win32-net/src/win32/nt6/net_initial_tests.rs` replays the kept
output and tests 32-bit x86, 64-bit x64 (including stacks, callbacks,
contexts and handle pointers above 4 GiB), ARM64, and blocking callbacks
that park off the CPU (#225).
