---
program: unwind1874.c
issues: [1874]
prints: "which byte ranges of a context buffer (a CONTEXT and 0x100 bytes more, filled with 0xCD) RtlVirtualUnwind writes, given the caller's integer registers and RIP alone or a whole captured CONTEXT (x64)"
kept_as: []
---

# unwind1874: `unwind1874.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `unwind1874.c` (`cl /nologo /W3 unwind1874.c /O2`, x64; a trimmed workflow, `unwind1874.yml`, on branch `ci-1874`, `windows-2025`) | `CONTEXT=4D0`, then for each case the byte ranges (offset, end) that differ after one RtlVirtualUnwind of the frame that called RtlCaptureContext | inline in `seh64/unwind_tests.rs`'s `rtl_virtual_unwind_writes_only_the_registers_into_the_context` |

Run 51534452806 (2026-12-24, Windows Server 2025 10.0.26100):

    CONTEXT=4D0
    registers: written 030-034 090-095 098-09A 0F8-0FA
    whole: written 090-095 098-09A 0F8-0FA

Why: Double Commander's Free Pascal runtime unwinds into a context
buffer of its own while it raises an exception, and the function's
return address lies within a CONTEXT's length of that buffer; OTW wrote
all 0x4D0 bytes and the program jumped to 0.

What it settled: RtlVirtualUnwind writes the registers it restores
(here RBX at 0x90, RSP at 0x98, RIP at 0xF8; only the bytes that
changed differ) and ContextFlags (0x30, which differed only where the
buffer held 0xCD there; its value was not printed, so OTW leaves it
alone). Nothing past the registers, nothing in the 0x100 bytes after
the CONTEXT.

Round 2 adds `captures()`: RtlCaptureContext into the same buffer, once
filled with 0xCD and once with 0x00 (the ranges are those that differ
from the 0xCD fill), and the flags it writes; kept inline in
`seh64/unwind_tests.rs`'s
`rtl_capture_context_writes_what_windows_writes_and_no_more`. Run
51565746780 (2026-12-24, Windows Server 2025 10.0.26100):

    CONTEXT=4D0
    capture: written 030-048 078-1A0 200-2A0
    capture: ContextFlags=1010101
    capture: ContextFlags=10000F MxCsr=1F80 EFlags=202
    registers: written 030-034 090-095 098-099 0F8-0FA
    whole: written 090-095 098-099 0F8-0FA

What it settled: RtlCaptureContext writes ContextFlags to EFlags
(0x30-0x48), the integer registers, RIP and FltSave's header and x87
area (0x78-0x1A0) and XMM6 to XMM15 (0x200-0x2A0); not the debug
registers, nothing past XMM15 (vector registers and the debug-control
fields). XMM0 to XMM5 (0x1A0-0x200) are not settled: the probe's
memset and memcpy leave the fill in those registers, so a write of them
cannot show; OTW writes them (they lie inside Free Pascal's shorter
TContext). The first ContextFlags line is the mask of written bytes
read as a number (all four written); the second is the value, 0x10000F
(CONTROL|INTEGER|SEGMENTS|FLOATING_POINT). Why: Free Pascal's
fpc_RaiseException captures into its TContext, which leaves out
FltSave's 96 reserved bytes; a whole CONTEXT overwrote its return
address and Double Commander's caught exceptions went unhandled.
