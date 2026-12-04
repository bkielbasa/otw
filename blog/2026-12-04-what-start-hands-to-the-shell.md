---
title: "start https://example.com/: what cmd's start hands to CreateProcess and what to the shell"
date: 2026-12-04
issue: [119, 113]
tags: [shell, processes, user32, testing]
description: "OTW's cmd passed everything start could not find as a program to CreateProcess, so a URL or a document failed with \"cannot find the file\". Windows' cmd splits start three ways: programs to CreateProcess, batch files to a new cmd, everything else to ShellExecuteEx. Plus what MB_TASKMODAL really disables."
---

OTW runs Windows programs on its own kernel, and its command prompt is
OTW's own `cmd.exe`: an interpreter in Rust that talks to the system only
through the Win32 API of its process (`CreateFile`, `FindFirstFile`,
`CreateProcess`, `WriteConsole`), so what it starts behaves as with any
other program. Since the default browser started working ([the UserChoice
post](2026-12-03-firefox-default-browser-userchoice.md)), the obvious test
was:

```
C:\Users\User>start https://example.com/
The system cannot find the file https://example.com/.
```

## Where it went

`start` (in `src/win32/cmd/builtins.rs`) parsed its title and switches,
then looked the first word up as a program: the current directory, then
`PATH`, with `PATHEXT`'s extensions. A URL is not found, and the code then
said, hopefully:

```rust
// Not a program: the host may still open it (a document,
// a folder, a URL).
None => (path::unquote(word), text.to_string()),
```

and passed it to the host's `start`, which on the real console host is
`CreateProcessA` with `https://example.com/` as the program. That fails
with `ERROR_FILE_NOT_FOUND`, and cmd prints the message above. `start
notes.txt` was worse: the search *finds* `notes.txt` (a name with an
extension that exists is a match), so `CreateProcessA` was asked to run a
text file and failed with `ERROR_BAD_EXE_FORMAT`.

## What Windows' cmd does

`start` is three commands in one. What decides is the file the search
finds, not whether it found one:

```mermaid
flowchart TD
    A["start [title] [/d dir] [/wait] target args"] --> B{search target:<br/>cwd, PATH, PATHEXT}
    B -- ".exe / .com" --> C["CreateProcess<br/>(new console unless /b)"]
    B -- ".bat / .cmd" --> D["CreateProcess cmd /K target args"]
    B -- "another file<br/>(notes.txt)" --> E["ShellExecuteEx<br/>full path, args, dir"]
    B -- "not found<br/>(URL, folder, missing)" --> E
    E --> F{association}
    F -- "UserChoice / ProgID" --> G["the program that opens it<br/>(hProcess for /wait)"]
    F -- "folder" --> H["a folder window, no process"]
    F -- "nothing" --> I["SE_ERR_NOASSOC<br/>ERROR_NO_ASSOCIATION"]
    F -- "no such file" --> J["SE_ERR_FNF<br/>ERROR_FILE_NOT_FOUND"]
```

Everything that is not an executable goes to `ShellExecuteEx`, which knows
about associations: a URL's scheme (the user's `UrlAssociations\https\
UserChoice`, else the `https` class), a document's extension (its ProgID's
`shell\open\command`), a folder. `/wait` still works: cmd asks for the
process with `SEE_MASK_NOCLOSEPROCESS` and waits on `hProcess` when there
is one, so `start /wait notes.txt` waits for the editor and returns its
exit code. `/d dir` becomes `lpDirectory`, the text after the target
`lpParameters`, and the title is ignored, as there is no console to name.

Two details of the parsing matter for URLs:

| Typed | Title | Target | Parameters |
|---|---|---|---|
| `start "Notes" /wait "C:\My Docs\read me.txt" -x` | `Notes` | `C:\My Docs\read me.txt` | `-x` |
| `start "C:\My Docs\read me.txt"` | `C:\My Docs\read me.txt` | (none: a new cmd) | |
| `start http://example.com/a?b=c` | | `http://example.com/a?b=c` | |

The first quoted word is always the title, which is why scripts write
`start "" "C:\path with spaces"`. And the target ends at a space or tab
only. Elsewhere cmd treats `=`, `,` and `;` as delimiters too (`echo=x`
is `echo x`), and OTW's first version used the same splitter: the unit
test for `?b=c` got `http://example.com/a?b` as the target and `c` as a
parameter.

## The fix

The interpreter's host interface (the trait both the real console host and
the in-memory test host implement) got a second way to start something:

```rust
/// Open a document, folder or URL as ShellExecuteEx does, in the
/// program associated with it. The process that opened it, when
/// there is one to wait for.
fn shell_open(&mut self, info: &OpenInfo) -> Result<Option<Process>, Error>;
```

`start` sends `.exe` and `.com` to `start`, batch files to `cmd /K`, and
everything else to `shell_open`: the found file's full path, or the word
as typed. The console host builds a `SHELLEXECUTEINFOA` in the process's
own layout (32 or 64-bit) and calls `ShellExecuteExA`, as the real cmd
does; `ERROR_NO_ASSOCIATION` (1155) became an error of its own with
Windows' text, "No application is associated with the specified file for
this operation."

OTW's `ShellExecuteEx` needed one change for this: for something it could
not open it logged "only programs are started" and *succeeded*, so a
missing file would have been silent. It now fails as Windows does: a URL
or document nothing opens with `SE_ERR_NOASSOC`/`ERROR_NO_ASSOCIATION`, a
file that is not there with `SE_ERR_FNF`/`ERROR_FILE_NOT_FOUND`. Folders
still succeed without opening anything (OTW's folder windows belong to the
shell, and a process cannot ask for one yet).

The in-memory host's `shell_open` records what it was asked and answers
from a small association table (extension or scheme to the exit code of
the program that "opens" it), which is enough to pin each behaviour
without a VM: the URL, the document found in the current directory, the
title/`/d`/`/wait`/quotes combination, the three errors, the folder, and
that programs and batch files still go the old way.

On a freshly built OTW in QEMU (no browser installed, nothing associated
with `.txt`), the same prompt now goes all the way through
`ShellExecuteExA` and back:

```
C:\Users\tester>start https://example.com/
No application is associated with the specified file for this operation.

C:\Users\tester>start C:\nothing.txt
The system cannot find the file C:\nothing.txt.

C:\Users\tester>start C:\notes.txt
No application is associated with the specified file for this operation.

C:\Users\tester>start C:\WINDOWS

C:\Users\tester>start "My title" /d C:\ http://example.com/ab=c
No application is associated with the specified file for this operation.
```

Each answer is now the shell's, not CreateProcess's: the URL and the
existing document reach the association lookup and find nothing, the
missing file is reported as missing, and the folder is accepted. (The
last line lost its `?` to the test harness's keyboard map, not to cmd.)
With a browser registered, the same `ShellExecuteEx` call opens the URL in
it, as it already did for programs that call it since the UserChoice work.

## The other one: MB_TASKMODAL

In the same area, issue #104 had made
`MessageBox(NULL, ...)` unowned, as on Windows: it gets a taskbar button
and disables nothing. That is right for the default `MB_APPLMODAL`, but
one flag changes it. `MB_TASKMODAL` (0x2000) with no owner means "this
thread's windows wait for me": Windows disables every top-level window of
the calling thread while the box is up and enables them afterwards.

```mermaid
sequenceDiagram
    participant P as Program (thread 7)
    participant U as USER32 (MessageBox)
    participant W as Windows of thread 7
    P->>U: MessageBox(NULL, text, caption, MB_TASKMODAL)
    U->>W: disable each enabled top-level window
    Note over W: already-disabled ones are left alone<br/>(they must stay disabled after)
    U->>U: run the box's modal loop
    U->>W: enable the ones it disabled (those still there)
    U->>W: activate the window that was active before
    U-->>P: IDOK
```

Only the windows that were enabled are disabled and later enabled again;
a window the program had disabled itself stays disabled, and a window
destroyed while the box was up is skipped. Child windows and other
threads' windows are not touched. Both rules are now a unit test of the
helper that picks the windows.

## What it teaches

- `start` is not "run a program". The real rule is by what the search
  finds: an executable, a batch file, or anything else, and anything else
  belongs to the shell's associations. A port that handles only the first
  case looks right until someone types a URL.
- Tokenizing is per command in cmd. The `=`/`,`/`;` delimiters that make
  `echo=` and `if a==b` work would cut a URL in two.
- A stub that succeeds ("only programs are started") hides the bug in the
  caller. Once `ShellExecuteEx` failed honestly, cmd's error messages came
  out right without any special cases.
