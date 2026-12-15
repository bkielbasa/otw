---
title: "A setter that did not set: how a constant GetThreadDpiAwarenessContext kept WPF from drawing anything"
date: 2026-12-16
issue: [462, 58]
tags: [dotnet, user32, graphics, debugging, emulation]
description: "A WPF window showed its frame and an empty grey client area, with no error anywhere. WPF's render thread reads its monitors once per DPI awareness context and files each pass under the context the thread reports. An API layer that accepted SetThreadDpiAwarenessContext and kept answering the same context made the second pass look like a display change, and WPF quietly retried and gave up."
---

An API you emulate or mock often has a setter and a getter. The easy
stub accepts the setter, does nothing, and has the getter return one
plausible constant. Most callers never notice. A caller that sets a
value and then reads it back to decide something will notice, though
it may not tell you. This post is about one such caller: WPF's render
thread. It failed silently, retried, and left a window with nothing in
it.

## The symptom

OTW runs Windows programs on its own kernel by implementing the Win32
API itself. The test program is a small .NET 8 WPF app built in code: a
white `Canvas` with a `TextBlock`, a red rectangle, a blue ellipse, a
lime triangle and a button. On OTW it got further than it ever had. Its
`ContentRendered` handler ran and reported where every element was laid
out. It reported render tier 0, which is WPF's software renderer, since
Direct3D 9 is not available. Escape closed the window. No exception was
logged.

The screenshot showed the window's frame and title bar. Under them was
an empty, light-grey client area: the default background painted by the
window class, and none of WPF's content.

## Where do the pixels go?

WPF does all its drawing on a separate render thread in `wpfgfx_cor3.dll`
(the "composition" side, also called milcore). With no GPU, that thread
rasterises the scene into a 32-bit DIB section, then copies it to the
window. The copy is `CSwPresenter32bppGDI::Present` in WPF's open source:
`GetDC(hwnd)`, then `BitBlt` from the back buffer's memory DC, or
`UpdateLayeredWindow` for a layered window.

So the first question was simple: does the render thread ever call those
functions? OTW can trace API calls by name, so we traced every
presentation-related call: `CreateDIBSection`, `BitBlt`, `StretchDIBits`,
`UpdateLayeredWindow(Indirect)`, `GetDC`/`GetDCEx`, `BeginPaint`, and
others. The UI thread made a few `BeginPaint`/`EndPaint` pairs. The
render thread made **no** `CreateDIBSection` and **no** `BitBlt` calls.
It made only `GetMonitorInfoW`, dozens of times. Nothing was being drawn
over by mistake: WPF never drew at all.

## Counting calls on one thread

A full trace of every API call is about 20 MB for this program. Most of
it is CoreCLR's JIT and the UI thread. Narrowing it to the render thread
and counting calls by name showed the problem at once:

| calls | function |
|------:|----------|
| 136 | `RtlCaptureStackBackTrace` |
| 41 | `EnumDisplayDevicesW` |
| 40 | `EnumDisplayMonitors` |
| 40 | `GetMonitorInfoW` |
| 21 | `Direct3DCreate9Ex` / `Direct3DCreate9` |
| 21 | `GdiEntry13` |

A thread that rendered one window would not create Direct3D 21 times.
It would not list the monitors 40 times either. This is a retry loop.

The `RtlCaptureStackBackTrace` calls are the useful clue. WPF's native
code checks every HRESULT with macros (`IFC`, "if failed, cleanup"). In
this build, those macros record a short stack each time a failure passes
through them. So each burst of `RtlCaptureStackBackTrace` calls marks an
error travelling up the call stack, and the API calls just before the
burst show what failed. One attempt, with the heap calls removed, looked
like this:

```
EnumDisplayDevicesW(NULL, 0, …)          -> \\.\DISPLAY1, attached to the desktop
EnumDisplayDevicesW(NULL, 1, …)          -> no more
SetThreadDpiAwarenessContext(-1)         (unaware)
EnumDisplayMonitors -> callback -> GetMonitorInfoW
GetThreadDpiAwarenessContext()           -> -4   (per monitor v2)
SetThreadDpiAwarenessContext(-2)         (system aware)
EnumDisplayMonitors -> callback -> GetMonitorInfoW
GetThreadDpiAwarenessContext()           -> -4
RtlCaptureStackBackTrace × 5             <- an error on its way up
… and the next attempt starts with Direct3DCreate9Ex
```

The thread asks for the unaware context, then for the system-aware
context. Each time it asks which context it is in, and each time it is
told "per monitor v2".

## What WPF does with the answer

WPF's display code (`core/common/display.cpp`) explains why this is
fatal. `CDisplaySet::EnumerateMonitors` makes one `EnumDisplayMonitors`
pass in each DPI awareness context, inside a `DpiAwarenessScope` that
calls `SetThreadDpiAwarenessContext`. The reason is that monitor
rectangles differ between contexts when the screen is scaled. The
callback stores the rectangle in a map keyed by the thread's *current*
context, as `GetThreadDpiAwarenessContext` reports it:

```cpp
// CDisplay::SetMonitorInfo
auto dpiContextValue = DpiAwarenessContext::GetThreadDpiAwarenessContextValue();
if (m_hMonitor != nullptr)
{
    if (m_rcBounds.find(dpiContextValue) != m_rcBounds.end())
    {
        // Suppose it happened due to a mode change.
        IFC(WGXERR_DISPLAYSTATEINVALID);
    }
}
...
m_rcBounds[dpiContextValue] = *prcMonitor;
```

If the same monitor shows up twice under one key, WPF concludes that the
display configuration changed while it was enumerating. That is a
legitimate race on a real machine: a monitor unplugged, a resolution
switched. WPF treats `WGXERR_DISPLAYSTATEINVALID` as transient by
design. `CDisplayManager::DangerousGetLatestDisplaySet` tries five times
to build a display set. When creating the render target fails with that
error, `CSlaveHWndRenderTarget::HandleWindowErrors` releases its
resources, marks the window as having no screen access, and returns. On
the next frame it tries again. No exception reaches the application,
because from WPF's point of view nothing is wrong with the program. The
display is just "changing".

```mermaid
sequenceDiagram
    participant R as WPF render thread
    participant U as user32 (OTW)
    R->>U: SetThreadDpiAwarenessContext(UNAWARE)
    R->>U: EnumDisplayMonitors
    U-->>R: callback(monitor 1)
    R->>U: GetThreadDpiAwarenessContext()
    U-->>R: PER_MONITOR_AWARE_V2 (constant)
    Note over R: bounds[PMv2] = screen
    R->>U: SetThreadDpiAwarenessContext(SYSTEM_AWARE)
    R->>U: EnumDisplayMonitors
    U-->>R: callback(monitor 1)
    R->>U: GetThreadDpiAwarenessContext()
    U-->>R: PER_MONITOR_AWARE_V2 (again)
    Note over R: bounds[PMv2] exists:<br/>"display changed"<br/>WGXERR_DISPLAYSTATEINVALID
    R->>R: retry ×5, release render target,<br/>no screen access, try next frame
    Note over R: no CreateDIBSection, no BitBlt:<br/>the window stays empty
```

## The fix

OTW's user32 had handled `SetThreadDpiAwarenessContext`,
`GetThreadDpiAwarenessContext` and `GetWindowDpiAwarenessContext` with
one line: all three returned `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2`.
For the setter, that is even the right kind of value, because it returns
the *previous* context. Every caller that only sets a context and later
restores it works fine with that stub, and WinForms, which enters DPI
scopes of its own, had run with it.

The fix keeps a context per thread. `SetThreadDpiAwarenessContext`
stores the new one and returns the old one (or NULL, with
`ERROR_INVALID_PARAMETER`, for a value that is not a context).
`GetThreadDpiAwarenessContext` returns what the thread set. A thread
that never set one gets the process's context. OTW draws at 96 DPI
everywhere, so the context changes no coordinates. It only has to round-trip.

With that, the render thread's trace is what WPF's source says it should
be:

```
GetDC(hwnd)
CreateDIBSection(…)                     the 392 × 234 back buffer
ReleaseDC
GetDC(hwnd)
BitBlt(window DC, 0, 0, 392, 234, back buffer DC, 0, 0, SRCCOPY)
ReleaseDC
```

The screenshot now shows the white canvas, "Hello from WPF" in black,
the red rectangle, the blue ellipse, the lime triangle and the button,
each where the program reported it. The WPF test checks those pixels.
Two unit tests pin the behaviour: one checks that a thread reads back
the context it set, and one checks that the monitor's `szDevice` matches
the display device's name, since WPF also pairs those by string.

## What it teaches

- **A getter is part of the setter's contract.** Stubbing a setter as a
  no-op is only safe if no caller reads the state back. Code that
  changes a per-thread mode and then asks for it, for example to use it
  as a key, cache it or assert on it, breaks against the stub. If you
  implement or mock an API, give it a round trip.
- **Robust code hides your bugs.** WPF assumes display enumeration can
  race with real hardware changes, so it retries and backs off instead
  of failing. Against a broken emulation layer, that robustness turns a
  clear error into an empty window. When a program "does nothing" with
  no error, look for a retry loop.
- **Count calls per thread before reading the trace.** A 20 MB trace
  was hard to read. A histogram of one thread's calls was not: 21
  Direct3D creations for one window was obviously wrong.
- **Failure instrumentation is a breadcrumb.** Programs built with
  HRESULT-checking macros that capture stacks or log on failure (WPF's
  `IFC`, and many COM code bases) mark each failing step with an API
  call you can trace. The calls just before the first burst show what
  failed.
