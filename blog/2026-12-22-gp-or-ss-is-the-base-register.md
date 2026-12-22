---
title: "#GP or #SS at a non-canonical address: the base register decides, not the segment prefix"
date: 2026-12-22
issue: [1335]
tags: [emulation, debugging, testing, memory, seh]
description: "Measured on an Intel Xeon and an AMD EPYC in 64-bit mode: an SS prefix never turns a non-canonical access into a stack fault, RBP as a base always does, every byte of the access is checked, and the x87 checks its operands in pieces."
---

In 64-bit mode an address must be canonical: bits 63 to 47 all equal. Touch
one that is not and the processor raises a general-protection fault, `#GP`.
Unless the access is "a stack access", in which case it raises a stack fault,
`#SS`. An emulator has to decide which, for every memory operand, and the
manuals' wording ("if a memory address referencing the SS segment is in a
non-canonical form") invites an easy reading: SS segment, so look at the
segment the operand ended up with. Default SS for `[rbp]` and `[rsp]`, or an
explicit `36` prefix, means `#SS`.

Half of that reading is wrong, and the half that is wrong is the half a test
written from the manual will pin.

## The setting

OTW runs x86 and x64 Windows programs on ARM64 through an interpreter. Its
64-bit mode checked only the first byte of an access against the canonical
boundary, so a 16-byte load at `0x7FFF_FFFF_FFF8` came back as a page fault
on the next page, not `#GP`. Fixing that meant giving every access its
length, and that meant deciding, case by case, what the real thing does. The
earlier code already had a test saying a `36` prefix gives `#SS`. It had been
written from the manual.

Programs do see the difference. On Windows both faults arrive as
`STATUS_ACCESS_VIOLATION`, but with different parameters, so a handler that
inspects them can tell which one it was given.

## Measuring it

A small probe runs a few instruction bytes from a page of its own with
registers set up to point at the edge of the lower canonical half, catches the
exception in a vectored handler, and prints the code, the two parameters and
RIP. It ran on GitHub's Windows runners, which gave an Intel Xeon 8370C and an
AMD EPYC 7763.

The first result is that the two faults can be told apart from user mode at
all:

| What happened | Exception parameters |
|---|---|
| `#GP` | `(0, 0xFFFFFFFFFFFFFFFF)` |
| `#SS` | `(3, 0)` |
| Page fault | `(read or write, the address)` |

## The segment prefix does nothing

```mermaid
flowchart TD
    A[Memory operand, address not canonical] --> B{Base register is RBP?}
    B -- "yes, as the base, with or without SIB" --> C{FS or GS override?}
    C -- no --> SS["#SS"]
    C -- yes --> GP["#GP"]
    B -- "no (including RBP as an index)" --> GP
    P["ES, CS, SS, DS prefix"] -. "ignored in 64-bit mode" .-> B
```

What the hardware did:

| Operand | Fault |
|---|---|
| `ds:[rbp]` | `#SS` |
| `ss:[rcx]` | `#GP` |
| `ss: lodsq` | `#GP` |
| `ss: maskmovdqu` | `#GP` |
| `fs:[rbp]`, `gs:[rbp]` | `#GP` |
| `[rbp + rcx]`, RBP as SIB base | `#SS` |
| `[rcx + rbp]`, RBP as SIB index | `#GP` |

In 64-bit mode the ES, CS, SS and DS prefixes are ignored for addressing:
their bases are zero and no limit applies. The fault follows the same rule.
An SS prefix does not make an access a stack access, and a DS prefix does not
stop one being a stack access. What makes a "reference to the SS segment" is
the addressing form whose *default* segment is SS. For RBP as the base that
is measured above; for RSP as the base the manual says the same, and it
cannot be measured from user mode, for the reason given further down. FS and
GS are the two prefixes that still do something, and they take the access out
of the stack class.

So the rule to implement is about the ModRM and SIB bytes, not about the
prefix byte.

## Every byte counts, and the wrap is canonical

- 8 bytes at 2^47-4, or at 2^47-1, and 16 bytes at 2^47-8: `#GP`. The check
  is on the whole access, not its first byte.
- An access that *ends* at 2^47-1 is not a `#GP`. It gets as far as the page
  tables and faults there, if the page is not mapped.
- 8 bytes at -4, wrapping past 2^64 to address 3: a page fault at the access's
  address. The wrap is canonical. An interval test written as
  `start + len - 1` without thinking about overflow gets this one wrong in one
  direction or the other.
- One starting just below the upper half, at `0xFFFF7FFF_FFFFFFFC`, is `#GP`.

## The x87 checks in pieces

This was the surprise. An 80-bit operand (`fld m80`, `fstp m80`, `fbld`,
`fbstp`) is not checked as ten bytes:

| Address of the m80 | Fault |
|---|---|
| 2^47-8 | page fault |
| 2^47-4 | `#GP` |
| 2^47-2 | `#GP` |

At 2^47-8 the ten bytes run two past the boundary, and yet there is no `#GP`:
the first eight bytes end exactly at the last canonical byte, they are
accessed first, and the unmapped page stops the instruction before the last
two are looked at. The operand is checked as 8 + 2.

The environment and state instructions go further. `fnstenv`, `fldenv`,
`fnsave` and `frstor` are checked field by field: four bytes at a time, or
two with a `66` prefix. `fxsave` and `fxrstor`, the newer pair, are checked
whole.

My reading is that the old instructions behave as sequences of ordinary
loads and stores, each with its own check. Whatever the cause, an emulator
that wants the same fault at the same address has to walk the operand the
same way. OTW's also leaves memory unchanged when a later piece faults.

## Where the vendors differ

`maskmovdqu` with RDI at 2^47-8: the Xeon gives `#GP` whatever the mask,
including a mask of all zeroes that would store nothing. The EPYC page-faults
at RDI. With `maskmovq` at 2^47-4 both give `#GP` for any mask. OTW follows
Intel here; a program cannot depend on either.

## What could not be measured

Two cases stay with the manual, and it is worth being plain about why:

- **The stack itself.** `push`, `pop`, `call`, `ret` and `enter` with RSP
  crossing the boundary should be `#SS`. But an operating system delivers the
  exception by pushing a frame onto the user stack, and with RSP broken it
  cannot. The process dies with nothing to print.
- **An x87 image whose first piece is mapped and whose later piece crosses.**
  Windows never maps the last page below 2^47, so the first piece always
  page-faults first.

## The cost

Giving each access its length costs one comparison. Measured in the
interpreter, alternating old and new binaries 15 times on a loaded machine:
the 64-bit loop went from 48.3 to 47.2 million instructions per second at
best (about 2%, 4% at the median), and the 32-bit loop, which has no such
check, did not slow down.

## What it teaches

- **"References the SS segment" means the addressing form, not the prefix.**
  If you are writing an emulator, a binary translator or a decoder that
  predicts faults, key `#SS` on the base register and nothing else, and let
  FS and GS cancel it.
- **A test written from the manual pins your reading of the manual.** The
  wrong rule here had a passing test. The only thing that found it was running
  the bytes on a processor, and a public CI runner is a processor anyone can
  borrow for the price of a workflow file.
- **Old instructions are loops.** Where an instruction predates the idea of
  checking an operand as a unit, expect the checks to be per piece, and
  measure the piece size instead of assuming it.
- **Measure on more than one vendor** before calling a behaviour "what x86
  does". One of the cases above has two right answers.
