---
title: "start C:\\WINDOWS: asking for a folder window from a shell that is not a process"
date: 2026-12-05
issue: [122, 118, 138]
tags: [shell, processes, user32, input, registry, firefox]
description: "On Windows, ShellExecute of a folder ends up in Explorer, another process. OTW's folder window belongs to a desktop that runs in the kernel, so a program had no one to ask. A small request queue fixed that, and gave Settings' Default apps its web browser and SetForegroundWindow its \"no\"."
---

Typing `start C:\WINDOWS` at OTW's command prompt printed nothing and
opened nothing. The serial log had one honest line:

```
[shell] ShellExecuteEx  C:\WINDOWS  (folders do not open yet)
```

`cmd` had done its part. Since #119 its `start` hands anything that is not
a program (a document, a URL, a folder) to `ShellExecuteEx`, exactly as
Windows' `cmd.exe` does. `ShellExecuteEx` saw a directory, had nobody to
give it to, and returned success. `SHOpenFolderAndSelectItems`, which
Firefox's Downloads panel calls for "Show in Folder", returned `E_NOTIMPL`
for the same reason. This post is about who that nobody is.

## Where a folder goes on Windows

A folder is not a program, and `ShellExecute` opens what is not a program
through its class in the registry: a directory belongs to the `Folder` and
`Directory` classes, whose `open` and `explore` verbs do not name a command
line but a COM object (`DelegateExecute`). shell32, inside the *calling*
program, does not draw a window itself: it finds the running Explorer and
asks it, across processes, to open a window on that folder. If no Explorer
runs, it starts `explorer.exe` with the folder. Either way the window
belongs to Explorer's process, and that is what lets you close the program
that asked and keep the folder window.

```mermaid
sequenceDiagram
    participant P as Program (cmd.exe)
    participant S as shell32 (in the program)
    participant E as explorer.exe
    P->>S: ShellExecuteEx(NULL verb, "C:\WINDOWS")
    S->>S: a directory: Folder class, verb "open"
    S->>E: open a window on C:\WINDOWS (COM, across processes)
    E-->>E: new folder window, in front
    S-->>P: TRUE, hInstApp > 32
```

## OTW has no explorer.exe

OTW's folder window, its taskbar and its Settings are not a Windows
program. They are the desktop shell (`src/shell`), Rust code that the
bare-metal kernel runs on its own desktop task, alongside the programs'
threads. There is no process to send a message to, no window handle to
find, no `explorer.exe` to start. The shell does take requests from
programs already, though: the firewall's "allow this app?" and User
Account Control prompts. A program posts a request into a queue in
kernel memory and goes on; the desktop looks at the queue on every step
of its loop and shows what is waiting (`win32::prompt`).

Folder windows got the same channel (`win32::explorer`):

```mermaid
sequenceDiagram
    participant P as Program thread
    participant Q as explorer queue (kernel)
    participant D as Desktop task (Shell)
    P->>P: ShellExecuteEx: verb "", "open", "explore" or "opennew",<br/>file resolved against lpDirectory / current dir,<br/>and it is a directory
    P->>Q: Request::Folder { path: "C:\WINDOWS", select: [] }
    P-->>P: TRUE, hInstApp = 42 (no process handle)
    D->>Q: take_next() (every step, not over the log-on screen)
    D->>D: Shell::explore(path), items selected,<br/>folder window in front
    D->>D: the shell has the focus: the programs'<br/>active windows are deactivated
```

A few details that the unit tests pin down:

* The verbs are the folder class's: none, `open`, `explore`, `opennew`.
  `print` on a folder is not a folder window, and neither is a path that
  is not there; those fall through to the old paths (`SE_ERR_FNF` for the
  missing one).
* A relative name is looked up in `lpDirectory` first, then in the
  caller's current directory, which is what `start SYSTEM` in
  `C:\WINDOWS` needs.
* `SEE_MASK_IDLIST` with no `lpFile` opens the folder the item ID list
  names.
* The shell keeps its own spelling of the path: `c:\windows` opens the
  window titled `WINDOWS`, because the shell resolves each part against
  the directory listing, as FAT does.
* `SHOpenFolderAndSelectItems(pidl, 0, NULL, 0)` means "this one item":
  its parent folder opens with it selected. With items, each item's ID list
  is read relative to the folder (or as an absolute one) and the names are
  selected, several at once when there are several.
  `SHParseDisplayName`, which programs call to make that ID list from a
  path, now makes one for paths that exist instead of `E_NOTIMPL`.

### And without a desktop

The same OTW code also runs on Linux in a headless runner (`otw-vm
--run`), used for tests and debugging. It has no shell. Nobody would ever
take a request from the queue there, so `explorer::ask` checks whether a
desktop is attached and, when none is, only logs the request:

```
[shell] folder window C:\WINDOWS (no desktop shell to show it)
```

The call still succeeds. On Windows, `ShellExecuteEx` of a folder succeeds
whether or not the window is still on screen when the program looks, so a
program should go on the same way in both runners.

## The same queue for Settings: `ms-settings:` and Default apps (#118)

Windows programs open Settings pages with links: `start
ms-settings:defaultapps`, or `ShellExecute` of the same URI, is how a
browser sends the user to choose the default browser. In OTW that URI had
no class, so it failed with `SE_ERR_NOASSOC`. It is now a second kind of
request, `Request::Settings(page)`, and the desktop opens Settings on the
section the page names (Default apps for `defaultapps`, Display for
`display`, and so on).

Default apps itself listed kinds of file only. Windows puts the *Web
browser* first, and it is not a kind of file: it is the application that
gets the user's choice for `http`, `https`, `.htm` and `.html` together.
The browsers are the applications in `RegisteredApplications` whose
`Capabilities\URLAssociations` take `http` (Firefox registers
`Software\Clients\StartMenuInternet\Firefox-<hash>\Capabilities` there).
Choosing one writes a signed `UserChoice` for each of the four, with the
hash Windows 10 uses (the work of #109), so Firefox, which checks those
hashes before it trusts anything, sees itself as the default.

```mermaid
flowchart LR
    RA["RegisteredApplications<br/>Firefox-308046B0AF4A39CB"] --> CAP["...\StartMenuInternet\Firefox-...\Capabilities"]
    CAP --> URL["URLAssociations<br/>http, https → FirefoxURL-..."]
    CAP --> FILE["FileAssociations<br/>.htm, .html → FirefoxHTML-..."]
    URL --> ROW["Default apps: Web browser → Firefox"]
    ROW -->|user picks it| UC["UserChoice for http, https, .htm, .html<br/>ProgId + Hash (signed)"]
    UC --> OPEN["ShellExecute https://... → firefox.exe -osint -url"]
```

## SetForegroundWindow learns to say no (#138)

Opening a window on someone else's behalf raises the question of who gets
the keyboard, which OTW answered in #135 with a system-wide foreground
window and Windows' rules for taking it: a process may take the foreground
when it already has it, when the foreground process started it or allowed
it (`AllowSetForegroundWindow`), when the user clicked it, or when nobody
has it. But the two APIs that programs see still answered per process:
`GetForegroundWindow` returned the caller's own active window, and
`SetForegroundWindow` was `SetActiveWindow`, so it always activated and
always returned TRUE.

Now `GetForegroundWindow` answers from the system's foreground: another
process's window when that process has it, NULL when the desktop or OTW's
shell has it (Windows would name Explorer's desktop window; OTW's has
none). `SetForegroundWindow` asks the same rules first:

```mermaid
stateDiagram-v2
    [*] --> Ask: SetForegroundWindow(hwnd)
    Ask --> Own: hwnd is the caller's
    Ask --> Other: hwnd is another process's
    Own --> Activate: rules allow
    Own --> Flash: rules refuse
    Other --> Hand: rules allow
    Other --> FlashThere: rules refuse
    Activate --> [*]: TRUE (activated, foreground)
    Hand --> [*]: TRUE (foreground moves; that process's thread activates it)
    Flash --> [*]: FALSE, nothing activated, taskbar button flashes
    FlashThere --> [*]: FALSE, that window's button flashes
```

A window of another process is activated by that process's own thread, as
on Windows: the request goes into the other process's message inbox (the
one cross-process `SendMessage` uses) as a non-message, and its thread
activates the window the next time it looks for messages.

Flashing was cheap: the taskbar button of a window that wants attention is
drawn lit in amber until the window is activated. `FlashWindow` and
`FlashWindowEx` (`FLASHW_TRAY`, `FLASHW_STOP`) set and clear the same
state, and a window that a background program shows while it may not take
the foreground flashes too, which is what Windows does when a program
started long ago pops up a window while you type elsewhere.

## Checking it

In the headless runner, OTW's `cmd` on an empty drive:

```
cmd /c start C:\WINDOWS              [shell] folder window C:\WINDOWS (no desktop shell to show it)
cmd /c start "" "C:\WINDOWS\SYSTEM"  [shell] folder window C:\WINDOWS\SYSTEM (no desktop shell to show it)
cmd /c cd C:\WINDOWS && start SYSTEM [shell] folder window C:\WINDOWS\SYSTEM (no desktop shell to show it)
cmd /c start ms-settings:defaultapps [shell] Settings, page "defaultapps" (no desktop shell to show it)
cmd /c start C:\NOWHERE              The system cannot find the file C:\NOWHERE.
```

For the browser, a test runs the real Firefox 161's `uninstall\helper.exe
/SetAsDefaultAppUser` in the headless runner and then reads the drive's
registry the way the shell does: the browsers found are `["Firefox"]`, and
choosing it leaves four signed choices and `https://` links opening with
`firefox.exe`.

On bare metal (QEMU, a fresh image whose drive C: had Firefox registered
by that helper), after creating the first account: the Menu's search
finds `cmd`, and `start C:\WINDOWS` at its prompt brings up the folder
window titled WINDOWS over the Command Prompt, listing Desktop, FONTS,
Start Menu, SYSTEM, System32, TEMP, REGISTRY.REG and RUNDLL32.EXE, with
its taskbar button the one in use. `start ms-settings:defaultapps` opens
Settings on Apps, Default apps, with *Web browser: Firefox* as the first
row selected (the helper had already made Firefox the default for the
new account, whose hive starts as a copy of `.DEFAULT`), and clicking
Firefox under "Open web links with" answers "Web links open with Firefox
from now on."

## What it teaches

* On Windows the shell is a process, and a lot of "simple" shell32 calls
  are really requests to it. An OS whose shell is not a process needs a
  channel for those requests, and the one it has for system prompts
  (queue in the kernel, drained by the desktop loop) fits them well: the
  caller never waits for the window, as on Windows.
* Whatever has no shell (a headless test runner) should still answer the
  way Windows answers, and say in the log what it did not show.
* A web browser is not a file type: it is a bundle of four associations,
  chosen together, and found through what the browser registered, not
  through the classes alone.
