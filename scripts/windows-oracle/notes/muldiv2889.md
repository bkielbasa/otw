---
program: muldiv2889.c
issues: [2889]
prints: "what KERNEL32's and KERNELBASE's MulDiv return on x86 and x64 across 32-bit signed bounds, INT_MIN arguments, half-way fractions and zero or negative divisors, and whether GetLastError changes"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/muldiv2889-windows.txt
---

# muldiv2889: `muldiv2889.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `muldiv2889.c` (x86 and x64, MSVC `/MT`, `kernel32.lib`; workflow `muldiv2889.yml`, branch `ci-2889`, `windows-2025` and `windows-2022`) | `a b c -> ret` for 500 triples, plus a summary checking `kernelbase.dll!MulDiv`, `GetLastError()` preservation (`0` and `0x13579BDF`), and non-zero upper 32 bits in x64 argument registers | `crates/otw-win32-core/src/win32/testdata/muldiv2889-windows.txt` (`a b c -> ret`, or `a b c -> ret64 ret32` where x64 and x86 differ), replayed by `lockless::pure::muldiv2889_tests` |

## Runs

- 53285717396 (2027-01-02, Server 2025 and Server 2022): 500 cases each on x86 and x64. Server 2025 and Server 2022 are byte-for-byte identical in both widths; `kernelbase.dll!MulDiv` matches `kernel32.dll!MulDiv` on every case (`kbase_diff=0`), `GetLastError()` is never touched (`err_changed=0`), and dirty high 32-bit halves of `RCX`, `RDX` and `R8` on x64 are ignored (`high_bits_diff=0`).

## What Windows does

- Half-way values round away from zero for every sign combination of `(a, b, c)`: `7 * 1 / 2 = 4`, `-7 * 1 / 2 = -4`, `7 * 1 / -2 = -4`, `-7 * 1 / -2 = 4`.
- A divisor of `0` returns `-1` (`0xFFFFFFFF`).
- The non-overflowing output range is symmetric, `[-0x7FFFFFFF, +0x7FFFFFFF]` (`-2147483647..=2147483647`): a rounded magnitude of `0x80000000` or greater returns `-1` for both positive and negative results. Thus `MulDiv(65535, 65537, 2)` (`+0x7FFFFFFF.5`), `MulDiv(-65535, 65537, 2)` (`-0x7FFFFFFF.5`), `MulDiv(32768, 65536, 1)` (`+0x80000000`) and `MulDiv(-32768, 65536, 1)` (`-0x80000000`) all return `-1`.
- Negative arguments are negated in 32-bit signed two's complement (`wrapping_neg`) while flipping the output sign, which leaves `INT_MIN` (`-2147483648`, `0x80000000`) unchanged as a 32-bit pattern and produces the 48 differences between x64 and x86:
  - On **x64**, the negated 32-bit signed `a` and `b` are multiplied as signed `LONGLONG` (`i64`) and cast to unsigned `ULONGLONG` (`u64`), with `(ULONG)c >> 1` added before unsigned division by `(ULONG)c`. Consequently `a = INT_MIN` with any `b != 0` (or `b = INT_MIN` with `a != 0`) either yields a negative 64-bit product (`>= 0xC0000000_80000000` unsigned) or `+2^62` (`INT_MIN * INT_MIN`), both of whose unsigned quotients exceed `0x7FFFFFFF` and return `-1`; whereas `c = INT_MIN` with `a, b != INT_MIN` divides by `2^31` with half `2^30` (`MulDiv(1073741824, 3, INT_MIN) = -2`, `MulDiv(0, 0, INT_MIN) = 0`).
  - On **x86**, the negated 32-bit `a` and `b` are multiplied unsigned (`u32 * u32 -> u64`), so `a = INT_MIN` has magnitude `2^31` (`MulDiv(INT_MIN, 1, 2) = -1073741824`, `MulDiv(INT_MIN, 3, 4) = -1610612736`); however, the rounding half of the negated `c` is formed by an arithmetic right shift of signed 32-bit `c` (`(c >> 1) as u32`), which for `c = INT_MIN` (`0x80000000`) produces `0xC0000000` (`3 * 2^30`) instead of `0x40000000`, adding an extra `1` to the unsigned quotient (`MulDiv(0, 0, INT_MIN) = -1`, `MulDiv(0, INT_MIN, INT_MIN) = 1`, `MulDiv(1073741824, 3, INT_MIN) = -3`).
