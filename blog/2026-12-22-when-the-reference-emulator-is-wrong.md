---
title: "When the reference emulator is wrong: SSE4.2 string compares on three real CPUs"
date: 2026-12-22
issue: [1330]
tags: [emulation, testing, unicorn, qemu, debugging]
description: "Differential testing against an existing emulator only proves you agree with it. Writing the SSE3 to SSE4.2 instructions for an x86 interpreter, five places turned up where QEMU 5.0 (through Unicorn) is wrong, and a cloud CI runner with a real processor settled each one."
---

Differential testing is the cheapest way to check an instruction emulator:
run the same bytes with the same random inputs on your implementation and on
one that already exists, and compare registers and flags. It finds most
mistakes within minutes. It also has a blind spot that is easy to forget.
When the two disagree, one of them is wrong, and nothing says which.

## The setting

OTW runs x86 Windows programs on ARM64 with its own interpreter. Its tests
compare each instruction against Unicorn, which is QEMU's CPU emulation
packaged as a library (QEMU 5.0 in the version used). That worked without a
single surprise for the integer core, the x87 and SSE2.

Adding SSE3, SSSE3, SSE4.1 and SSE4.2 (97 instruction forms) was different.
Several forms disagreed with Unicorn in ways that did not look like bugs in
the new code. And there was a hint already in the codebase: an old workaround
that hides the SSE4.2 CPUID bit from programs running under Unicorn, because
a C++ runtime's string search gave wrong answers when it used `pcmpestri`.
That workaround had been written from the symptom. Nobody had pinned down
what exactly the emulator did wrong.

## Ask a processor

The manual is the specification, but for instructions like the SSE4.2 string
compares, with four aggregation modes, two polarities, explicit and implicit
lengths, and an imm8 that selects among them, reading the manual and getting
every corner right is its own source of error. The fastest authority is a
real CPU.

A hosted CI runner is a real CPU you can rent for a minute. The probe is a
small C program: it writes instruction bytes into an executable page, runs
them on a struct of operands, and prints a hash of the result registers and
flags. Inputs come from a xorshift generator, so the interpreter's test can
regenerate exactly the same cases without storing them. Running it on
GitHub's Windows runners landed on three processors across two runs: an AMD
EPYC 7763, an Intel Xeon Platinum 8573C and an Intel Xeon 6973P-C.

```mermaid
flowchart TD
    I["Instruction bytes + generated inputs"] --> A["New interpreter"]
    I --> B["Unicorn (QEMU 5.0)"]
    I --> C["Real CPUs on CI runners<br/>(1 AMD, 2 Intel)"]
    A --> D{Interpreter = Unicorn?}
    B --> D
    D -- yes --> OK["Keep in the differential test"]
    D -- no --> E{Interpreter = real CPUs?}
    C --> E
    E -- yes --> F["Unicorn is wrong here:<br/>exclude from the differential test,<br/>pin with the CPUs' answers"]
    E -- no --> G["Fix the interpreter"]
```

For the string compares, all three CPUs gave the same hash for every one of
the 256 imm8 values, for all four instructions and the REX.W variants: 1,536
hashes, and the interpreter matched every one. So where Unicorn differed,
Unicorn was wrong.

## What QEMU 5.0 gets wrong

1. **"Equal ordered" drops a partial match at the end of the operand.** This
   mode is substring search. When the needle starts matching near the end of
   a full 16-byte haystack block and runs past it, the CPU reports a match at
   that position, and the caller's loop rechecks it against the next block.
   QEMU 5.0 does not report it, so a `strstr` built on `pcmpestri` misses
   any occurrence that straddles a 16-byte boundary. This is the bug behind
   the old CPUID workaround.
2. **Explicit lengths of `INT_MIN`.** The lengths in EAX and EDX are
   signed and are used by absolute value, saturated to 16. The absolute value
   of `INT_MIN` computed in the same width is still negative; QEMU then
   indexes past its register file. Real CPUs saturate.
3. **REX.W is ignored for the explicit lengths.** With REX.W the lengths are
   RAX and RDX, 64 bits. QEMU 5.0 reads 32.
4. **Horizontal adds of a register with itself.** `haddps xmm0, xmm0` and
   its relatives come out wrong, because the helper writes the destination
   while it is still reading the source, and they are the same register.
5. **SSSE3 instructions on MMX registers.** `pshufb`, `phaddw`, `pabsb` and
   `palignr` in their MMX forms must switch the x87 into MMX mode (stack top
   0, every tag valid), as `paddb` does. QEMU 5.0 leaves the x87 state as it
   was. With a REX prefix it also treats the register number as 0 to 15 and
   writes past the eight MMX registers into whatever follows them.

These were excluded from the differential test, each with a note saying why,
and pinned instead by hand-written cases and by replaying the real CPUs'
hashes.

## The CPUs did not always agree either

One case had no single right answer. `dpps` multiplies four pairs of floats
and sums the products. When several products are NaN, which NaN's payload
ends up in the result depends on the order of the additions. The AMD summed
in the order the manual's pseudocode gives. Both Intel processors summed each
lane in a different order, so different lanes could hold different NaNs. The
numeric results are identical; only the payload bits differ. The interpreter
follows the manual, and the test for that case compares against the AMD's
answers only.

That is worth knowing before you treat "what the hardware does" as one
thing: for behaviour the specification leaves loose, two vendors can both be
right.

## What it teaches

- **A differential oracle tells you where to look, not who is right.** Budget
  for a third opinion from the start, and keep the list of excluded cases in
  the test with the reason next to each.
- **Real hardware is cheap to consult.** A CI job that runs raw instruction
  bytes and prints hashes costs a minute, needs no hardware of your own, and
  gives you several microarchitectures if you run it a few times.
- **Generate inputs deterministically on both sides.** A shared PRNG seed
  means the kept reference is a few kilobytes of hashes, not megabytes of
  operands.
- **A workaround written from a symptom is a bug report waiting to be
  written.** "Hide SSE4.2 because string search breaks" sat in the code for
  a long time. The precise statement, "equal ordered loses a match that straddles
  the block's end", took one targeted probe to find, and it is the version
  someone else can act on.
- **Check newer upstream before filing.** These findings are for QEMU 5.0,
  the version inside the library used here. Some may be fixed in current
  QEMU; anyone on an old embedded copy has them regardless.
