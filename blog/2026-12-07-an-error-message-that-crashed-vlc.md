---
title: "An error message that crashed VLC: msvcrt's data exports, and a WASAPI argument split twice"
date: 2026-12-07
issue: [158]
tags: [msvcrt, pe-loader, audio, debugging, testing]
description: "VLC died with 0xC0000005 when it was given a broken MP4, while it was writing the error message. msvcrt exports _sys_errlist as data, not code, and OTW pointed the import at a stub. Once VLC could open the file, its sound failed too: a 64-bit call had its arguments split once by the x64 layer and read a second way by WASAPI, two fixes for one difference."
---

A user opened a 2 KB `example.mp4` from OTW's Explorer. VLC 3.0.24 (64-bit)
started and exited at once:

```
vlc.exe exited with code 3221225477.
```

That is 0xC0000005, an access violation. A second VLC window sat behind
OTW's message box. It turned out to be VLC's own question, *"Ooops: VLC
media player just crashed. Would you like to send a bug report?"*, which
VLC asks on the next start when it finds a crash dump in
`%APPDATA%\vlc\crashdump`. So the user had seen VLC crash at least once
before.

## Reproducing it without the user's file

We don't have the user's file, so the test makes two of its own: a 2-second
160x120 H.264 + AAC clip from ffmpeg's test sources (12 KB, now
`tests/media/clip.mp4`), and the same clip cut off after 2048 bytes. The
headless runner (`otw-vm --run`) started VLC with each one:

| file | result |
|---|---|
| `clip.mp4` | plays, no crash, but no sound: `wasapi generic error: cannot initialize audio client (error 0x80004003)` on every audio stream |
| `short.mp4` | `[mov,mp4,...] error reading header`, then `[eh] access violation reading 0x27a2277d4 at 0x100ed487` |

So the cut-off file crashed VLC the same way as the user's file.

## Where it faults

For a 64-bit process, the runner's log only gave the faulting address.
OTW now also names the module and offset, and with `OTW_TRACE_FAULTS` it
dumps the registers and the stack too:

```
[eh] unhandled exception 0xc0000005 at 0x100ed487 (libvlccore.dll+0xad487)
[eh] registers: rax 0x7000058c rcx 0x41444e49 rdx 0x0 rbx 0x41444e49 ...
[eh] stack: ... libavcodec_plugin.dll+0x1872b ...
```

`rbx` holds `0x41444e49`, the bytes `INDA`. That is FFmpeg's
`AVERROR_INVALIDDATA` (`-MKTAG('I','N','D','A')`) turned back into a
positive number. The code at that address is `vlc_strerror_c`. FFmpeg
failed to read the header, VLC wanted the message for that error, and
the crash happened while VLC was looking the message up:

```
vlc_strerror_c:
  movslq %ecx,%rbx            ; errnum = 0x41444e49
  call   *__sys_nerr          ; MinGW: returns &_sys_nerr (an import)
  cmp    %ebx,(%rax)          ; errnum < _sys_nerr ?
  ja     use_table
  ...                         ; otherwise VLC's own table: "Unknown error"
use_table:
  call   *__sys_errlist       ; returns &_sys_errlist (an import)
  mov    (%rax,%rbx,8),%rax   ; _sys_errlist[errnum]   <- faults
```

`rax` is `0x7000058c`. That isn't data at all: it's an OTW stub, the code
a program gets for an import OTW doesn't implement. msvcrt exports
`_sys_nerr` and `_sys_errlist` as **variables**: an `int` and a
`char *[]`. A program reads through the import slot as data. OTW didn't
export either one, so both slots pointed at stub code. VLC read the
stub's machine code as the error count, a number bigger than
0x41444e49, and took the table path. Then it indexed past the end of
that "table" by 0x41444e49 × 8 bytes.

```mermaid
sequenceDiagram
    participant FF as libavcodec (FFmpeg)
    participant VLC as libvlccore vlc_strerror_c
    participant Slot as import slots (libvlccore)
    FF->>VLC: AVERROR_INVALIDDATA, as 0x41444e49
    VLC->>Slot: read _sys_nerr
    Note over Slot: before: points at stub code<br/>reads as a count larger than 0x41444e49
    Slot-->>VLC: huge count
    VLC->>Slot: _sys_errlist[0x41444e49]
    Note over Slot: before: stub code + 0x20_D113_B248<br/>access violation
    Note over Slot: after: _sys_nerr = 43,<br/>so VLC uses its own "Unknown error"
```

## The fix: data exports for every module

OTW already had a way to place msvcrt's variables (`_acmdln`, `__argc`,
`_environ`...): the loader writes them next to the command line and
points the import slot at them. Two gaps let VLC through:

1. **Only the executable's slots were filled.** `libvlccore.dll` is a
   DLL that `libvlc.dll` imports, and its slots kept their stubs. The
   loader now fills a slot in whichever module holds it: the
   executable, a DLL loaded with it, or a DLL loaded later with
   `LoadLibrary` (`src/win32/module.rs` now asks msvcrt for a variable
   before it hands out a stub).
2. **`_sys_nerr` and `_sys_errlist` were missing.** `_sys_nerr` is 43,
   and `_sys_errlist` is the C library's 43 messages, from "No error" to
   "Illegal byte sequence". Both work for 32-bit and 64-bit programs.

There's a trap in the second one. `_acmdln` is a `char *`, so its import
slot points at a pointer to the text. `_sys_errlist` is declared
`char *_sys_errlist[]`: the export is the array itself. The first try
gave it one pointer too many. VLC then printed `cannot open config file
(...vlcrc): 0AP` (an address read as text) where Windows prints "No such
file or directory". The unit tests now check the array from both a
32-bit and a 64-bit program, and from a DLL's slot.

With the fix, the cut-off file gives VLC's own error and no crash:

```
[mov,mp4,m4a,3gp,3g2,mj2 @ ...] error reading header
avcodec demux error: Could not open C:\Users\admin\short.mp4: Unknown error
```

## The sound: one 64-bit call, two ways to read its arguments

The good clip played, but every audio stream failed with E_POINTER from
`IAudioClient::Initialize`. With `OTW_TRACE_AUDIO`:

```
WASAPI_Client_Initialize[c06160, 0, 0, 1312d00, 0, 0, 0, 454ef530, 40109ac0] = 0x80004003
```

The format pointer `0x454ef530` is the eighth value, after
`1312d00, 0, 0, 0`. That's the 32-bit layout: each `REFERENCE_TIME` takes
two 4-byte stack slots. But VLC is 64-bit, and on x64 each argument takes
one register or stack slot. A stack dump at the call confirmed what VLC
passed:

```
rsp+0x28: 0            period
rsp+0x30: 0x454ef530   format
rsp+0x38: 0x40109ac0   session GUID
```

Two parts of OTW had each corrected for the same difference:

- the x64 call layer cuts named 64-bit arguments into halves, so that
  functions written for 32-bit callers get the 32-bit layout. Its list
  had `WASAPI_Client_Initialize => [3, 4]`, the two `REFERENCE_TIME`s;
- a later fix in WASAPI itself (#61) read a 64-bit caller's format as the
  sixth argument, one slot each.

Each was right alone. Together, the sixth argument was the period's high
half, 0, so the format pointer looked null and the call returned
E_POINTER. This hit every 64-bit program that uses WASAPI. WASAPI's own
unit tests passed because they call it directly, without the x64 layer.

Only one of the two corrections could stay. The Firefox audio work (#145,
#61) found the same E_POINTER at the same time and settled it the other
way: the x64 layer keeps splitting the `REFERENCE_TIME`s, and WASAPI reads
the format from the same slot for every caller. Both fixes reached the
same place, so OTW keeps that one. What #158 adds is a test that goes
through the x64 layer the way a real 64-bit call does, which is the test
that was missing when the two corrections met.

```mermaid
flowchart LR
    A["VLC (x64): this, mode, flags, duration, period, format, session"] --> B["x64 layer: split [3, 4]"]
    B --> C["this, mode, flags, dur.lo, dur.hi, per.lo, per.hi, format, session"]
    C -- before --> D["WASAPI (x64): format = arg 5 = per.hi = 0 → E_POINTER"]
    C -- after --> F["WASAPI (any caller): format = arg 7 ✓"]
```

## What VLC tries before the picture shows

With `-vv` the log shows how VLC gets a picture on OTW. FFmpeg offers
hardware formats first: `d3d11va_vld` (OTW's software Direct3D 11 has
no video decoder, so `no hw decoder modules matched`), then `dxva2_vld`
(no Direct3D 9). Then it falls back to `yuv420p`. Of the video outputs,
Direct3D 11 needs `D3DCompile`, and DirectDraw needs `ddraw.dll`. When
this was tracked down, OpenGL also failed (`glCreateShader symbol not
found`: OTW's GL was 1.1), so VLC used `wingdi`, with swscale converting
I420 to RV24 for it. That's how the clip showed in the headless runner,
and on bare metal in a mini2 VM where VLC was installed with its own
installer and the clip was double-clicked in Explorer. OpenGL 2.1 then
landed on master (#65). Now VLC's `glwin32` output finds its shaders and
VLC picks it first. A second bare-metal run confirmed that the test pattern
plays through `glwin32` there too. It started slowly, though: the first
picture came after 42.7 s, against 1.6 s headless. While VLC looks for a
DXA9 → I420 converter, it writes several hundred error lines, and on bare
metal each byte of a program's stderr becomes its own line in the serial
log (#159).

## Tests

- Unit tests (no VLC): a DLL's data-import slots point at the variables,
  with `_sys_errlist` as the array itself (`kernel/image.rs`);
  `_sys_nerr`/`_sys_errlist` from 32-bit and 64-bit programs
  (`msvcrt.rs`); a 64-bit `Initialize` through the x64 layer
  (`wasapi.rs`); `_swab` (VLC's ES demuxer imports it), `SHDeleteKeyW`
  and `UnRegisterTypeLib` (VLC's ActiveX plugin calls them while it
  registers).
- A real-program test, `tests/vlc_play.rs` (`#[ignore]`): it installs
  VLC, plays the clip (first picture, a video output, to the end, sound through
  WASAPI with no Initialize error), then opens the cut-off file and
  expects VLC's "Could not open" and no crash.

## What it teaches

- **An import can be data.** A stub is fine for a missing function, since
  the program calls it and gets an error code back. For a missing
  variable it's poison: the program reads machine code as data and
  goes on with nonsense. msvcrt's variables need real data, in every
  module that imports them, not only in the executable.
- **An error path can crash.** Here the crash wasn't in parsing the
  broken file. It came after parsing failed, in the code that turns the
  error into text.
- **Two fixes for the same difference cancel out.** When one layer
  translates a calling convention, the code behind it must not
  translate it again. A test of the code alone can't see that; a test
  through the real call path can.
