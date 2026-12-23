---
title: "A window that never answers, because `i128 as f64` converted a stack address"
date: 2026-12-23
issue: [1698, 289]
tags: [rust, build, kernel, debugging, fonts, machine-code]
description: "On a custom x86_64 UEFI target with SSE turned on, the compiler passed 128-bit integers by reference while the prebuilt-from-source helper that turns them into floats read them from two registers. Every `i128 as f64` returned garbage, and a square-root loop in a font rasteriser counted down from tens of billions."
---

## The symptom

A program's window stopped answering the moment it drew its first line of
text. No crash, no panic, no error: one thread sat inside a single
`TextOutW` call holding the process lock, and everything else waited for it.
It happened only on the bare-metal kernel. The same code under a hosted
test runner drew the same text in microseconds, so no unit test had ever
seen it.

The first guesses were all about the network, because the program was
loading a catalogue at the time. They were all wrong. The network was fine;
the thread never got as far as using it.

## Tracking it down

The kernel already logged "process X has kept its lock for 5 s". That says
*that* something is stuck, not *where*. The first useful step was making
that line name the holder: which task, on which CPU, and in which API call
it was.

```
task 14 is running on CPU 2, process 0x1004, in gdi32.dll!TextOutW
```

"Running", not "waiting": a busy loop, not a deadlock. From there the
virtual machine's monitor gave the registers and the stack of that CPU, and
the kernel's symbol file placed the instruction pointer in the TrueType scan
converter, in the part that finds where a quadratic curve crosses a scan
line. That code needs an integer square root, and takes a first estimate
from floating point before correcting it:

```rust
let mut root = (under as f64).sqrt() as i128;   // under: i128
while root * root > under { root -= 1; }
while (root + 1) * (root + 1) <= under { root += 1; }
```

The stack showed `under = 22032`, whose root is 148. `root` was in the tens
of billions, going down by one per iteration. The correction loop was
right; its starting point was absurd. `22032i128 as f64` had not returned
22032.0.

## The root cause

Rust has no instruction for "128-bit integer to double". The compiler emits
a call to a helper, `__floattidf` (and `__floatuntidf`, `__floattisf`,
`__floatuntisf` for the unsigned and single-precision forms), which lives in
`compiler_builtins`. Caller and helper are compiled separately and must
agree on how an `i128` is passed.

On Windows-style x86_64 ABIs that is not obvious. A 128-bit integer does
not fit a register, and the Win64 convention passes it by reference: the
caller stores it on its stack and puts the *address* in RCX. Rust's stock
`x86_64-unknown-uefi` target is soft-float, and for it the helpers are built
to take the value split across two registers, RCX and RDX.

The kernel does not use the stock target. It has its own target file, the
stock one with SSE turned on and the soft-float ABI removed, so that the
kernel's own floating point is fast. With that change the compiler's call
sites follow the ordinary Win64 rule, by reference. The helper, built from
the same `compiler_builtins` source with `-Z build-std` and selected by
`target_os = "uefi"`, kept the two-register form.

The disassembly shows both halves disagreeing:

```
; caller
lea  0x190(%rsp),%rcx      ; address of the i128
call __floattidf

; callee
mov  %rcx,%rax             ; low half  := the address
mov  %rdx,%rcx             ; high half := whatever was in RDX
```

```mermaid
sequenceDiagram
    participant C as Caller (custom target, SSE on)
    participant H as __floattidf (built for os = uefi)
    Note over C: i128 22032 stored at rsp+0x190
    C->>H: RCX = address of the value, RDX = leftover
    Note over H: reads RCX as the low 64 bits,<br/>RDX as the high 64 bits
    H-->>C: f64 of (RDX << 64 | address), about 1e10 or far more
    Note over C: sqrt, then "while root * root > under: root -= 1"<br/>tens of billions of iterations
```

So every `i128 as f64` in the kernel converted a stack address. There were
fourteen such call sites. Most had never run on real hardware with a value
that mattered; the font rasteriser ran on the first glyph with a curve steep
enough to take that branch.

Nothing warned about it. The link succeeds, because the symbol exists and
symbols carry no signature. The result is a perfectly valid finite float.
The code that consumed it was written defensively enough to survive a bad
estimate, which is exactly why it looped instead of crashing.

## The fix

The kernel now defines those four symbols itself for its SSE target, with a
plain `extern "C" fn(i128) -> f64` that the compiler lays out with the same
convention as the call sites, since both come from the same target file.
The strong definitions take the place of `compiler_builtins`' weak ones.
The arithmetic behind them is ordinary Rust in a library crate, so it is
tested on the host against the language's own `as` for about twenty thousand
values: powers of two, rounding ties, the extremes.

Two guards keep it fixed:

* at boot, the kernel converts three known values and logs a line if any is
  wrong, so a toolchain update that changes either side shows up in the
  first second, not as a hung window;
* a unit test pins that the symbols exist, with those signatures, for that
  target only (for the soft-float target the library's own are right).

A neighbour with the same shape, `__muloti4` (128-bit multiply reporting
overflow), has no caller in the kernel today. It is written down rather than
fixed blind.

## What it teaches

* **A custom target file changes ABI, not only codegen.** Turning on a CPU
  feature moved 128-bit arguments from registers to memory. Anything
  compiled with its own idea of the target (here, helpers chosen by
  `cfg(target_os)` instead of by the actual ABI) can silently disagree.
  If you maintain a target JSON, test the compiler's helper calls on it:
  128-bit conversions, multiplication with overflow, division.
* **A wrong float is the quietest failure there is.** No trap, no NaN. Check
  such helpers at startup with known answers; it costs microseconds.
* **Hosted tests cannot see target-specific lowering.** The same source was
  correct on every host. Only a check that runs on the real target would
  have caught it.
* **"Not responding" needs a where.** The decisive step was not a theory but
  making the watchdog say which thread was running in which call. After
  that the registers told the rest.
* **Correction loops hide bad estimates.** `while root * root > n { root -= 1 }`
  is fine after a good guess and unbounded after a bad one. Bound it, or
  assert on the estimate.
