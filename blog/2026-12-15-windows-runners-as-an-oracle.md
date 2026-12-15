---
title: "Asking real Windows: hosted CI runners as an oracle for undocumented behaviour"
date: 2026-12-15
issue: [325, 418]
tags: [testing, gdi, d3d11, ci, reverse-engineering]
description: "Without a Windows machine, a temporary GitHub Actions workflow ran small probes on windows-latest and printed their results as Rust test data. They showed that WidenPath's real output looks nothing like Wine's, and what the four undocumented words of an SM5 RDEF type hold."
---

When you reimplement an API, sooner or later you need to know what the
real one does in a case nobody wrote down. The usual sources are the
documentation, Wine's source and Wine's conformance tests. When all three
are silent, you need the real thing. OTW is developed on Linux and macOS
machines only, with no Windows install anywhere, and two open questions
had sat for days because of that:

- **`WidenPath`** (GDI): which points does it put in the path? Wine's
  `PATH_WidenPath` makes up an answer, and Wine's test only checks that the
  result has "more than six points".
- **`D3DReflect` on shaders with `interface` and `class`**: a shader model
  5 type record in the RDEF chunk has four words that Wine reads as
  "unknown" and skips. Nothing says what they are.

Hosted CI has Windows. GitHub's `windows-latest` runner comes with Visual
Studio, the Windows SDK (so `fxc.exe` and `d3dcompiler_47.dll`) and, of
course, a real `gdi32.dll`. It is free for public repositories. So the
plan was to treat it as a test oracle: run small probe programs on it,
have them print what Windows did, and turn that into unit tests.

## The setup

The workflow cannot go on the main branch: it would run on every push,
and it is not a check, it is a one-off measurement. It goes on a branch of
its own, triggered by a push to that branch (`workflow_dispatch` would need
the file on the default branch first):

```mermaid
sequenceDiagram
    participant Dev as Developer (Linux)
    participant GH as GitHub
    participant Win as windows-latest runner
    Dev->>GH: push branch ci-418 (probes + workflow)
    GH->>Win: run the job
    Win->>Win: cl widenpath.c, run it
    Win->>Win: fxc *.hlsl, cl reflect.cpp, run it on each blob
    Win->>GH: upload out/ as an artifact
    Dev->>GH: gh run download
    Dev->>Dev: commit the output as test data, delete the branch
```

Three things made it pay off:

1. **The probe prints source code, not a log.** `widenpath.c` writes
   a Rust array of cases, each with its inputs and Windows' points:

   ```rust
   Case {
       name: "l4_flat_miter",
       pen: Pen::Ext, style: 0x12200, width: 4, miter: 0,
       map: Map::None, figure: Figure::Polyline,
       points: &[(10, 10), (20, 10), (20, 20)],
       windows: Ok(&[
           (10, 8, 6), (10, 12, 2), (20, 12, 2), (20, 10, 2), (18, 10, 2), (18, 20, 2),
           (22, 20, 2), (22, 10, 2), (22, 8, 2), (20, 8, 3)
       ]),
   },
   ```

   The test `include!`s the file, replays every case through the
   emulated API and compares. Adding a case means adding a line to the C
   table and rerunning; there is no hand transcription to get wrong.
2. **The probe for an API that returns objects prints a walk, and the
   test does the same walk.** `reflect.cpp` calls `D3DReflect` and walks
   every buffer, variable and type in a fixed order, printing each
   answer. OTW's unit test drives OTW's `ID3D11ShaderReflection` through
   the same calls in the same order, builds the same text, and compares the
   two strings line by line. One diff shows every disagreement.
3. **Run it twice.** The second run (with more cases) gave byte-identical
   DXBC and identical points for every case already there, so the output
   is deterministic and safe to pin.

Small things that bit: a C enum member named `RECT` collides with
`windows.h`; `GetVersionEx` reports 6.2 to a program without a manifest
(use `RtlGetVersion`); the artifacts come back with CRLF line ends.

## What WidenPath really makes

Wine widens a figure into two outlines and leaves the inside of a corner
out. Windows does something else. For an L-shaped polyline
(10,10) → (20,10) → (20,20) with a 4-wide flat-capped, mitred pen, the
points above trace this, one closed figure:

```mermaid
flowchart LR
    A["(10,8) start cap,<br/>left side"] --> B["(10,12) start cap,<br/>right side"]
    B --> C["(20,12) right side<br/>to the corner"]
    C --> D["(20,10) the vertex<br/>itself"]
    D --> E["(18,10) next line's<br/>right side"]
    E --> F["(18,20) end cap,<br/>right"]
    F --> G["(22,20) end cap,<br/>left"]
    G --> H["(22,10) left side<br/>back"]
    H --> I["(22,8) mitre"]
    I --> J["(20,8) first line's<br/>left side, close"]
```

The rules, all confirmed across the 77 cases:

| | Wine's `PATH_WidenPath` | Windows |
| --- | --- | --- |
| open figure | two figures (one per side) | one closed figure: start cap, right side, end cap, left side back |
| closed figure | two figures, not closed | two closed figures: right side forward from the second vertex, left side backward from the first |
| inside of a corner | the two offsets | first line's end, **the vertex**, second line's start |
| square cap | corners 45° ahead of the end | half a width past the end |
| dashed geometric pen | dashes ignored | every dash its own figure, joined across corners, caps on each |
| pen width under a scaling mapping | device units | logical units: a 2× mapping doubles the outline's width |
| odd width (1, 3, 5) | | the side offsets are ±w/2 rounded half up, so the +x/+y side gets the extra pixel |

The vertex on the inside of each corner is the surprising part: the
outline runs into the corner point and back out, so the polygon overlaps
itself there. Filled with the winding rule it covers exactly the stroke;
anyone who treats `WidenPath`'s output as a simple polygon (for example to
offset it again) has to cope with that.

Lines along the axes, their caps and corners now come out of OTW point for
point. Two things are left approximate, on purpose: diagonal sides can be
a pixel off (Windows does not round a side's offset to the nearest: a
diagonal side 2.4 pixels out lands 3 out on one side and 2 on the other),
and round caps and joins use OTW's own arc points. For those the test
compares the pixels the outlines cover instead of the points.

## What the four words of an SM5 RDEF type are

The probe compiled four shaders with fxc, for example

```hlsl
interface ILight { float3 Shade(float3 n); };
class Directional : ILight { float3 direction; float3 colour; ... };
class Spot : Directional { float cone; ... };
ILight g_lights[3];
```

and `D3DReflect` reported each type's `GetSubType`, `GetBaseClass`,
`GetNumInterfaces` and `GetInterfaceByIndex`. Lining those answers up with
the raw RDEF bytes leaves no doubt about the four "unknown" words of a
36-byte model 5 type record:

| Offset | Word | Seen as |
| --- | --- | --- |
| 0 | class \| type << 16 | `Class`, `Type` |
| 4 | rows \| columns << 16 | |
| 8 | elements \| members << 16 | |
| 12 | offset of the member list | |
| **16** | **offset of the subtype** | an interface pointer's interface (`GetSubType`) |
| **20** | **offset of the base class** | `GetBaseClass` (its fields are also the member `$super`) |
| **24** | **number of interfaces** | `GetNumInterfaces` (a class's own, not its base's) |
| **28** | **offset of a list of type offsets** | `GetInterfaceByIndex` |
| 32 | offset of the name | `Name` |

Other details that only the oracle could give:

- Interface variables live in a constant buffer named `$ThisPointer` of
  type `D3D_CT_INTERFACE_POINTERS`; their offset and size count interface
  slots, not bytes (`g_lights[3]` is offset 0 size 3, the next one offset
  3), and `GetInterfaceSlot(i)` is offset + i, or `UINT_MAX` past the end.
- An interface variable's type is `D3D_SVC_INTERFACE_POINTER` /
  `D3D_SVT_INTERFACE_POINTER`, 1×4; its subtype is the interface itself,
  `D3D_SVC_INTERFACE_CLASS`, 1×0.
- `ImplementsInterface` is true for a class whose base class implements
  the interface, false for the pointer type, and false for an interface
  asked about itself.
- Each reference gets its own reflection object: the same interface
  reached through two classes is two different pointers, though `IsOfType`
  says they are the same type.

## What it teaches

- If the API you emulate runs on a hosted CI image, you have an oracle,
  even with no license or machine of your own. It suits deterministic,
  headless APIs: GDI paths, compilers, file formats, reflection. It does
  not suit anything that needs a GPU or a desktop session.
- Make the probe emit the test data in the language of the tests, and
  keep the probe in the repository next to its output, with the command to
  rerun it. The data then stays reproducible rather than a pasted log.
- For object-returning APIs, print a canonical walk and make the emulation
  print the same walk; string equality is a very cheap and very strict
  test.
- Check the "obvious" reference implementation against it. Here the
  well-known open-source behaviour (Wine's) was wrong in shape, not only in
  details, and the hand-derived unit tests written from it had pinned the
  wrong answer.
