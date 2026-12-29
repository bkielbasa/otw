---
program: propv2773.cpp
issues: [2773]
prints: "what PropVariantToString, PropVariantToStringAlloc, PropVariantToGUID and PropVariantToUInt32 give for each type of PROPVARIANT (numbers, text, times, GUIDs, vectors, SAFEARRAYs, by reference), and what a buffer too small is left with"
kept_as:
  - crates/otw-win32-com/src/win32/propsys/testdata/propv2773-windows.txt
---

# propv2773: `propv2773.cpp`

Built and run by `propv2773.yml` (copied to `.github/workflows` on a
throwaway branch `ci-2773`, deleted) on Windows Server 2025 and 2022, x64
and x86. The program's header says how a value is written; OTW's test
makes the same values from the same text.

| Run | What it gave |
| --- | --- |
| 52565157809 | the first list of values |
| 52566178333 | those, more doubles, arrays and text that is nearly a number |
| 52566719068 | the final list; 174 lines of it kept |

Server 2025 and 2022 gave the same. x86 and x64 differ only for -0, inf
and -inf as text.

What it showed:

- **Every out is cleared first**: an empty string, a NULL pointer, a zero
  GUID, 0; a failure leaves it so.
- **A buffer too small keeps what fits**, ended with a zero, and the call
  gives 0x8007007A.
- VT_EMPTY and VT_NULL are an empty string, a zero GUID and 0, with S_OK.
- A number out of a UINT32's range is 0x80070216 from an integer and
  0x8002000A from a double; a double is rounded, a half to the even one.
- A BLOB as text has one byte from beyond its end, another each time: not
  kept, and not copied.
- A VT_LPWSTR of NULL as text and a VT_CLSID of NULL as a GUID are access
  violations.
