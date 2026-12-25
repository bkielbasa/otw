# Common controls compared three ways (#2222)

OTW's own probe programs exercise one common control each and print what
it does, line by line. The same probe runs three ways:

1. on Windows (a GitHub Actions runner): the truth, kept as test data;
2. on OTW with OTW's own DLLs (`otw-vm PROBE.exe --run`);
3. on OTW in the local native DLL diagnosis (`docs/native-dll-overrides.md`,
   `OTW_NATIVE=comctl32v5`): OTW's lower layers under a real comctl32.

`scripts/windows-oracle/threeway.py` puts every line where OTW differs
from Windows in a class: **control** when run 3 prints what Windows does
(the bug is in OTW's version of the control), **lower** when run 3 differs
too (OTW's user32, gdi32 and the like, or a function the native DLL needs
that OTW lacks: the run's `[native]` report, printed with it, says which).
Run 3 only tells the layer; tests and CI never use it, and what is kept
as test data is always Windows' output.

## The probes

`scripts/windows-oracle/`:

| probe | control |
|---|---|
| `lv2222.c` | list view: report, icon, small icon, list, LVS_OWNERDATA |
| `tv2222.c` | tree view |
| `tb2222.c` | toolbar: plain, flat, flat list, drop-down arrows |
| `sb2222.c` | status bar |
| `tab2222.c` | tab control |
| `hd2222.c` | header |
| `rb2222.c` | rebar |

All share `ctl2222.h`: a parent window that logs every WM_NOTIFY (the
control, the code by name, its structure's fields), WM_COMMAND,
WM_MEASUREITEM and WM_NOTIFYFORMAT, and while a picture is taken
WM_DRAWITEM, WM_CTLCOLOR*, NM_CUSTOMDRAW and the display-info callbacks
(those of real WM_PAINTs, whose number is the machine's, are left out);
`SEND(h, MSG, w, l)` (and `SENDP`, `SENDH`, `SENDPH` for a pointer
argument or a handle result) that prints `NAME MSG w l -> result le=N`;
and `cp_paint`, which has the control paint itself into a DIB that starts
magenta (WM_ERASEBKGND, WM_PRINTCLIENT) and describes the areas and points
the probe named by colour class (system colours, the image lists' pure
red, green and blue, the custom-draw colour, "other"), never by hash, so
that the lines hold on any machine. Each probe is built twice: without a
manifest (comctl32 version 5) and with `ctl2222v6.rc` (version 6).

### Adding a probe

1. Write `scripts/windows-oracle/NAME2222.c` (or `NAMEnnnn.c` for a new
   issue) on `ctl2222.h`: `cp_init`, `cp_create` (names and watches the
   control), a section per state (`cp_section`), messages through `SEND`,
   geometry printed from the control's own messages, `cp_area` /
   `cp_point` / `cp_paint` for pictures, `cp_click` / `cp_key` /
   `cp_focus` for input, `cp_done`. Print nothing that differs between
   runs on Windows: no handles (name them with `cp_handle`), no pointers,
   no screen coordinates, no fields Windows leaves unset (run x86 and x64
   and two Windows versions: their differences show such fields).
2. Add its name to the list in `ctl2222.yml` and `ctl2222-otw.sh`, and a
   notes file (`notes/NAME.md`, see the README).

## Running it

Windows: put `ctl2222.yml` on a throwaway branch as the README says
(`ci-NNNN`), download the artifact to a scratch folder, `sed 's/\r$//'`.

OTW (on a build host, never on CI):

    scripts/windows-oracle/ctl2222-otw.sh otw OUT/otw [PROBE...]
    OTW_NATIVE_DLLS=$HOME/natives scripts/windows-oracle/ctl2222-otw.sh native OUT/native [PROBE...]

It builds the probes with llvm-mingw (x64 and x86, both versions; the
native run takes only version 5's), builds the release runner and runs
each probe, `NAME-ARCH[-v6].txt` its output, `.err` the runner's.

Compare:

    python3 scripts/windows-oracle/threeway.py --ignore-le --dirs WINDOWS/x64 OUT/otw OUT/native
    python3 scripts/windows-oracle/threeway.py WINDOWS/lv2222-x64.txt OUT/otw/lv2222-x64.txt OUT/native/lv2222-x64.txt

`--ignore-le` leaves out the `le=N` of each message (the last error
after a control's message, which programs do not read); `--equal` lists
the equal lines as well; `--self-test` tests the script.

## What is kept

The Windows lines that a unit test replays are kept as test data next to
the test (`crates/otw-win32-comctl/src/win32/testdata/NAME-windows.txt`),
named in the probe's notes; the unit tests drive OTW's control alone.
