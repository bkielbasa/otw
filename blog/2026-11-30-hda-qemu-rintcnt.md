---
title: "An HD Audio codec that answered only once: RINTCNT, RIRBSTS and QEMU's controller"
date: 2026-11-30
issue: [6]
tags: [audio, drivers, kernel, qemu, testing]
description: "Why QEMU's HD Audio codec answered only the first command of a polling driver, and how to test an audio driver with fake codecs and a pitch measurement."
---

OTW's kernel drives Intel High Definition Audio controllers: QEMU's
`intel-hda` with `hda-duplex`, and the HDA controller most real PCs have.
On top of it sit a system mixer and the Windows APIs programs use: `waveOut*`,
`PlaySound`, and WASAPI. This post is about the bug between "the driver is
written" and "the codec talks", and a few design choices that make an
audio driver testable without hardware.

## How HDA commands work

Software talks to the codecs through two rings in memory:

- **CORB** (Command Outbound Ring Buffer): the driver writes 32-bit verbs
  and advances `CORBWP`;
- **RIRB** (Response Inbound Ring Buffer): the controller writes 64-bit
  responses and advances `RIRBWP`.

```mermaid
flowchart LR
    D["driver"] -- "32-bit verb, advance CORBWP" --> CORB[("CORB in memory")]
    CORB --> C["controller"]
    C <--> K["codec"]
    C -- "64-bit response, advance RIRBWP" --> RIRB[("RIRB in memory")]
    RIRB -- "polled: spin on RIRBWP" --> D
```

Two registers control the response side's interrupt: `RINTCNT` (after how
many responses to raise the response interrupt) and `RIRBCTL` (bit 0:
response interrupt enable; bit 1: DMA enable). `RIRBSTS` holds the
response-interrupt flag, cleared by writing 1.

OTW's driver polls: it never wants the interrupt to reach the CPU, so it
leaves `INTCTL` at 0. The first version therefore set `RINTCNT` to 1 and
`RIRBCTL` to 2 (DMA on, interrupt off), wrote a command, and spun on
`RIRBWP`.

## The symptom

The codec answered **only the first command**. Every verb after it,
including the many that widget discovery sends, got no response.

## The cause

The commit message (0159dc5) gives the behaviour of QEMU's controller:

> QEMU's controller stops taking commands once RINTCNT responses came
> until the response interrupt flag is cleared, and sets that flag only
> with the RIRB interrupt enabled: with RINTCNT 1 and the interrupt off,
> the codec answered only the first command.

So with `RINTCNT = 1`, after one response the controller waits for the
flag in `RIRBSTS` to be cleared. With the RIRB interrupt disabled, the flag
was never set, so there was nothing a driver could clear, and the
controller never took another command.

```mermaid
sequenceDiagram
    participant D as Driver
    participant C as QEMU's controller
    participant K as Codec
    rect rgba(200, 0, 0, 0.08)
    Note over D,K: Before: RINTCNT = 1, RIRBCTL = 2 (DMA on, RIRB interrupt off)
    D->>C: verb 1 (CORBWP)
    C->>K: verb 1
    K-->>C: response
    C-->>D: response 1 (RIRBWP)
    Note over C: count of 1 reached: stop taking commands<br/>until the flag is cleared
    Note over C: RIRB interrupt off: the flag is never set
    D->>C: verb 2
    Note over D: spins on RIRBWP, no response ever
    end
    rect rgba(0, 160, 0, 0.08)
    Note over D,K: After: RINTCNT = 255, RIRBCTL = 3, INTCTL = 0
    loop every command
        D->>C: write RIRBSTS: clear the flag
        D->>C: verb (CORBWP)
        C->>K: verb
        K-->>C: response
        C-->>D: response (RIRBWP)
    end
    Note over C,D: nothing reaches the CPU: INTCTL is 0
    end
```

## The fix

Make the flag exist, and clear it before every command, while still keeping
interrupts away from the CPU:

```rust
// A response count flag (no interrupt reaches the CPU: INTCTL is 0)
// that `send` clears; QEMU's controller stops taking commands at
// the count until it is cleared.
regs.w16(hda::RINTCNT, 0xFF);
regs.w8(hda::RIRBCTL, 3);
```

and in `send`:

```rust
// The response count flag cleared first, so the controller takes
// the command.
regs.w8(hda::RIRBSTS, 0x5);
```

`RIRBCTL = 3` enables both DMA and the RIRB interrupt *at the controller*;
since the global interrupt control is 0, nothing is delivered to the CPU.
`RINTCNT` is raised to 255 so the count is rarely reached, and `RIRBSTS`
is cleared before each command (and after each response read) so that,
when it is, the controller keeps going.

## Making it testable

The driver is split so that most of it never touches hardware. The library
side (`audio::hda`) holds the verb encoding, stream formats, buffer
descriptor list (BDL) entries, connection lists, codec discovery (finding a
path from an output pin back to a DAC through mixers and selectors) and the
set-up commands, and it is tested against **fake codecs**: one modelled on
QEMU's `hda-duplex` and a laptop-like one. The kernel side only does
register and DMA work: reset, the rings, and one output stream on a cyclic
buffer of eight BDL pieces, kept filled 30 ms ahead of the link position by
a task of its own.

The end-to-end check is a pitch measurement. `SOUND.EXE`, a test program
generated by a script, plays a quarter of a second of a 441 Hz square wave
(22,050 Hz, 16-bit) through `waveOut` and `PlaySound`. The mixer resamples it
to the stream's 48 kHz. QEMU records what the VM's HDA card plays to a WAV
file (`VM_AUDIO=wav=FILE`), and the test measures the frequency from sign
changes, accepting 430 to 452 Hz. On bare metal the recorded tone measured
443.9 Hz.

```mermaid
flowchart LR
    S["SOUND.EXE<br/>441 Hz square wave<br/>22,050 Hz, 16-bit"] -- "waveOut, PlaySound" --> M["mixer<br/>resamples to 48 kHz"]
    M --> B["cyclic buffer, 8 BDL pieces<br/>kept 30 ms ahead"]
    B -- DMA --> H["QEMU's HDA card"]
    H -- "VM_AUDIO=wav=FILE" --> W["WAV file"]
    W --> P{"frequency from<br/>sign changes"}
    P -- "430 to 452 Hz" --> OK["pass"]
```

## What it teaches

- **Polling drivers still depend on interrupt state.** A controller may
  gate progress on a status flag that is only set when its interrupt is
  enabled. Enable the source at the device, keep it masked at the
  controller's global control (or the CPU), and clear the status yourself.
- **Emulated hardware has its own reading of the spec.** A driver brought
  up only on QEMU learns QEMU's reading; the safest set-up is one that
  satisfies the strictest reading (here: the flag enabled, and cleared
  before every command).
- **Measure the output, not the API.** A pitch check on a recording of the
  emulated card proves the whole chain: the program's API calls, the
  mixer's resampling, the BDL, and the DMA.
