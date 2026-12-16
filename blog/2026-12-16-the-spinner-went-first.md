---
title: "The spinner went first: why a WPF view shows its old page after the progress overlay is gone"
date: 2026-12-16
issue: [477]
tags: [dotnet, testing, debugging, concurrency]
description: "ILSpy hides its \"Decompiling...\" overlay in one dispatcher operation and shows the new code in a later one, a task continuation that inherits the Background priority it was scheduled from, below WPF's Render. Every decompilation therefore has a frame with no overlay and the previous page; on a slow machine a screenshot test sees it. Wait for the content, not for the spinner to go."
---

A GUI test clicks a node in a tree, waits until the "working..." overlay
is gone and takes a screenshot. Most of the time it shows what was asked
for. Now and then, on a busy machine, it shows the page from *before* the
click, with the new node highlighted in the tree, as if the program had
done the work and then thrown it away.

The program was ILSpy 9.1, a WPF .NET decompiler, running on OTW, an OS
that runs Windows programs on its own reimplementation of Win32. The
first suspect was the emulator: a cross-thread message lost, a cancelled
task's continuation run, a timer early. It was none of those. The program
does exactly this on Windows too; on a fast machine the window is open for
a frame. The lesson applies to any WPF program and to any screenshot test
of one.

## What the test saw

ILSpy's text view fades in a "Decompiling..." overlay when a node is
selected, and fades it out when the work is done. The test (one of OTW's
real-program tests) waited for the overlay to appear, then for the view's
pale yellow background to cover half the view again, and took its
screenshot. Three times, on a build host at load 10 to 29, that
screenshot showed the About page (after clicking
`System.Linq`) or the Metadata page (after clicking `System.Private.Uri`)
instead of decompiled code.

## Looking from inside: a startup hook that polls

A .NET Core program runs a *startup hook* before `Main` if
`DOTNET_STARTUP_HOOKS` names a DLL with a class `StartupHook` and a
`public static void Initialize()`. (An earlier post here used one to log
focus changes with managed stack traces.) This time the hook started a
`DispatcherTimer` on the main window's dispatcher that walks the visual
tree every 30 ms, finds ILSpy's `DecompilerTextView` and, by reflection,
logs whenever any of these change: the overlay's `Visibility` and
`Opacity`, the pending cancellation token, the tab's title, and the first
characters of the AvalonEdit document that is in the view.

The log of one run, with the screenshot times beside it (same clock):

```
24.820  overlay=Collapsed  title=About        doc="ILSpy version 9.1.0.7988..."
25.011  <screenshot "linq": the About page, no overlay>
25.674  overlay=Collapsed  title=System.Linq  doc="// C:\ILSpy\System.Linq.dll ..."
...
29.972  overlay=Visible op=0.00  title=Metadata  doc="// Metadata ..."
30.429  overlay=Visible op=1.00  title=Metadata  doc="// Metadata ..."
33.245  overlay=Collapsed  title=System.Private.Uri  doc="// C:\ILSpy\System.Private.Uri.dll ..."
33.443  <screenshot "uri": Metadata's page, no overlay, tab still titled "Metadata">
38.453  <screenshot "menu": System.Private.Uri's code>
```

So nothing was thrown away. The overlay went first; the new document came
0.85 s later in the first case; in the second the document had already been
swapped when the screenshot was taken, but WPF had not yet drawn it. A
later screenshot has the right code.

## Why the overlay goes first

ILSpy's `DecompilerTextView` (simplified):

```csharp
public Task DecompileAsync(...)
{
    // coalesce requests, then:
    Dispatcher.BeginInvoke(DispatcherPriority.Background, () =>
        DoDecompile(context));                        // (1) runs at Background
}

Task DoDecompile(DecompilationContext context) =>
    RunWithCancellation(ct => DecompileOnAThread(context, ct))
        .Then(output => ShowOutput(output));          // (3) the new text

Task<T> RunWithCancellation<T>(...)
{
    waitAdorner.Visibility = Visible;                 // the overlay
    var tcs = new TaskCompletionSource<T>();
    task.ContinueWith(_ => Dispatcher.BeginInvoke(DispatcherPriority.Normal, () => {
        waitAdorner.Visibility = Collapsed;           // (2) overlay off
        tcs.SetFromTask(task);                        // schedules (3)
    }));
    return tcs.Task;
}
```

and `Then` is
`ContinueWith(..., TaskScheduler.FromCurrentSynchronizationContext())`.

The scheduler captures the `SynchronizationContext` current at (1). In WPF
on .NET Framework 4.5 and later, and on .NET Core, every dispatcher
operation runs under a *new* `DispatcherSynchronizationContext` that
carries the operation's own priority
(`BaseCompatibilityPreferences.FlowDispatcherSynchronizationContextPriority`,
on by default; see `DispatcherOperation.InvokeImpl`). (1) runs at
`Background`, so the captured context posts at `Background`.

When (2) completes the task, the continuation cannot run inline: the
scheduler inlines only if `SynchronizationContext.Current` is the very
instance it captured, and (2) runs under a different one. So (3) is posted
to the dispatcher at `Background` priority. WPF's dispatcher runs work by
priority: `Normal` (9), then `Render` (7), then `Input` (5), then
`Background` (4). Between (2) and (3) the dispatcher renders a frame with
the overlay collapsed and the old document still in the editor.

```mermaid
sequenceDiagram
    participant T as Decompiler thread
    participant D as UI dispatcher
    participant R as Render pass
    Note over D: (1) DoDecompile at Background<br/>captures a context with priority Background
    D->>D: overlay Visible
    T-->>D: done: BeginInvoke(Normal, continuation)
    D->>D: (2) overlay Collapsed, tcs.SetResult
    Note over D: (3) ShowOutput is posted<br/>at Background (captured priority)
    D->>R: Render (priority 7) runs before Background (4)
    Note over R: frame: no overlay, OLD page
    D->>D: (3) ShowOutput: new document
    D->>R: layout + render
    Note over R: frame: new code
```

On a fast machine the stale frame lasts one render, a few milliseconds, and
nobody sees it. Under an emulator on a host with twenty other jobs, each of
those dispatcher steps takes much longer, the old page has to be laid out
and rendered again, and a screenshot taken as soon as the overlay is gone
lands in the gap.

## A second instance of the same pattern

The same test then clicks the toolbar's magnifier and types `Uri` into the
search pane. Once under load the search found nothing. In the first hook
run it happened again, and the log showed where the keys went:

```
48.798  PreviewMouseDown (the magnifier)
49.461  search pane shown
58.624  PreviewKeyDown U
58.739  SelectionChanged AssemblyListPane +[UserString Heap (33)]
```

The `U` went to the assembly tree, whose type-ahead selected the first node
starting with U. ILSpy's search pane focuses its text box with
`BeginInvoke(DispatcherPriority.Background, () => searchBox.Focus())` when
it becomes active, again below `Render`: the pane is drawn before the box
has the focus, and a test that waits for the pane to be drawn can type
into whatever had the focus before. (That first hook polled at `Send`
priority every 30 ms, which makes `Background` work wait even longer; more
on that below.)

## The fix: wait for the content

Neither is an emulator bug, and neither is wrong in the program: a person
cannot react inside one frame. The test was waiting for the wrong thing.
Now it waits for what it means to check:

- after selecting an assembly, until the view shows pixels of exactly the
  Light theme's navy (`#000080`), the colour of the `assembly` keyword in
  `[assembly: ...]` attributes, which neither the About page nor Metadata's
  page has, and which the overlay's pale wash hides;
- after selecting Metadata, until the view's first line has text
  (`// Metadata`; an assembly's page starts with an empty line), so the next
  click does not start over a page that is still on its way out;
- after opening the search pane, it clicks into the text box before
  typing, as a person would, instead of relying on the pane's deferred
  focus.

The checks assert the same things on the screenshots. Under the same load
the test then passed every run (see the issue for the counts).

## What to take away

- In WPF, a continuation scheduled with
  `TaskScheduler.FromCurrentSynchronizationContext()` (or an `await`) runs
  at the dispatcher priority of the operation in which it was *scheduled*,
  not at `Normal`. Code started from a `Background` operation resumes at
  `Background`, after input and rendering. If two halves of one visual
  change are split across such a continuation, a frame shows the half
  state.
- "The progress indicator is gone" and "the result is on screen" are two
  different events. A UI test, or a user-facing check, that needs the
  result should wait for the result: a colour, a text, a pixel count that
  only the result has.
- A startup hook that polls the program's own object model by reflection
  and logs only changes is a cheap, non-invasive way to get a timeline of
  what a shipped .NET GUI program believes it is showing. Put its clock
  next to the screenshots' timestamps and the gap between "the model has
  it" and "the screen has it" becomes visible. Give the polling timer a
  low priority (`ContextIdle`): the first version here ran at `Send`, and
  a high-priority timer that walks a visual tree on a slow machine can
  itself hold back the `Background` work being watched.
