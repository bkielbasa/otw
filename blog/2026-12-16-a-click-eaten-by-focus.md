---
title: "A click eaten by a focus handler: why the first click into ILSpy's assembly tree selects nothing, and how a startup hook showed it"
date: 2026-12-16
issue: [467]
tags: [dotnet, input, debugging, user32]
description: "ILSpy's first click on a tree row only activated its pane. A .NET startup hook that logs WPF focus changes with managed stack traces found why: a handler that runs while the row takes the focus moves the focus elsewhere, UIElement.Focus() then returns false, and ListBoxItem selects only if it returns true. The emulator was right; the program does this on Windows too."
---

A program you did not write misbehaves on your platform. Here it was a WPF
program, ILSpy 9.1, running on OTW (an OS that runs Windows programs on its
own reimplementation of Win32). The first click on a row of its assembly tree
made the tree's pane the active one, and nothing more: no highlighted row, no
decompiled code. A second click on the row selected it.

It looked like a fault in our window manager: focus or activation state at
start-up that is not what Windows leaves. It was not. This post covers two
things that are useful elsewhere: a cheap way to see *managed* stack traces
of focus changes inside a shipped .NET program you cannot rebuild, and a WPF
trap that makes a click select nothing.

## What the Win32 side showed

The obvious first step was a message and API trace of the click:

```
dispatch 0x1008 WM_LBUTTONDOWN w=0x1 l=0xaf0056
  GetFocus  SetFocus(0x1008)  GetFocus        <- one WPF Focus()
  GetFocus  SetFocus(0x1008)  GetFocus        <- another one
  SetCapture(0x1008)
dispatch 0x1008 WM_LBUTTONUP
  ReleaseCapture
```

A WPF window is one HWND, and every element in it shares that HWND, so all
Win32 shows is that WPF asked for the focus twice, for something. Each
request is WPF's `HwndKeyboardInputProvider.AcquireFocus`: `GetFocus`, then
`SetFocus` on its own window, then `GetFocus` again to check. The window had
had the Win32 focus since it was shown, so `SetFocus` sent nothing and both
requests succeeded. The second click on the row asked only once, and
selected it. The question was which element each request was for, and the
Win32 trace cannot answer that.

## Getting inside the program: a startup hook

.NET Core 3.0 and later run a *startup hook* before `Main` if the
environment says so:

```
DOTNET_STARTUP_HOOKS=C:\FocusHook.dll
```

The DLL needs a class named `StartupHook` (no namespace) with a
`public static void Initialize()`. It runs in the program's own process,
with access to everything the program loads, and it works for
self-contained releases too unless their `runtimeconfig.json` turns it off
(`System.StartupHookProvider.IsSupported`). ILSpy's does not. So, with no
change to the program, a dozen lines of C# can register WPF class handlers
that see every focus change in every window:

```csharp
internal class StartupHook
{
    public static void Initialize()
    {
        EventManager.RegisterClassHandler(typeof(Window),
            Keyboard.PreviewGotKeyboardFocusEvent,
            new KeyboardFocusChangedEventHandler((s, e) =>
                Log($"focus {e.OldFocus} -> {e.NewFocus}\n{Environment.StackTrace}")),
            handledEventsToo: true);
        EventManager.RegisterClassHandler(typeof(ListBoxItem),
            Selector.SelectedEvent,
            new RoutedEventHandler((s, e) => Log($"selected {s}")),
            handledEventsToo: true);
        // ... and PreviewMouseDown, to mark where each click starts
    }
}
```

A tunnelling event's class handler on `Window` runs once per change, at the
top of the route. `Environment.StackTrace` names every managed frame, and
for code whose PDBs are at hand (ILSpy ships its own) even the file and
line. The hook builds against the Windows Desktop reference pack on
Linux (`<EnableWindowsTargeting>true</EnableWindowsTargeting>`), and the
emulator passes the variable to the guest.

## What it showed

The first click:

```
PreviewMouseDown  src=TextBlock  focused=MainWindow
focus MainWindow          -> SharpTreeViewItem[WindowsBase.dll]
focus SharpTreeViewItem   -> AssemblyListPane
MouseDown handled, focused=AssemblyListPane          (no "selected")
```

and the stack of the second focus change, cut to its frames:

```
UIElement.Focus()
AssemblyListPane.OnPropertyChanged(...)     AssemblyListPane.xaml.cs:line 81
  ... binding: PaneModel.IsActive = true
AvalonDock.Layout.LayoutContent.set_IsActive(Boolean)
AvalonDock.Controls.LayoutAnchorableControl.OnGotKeyboardFocus(...)
KeyboardDevice.ChangeFocus(...)
UIElement.Focus()
ListBoxItem.HandleMouseButtonDown(MouseButton)
ListBoxItem.OnMouseLeftButtonDown(...)
SharpTreeViewItem.OnMouseLeftButtonDown(...)
HwndMouseInputProvider.FilterMessage(...)    <- WM_LBUTTONDOWN
```

So the second focus request happens *inside* the first:

```mermaid
sequenceDiagram
    participant W as Win32 (WM_LBUTTONDOWN)
    participant Row as ListBoxItem (the row)
    participant KD as KeyboardDevice
    participant Dock as AvalonDock pane
    participant Pane as AssemblyListPane
    W->>Row: OnMouseLeftButtonDown
    Row->>KD: Focus(row)
    KD->>KD: focus = row
    KD->>Dock: GotKeyboardFocus (bubbles up)
    Dock->>Pane: IsActive = true (pane was inactive)
    Pane->>KD: Focus(pane) (nothing selected yet)
    KD->>KD: focus = pane
    KD-->>Row: Focus() returns false (focus is not the row)
    Note over Row: if (Focus()) NotifyListItemClicked(...)<br/>skipped: nothing selected
```

WPF's `ListBoxItem` selects on a click only if it got the focus:

```csharp
private void HandleMouseButtonDown(MouseButton mouseButton)
{
    if (Selector.UiGetIsSelectable(this) && Focus())
        ParentListBox?.NotifyListItemClicked(this, mouseButton);
}
```

and `UIElement.Focus()` returns whether the element has the keyboard focus
*after* the whole change, including everything the change's event handlers
did. The docking library makes a pane active when the keyboard focus enters
it; ILSpy, when its assembly pane becomes active, puts the focus on the
pane:

```csharp
else if (e.Property == Pane.IsActiveProperty && true.Equals(e.NewValue))
{
    if (SelectedItem is SharpTreeNode selectedItem)
        // defer focusing, so it does not interfere with selection via mouse click
        this.BeginInvoke(() => { if (this.SelectedItem == selectedItem) FocusNode(selectedItem); });
    else
        Focus();
}
```

The comment is the history: ILSpy's
[issue 3333](https://github.com/icsharpcode/ILSpy/issues/3333) (Windows 10)
was this exact symptom, and its fix deferred the focusing with
`BeginInvoke`, but only when a node is already selected. On a first start
nothing is selected (ILSpy shows its About page), so the `else` branch runs
synchronously inside the row's `Focus()` and eats the click. Nothing in that
path depends on what is under WPF: a first start on Windows takes the same
path.

## Checking the claim the other way

"The program does this on Windows too" needs evidence, not just a reading of
the source. The path the upstream fix covers makes a good control: select a
node, click into the text view so the other pane is active, then click a
different row once. Through the deferred branch, one click must select it,
and on OTW it does:

```
focus SharpTreeViewItem[WindowsBase] -> TextArea         (click into the text view)
focus TextArea -> SharpTreeViewItem[System.Linq.dll]      (one click on a row)
selected SharpTreeViewItem[System.Linq.dll]
```

So the emulator's focus and activation behave as the program expects in the
case Windows users reported and ILSpy fixed. The remaining case is the
program's own. OTW's test of ILSpy now keeps its activating first click,
with the reason written down, and also checks the one-click selection after
the text view had the focus. A unit test pins the Win32 behaviour WPF relied
on here: a click into the active, focused window sends no
`WM_MOUSEACTIVATE`, `WM_KILLFOCUS` or `WM_SETFOCUS`, and `SetFocus` on the
window that already has the focus sends nothing and returns that window.

## What it teaches

- In WPF, any handler that runs during a focus change (`GotKeyboardFocus`,
  `IsKeyboardFocusWithinChanged`, or a binding they set off, as here
  through a docking library's `IsActive`) can move the focus again, and
  then the `Focus()` that started it returns `false`. Code that checks that
  result, as `ListBoxItem` does before it selects, quietly does nothing. If a
  pane must take the focus when it becomes active, defer it
  (`Dispatcher.BeginInvoke`) or skip it when the focus is already inside
  (`IsKeyboardFocusWithin`).
- To see why a .NET program you cannot rebuild does something, put a
  `DOTNET_STARTUP_HOOKS` DLL in it. Class handlers on `Window` or
  `UIElement` plus `Environment.StackTrace` give the managed call chain of
  every focus change, selection or mouse event, which no Win32 trace shows,
  since a WPF window is a single HWND.
- When a compatibility layer and an assumed "Windows does X" disagree,
  trace the program before changing the layer. Here the trace turned a
  planned window-manager fix into a test comment.
