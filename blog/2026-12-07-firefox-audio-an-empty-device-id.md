---
title: "A silent audio element in Firefox: AudioIPC was fine, the device ID was an empty string"
date: 2026-12-07
issue: [145, 61]
tags: [audio, firefox, kernel32, unicode, debugging, testing]
description: "A sandboxed Firefox tab played no sound on OTW. The suspect was AudioIPC, its cross-process pipes and completion ports; the traces cleared it and found MultiByteToWideChar turning a null device ID into \"\", an IAudioClient::Initialize 'fix' that read the format from the wrong slot, and a GetBuffer of zero frames that had to be released."
---

OTW is an operating system that boots on bare metal and runs unmodified
Windows programs by reimplementing the Win32 API. Firefox runs on it, and
since #6 OTW has sound: an Intel HD Audio driver, a system mixer, and
WASAPI on top. Issue #61 asked for the obvious test of all that: a web
page's `<audio>` element, heard through the virtual sound card.

It stayed silent. This is how the blame moved from the most complicated
component in the path to three small ones.

## The symptom

The test page is `file:///C:/audio/page.html` on drive C: of a QEMU VM
(`intel-hda` and `hda-duplex`, with QEMU's output going through ALSA's
`file` plugin into a raw file we can analyse):

```html
<audio src="tone.wav" autoplay loop controls></audio>
```

`tone.wav` is three seconds of 880 Hz at a quarter of full scale (peak
8192). Firefox loads the page, decodes the WAV's header, shows the control
playing, and the captured output is silence. Its own log said why, in the
content process:

```
[Child 5160: MediaDecoderStateMachine #1]: I/cubeb media.cubeb.sandbox: true
[Child 5160: MediaDecoderStateMachine #1]: I/cubeb CubebStreamInit output stream rate 48000
[Child 5160: Unnamed thread 68330400]: I/audioipc2_client::context Audio thread promoted to real-time.
[Child 5160, MediaDecoderStateMachine #1] WARNING: 4829a3a0 OpenCubeb() failed to init cubeb
```

## Why AudioIPC was the suspect

A Firefox tab is a sandboxed process. It may not open the sound device, so
it does not: its audio library, cubeb, is a client of *AudioIPC*
(Mozilla's `audioipc2`, in Rust), whose server runs in the parent process
and owns the real WASAPI streams. On Windows the two talk like this:

```mermaid
sequenceDiagram
    participant C as Content process (sandboxed)
    participant P as Parent: AudioIPC server
    participant W as WASAPI (OTW)
    P->>P: CreateNamedPipeW(\\.\pipe\LOCAL\cubeb-pipe-PID-N,<br/>FIRST_PIPE_INSTANCE | OVERLAPPED)
    P->>P: CreateFileW(same name): the client end
    P->>C: DuplicateHandle(client end) via Gecko IPC
    Note over C,P: both ends: CreateIoCompletionPort,<br/>overlapped ReadFile/WriteFile,<br/>GetQueuedCompletionStatusEx (mio)
    C->>P: ClientConnect(pid), ContextGetBackendId
    C->>P: StreamCreate(params)
    P->>P: CreateFileMappingA (shared buffer), new pipe pair
    P->>C: OpenProcess + DuplicateHandle(shm, pipe end)
    C->>C: MapViewOfFile
    C->>P: StreamInit(token)
    P->>W: IMMDeviceEnumerator, IAudioClient::Initialize, Start
    loop every period
        W-->>P: event: GetBuffer
        P->>C: data callback request (pipe)
        C-->>P: frames (shared memory)
        P->>W: ReleaseBuffer
    end
```

Everything above the loop is cross-process machinery an OS has to get
exactly right: named pipes with overlapped I/O, completion ports fed by a
write in *another* process, handles duplicated into a process the caller
only knows by ID, sections mapped in both. The log line before the failure
was the client's callback thread starting, so the client context was up,
and the stream creation failed after that. Every one of those calls was a
plausible culprit.

## Tracing the whole path

OTW has a trace for exactly that layer (`OTW_TRACE_IPC`: pipes, ports,
sections, handle duplication). On bare metal, the kernel's settings come
from what it was built with, so the image was built with
`OTW_KERNEL_ENV=OTW_TRACE_IPC=1,OTW_TRACE_AUDIO=1`. The stream's creation,
parent is process 4100 and the tab 5192:

```
[Child 5192]: I/cubeb CubebStreamInit output stream rate 48000
[ipc 4100] CreateFileMapping 0x60000 None = 0xa00cc8
[ipc 4100] MapViewOfFile 0xa00cc8 at 0x230c0000 (0x60000 bytes)
[ipc 4100] CreateNamedPipe \\.\pipe\local\cubeb-pipe-4100-5 = 0xa00cd0
[ipc 4100] open pipe \\.\pipe\local\cubeb-pipe-4100-5 = 0xa00cd4
[ipc 4100] DuplicateHandle 0xa00ccc of 4100 into 5192 = Some(a00cd8)
[ipc 5192] Read { buffer: 1748217856, len: 4096 } on 0xa00cc4 done: 0x0, 24 bytes
[ipc 5192] MapViewOfFile 0xa00cd8 at 0x20210000 (0x60000 bytes)
[ipc 4100] Read { buffer: 2455957504, len: 4096 } on 0xa00c34 done: 0x0, 14 bytes
[audio] WASAPI_Enumerator_GetDevice[82c490, 96de3bf0, 99919a90] = 0x80070490
[ipc 4100] CloseHandle 0xa00cd4
[ipc 4100] Read { ... } on 0xa00cd0 done: 0xc000014b, 0 bytes
[Child 5192] WARNING: 4829a3a0 OpenCubeb() failed to init cubeb
```

AudioIPC was working. The RPCs went back and forth (the `Read ... done`
lines are overlapped reads finished in the other process's completion
port), the shared buffer was made, duplicated into the tab and mapped
there, the stream's pipe pair was made. Then the *server*, initialising
its WASAPI stream for `StreamInit` (the 14-byte message), asked
`IMMDeviceEnumerator::GetDevice` for a device and got `E_NOTFOUND`
(0x80070490). It tore the stream down; the broken pipe (0xc000014b) is the
server closing its end.

## Bug 1: a device ID nobody gave

The page asked for no particular device, so cubeb should have opened the
default one with `GetDefaultAudioEndpoint`. A trace of the ID `GetDevice`
was asked for showed:

```
[audio] GetDevice ""
```

An empty string, and `GetId` was never called, so no ID had been read
from a device either. In cubeb's WASAPI backend, `wasapi_stream_init`
converts whatever device it was given:

```cpp
stm->output_device_id =
    utf8_to_wstr(reinterpret_cast<char const *>(output_device));
```

with

```cpp
static std::unique_ptr<wchar_t const[]>
utf8_to_wstr(char const * str)
{
  int size = ::MultiByteToWideChar(CP_UTF8, 0, str, -1, nullptr, 0);
  if (size <= 0) {
    return nullptr;
  }
  ...
```

For the default device `output_device` is NULL. On Windows,
`MultiByteToWideChar` with a NULL source fails: 0, `ERROR_INVALID_PARAMETER`,
and cubeb gets "no device". OTW read the NULL source as an empty string,
counted its terminator and returned **1**. cubeb then allocated a
one-character wide string, `L""`, and later asked for the device named
`""`:

```mermaid
flowchart LR
    A["output_device = NULL<br/>(default device)"] --> B["MultiByteToWideChar(CP_UTF8, 0,<br/>NULL, -1, NULL, 0)"]
    B -->|Windows: 0| C["output_device_id = nullptr"] --> D["GetDefaultAudioEndpoint"] --> E["Initialize, Start: sound"]
    B -->|OTW before: 1| F["output_device_id = L&quot;&quot;"] --> G["GetDevice(L&quot;&quot;)"] --> H["E_NOTFOUND:<br/>stream fails, silence"]
```

The fix: both `MultiByteToWideChar` and `WideCharToMultiByte` fail with
`ERROR_INVALID_PARAMETER` for a NULL source or a length of 0, as Windows
does. A unit test pins it, with the reason in its comment.

## Bug 2: a fix that broke it

With that fixed, the next run got further, to the server's
`IAudioClient::Initialize`, and failed there with `E_POINTER`:

```
[audio] WASAPI_Client_Initialize[82c4b0, 0, 40000, f4240, 0, 0, 0, 7cd9230, 0] = 0x80004003
```

`Initialize(ShareMode, StreamFlags, hnsBufferDuration, hnsPeriodicity,
pFormat, AudioSessionGuid)` has two `REFERENCE_TIME`s, 64-bit values. A
day earlier (#61's first round) its code had been changed to read the
format from the sixth argument for 64-bit callers, reasoning that x64
passes one register or stack slot per argument, so only 32-bit code splits
the `REFERENCE_TIME`s into two slots. The trace says otherwise: the
arguments arrive as nine 32-bit values, `f4240, 0` (100 ms, then its high
half), `0, 0` (the period), `7cd9230` (the format) in the eighth place.

The reason is OTW's own call layer: 64-bit calls reach the subsystem
through `x64::call`, which narrows every argument to 32 bits and, for the
few functions that take 64-bit values *by value*, splits those into two
halves so the subsystem has one signature for both bitnesses
(`split_args`: `SetFilePointerEx`, `PtInRect`'s `POINT`, and
`"WASAPI_Client_Initialize" => &[3, 4]`). The "fix" read the sixth of
those, the period's high half: a NULL format.

The unit tests had been changed with it, calling `dispatch` directly with
an x64 layout that no real caller ever produces. The new test goes through
`x64::call` with the six 64-bit arguments a 64-bit program passes, which
is the path Firefox takes.

## Sound, then not quite

With both fixed, the parent activates its `IAudioClient`, initialises it
event-driven (`AUDCLNT_STREAMFLAGS_EVENTCALLBACK`, a 100 ms buffer),
sets the event, and runs cubeb's render loop:
`GetCurrentPadding`, `GetBuffer`, the data callback through AudioIPC,
`ReleaseBuffer`. The captured file had the tone, peak 8192, but a
per-10-seconds count of non-zero samples said 9 to 34 % of the time, and
the tab's log was full of

```
[Child 5200: AudioIPC Client Callback]: W/AudioStream 0x4829a3a0 lost 735 frames
```

Gecko's `AudioStream` had underrun: its data callback found fewer decoded
frames than asked for and wrote silence. Before chasing a scheduling
problem, the same run without the IPC trace:

| run | kernel traces | non-zero samples | pitch |
|---|---|---|---|
| traced | `OTW_TRACE_IPC`, `OTW_TRACE_AUDIO` | 9-34 % | 50-600 Hz "measured" |
| `OTW_TRACE_AUDIO` only | one line per WASAPI call | 99.7 % for 166 s | 880 Hz |

The IPC trace writes a line for every overlapped read finished, in every
process, to the serial port; the audio callback's round trip crosses
several of those per period. The trace that showed what was wrong was
also making the result wrong. With it off the tone is continuous and at
its pitch.

## Bug 3: a buffer of nothing that had to be given back

Quiet runs then split in two. Some played the loop for the whole two
minutes the script waited; others stopped after 17, 21, 55 or 63 seconds,
with the control still showing "playing" and nothing in Firefox's log:
no `StateCallback` with an error, no "Drained", no underrun. A stall
detector (report the threads' waits when a running stream has not asked
for a buffer in 1.5 s) never fired. A one-line report on
`IAudioClient::Stop` did:

```
[Child 5216]: D/AudioStream 0x4829a3a0 started, state STARTED
[audio] process 0x1004: a client stopped
```

The parent, process 0x1004, had stopped its own client, and no one had
asked it to. In cubeb's WASAPI backend that happens in one place: when
the render loop ends, it stops its clients. It ends with an error state
callback only if a *wait* failed; a refill that returns `false` ends it
silently. The refill for an output stream is:

```cpp
hr = stm->output_client->GetCurrentPadding(&padding_out);
frame_count = stm->output_buffer_frame_count - padding_out;
hr = stm->render_client->GetBuffer(frame_count, &output_buffer);
if (FAILED(hr)) { LOG("cannot get render buffer"); return false; }
...
if (stm->draining || output_frames == 0) {
  return true;              // no ReleaseBuffer
}
```

When the event arrives while the buffer is still full, `frame_count` is 0:
cubeb asks for a buffer of no frames and returns without releasing it.
Windows allows that: `GetBuffer` with `NumFramesRequested` 0 succeeds,
doesn't touch `*ppData` and holds no buffer. OTW recorded a pending buffer
of 0 frames, so the next `GetBuffer` failed with `AUDCLNT_E_OUT_OF_ORDER`,
and the render loop ended:

```mermaid
sequenceDiagram
    participant R as cubeb render thread (parent)
    participant O as OTW WASAPI
    R->>O: GetCurrentPadding = 4800 (full)
    R->>O: GetBuffer(0)
    O-->>R: S_OK, pending = 0 frames (before)
    Note over R: output_frames == 0: return true, no ReleaseBuffer
    R->>O: GetBuffer(480) next period
    O-->>R: AUDCLNT_E_OUT_OF_ORDER (before)
    Note over R: refill false: loop ends, Stop(), no state callback
    Note over O: after: GetBuffer(0) = S_OK and holds nothing
```

Whether the event ever comes with a full buffer depends on timing: OTW
sets the event once per mixer period from its wait loops, and only when
the render thread was late in one period and early in the next does it
find nothing to fill. That is why some runs played on and the others
stopped at a different time each run. Now
`GetBuffer(0)` succeeds and holds nothing, as on Windows, and a unit test
calls it with a full buffer and then carries on without a `ReleaseBuffer`.
The next run, left playing for seven minutes, has the tone in every
ten-second window from the page's first second to the end: 99.7 %
non-zero samples (the rest are the loop's zero crossings), peak 8192,
880 Hz.

## What it teaches

- **Follow the evidence past the suspect.** The issue was filed against
  AudioIPC because the failure followed its startup, and AudioIPC is where
  an OS emulating Windows is most likely to be subtly wrong. The trace of
  the full path cleared it in one run, and the culprit was the most boring
  function in the path.
- **Error returns are part of the API.** `MultiByteToWideChar(NULL)`
  returning 0 is not an edge case nobody relies on: cubeb relies on it to
  mean "default device". Being more forgiving than Windows changed a
  program's control flow.
- **Test through the path the program takes.** A test that calls an
  inner function with the argument layout you *think* the outer layer
  produces checks your belief, not the system. The x64 test now goes in
  where a 64-bit program's call does.
- **Traces perturb timing.** In a pipeline with a real-time deadline (a
  100 ms buffer refilled through two processes), a synchronous log line
  per I/O completion is enough to cause the underruns you are looking at.
- **When a stream stops for no reason, ask who stopped it.** A day of
  suspecting lost wake-ups ended with a single line printed in
  `IAudioClient::Stop`: the program had stopped itself, and from there
  its source said why.
