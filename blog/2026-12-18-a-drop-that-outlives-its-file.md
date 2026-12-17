---
title: "A drop that outlives its file: why IDropTarget::Drop has to finish before it returns"
date: 2026-12-18
issue: [662, 664, 665]
tags: [firefox, shell, concurrency, debugging]
description: "Firefox hands a dragged picture to Explorer as a file it writes to a temp folder for the length of the drag. A drop target that queues the drop and handles it a moment later finds the file gone. The drop has to be done, or the data copied, before Drop returns; and what else a target has to answer while the pointer rests."
---

Drag a picture out of Firefox onto the Windows desktop and a PNG file
appears there. Behind that is an OLE drag: Firefox calls `DoDragDrop`
with an `IDataObject`, and Explorer's drop target picks what it wants out
of it. In OTW, the desktop is not a Windows process with its own message
loop. It is the shell, which runs beside the programs and reads their
drags from a queue. The first time a picture was dragged from Firefox onto
OTW's desktop, everything looked right until the drop: the drag cursor
showed, `DoDragDrop` returned `DRAGDROP_S_DROP` with `DROPEFFECT_MOVE`,
and no file appeared.

The lesson applies to any drop target, not only to a desktop shell: **the
data in a drag is only good until `Drop` returns.**

## What Firefox offers

A trace of the formats Firefox 146 offered for its logo (`about:logo`),
taken in a VM, explains it:

| Format | Size | What it is |
|---|---|---|
| `text/x-moz-url` | | the picture's URL |
| `FileGroupDescriptorW` | 596 bytes | one file not on a disk, `Untitled.png` |
| `UniformResourceLocatorW` | | the URL again |
| `HTML Format` | | an `<img>` fragment |
| `CF_UNICODETEXT`, `CF_TEXT` | | the URL as text |
| `PNG` | 23531 bytes | the picture |
| `CF_DIBV5`, `CF_DIB` | | the picture as a bitmap |
| `CF_HDROP` | 116 bytes | `C:\Users\…\AppData\Local\Temp\Untitled.png` |
| `Preferred DropEffect` | 4 bytes | `DROPEFFECT_MOVE` |

Firefox gives the same picture three ways: as bytes (`PNG`, `CF_DIB`), as
a virtual file (`FileGroupDescriptorW`, whose contents come from
`FileContents` one file at a time), and as a real file in the temp folder
(`CF_HDROP`), which it asks the target to *move* rather than copy. Explorer
takes the `CF_HDROP` first, and so did OTW's shell. The file is Firefox's:
it is written for the drag and is not meant to outlive it. When the shell
looked for it, it was already gone. Nothing was left in the temp folder
either.

## A drop that came too late

Windows has exactly two ways for a target to finish. Either it is done
when `IDropTarget::Drop` returns, or, if the data object implements
`IDataObjectAsyncCapability` (Firefox's does), it may finish later and
then call `EndOperation`. Both tell the source when it may clean up. OTW's
shell did neither: it queued the drop and returned.

```mermaid
sequenceDiagram
    participant FF as Firefox (DoDragDrop)
    participant OLE as OLE drag loop
    participant Q as Drop queue
    participant SH as Shell / desktop
    FF->>OLE: DoDragDrop(data, MOVE|COPY)
    OLE->>OLE: button up over the desktop
    OLE->>Q: push drop (formats copied, CF_HDROP = temp path)
    OLE-->>FF: DRAGDROP_S_DROP, effect MOVE
    FF->>FF: drag over: temp file removed
    Note over SH: next desktop frame
    SH->>Q: take drop
    SH->>SH: move temp\Untitled.png → Desktop
    Note right of SH: the file is gone: nothing saved
```

The formats had been copied out of the data object, so the drop *looked*
complete. A path is not the file, though. Anything a data object names
by reference has the same problem: a path in `CF_HDROP`, an `IStream` in a
`STGMEDIUM`, a `FileContents` stream, the source's own temp folder. These
are only valid while the source is still inside `DoDragDrop`.

## The fix: answer before the source moves on

There were two ways out: copy every byte at the drop, or make the source
wait. Copying is not always possible, since a `CF_HDROP` can name
gigabytes or a whole folder tree. So the drag loop now does what a
synchronous `Drop` does. After queuing the drop it waits until the shell
says it is done, and keeps serving cross-process messages in the meantime
so nothing else stalls:

```mermaid
sequenceDiagram
    participant FF as Firefox (DoDragDrop)
    participant OLE as OLE drag loop
    participant SH as Shell / desktop
    FF->>OLE: DoDragDrop
    OLE->>SH: drop #4 (formats; FileContents read now if needed)
    loop until done (60 s at most)
        OLE->>OLE: pump sent messages
    end
    SH->>SH: move temp\Untitled.png → Desktop
    SH-->>OLE: drop #4 done
    OLE-->>FF: DRAGDROP_S_DROP, effect MOVE
    FF->>FF: temp file removed (already moved)
```

The VM trace after the fix:

```
[dragdrop] at (1649, 949) keys 0x0 … QueryContinueDrag 0x40100
[dragdrop] dropped on the shell: ["C:\\Users\\user\\AppData\\Local\\Temp\\Untitled.png"], effect 0x2
[shell] drop 4 at (1649, 949), effect 0x2: Files([...Untitled.png]) (there: [true])
[dragdrop] DoDragDrop ends 0x40100, effect 0x2
```

`there: [true]` is the shell checking that the file exists when it gets
to the drop, and `Untitled.png` now shows up on the desktop.

Waiting also covers a second case. A drop can need the user: the target
folder may already have a file of that name (Windows asks *Replace or
Skip*), or the folder may need an administrator (*Destination Folder
Access Denied*, Continue with the shield). Explorer keeps the source
waiting through those dialogs too, and so does OTW now. The done signal
comes when the question is answered, not when the drop arrives.

When the source offers *only* virtual files (`FileGroupDescriptorW` and
`FileContents`, as mail clients do for attachments), the target reads each
file's stream at the drop, by its `lindex`, before `Drop` returns. That is
the same rule from the other side. `FileContents` is not even read when a
real file is also offered, since Firefox would have written the picture
twice for nothing.

## The other half: a target that is asked again and again

The shell is also a drag *source*: files dragged out of a folder window
onto a program. Here the rule turns around, and the shell has to behave
like `DoDragDrop`, which keeps the target informed while nothing happens.
Wine's `DoDragDrop` (ole32's `DRAG_TIMER_DELAY`) runs a 50 ms timer, and
on each tick calls `QueryContinueDrag`, then `DragOver` with the same
point, then `GiveFeedback`, even if the mouse has not moved. Windows also
keeps calling `DragOver` while the pointer rests. Programs depend on this:
a target that auto-scrolls or springs a folder open counts the ticks while
the pointer rests on it. In the VM, with NotepadNext under a resting
pointer, the serial log showed the `DragOver` message arriving every tick
at the same point (`at (899, 499)`).

The effect the target returns is the only thing that decides the cursor.
NotepadNext's editor answered `DROPEFFECT_COPY`, and the pointer showed the
copy cursor. Its About box, a window whose target refuses everything,
answered `DROPEFFECT_NONE`, and the pointer showed the no-drop circle.
Letting go there sent `DragLeave`, not `Drop`, as `DoDragDrop` does when the
last answer was NONE. Until the first answer comes back the shell shows
no-drop too: it cannot know what the program would do with the files.

## What to take from it

- `IDropTarget::Drop` is a synchronous contract. Whatever the data object
  refers to (paths, streams, temp files, the source's own objects) is only
  guaranteed until `Drop` returns. If your target defers work, copy the
  bytes first, keep the source waiting, or use
  `IDataObjectAsyncCapability` and call `EndOperation` when done.
- Sources rely on this. Firefox writes its picture to a temp file and asks
  for a *move*. A drop handled a frame later finds nothing to move, and
  nothing fails loudly.
- Keep serving messages while you hold the source. A drop that waits for a
  user's answer must not stop the source's other windows from repainting.
- A drag source has duties even when nothing happens: repeat `DragOver` on
  a timer, and let the target's returned effect, not your own guess, choose
  the cursor.
