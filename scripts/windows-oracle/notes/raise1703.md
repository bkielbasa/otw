---
program: raise1703.c
issues: [1703, 2735]
prints: "What a vectored handler of an ARM64 (and x64) program sees of RaiseException, RtlRaiseException, RtlRaiseStatus, a C++ throw, a fault, OutputDebugStringA and a filter continuing a noncontinuable exception: the record's flags and ExceptionAddress, the context's Pc, Sp, Fp and Lr against the raising function's, the frame record at Fp, each RtlVirtualUnwind of the context up to the program, and what is left in the caller's record"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/raise1703-windows.txt
---

# raise1703: `raise1703.c`

Built as `raise1703.yml` says, ARM64 on `windows-11-arm` and x64 on Server
2025, on the throwaway branch `ci-1703` (deleted). One process, each case
raised by one function (`raiser`) in a `__try`. The x64 build cannot tell
the raising function's stack pointer: its sp and fp columns say nothing
(`rtl1445.c` round 6 measured x64's).

## Runs

- 52472267989 (2026-12-29): the raises.
- 52472678763 (2026-12-29): the frame record too; the rest the same.
- 52473227998 (2026-12-29): `ods` and `nc` too; the rest the same. The kept
  lines are its, from the ARM64 build on Windows 11 (10.0.26200).

## What Windows on ARM does

- **RaiseException**: ExceptionAddress, Pc and Lr are one address in
  KERNELBASE.dll. Sp is 176 bytes under the caller's, Fp 16 under it, at a
  frame record {the caller's Fp, the return address}; the return address
  there is not a plain one (no module has it: presumably signed by pointer
  authentication). ContextFlags has CONTEXT_UNWOUND_TO_CALL (0x20000000).
  There is a function table entry; one RtlVirtualUnwind (at Pc - 4) gives
  the return address in the caller with its Sp and Fp, Lr the same address.
- **RtlRaiseException**: ExceptionAddress, Pc and Lr are the call's return
  address in the caller, whatever the record held; Sp and Fp the caller's.
  A chained record is kept. Continued, the caller's own record has the
  flags and the address that were put in (x64 too).
- **The flags**: EXCEPTION_SOFTWARE_ORIGINATE (0x80) is set, as on x64, by
  each: RaiseException (of its flags only EXCEPTION_NONCONTINUABLE is kept:
  0xFFFFFFFF gives 0x81), RtlRaiseException, RtlRaiseStatus, a throw,
  OutputDebugStringA and NTDLL's STATUS_NONCONTINUABLE_EXCEPTION. A fault has
  0.
- **RtlRaiseStatus** and STATUS_NONCONTINUABLE_EXCEPTION: ExceptionAddress
  and Pc one address in ntdll.dll, Lr 0, no CONTEXT_UNWOUND_TO_CALL, Sp 1376
  under the caller's for RtlRaiseStatus. The unwind reaches the caller.
- **A C++ throw**: RaiseException called from the runtime's
  `_CxxThrowException`, whose frame is 96 bytes.
- **OutputDebugStringA** with no debugger: DBG_PRINTEXCEPTION_C (0x40010006)
  through RaiseException, two parameters.
- ContextFlags is 0x400027 (0x40002F for the fault) besides that bit: 0x20
  and 0x8 are not in OTW's contexts (0x400007).

## Tests

`crates/otw-win32-core/src/win32/seh64/arm64_raise_tests.rs` replays the
kept lines (`seh64/guest_run_tests.rs` the x64 `RtlRaiseException` return
lines, #2735); `crates/otw-kernel/src/cpu_arm64/raise_tests.rs` runs the code
OTW's KERNELBASE image has where the context is.
