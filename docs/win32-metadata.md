# Which arguments are pointers: the Win32 metadata table

`scripts/win32-metadata/x64-args.txt` (#2123) says, for each function
of a DLL OTW serves, which arguments are pointers, handles or
pointer-sized on x64. `scripts/pointer-args.py` uses it to list the
functions OTW implements whose pointer arguments a 64-bit program's call
may still cut to 32 bits (the pointer rounds, #2028).

## Where it comes from

Microsoft publishes the Win32 API's signatures as machine-readable
metadata: <https://github.com/microsoft/win32metadata>. Its README's
Licensing section puts the metadata assemblies (`Windows.Win32.winmd`)
and the tooling under the MIT License; the Windows SDK headers and IDL
files in that repository and in its NuGet package stay under the Windows
SDK licence. The NuGet package
(`Microsoft.Windows.SDK.Win32Metadata`) names the SDK licence file as
its licence because it carries those headers too.

The table is generated from `Windows.Win32.winmd` of release
v71.0.60-preview by `scripts/win32-pointers.py`, which reads the
ECMA-335 tables with the Python standard library. It keeps only names,
argument positions and kinds: no documentation text and no other part
of the metadata. The winmd is not kept in the repository. The table's
header carries the MIT notice.

## The letters

One per argument, then the return value's (`-` void):

| letter | meaning |
|---|---|
| `p` `o` `b` | a pointer the function reads, writes, or both (the metadata's `[In]`/`[Out]`) |
| `s` | a structure by value of more than 8 bytes: x64 passes its address |
| `h` | a handle or other pointer-sized typedef (HWND, HANDLE, LPARAM, WPARAM, LRESULT) |
| `z` | a pointer-sized integer (SIZE_T, ULONG_PTR, INT_PTR) |
| `v` | a structure by value of up to 8 bytes (in a register) |
| `q` | a 64-bit integer |
| `i` | an integer of 32 bits or less (enums, BOOL) |
| `f` | a float or a double |

`void*` handles (HINTERNET) are `p` in the metadata: a handle OTW never
dereferences shows up among the pointers.

## Regenerating

Download the `.nupkg` of a release from
<https://github.com/microsoft/win32metadata/releases> (a zip), take
`Windows.Win32.winmd` out, and run

    scripts/win32-pointers.py PATH/Windows.Win32.winmd --version VERSION

It writes only the DLLs `scripts/api-inventory.py builtin-dlls` lists,
and with the table two more, from the same winmd:

- `x86-args.txt` (#2127): how many stack dwords each function's
  arguments take on x86 and who pops them (`s` stdcall, `c` cdecl, `v`
  varargs), only where that is not one stdcall dword per argument of
  `x64-args.txt` (a double, a 64-bit integer or an 8-byte structure by
  value takes two, a larger structure by value all of its own; `- -` a
  function x86 does not have).
- `x64-structs.txt` (#2125): the x64 and x86 sizes and field offsets of
  the structures the functions OTW implements take by pointer and of
  those OTW's layouts name (`x64::MSG`), a structure or union held
  inside another as `NAME.FIELD.INNER`. A structure the metadata has one
  of per architecture (TBBUTTON, SHELLEXECUTEINFOW, whose x86 form is
  packed to bytes) is each architecture's own.

## Argument counts (#2127)

`src/leaves/arg_counts_tests.rs` asks OTW's real chains
(`SystemCalls::arg_count` and `arg_count64`, all DLL families
registered) the count of every function of the two tables and fails on
one that is not the metadata's: a 32-bit stdcall function's stack
dwords (what it pops: a wrong count moves the program's stack pointer),
a 64-bit call's arguments. cdecl and varargs functions pop nothing and
are not compared on x86. With `OTW_ARG_COUNTS_OUT=FILE` it writes the
counts, and

    scripts/arg-counts.py --counts FILE     # writes arg-count-diffs.txt
    scripts/arg-counts.py --check           # every difference allowed or an issue's

`arg-counts-allowed.txt` has the differences that stay, each with its
reason (a 64-bit catch-all that reads more slots than a call has) or the
issue that is to fix it.

## Structure layouts (#2125)

    scripts/struct-offsets.py               # the differences, what was compared
    scripts/struct-offsets.py --check
    scripts/struct-offsets.py --uncompared  # the structures read by literal offsets

compares the layouts OTW's sources state mechanically with the table:
x64.rs's `const NAME: Layout = Layout::new(&[P, D, ...])` helpers (each
field has to start where one of the metadata's does and end where one
ends, in both processes) and the `NAME_SIZE`/`NAME_SIZE64` constants.
The handlers' literal offsets (`va + 24`, `if x64 { 48 } else { 28 }`)
cannot be read so; `--uncompared` lists the structures that have only
those. `struct-offsets-allowed.txt` has the differences where OTW is
right.

`tests/win32_metadata.rs` runs the scripts' self-tests and both
`--check`s with the workspace's tests.

## Using it

    scripts/pointer-args.py                 # top 30 and the count by file
    scripts/pointer-args.py --imports FILE  # ranked by programs importing them
    scripts/pointer-args.py --names         # every unguarded one
    scripts/pointer-args.py --disagree      # where the metadata and OTW differ
    scripts/pointer-args.py count-imports PATH... --out FILE

`count-imports` reads the PE files under the paths (as
`api-inventory.py scan` does) and counts, per function, the 64-bit
programs importing it; its output stays out of the repository.

A function counts as guarded when it is in `high-pointer-guard.py`'s
GUARDED or x64.rs's `split_args`. An arm reads an address cut when it
uses `args[N]`, `p(N)`, `a[N] as u32` or `arg(N) as u32` at a position
the metadata calls an address. It is not counted when the enclosing
function declares `args: &[u64]` or a `let p =` without `as u32` (dsound's
`let p = arg`). The arms only a 32-bit program reaches are left out, as
`high-pointer-guard.py --all` leaves them out. `--disagree` lists the
guarded arms that check an address for NULL on its low half but read it
whole (a RECT at 0x8_0000_0000 was taken for NULL), and the guarded
functions with an address argument still read cut somewhere. Those are
leads to check by hand, not proven bugs.
