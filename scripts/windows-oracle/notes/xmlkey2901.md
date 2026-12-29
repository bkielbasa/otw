---
program: xmlkey2901.cpp
issues: [2885, 2901]
prints: "what XmlLite's IXmlReader gives for documents right and wrong (nodes, attributes, depths, lines and positions, errors, encodings, DTDs, properties, functions), and what PSPropertyKeyFromString and PSStringFromPropertyKey take and give"
kept_as:
  - crates/otw-win32-com/src/win32/propsys/testdata/propkey2885-windows.txt
  - crates/otw-win32-com/src/win32/xmllite/testdata/xmlkey2901-windows.txt
---

# xmlkey2901: `xmlkey2901.cpp`

Built and run by `xmlkey2901.yml` (copied to `.github/workflows` on a
throwaway branch `ci-2901`, deleted) on Windows Server 2025 and 2022, x64
and x86. All four jobs printed the same in each run.

| Run | What it gave |
| --- | --- |
| 52615431281 | did not build |
| 52615862831 | the documents; it ended in an access violation at SetProperty of a pointer property with a number |
| 52616490561 | everything; the kept files are from this run |

## Property keys

- PSPropertyKeyFromString zeroes the key and stores the GUID as it reads it.
  After `}`: spaces, one comma or `-`, spaces, then digits; what is no digit
  is 0 and S_OK, nothing at all E_INVALIDARG.
- PSStringFromPropertyKey writes nothing under 41 units of room.

## XmlLite

- Read without an input is an access violation.
- MaxElementDepth is 256 to start with, MaxEntityExpansion 100000.
- A text, comment, CDATA section or instruction that goes wrong inside an
  element may be given first, its error at GetValue and the next Read.
- Depth of an end tag is one more than its element's.
- xmllite.dll exports none of DllGetClassObject and its siblings.
