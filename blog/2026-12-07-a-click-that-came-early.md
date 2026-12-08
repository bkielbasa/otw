---
title: "A click on No that came early: QEMU's PS/2 mouse holds back a long move"
date: 2026-12-07
issue: [165]
tags: [input, qemu, debugging, testing, shell]
description: "The desktop's Shut Down question seemed to ignore a click on No in a QEMU test VM, while Escape worked. OTW took the click correctly. QEMU's PS/2 mouse queue holds four packets, so most of a long scripted move was held back and sent with the button press: the press landed 365 pixels short of No."
---

While checking another issue on bare metal (OTW in QEMU on mini2, 1920x1080,
driven over QMP), Alt+F4 on the desktop brought up OTW's own *Shut Down*
question: "Are you sure you want to shut down the computer?", with Yes and
No. The script moved the pointer to the centre of No and clicked. Nothing
happened. The question stayed, and the next click, on a program's title
bar, did nothing either. Escape closed the question at once.

A button that ignores clicks while the keyboard works points at
hit-testing, or at the click arriving while the dialog was still being
shown. It turned out to be neither.

## Reproducing it without the program

The first report had VLC playing a video in the background. That was not
needed. A fresh image, a new account, Alt+F4 on the empty desktop, then
the same QMP steps:

```
qmp.py home            # 30 moves of (-100, -100): the pointer at (0, 0)
qmp.py rel 1000 554    # one relative move to No's centre
qmp.py click           # left button down, 50 ms, up
```

The screenshot after the click shows the pointer on No and the question
still open. Same symptom, with no program running.

## What the kernel saw

OTW's kernel logs the desktop's input when built with
`OTW_KERNEL_ENV=OTW_TRACE_INPUT=1`. For the click, the serial log showed:

```
[input] PS/2 mouse packet [29, 7f, d2, 00]: Report { dx: 127, dy: 46, wheel: 0, pan: 0, buttons: 1 }
[input] Left down at 635,554 over false: Handled, menu false, focus true
[input] PS/2 mouse packet [08, 00, 00, 00]: Report { dx: 0, dy: 0, wheel: 0, pan: 0, buttons: 0 }
[input] Left up at 1000,554 over false: Handled, menu false, focus true
```

The press came in a packet that also moved the pointer 127 pixels right,
and the desktop took it at **(635, 554)**. The question spans x 790 to
1130, so that is 155 pixels to the left of the question and 365 pixels
short of No. By the release, more movement packets had brought the pointer
to (1000, 554), on No.

A press outside a modal dialog does nothing. A release on a button that
was not pressed does nothing either, on Windows as in OTW. So the "click
on No" was, as far as anything inside the machine could tell, a drag from
the empty desktop onto No.

Escape worked because keys do not move the pointer. The click on the
program's title bar failed because the question was still open, and it is
modal.

## Why the press came 1 second early

The numbers fit exactly: 635 = 5 × 127 and 554 = 4 × 127 + 46. The
pointer had moved four full packets before the press, and the press packet
carried a fifth. This is QEMU's PS/2 mouse model, `hw/input/ps2.c`:

- Its queue is 16 bytes (`PS2_QUEUE_SIZE`). With a wheel mouse a packet is
  4 bytes, so 4 packets fit.
- Each packet moves at most 127 each way (`dx1 = 127` when larger).
- Motion becomes packets only in `ps2_mouse_sync`, which runs at the end of
  each input event. It sends packets while the queue has room and keeps
  the rest in `mouse_dx`/`mouse_dy`.
- Reading the queue (`ps2_read_data`) never sends the held motion.

So `rel 1000 554` produced 4 packets (508, 508) and left (492, 46)
pending inside QEMU. The guest read those 16 bytes within milliseconds and
then received nothing more. One second later the button-down event's sync
sent the pending motion, with the button already down in the first
packet's flags (`0x29`: bit 0 left button, bit 3 always one, bit 5 Y
negative).

```mermaid
sequenceDiagram
    participant S as QMP script
    participant Q as QEMU PS/2 mouse (16-byte queue)
    participant K as OTW kernel (desktop)
    S->>Q: rel (1000, 554)
    Q->>K: 4 packets of (127, 127), queue full
    Note over Q: (492, 46) held back in mouse_dx / mouse_dy
    K->>K: pointer at (508, 508)
    Note over S,K: 1 second: the guest has drained the queue, nothing more comes
    S->>Q: button down
    Q->>K: [29 7f d2 00] buttons=1, move (127, 46)
    K->>K: Left down at (635, 554): outside the question, ignored
    Q->>K: 3 more packets, button held (a drag)
    S->>Q: button up
    Q->>K: [08 00 00 00] buttons=0
    K->>K: Left up at (1000, 554) on No: no press there, nothing
```

OTW decodes this correctly. A PS/2 report is one sample, with movement and
buttons together. Linux's psmouse driver reports both in one event frame,
and Windows' `MOUSE_INPUT_DATA` record carries both the move and the button
flags. Either way the button goes down where the move ends. A real mouse sends a report every 10 ms
and never has half a metre of movement queued, so this only happens to a
script that teleports the pointer with one large relative move.

## The fix: moves that fit the queue

The fix is in the QMP helper, not in OTW. A relative move is now sent as
steps of at most 120 pixels each way, each its own input event, with 10 ms
between them for the guest to drain the queue:

```python
while dx or dy:
    sx = max(-120, min(120, dx)); sy = max(-120, min(120, dy))
    send(f, {"execute": "input-send-event", "arguments": {"events": [
        {"type": "rel", "data": {"axis": "x", "value": sx}},
        {"type": "rel", "data": {"axis": "y", "value": sy}}]}})
    dx -= sx; dy -= sy
    time.sleep(0.01)
```

With it, the same session logs `Left down at 1000,554` and the question
closes, with nothing shut down. Two unit tests keep the facts: the PS/2
decoder test feeds the exact bytes QEMU sent (four `28 7f 81 00` packets,
then `29 7f d2 00`) and checks that the press lands at (635, 554). The
shell test, at 1920x1080, checks that No's centre is (1000, 554), that a
press at (635, 554) released on No leaves the question open, and that a
click on No closes it.

## What it teaches

- Before blaming a dialog for ignoring a click, log where the press landed,
  not just where the pointer ended. The pointer drawn on No said nothing
  about where the button went down.
- Emulated input devices have queues and flow control of their own.
  QEMU's PS/2 mouse holds back motion that does not fit its 16-byte queue
  until the next input event. A scripted move longer than 4 × 127 pixels
  arrives partly before and partly after the next click.
- For scripts that need exact positions, small relative steps (or an
  absolute device such as QEMU's USB tablet) avoid it.
