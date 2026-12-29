---
program: streams2772.cpp vtbl2772.py
issues: [2772]
prints: "Windows.Storage.Streams' DataWriter, InMemoryRandomAccessStream and RandomAccessStreamReference: factories, interfaces, names, the bytes each Write method puts down, storing, detaching and closing, reads, seeks, clones and parts of a stream; the interfaces' method order from the SDK's headers"
kept_as:
  - crates/otw-win32-com/src/win32/streams/tests.rs
---

# streams2772: `streams2772.cpp`, `vtbl2772.py`

Built and run by `streams2772.yml` (copied to `.github/workflows` on a
throwaway branch `ci-2772`, deleted) on Windows Server 2025 and 2022, x64
and x86, in a single-threaded and a multithreaded apartment: all the same.

| Run | What it gave |
| --- | --- |
| 52566176082 | three parts cut short by access violations (NULL outs, one byte at NULL), since taken out |
| 52566720349 | every part |
| 52568113598 | those, and the vtables' method order; its values are the test's |

What it showed:

- **A writer let go, or closed, closes the stream it still has**: the
  stream's size is then RO_E_CLOSED. A program calls DetachStream first.
- A writer without a stream answers StoreAsync and FlushAsync with
  0x800710DD.
- FlushAsync does not store: what was written stays with the writer.
- WriteString counts bytes in UTF-8 and characters in UTF-16; an encoding
  that is none is taken by put_UnicodeEncoding and refused (E_UNEXPECTED)
  when a string is written.
- Reading more than the buffer holds is an operation that failed with
  E_INVALIDARG, not a call that did.
- RandomAccessStreamReference has no ActivateInstance (0x80040111), and
  each OpenReadAsync gives a stream with a position of its own.
