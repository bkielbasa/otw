---
title: "A font collection that calls back: Firefox's bundled emoji font and DirectWrite's custom loaders"
date: 2026-12-11
issue: [249]
tags: [directwrite, firefox, debugging, testing]
description: "Firefox builds a DirectWrite collection of its bundled Twemoji font nine times a minute, through a loader whose enumerator calls back into the factory. OTW answered E_NOTIMPL, and its stub wrote a null pointer to the address named by the key's size."
---

Firefox ships one font of its own, `fonts\TwemojiMozilla.ttf` in its
program folder, so emoji look the same on every Windows. It hands the file
to DirectWrite through a *custom font collection*: an
`IDWriteFontCollectionLoader` of its own, registered with the factory, and
`IDWriteFactory::CreateCustomFontCollection`. Under OTW every one of those
calls failed:

```
[dwrite] Factory.CreateCustomFontCollection is not implemented
```

nine times in a 100-second headless run of 32-bit Firefox (#249). Firefox
falls back to the system collection, so nothing crashed, but its own font
was never there.

## What the call does

A custom collection inverts the usual direction of a COM API: DirectWrite
does not open files itself, it asks the program for them. The factory calls
the loader the program registered for an enumerator, walks the enumerator
for `IDWriteFontFile` objects, and reads each file through whatever
`IDWriteFontFileLoader` that file names. Wine's `dlls/dwrite`
(`dwritefactory_CreateCustomFontCollection`, `create_font_collection`) does
exactly this, and is what OTW's version follows: an unregistered loader is
`E_INVALIDARG`, a failing `GetCurrentFontFile` fails the whole collection
with its HRESULT, and a file given twice (same loader, same key) is added
once.

The trace of a 64-bit run with the new code showed something the Wine
source only hints at: Firefox's enumerator does not hand back files of its
own. From inside `CreateCustomFontCollection`, it calls straight back into
the factory:

```
[dwrite] Factory.RegisterFontCollectionLoader
[dwrite] Factory.CreateCustomFontCollection
[dwrite] Factory.CreateFontFileReference
[dwrite] custom collection of 1 files: [("C:\\Program Files\\Mozilla Firefox\\fonts\\TwemojiMozilla.ttf", 1474284)]
[dwrite] Factory.UnregisterFontCollectionLoader
```

```mermaid
sequenceDiagram
    participant FF as Firefox (gfx)
    participant F as OTW IDWriteFactory
    participant L as Firefox collection loader
    participant E as Firefox enumerator
    FF->>F: RegisterFontCollectionLoader(L)
    F->>L: AddRef
    FF->>F: CreateCustomFontCollection(L, key)
    F->>L: CreateEnumeratorFromKey(factory, key)
    L-->>F: E
    loop each file
        F->>E: MoveNext(&more)
        F->>E: GetCurrentFontFile(&file)
        E->>F: CreateFontFileReference("C:\Program Files\Mozilla Firefox\fonts\TwemojiMozilla.ttf")
        Note over F: nested call: the factory is<br/>inside its own method
        F-->>E: IDWriteFontFile (OTW's)
        E-->>F: file
        F->>F: read file once, Release(file)
    end
    F->>E: Release
    F-->>FF: IDWriteFontCollection ("Twemoji Mozilla")
    FF->>F: UnregisterFontCollectionLoader(L)
    F->>L: Release
```

So the factory is re-entered while it is building the collection: OTW's
dispatcher must not hold any of its process state borrowed across the call
into the program's code, and the nested `CreateFontFileReference` must
accept a path that is not in the fonts folder. OTW's version only knew
files of `C:\WINDOWS\FONTS` by name, and answered any other path with an
error code that was not even the right one (below).

Firefox also does not keep the collection: it registers the loader, builds
the collection, and unregisters, each time it wants it: nine times in the
first minute of the 64-bit run. A file read through a path is now kept by
that path, so the 1.4 MB font is read from disk once.

## One fonts database per set

OTW's DirectWrite objects were indices into the one system font database:
`Font(face)`, `Family(family)`, `File(file)`, all into `fonts::db()`. A
custom collection's fonts are not in it. Rather than a second kind of every
object, each object now carries the *set* its indices are into: set 0 is
the system's, and each custom collection (or file the program named) gets a
`FontDb` built from bytes, with nothing on disk. Everything that resolved a
face through the system database resolves it through the object's set, so
`GetFontFamily`, `CreateFontFace`, `TryGetFontTable`, glyph-run analyses
and the GDI interop work unchanged on Twemoji. A face from one collection
asked of another (`GetFontFromFontFace`) is `DWRITE_E_NOFONT`, as on
Windows.

| Object | Before | After |
|---|---|---|
| `Font`, `Face`, `Family` | face/family index into the system fonts | index into the object's set |
| `File` | system file index, key = 4 bytes | index into its set; local key = file + set (8 bytes), or the program's own key |
| `GetLoader` | always OTW's local loader | the program's loader (with a reference) for its files |
| Program's file loaders | ignored, `S_OK` | registered once with `AddRef`, `DWRITE_E_ALREADYREGISTERED` twice |

## A program's own stream, 32-bit

When the file object is the program's, OTW reads it the way DirectWrite
does: `GetReferenceKey`, `GetLoader`, `CreateStreamFromKey`, the stream's
`GetFileSize`, one `ReadFileFragment` of the whole file,
`ReleaseFileFragment`, `Release`. In a 32-bit process those are `stdcall`
and `ReadFileFragment(&start, UINT64 offset, UINT64 size, &context)` takes
its two 64-bit numbers in two stack slots each, low half first: seven
slots, `this` included. The same split was already there in the other
direction (a 32-bit program calling OTW's own stream); calling the program's
needs it built by hand.

## What the old stub did

The `E_NOTIMPL` stub was not harmless. Before failing, it set the caller's
out pointer to null, at argument 3, which for
`CreateCustomFontCollection(loader, key, keySize, &collection)` is
`keySize`, not `&collection`. Every call wrote four zero bytes to the
address equal to the key's size. Firefox's keys are a few bytes long, so
the write aimed at the first page, which no Windows process has mapped (OTW
writes through a helper that ignores a failed write, so nothing showed);
with a key of 64 KiB or more it would have overwritten whatever the
program had mapped there.

And two of the DirectWrite errors OTW returned were off by a few:
`0x8898500A` for a missing file (that is
`DWRITE_E_TEXTRENDERERINCOMPATIBLE`; `DWRITE_E_FILENOTFOUND` is
`0x88985003`) and `0x88985004` for a file with no such face
(`DWRITE_E_FILEACCESS`; `DWRITE_E_FILEFORMAT` is `0x88985000`). Both now
come from the table in Wine's `winerror.h`.

## Tests

The Firefox runs found the behaviour; unit tests keep it, with no Firefox
and no VM. A fake program in `dwrite.rs`'s tests puts a collection loader,
an enumerator, file objects, a file loader and a stream in memory, each
method at an address its `call_guest_at` recognises, recording calls and
`AddRef`/`Release` counts:

- the collection holds the enumerated files grouped into families
  (Caladea's two weights, Gelasio), each file read once through one stream,
  every stream, file and the enumerator released, and the face's tables are
  the file's bytes;
- the 32-bit version: four-byte pointers, `ReadFileFragment`'s offset and
  size split into low and high slots;
- files the enumerator made with OTW's own factory read nothing of the
  program's, and their keys round-trip through OTW's local loader;
- the Firefox case: a bundled font read from its path once, found again by
  its key's path, its face made;
- registration rules and the failing enumerator.
