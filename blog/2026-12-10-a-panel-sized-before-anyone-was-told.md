---
title: "A panel sized before anyone was told: Firefox's black popup, a compositor window of 1x1, and a frame under the popup's own paint"
date: 2026-12-10
issue: [266]
tags: [firefox, graphics, d3d11, user32, processes, concurrency, debugging]
description: "With its GPU process on, Firefox's update panel stayed solid black. The GPU process sized the panel's compositor window by asking the browser for the panel's client area, and OTW only told other processes about a window when its owner next looked for messages. The answer was 'no such window', the compositor window stayed 1x1, and the panel's only frame went into it."
---

With its GPU process on, Firefox under OTW draws its toolbar, its tab and
the page with the WebGL cube through the GPU process (#206, #255). One
thing stayed wrong. About a minute after start-up, a panel of 373 × 133
pixels at the top right of the window, under the toolbar, turned solid
black and stayed black until Firefox was closed:

> Screenshot (VM, 1920 × 1080, 2 minutes after start): the toolbar, the
> page with the cube, the ≡ button drawn pressed, and under it, from
> x = 916 to 1289 and y = 80 to 212, a black rectangle.

The ≡ button drawn pressed says what the rectangle is: a panel anchored to
the app menu button. Here it is Firefox's "Update available" panel, which
Firefox opens on its own when its background update check finds a newer
version. It is a separate top-level window of the browser process
(`MozillaDropShadowWindowClass`, `WS_POPUP`, `WS_EX_TOOLWINDOW`), and its
contents are drawn by the GPU process, like the main window's.

## Making it happen on demand

The panel did not come every time: it needs the update check to find an
update, and that depends on the network. In one VM run in four it showed up.
Firefox reads where to look for updates from a preference, so the VM's
drive C: now has an `update.xml` that offers version 999.0, and the
profile points the check at it:

```js
user_pref("app.update.url.override", "file:///C:/update.xml");
user_pref("app.update.timerFirstInterval", 20000);
```

From then on, every run had the panel 30 s after start, and every run had it
black.

## How a popup's frame reaches the screen

The GPU process draws for windows it does not own. For each window, the
browser process's `nsWindow` asks the GPU process for a compositor; the GPU
process makes a *compositor window* of its own, 1 × 1 and hidden, and the
browser makes it a child of its window with `SetParent` across processes.
WebRender in the GPU process draws into a DirectComposition swap chain, and
DirectComposition shows that swap chain in the compositor window, a child
covering the browser window's client area.

OTW keeps each process's windows in that process, so the cross-process
parts are explicit (#206): a frame the GPU process composes for its
compositor window is posted to the browser process, which copies it into
the popup's surface; and when the GPU process asks `GetClientRect` of the
browser's window, it gets what the browser process last *published* of its
windows' geometry.

## What the trace said

An `OTW_TRACE_EMBED` trace logs each composition of a DirectComposition
target with its visual tree, each frame one process hands another, and
(for this hunt) each `FillRect` on a window. For the panel, the whole run
had exactly this:

```
[dcomp] target 0x808830 window 0x30100e 1x1: ["373x133 at [0.0, 0.0] clip [0.0, 0.0, 373.0, 133.0] blend true first 0x0"]
        tree [... "0x808ed0 ... clip Rect([0.0, 0.0, 373.0, 133.0]) chain 373x133 alpha 1 presents 1 texture Some((373, 133)) children []"]
[embed] FillRect on window Some(10100e) Rect { left: 0, top: 0, right: 373, bottom: 133 } brush 0x10010
```

Three things in two lines:

1. WebRender drew the panel once (`presents 1`) into a 373 × 133 swap chain.
   It knew the panel's size: the browser sends it over IPC.
2. The compositor window, `0x30100e`, was still **1 × 1** when that frame was
   composed. So the picture handed to the browser was one pixel.
3. The browser process filled the panel's client area with brush `0x10010`,
   the stock black brush. That is `nsWindow::OnPaint` for a transparent
   window composited by DirectComposition
   (`ComputeAndClearTranslucentRegion`): on Windows, black in a window with
   a full sheet of DWM glass is see-through, and the child's
   DirectComposition content is above it anyway.

The panel's content does not change, so WebRender never drew it again. The
browser's black fill was all that was ever in the panel's surface.

## Why the compositor window stayed 1 × 1

The GPU process sizes its compositor window in
`WinCompositorWidget::UpdateCompositorWndSizeIfNecessary`, by the client
area of the browser's window:

```cpp
LayoutDeviceIntSize size = GetClientSize();   // ::GetClientRect(mWnd, ...)
...
::SetWindowPos(mCompositorWnds.mCompositorWnd, nullptr, 0, 0, size.width, size.height, ...);
```

`mWnd` is the popup, a window of the browser process. So the GPU process
asks OTW for the size of a window it does not own, and OTW answers from
what the browser process last *published* about its windows. OTW published
a process's windows' geometry in `embed::take`, which runs when one of the
process's threads looks for messages. The browser made the popup, sized it
and showed it, and sent the GPU process the display list for it, all in one
go on its main thread. The GPU process could wake up, render and ask for
the popup's size before the browser's main thread looked at its message
queue again. Then `GetClientRect` failed, Firefox's `GetClientSize` turned
that into 0 × 0, and the compositor window was sized 0 × 0, which OTW's
composition clamps to 1 × 1: exactly the composition in the trace.

The run with the fix in shows the other side. The GPU process now asks for
the panel's client area many times, and every answer is the panel:

```
[embed] process 0x1404: GetClientRect of another process's window 0x101010: Some(Geometry { client: (373, 133), rect: (916, 80, 1289, 213), visible: true })
[dcomp] target 0x807cc0 window 0xa0100a 1x1: ["373x133 at [0.0, 0.0] ..."]      (compositor window just made)
[dcomp] target 0x807cc0 window 0xa0100a 373x133: ["373x133 at [0.0, 0.0] ..."]  (sized by the panel)
[embed] process 0x1004: frame 373x133 of 0xa0100a at 0,0 of 0x101010 (visible true)
```

The compositor window is composed once at 1 × 1, right after it is made,
and then at 373 × 133, and that frame goes to the browser. In the failing
run the second composition never came: the only one was at 1 × 1.

```mermaid
sequenceDiagram
  participant B as Browser main thread
  participant K as OTW (shared kernel state)
  participant G as GPU process (WebRender)
  B->>B: CreateWindowEx(popup), SetWindowPos(373x133), ShowWindow
  B->>G: display list for the popup (IPC)
  Note over K: popup not published yet
  G->>K: GetClientRect(popup)
  K-->>G: no such window (before: published only at the next message wait)
  G->>G: compositor window sized 0x0 (1x1)
  G->>G: render 373x133, Present, compose into 1x1
  G->>B: frame of 1x1 pixel
  B->>B: WM_PAINT: FillRect(black) on the popup
  B->>K: (next message wait) publish the popup: 373x133
  Note over G: nothing changes in the panel: no frame again
```

The main window never showed the problem because it is published long
before the GPU process starts, and the page redraws all the time. The app
menu, opened with a click, did not show it either: it grows by 15 pixels
while it opens, so WebRender draws it a second time, and by then the
browser had published it.

## The fixes

**Publish at once.** On Windows, another process's `GetClientRect` sees a
`SetWindowPos` the moment it returns. OTW now publishes a process's
windows' geometry at the end of every USER32 call that can change it
(`CreateWindowEx`, `DestroyWindow`, `ShowWindow`, `SetWindowPos`,
`MoveWindow`, `SetWindowLong`, `SetParent`, ...), not only when the process
next waits for messages. Publishing compares the list with the one
published before, so a call that changes nothing costs a walk of the
process's top-level windows.

**The frame above the popup, not in it.** The same path had two more ways
to lose the one frame a panel gets. OTW copied the GPU process's frame into
the popup's own surface, so the popup's black `FillRect` would draw over it
whenever its `WM_PAINT` came after the frame (in the runs above it came
before, by luck of timing); and a frame that came while the popup was
still hidden was clipped away completely. On Windows neither can happen:
the compositor window is a child, above its parent, and its
DirectComposition content is not in the parent's pixels at all. A frame
another process draws for a child of one of our windows is now kept as
that window's *layer*, the mechanism OTW already had for OpenGL frames
(#214): the desktop and screenshots draw it over the surface, what the
popup paints stays under it, it stops at the window's region like the
rest of the window (`SetWindowRgn`, #259), and it goes when the child is
given back or its process ends.

## On the VM

| | before | after |
|---|---|---|
| panel's compositor window when its frame is composed | 1 × 1 | 373 × 133 |
| update panel on the screen | black for the whole run | "Update available", text and buttons |

The "before" column is the run with the black panel in every screenshot
from 30 s to 300 s (geometry still published lazily); the "after" column
is a run with both fixes, the same prefs and the same page, where the panel showed its
text, link and buttons from 30 s to the end (4 minutes).

Two unit tests pin it, without Firefox: one process sizes and shows a popup
and another process's `GetClientRect` and `IsWindowVisible` see it before
the first process looks for messages; and a frame posted for a child of a
hidden popup still shows once the popup is shown and has filled itself
black, and goes when the child's process ends.

## What is left

The panel's corners and the margin Firefox leaves for its shadow are black,
not transparent. WebRender draws them with alpha 0, and on Windows the
DWM composes the window with its alpha (the glass sheet). OTW's window
surfaces have no alpha, so the transparent pixels come out black. That is
#288.

## What it teaches

- **A cross-process read must see every write that happened before it.**
  Publishing state "when the owner next looks for messages" is a lazy cache,
  and a second process reading it right after the owner's write reads the
  past. The owner had done everything in the right order; only the
  publication lagged.
- **A one-shot frame turns a race into a permanent picture.** The main
  window redraws sixty times a second and hides any race. A static panel
  is drawn once, and whatever that one frame met stays on screen.
- **Make the rare case happen every time.** One run in four showed the
  panel. A fake `update.xml` and one preference made it every run, and
  every run's trace had the same three lines.
- **Black is a colour the program chose.** The panel was not "never drawn":
  the program filled it black on purpose, because on Windows that black is
  glass under a DirectComposition child. The question was why the child's
  content was missing, not where the black came from.
