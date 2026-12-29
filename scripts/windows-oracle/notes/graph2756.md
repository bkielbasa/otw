---
program: graph2756.cpp slots2756.py
issues: [2756]
prints: "What DirectShow's filter graph manager, memory allocator, system clock, filter mapper and seeking pass-through answer, and what the graph calls on a program's filters to connect, run, pause, stop and seek them (#2756)"
kept_as:
  - crates/otw-win32-com/src/win32/quartz/testdata/graph2756-play.txt
  - crates/otw-win32-com/src/win32/quartz/testdata/graph2756-two.txt
  - crates/otw-win32-com/src/win32/quartz/testdata/graph2756-slots.txt
---

# graph2756: `graph2756.cpp` and `slots2756.py`

| Program | Prints | Kept as |
| --- | --- | --- |
| `graph2756.cpp ROUND` (built and run by `graph2756.yml` on a branch of its own), 32- and 64-bit | A source and a renderer of the probe's own, which log every call. `graph`: which interfaces an empty graph has and what each method answers. `play`: AddFilter's names, connecting, Pause, Run, seeks, rates, events, a renderer that is not ready, Stop. `playclock`: the same with a clock in the renderer. `two`: two streams of different lengths. `alloc`, `clock`, `mapper`, `pass`: the allocator and its samples, the system clock's advises, a search of the registered filters, the seeking pass-through. Every class aggregated too | `playclock` and `two` as `graph2756-play.txt` and `graph2756-two.txt`, without the questions the graph asks its filters; the other rounds are quoted by the tests of `quartz/` |
| `slots2756.py` (writes a C program from the SDK's names) | The IID and the vtable slots of each interface | `graph2756-slots.txt`, one line an interface |

Run 52491452954 (2026-12-29, Windows Server 2025 and 2022, x86 and x64: the
same but for times).

- Rounds `play` and `playclock` end in a crash of the probe's own: it gives
  EC_ACTIVATE a number where the graph takes a filter. What comes after it
  (more events, RemoveFilter while the graph runs) is not measured.
- After both streams of round `two` had ended, Stop sought the renderers to
  the end of the longer one; after the one stream of `play` had ended, to
  where the clock was. OTW does the latter in both cases, so the last lines
  of `two` are not kept.
- `play` and `playclock` print `SetTimeFormat frame hr=0`, as the probe's
  renderer takes frames. OTW's graph counts in media time only and refuses.
