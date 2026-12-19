---
title: "A WriteConsoleW call that never returns: one double-width character in the last column, and what else the Windows console does at the end of a row"
date: 2026-12-19
issue: [836, 837]
tags: [kernel32, unicode, testing, debugging, ci]
description: "With ENABLE_WRAP_AT_EOL_OUTPUT off and no virtual-terminal processing, WriteConsoleW of one double-width character with the cursor in the last column did not return on Windows Server 2025, not in ten minutes. How a measurement script found it, how to keep such a probe from taking the CI job with it, and the rest of what the console does when a character does not fit."
---

A Windows console screen buffer is a grid of cells. Most characters take
one cell; East Asian wide characters and the emoji shown as pictures take
two, a leading and a trailing cell (`COMMON_LVB_LEADING_BYTE`,
`COMMON_LVB_TRAILING_BYTE` in the cell's attributes). Anything that keeps a
grid like that has to decide what happens when a two-cell character meets
the end of a row with one cell left. A program that draws its own
full-screen interface usually turns wrapping off
(`ENABLE_WRAP_AT_EOL_OUTPUT`) so that writing in the bottom right corner
does not scroll the screen, and that is where this goes wrong.

I was measuring what the console does in those cases, to reimplement it:
a Python script on a GitHub Actions `windows-latest` runner (Windows Server
2025, build 10.0.26100.34034) that makes each call through `ctypes`, reads
the cells back and prints a line. The job did not finish. It did not fail
either: it sat in the step for ten minutes until I cancelled it, twice.

## Finding the call

The script collected its lines in a list and wrote the file at the end, so
a run that never ends leaves nothing. Three changes made it tell what it
was doing:

- every line goes to a progress file and is flushed as soon as it exists,
  and the upload step runs `if: always()`;
- the line that names a call is written *before* the call;
- the step has `timeout-minutes`, so the job ends and the artifact is
  uploaded whatever the script does.

I also added a watchdog thread that, after a time limit of its own, dumps
the Python stacks with `faulthandler` and calls `os._exit(3)`. In the first
run with it the watchdog fired after its 90 seconds and wrote its dump
(main thread: inside the `WriteConsoleW` wrapper), and the step still
lasted until its five-minute limit. In the next run, where the text
written was the character alone instead of the character and a letter,
the step ended two seconds after the watchdog's minute. So the in-process way out worked once out of
twice, and I do not know what made the difference; the limit outside the
process is the one to rely on.

The progress file of that second run ended like this:

```
W 5 wide-wide 2 cursor 109,27 | end rcw 4 : 002e 002e 0020 0020 | ...
# W 1 wide-last-alone: writing
```

The call after that comment is the whole reproduction, in a buffer 110
cells wide:

```python
k.SetConsoleMode(buffer, 1)                   # ENABLE_PROCESSED_OUTPUT only
k.SetConsoleCursorPosition(buffer, at(109, y))  # the last column
k.WriteConsoleW(buffer, "中", 1, byref(done), None)   # does not return
```

Output mode 1 is `ENABLE_PROCESSED_OUTPUT` alone: no
`ENABLE_WRAP_AT_EOL_OUTPUT` (2) and no
`ENABLE_VIRTUAL_TERMINAL_PROCESSING` (4). The buffer was one the script
made with `CreateConsoleScreenBuffer`, in a console it had allocated for
itself with `FreeConsole` and `AllocConsole`, so no other process was
writing to it.

```mermaid
sequenceDiagram
    participant P as probe (python.exe)
    participant C as console host
    P->>C: SetConsoleMode(buffer, ENABLE_PROCESSED_OUTPUT)
    C-->>P: ok
    P->>C: SetConsoleCursorPosition(last column)
    C-->>P: ok
    P->>C: WriteConsoleW(U+4E2D)
    Note over C: one cell left, two needed, no wrap
    Note over C: no answer (60 s, 90 s, 10 min waited)
    Note over P: watchdog thread: stack dump, os._exit(3)
    Note over P: step ended at once in one run,<br/>at its 5-minute limit in another
```

Everything else about the same character is fine. With wrapping on, the
console puts a space in the last cell and the character at the start of
the next row. With wrapping off but virtual-terminal processing on (mode
5), it puts a space in the last cell, drops the character, and returns.
Only the combination "no wrap, no VT, double-width, one cell left, and
the text began in that last column" has no answer. I did not look inside
the console host, and I measured one Windows build; what follows from the
neighbouring cases is in the next section.

## What the console does at the end of a row

The measurements around the hang explain it. These are the rows as read
back with `ReadConsoleOutputW`, in a 110-column buffer, each starting from
a row of dots.

**Wrap on.** A double-width character with one cell left: the last cell
becomes a space (in the current colours for `WriteConsoleW`; the cell
keeps its own colours for `WriteConsoleOutputCharacterW`), and the
character goes to cells 0 and 1 of the next row.

**Wrap off, VT on (mode 5).** The cursor stops in the last column and
every further character overwrites that cell. A double-width character
with one cell left is not written; the cell becomes a space.

**Wrap off, VT off (mode 1).** This one I did not expect. When the cursor
passes the end of the row, it goes back to *the column where the current
run of characters began*: where the `WriteConsoleW` call started, or
where the cursor was after the last control character in it. Writing the
ten digits `0123456789` from six columns before the end:

| | 102 | 103 | 104 | 105 | 106 | 107 | 108 | 109 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| before | . | . | . | . | . | . | . | . |
| after `012345` | . | . | 0 | 1 | 2 | 3 | 4 | 5 |
| after `6789` | . | . | 6 | 7 | 8 | 9 | 4 | 5 |

and the cursor is left in column 108. A second `WriteConsoleW` call starts
a new run at the cursor, a backspace in the text starts one where it
leaves the cursor, and a carriage return starts one in column 0. A
double-width character that does not fit behaves the same way: a space in
the last cell, back to the start of the run, and the character is written
there.

That is the loop. If the run began in the last column, "back to the start
of the run" is the last column again, the character still does not fit,
and there is no step that makes progress. With a narrow character the
same rule just overwrites the last cell again and again, which is what a
full-screen program wants. The rule and the hang fit together; whether the
console really spins there or waits on something, I cannot tell from
outside.

## What to take from it

- If you write to a Windows console with wrapping off, either turn
  `ENABLE_VIRTUAL_TERMINAL_PROCESSING` on as well, or never let a
  double-width character be written with the cursor in the last column.
  Truncating text to the width in UTF-16 units is not enough: count cells.
- A reimplementation cannot copy this behaviour and should not. OTW's
  console does what mode 5 does (a space, the character dropped), and the
  unit test that replays the measurements leaves that call out, with a
  comment that says why.
- A probe that asks a system what it does must expect that one answer is
  "nothing, ever". Flush each result as it is made, name a call before
  making it, and put the time limit outside the process: the watchdog
  inside it ended the step in one run and not in another.
- A CI runner does have a real console to measure. The step's process had
  one (`GetConsoleOutputCP` answered), and `FreeConsole` followed by
  `AllocConsole` gave the probe one of its own, which is the safer thing to
  break.

The measurements are GitHub Actions runs 50469959640, 50470889578 and
50471533257 of the OTW repository. Runs 50469959640 and 50470889578
stopped in that call (the stack dumps say so); runs 50468674883 and
50469211181, before the progress file existed, stopped in the same step
of the same script and left nothing to read. Once the call was taken out,
the script ran to its end in twelve seconds.
