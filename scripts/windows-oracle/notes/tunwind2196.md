---
program: tunwind2196.c
issues: [2196]
prints: "For a function made at run time (RtlAddFunctionTable) with its own language handler, which RtlUnwindEx unwinds to: what the target resumes with when the handler writes Rdx, Rdx and Rax, or Rbx into its CONTEXT at EXCEPTION_TARGET_UNWIND; the handler's calls and record flags (#2196)"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/tunwind2196-windows.txt
---

# tunwind2196: `tunwind2196.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `tunwind2196.c` (`cl /nologo /W3 tunwind2196.c`, x64 only; workflow `tunwind2196.yml` on branch `ci-2196`, Server 2025 and Server 2022 in a matrix) | One line per mode: what F returned (Rbx if the handler set it, else Rdx), Rax at the label, how often the handler ran and the record flags it saw. | `crates/otw-win32-core/src/win32/testdata/tunwind2196-windows.txt` (the Server 2022 run), replayed by `seh64/target_context_tests.rs` |

Run 51834760550 (2026-12-25); both systems printed the same, but for
mode 0's Rdx (whatever the register held):

```text
mode 0: F returned 0x2b8f2fec90, rax at L 0x1234, handler calls 1, flags 0x22
mode 1: F returned 0x5e1ec7, rax at L 0x1234, handler calls 1, flags 0x22
mode 2: F returned 0x5e1ec7, rax at L 0x1234, handler calls 1, flags 0x22
mode 3: F returned 0xb0b, rax at L 0x1234, handler calls 1, flags 0x22
```

- The target frame's handler is called once, with EXCEPTION_UNWINDING |
  EXCEPTION_TARGET_UNWIND (0x22).
- What it writes into the CONTEXT it is given is what the target resumes
  with: a volatile register (Rdx) and a nonvolatile one (Rbx) alike.
- Rax is the unwind's ReturnValue whatever the handler wrote.

Why it was asked: llvm-mingw's libunwind (`_GCC_specific_handler`) hands
a C++ landing pad its selector this way, in Rdx, during the unwind to
it. OTW resumed with the registers from before the handler ran. GIMP 3's
`gexiv2_metadata_try_register_xmp_namespace` caught Exiv2's exception,
read a stale selector, called `_Unwind_Resume`, and landed in its own
catch again: about 18,000 unwinds a second, for good, after File > New.
