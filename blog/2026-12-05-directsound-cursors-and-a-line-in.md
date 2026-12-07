---
title: "DirectSound's two cursors on a mixer that has no hardware buffer, and a line in fed from a file"
date: 2026-12-05
issue: [63, 62, 61]
tags: [audio, drivers, qemu, testing]
description: "How OTW maps DirectSound's play and write cursors onto a software mixer, records from HD Audio's line in, and tests both end to end by feeding QEMU's line in from ALSA's file plugin."
---

OTW is an operating system that boots on bare metal and runs unmodified
Windows programs by reimplementing the Win32 API. Its sound stack so far
was output only: an Intel HD Audio driver in the kernel, a system mixer,
and `waveOut`, `PlaySound` and WASAPI render clients on top. Issue #63
asked for the rest of what Windows programs use: **DirectSound**, the API
of most games from 1996 to the late 2000s, and **recording** (`waveIn`,
WASAPI capture clients, and an HD Audio input stream). This post is about
the two parts that needed some thought: what DirectSound's play and write
cursors mean when there is no hardware buffer behind them, and how to
check that a recording really arrives from a virtual machine's line in.

## DirectSound in one picture

A DirectSound *secondary buffer* is a block of memory the program owns in
all but name. It calls `Lock(offset, bytes)` and gets back one or two
pointers into the buffer (two when the region wraps round the end), writes
samples, and calls `Unlock`. While the buffer plays, two positions move
through it:

- the **play cursor**: what is being heard now;
- the **write cursor**: the first byte it is still safe to write. Between
  the two lies data the sound card has already taken.

A game that streams music keeps writing just behind the play cursor's
previous position and polls `GetCurrentPosition`; one that plays a sound
effect writes the whole buffer once and calls `Play`.

```mermaid
flowchart LR
    subgraph buffer["secondary buffer (program memory, looping)"]
        direction LR
        A["already played<br/>(free to write)"] --> P(["play cursor"])
        P --> M["taken by the mixer<br/>(do not touch)"]
        M --> W(["write cursor"])
        W --> F["not yet read<br/>(free to write)"]
    end
```

Windows mixes in software since Vista, and so does OTW: there is no
hardware buffer. So the cursors have to be *defined* in terms of the mixer.
OTW's choice:

- Each secondary buffer gets its own stream in the system mixer.
- While it plays, the buffer is read into its stream **30 ms ahead**
  (`LEAD_MS`) of what has been heard. The read position is the write
  cursor: everything before it is already in the mixer's queue, which is
  exactly the "do not touch" region DirectSound documents.
- The play cursor is computed from the number of frames the mixer has
  played from the stream since the last `Play` or `SetCurrentPosition`:
  `base + played × block_align`, modulo the buffer's size for a looping
  buffer, clamped at the end for a one-shot one.

```mermaid
sequenceDiagram
    participant G as Game
    participant D as dsound (OTW)
    participant M as Mixer stream
    participant C as Card / clock
    G->>D: Lock(0, 9600) / write / Unlock
    G->>D: Play(DSBPLAY_LOOPING)
    D->>M: write frames [0, 30 ms)  (write cursor = 2880 bytes)
    C->>M: take 100 frames
    G->>D: GetCurrentPosition
    D->>M: played? (100)
    D->>M: top up to 30 ms ahead (write cursor = 3080)
    D-->>G: play 200, write 3080
    Note over D,M: every API call and every wait polls:<br/>feed, fire notifications, stop one-shots at their end
```

The rest follows from that model:

- `Stop` keeps the play cursor where it is and drops what the mixer had
  queued; `Play` rebases on the stream's count and goes on from there.
- `SetCurrentPosition` flushes the queue and moves both cursors.
- A one-shot buffer that has been read to its end and whose stream has
  drained stops by itself, back at position 0, and its
  `DSBPN_OFFSETSTOP` notifications fire.
- Notification positions (`IDirectSoundNotify`) are checked against an
  *absolute* count of bytes played, not the wrapped play cursor, so a
  position is not missed when the cursor wraps between two polls, and a
  looping buffer fires each position once per lap.
- `SetVolume` (hundredths of a decibel) and `SetPan` become the stream's
  left and right gains (`10^(v/2000)`, the far side attenuated by the pan),
  `SetFrequency` the stream's rate: the mixer's resampler already handles
  any rate, so a game's pitch shifts cost nothing extra.
- A program can only change the primary buffer's format with
  `DSSCL_PRIORITY`, and asking to `Lock` the primary buffer is refused, as
  on any Windows since Vista.
- `DuplicateSoundBuffer` shares the memory (it is freed with the last
  buffer using it) and gets a stream, cursors and volume of its own.

## Recording

Recording is the same pipeline the other way round. The kernel's HD Audio
driver now looks for a path from an ADC back to an input pin (preferring a
line in over a microphone, through selectors and mixers, as for the output
path), sends the commands that unmute it and select it, and runs an
*input* stream descriptor on a cyclic buffer. The same polling task that
keeps the output buffer full reads the input stream's link position and
hands what the controller wrote to the system's **recorder**, which
resamples it to each program's rate: `waveIn` buffers are filled in turn
(`WIM_DATA` when one is full), and a WASAPI capture client gets packets of
10 ms through `IAudioCaptureClient::GetBuffer`.

```mermaid
flowchart LR
    LI["line in (pin 5)"] --> ADC["ADC (node 4)"] --> SD["input stream<br/>descriptor 0"] --> R[("cyclic DMA buffer")]
    R -- "LPIB polled every 2 ms" --> REC["recorder"]
    REC --> WI["waveIn buffers"]
    REC --> CAP["WASAPI capture client"]
```

On Linux (the headless runner used by tests), the line in is a WAV file
named by `OTW_AUDIO_IN`, played in a loop at the mixer's clock.

## Checking it end to end

Unit tests pin each behaviour with a fake codec, a fake mixer clock and
guest memory in a hash map. But "a recording arrives from the VM's line
in" needs a line in with something on it. QEMU's `hda-duplex` has one; the
question is what to plug into it on a headless build machine. QEMU's `wav`
audio backend only writes. PulseAudio and PipeWire need a server.

ALSA's **`file` plugin** does both directions with no server at all: its
`infile` is read as the capture data, and its `file` receives what is
played. With a private `ALSA_CONFIG_PATH`:

```
pcm.tonein {
  type file
  slave { pcm { type null } }
  file "/dev/null"
  infile "tone.raw"       # 440 Hz, S16_LE, stereo, 48 kHz
  format "raw"
}
pcm.capout {
  type file
  slave { pcm { type null } }
  file "out.raw"
  format "raw"
}
```

and QEMU started with
`-audiodev alsa,id=snd0,in.dev=tonein,out.dev=capout,in.frequency=48000,...`,
the guest's line in hears a 440 Hz tone and everything the guest plays ends
up in `out.raw`.

The guest side is a 4 KB test program, `AUDIO.EXE`: it records a second
with `waveIn`, measures the pitch of the second half from its zero
crossings, plays the recording back through a DirectSound buffer, waits
for the buffer to stop by itself, and exits with the pitch it heard.

The kernel's serial log of the run on QEMU 10.2 (OTW's x86_64 kernel,
`intel-hda` + `hda-duplex`) shows each step:

```
OTW kernel: HD Audio controller 8086:2668 at 00:04.0: codecs 0x1, capabilities 0x4401
OTW kernel: HD Audio: codec 0: 1af40022, 4 widgets, output paths [[3, 2]]
OTW kernel: HD Audio: recording from [4, 5]
OTW kernel: HD Audio: the input records (48077 frames)
OTW kernel: asked to run C:\OTW\AUDIO.EXE
OTW kernel: C:\OTW\AUDIO.EXE ran 1463 ms, 228 system calls, 1 threads (at 45179 ms)
OTW kernel: AUDIO.EXE exited with 440
```

`capabilities 0x4401` is GCAP: 4 output streams, 4 input streams, so input
stream descriptor 0 is at `0x80` and the first output one at `0x100`. The
path `[4, 5]` is QEMU's ADC (node 4) taking from its line-in pin (node 5).
The program heard 440 Hz. On the other side, measuring `out.raw` in half
seconds finds exactly one stretch of sound, a second long at 61 s, peak
8192 (the level of the tone fed in) and 440 Hz: the recording, played back
through DirectSound, recorded again by the host.

| half second | peak | rising zero crossings × 2 |
|---|---|---|
| 60.5 s | 8192 | 336 Hz (the sound starts within this half second) |
| 61.0 s | 8192 | 440 Hz |
| 61.5 s | 8192 | 106 Hz (it ends within this one) |

The same program runs in the unit-test suite under the headless runner
(`tests/audio_vm.rs`), with a WAV file for the line in and
`OTW_AUDIO_WAV` recording the mixer: it exits with 440 there too, and the
recorded output is one second at 440 Hz.

One thing the end-to-end runs turned up that unit tests had hidden:
`IAudioClient::Initialize` takes two `REFERENCE_TIME`s. 32-bit code passes
each in two stack slots, so the format pointer is the eighth slot; x64 code
passes one register or slot per argument, so it is the sixth. The tests
called the 64-bit path with the 32-bit layout, and the code read the
format from the eighth slot on both. A 64-bit program like Firefox would
have had its stream initialised from whatever lay on its stack. The tests
now build each bitness's own layout and put junk after the sixth argument
on x64.

> **Correction (2026-12-07, #61):** this was wrong. OTW's x64 call layer
> splits by-value 64-bit arguments into two 32-bit halves before the
> subsystem sees them (`split_args` in `src/win32/x64.rs`), so the format
> is in the eighth slot for both bitnesses. Reading the sixth on x64 gave
> Firefox's stream a NULL format and `E_POINTER`; see
> [A silent audio element in Firefox](2026-12-07-firefox-audio-an-empty-device-id.md).

## What it teaches

- On a software mixer, DirectSound's cursors are a *contract*, not
  hardware state: "the write cursor is how far the mixer has read" gives
  programs exactly the guarantee the documentation promises, and makes
  latency a single constant.
- Count positions absolutely and derive the wrapped cursor from the count:
  wrapping first is how notifications get lost.
- A loopback through a real virtual sound card needs no audio server:
  ALSA's `file` plugin is a line in and a recorder in eight lines of
  configuration.
