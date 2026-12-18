---
title: "lstrcmpW(\"a\", \"B\") is -1: how Windows' CompareString orders text"
date: 2026-12-18
issue: [700]
tags: [kernel32, unicode, testing, emulation]
description: "Windows' string comparison is not strcmp with a case fold: it builds a sort key in five levels, adds accents up, skips NULs, sorts hyphens last and counts digits in runs of 19. What it takes to reproduce it, pinned by 368 checks taken from tests that pass on Windows."
---

Ask Windows whether `"a"` sorts before `"B"` and `lstrcmpW` says yes, -1.
`wcscmp` says no: 0x61 is greater than 0x42. Any code that lowercases both
strings and compares code units gets `"a" < "B"` right, but then puts
`"Éclair"` after `"zebra"` (0xC9 is past every ASCII letter), `"_a"` after
`"Ab"`, and calls `"a"` and `"A"` equal where Windows says `"a"` comes
first. Programs sort list boxes, tree views and their own tables with
`CompareString` and `lstrcmp`, and a reimplementation of Win32 that
compares code units gives them a different order than Windows does.

OTW, an OS that runs Windows programs on its own kernel, did exactly that
until now: `CompareStringW` mapped each unit to lower case and compared.
This post is about what Windows actually does, and how much of it has to
be rebuilt to match it.

## Finding out what Windows does

The reference was not guessed: Wine's `dlls/kernel32/tests/locale.c` has
hundreds of `CompareString`, `LCMapString(LCMAP_SORTKEY)` and
`FindNLSStringEx` cases, and Wine's tests run on real Windows in their
CI, so each expectation is Windows' answer. A small C program
(`COLLATE.EXE`, built for x86 and x64 with llvm-mingw) runs 368 of them,
plus Microsoft's documented examples for each flag, and prints `FAIL` for
every wrong answer. Against the old code the 64-bit build failed 161 of
the first 318 checks and then died on `FindNLSString`, which did not
exist.

Some of the answers that pin the design:

| Call | Windows says | Why |
|---|---|---|
| `CompareStringW(0, "a", "B")` | less | letters first, case last |
| `CompareStringW(0, "AAA", "aaa")` | greater | small letters before capitals |
| `CompareStringW(0, "a ă", "A a")` | greater | accents count before case |
| `CompareStringW(0, "ÁBC", "ÁBC")` | equal | a mark adds to the letter before it |
| `CompareStringW(0, "a", 1, "a\0\0", 4)` | equal | NUL counts for nothing |
| `CompareStringW(0, "-o", "/m")` | greater | word sort skips the hyphen: `"o"` vs `"/m"` |
| `CompareStringW(SORT_STRINGSORT, "-o", "/m")` | less | string sort: `-` is a symbol before `/` |
| `CompareStringW(0, "Æ", "AE")` | equal | Æ expands to two letters |
| `CompareStringW(SORT_DIGITSASNUMBERS, "1230", "321")` | greater | a run of digits is a number |
| `CompareStringOrdinal("_", "a", ignore case)` | greater | ordinal ignore-case uppercases: `_` vs `A` |

## The model: a sort key in levels

Windows answers all of these the same way: each string becomes a sort key
(what `LCMapStringEx(LCMAP_SORTKEY)` returns), and the keys are compared
as bytes. The key is a sequence of levels, each ended by a byte 1, and a
later level only matters where every earlier one is equal. Wine's
`kernelbase/locale.c` reads the same layout out of Windows'
`sortdefault.nls`.

```mermaid
flowchart LR
    P["1. primary<br/>script + weight<br/>per letter/digit/symbol"] --> S1[01]
    S1 --> D["2. diacritics<br/>one byte per letter,<br/>marks added in"]
    D --> S2[01]
    S2 --> C["3. case<br/>upper, width,<br/>superscript bits"]
    C --> S3[01]
    S3 --> K["4. kana<br/>small, katakana/hiragana,<br/>half/full width"]
    K --> S4[01]
    S4 --> X["5. special<br/>hyphens, apostrophes<br/>and where they were"]
    X --> Z[00]
```

For `"Ab"` the key is the two Latin primary weights, an empty diacritic
level (trailing "no accent" weights are dropped), a case level holding
only the capital A's weight, and nothing else. `"ab"` has the same
primary level and an empty case level, so it is shorter at level 3 and
sorts first. That is the whole reason `lstrcmpW("a", "A")` is -1 and
`lstrcmpW("a", "B")` is -1 too: the case byte of `A` is never reached
when the primary bytes already differ.

Several details fall out of this layout and are easy to miss:

- **Accents are a sum.** A combining mark does not get its own element; its
  weight is added to the diacritic byte of the letter before it. So `Á` and
  `A` + U+0301 are byte-identical, and `q` + U+0307 + U+0323 equals `q` +
  U+0323 + U+0307: order does not matter. `FindNLSStringEx` relies on this
  when it finds a decomposed string inside a composed one and reports the
  length in the *source's* units.
- **Word sort is a fifth level, not a deletion.** By default the hyphen, the
  apostrophe and the C0 control characters get no primary weight; they are
  appended to the last level as (position, weight) pairs, with position
  encoded so that an earlier hyphen sorts later. `"co-op"` therefore sits
  right after `"coop"` but before `"Coop"` (case is level 3, the hyphen
  level 5). `SORT_STRINGSORT` turns them back into ordinary symbols that
  sort before every other symbol.
- **Some characters have no weight at all.** NUL, the soft hyphen, the
  zero-width and directional marks and U+FFFD produce nothing, which is why
  a counted string with trailing NULs equals the same string without them,
  and `"ABC\0"` equals `"A\0BC"`.
- **The flags remove pieces of the key.** `NORM_IGNORECASE` clears the
  upper/subscript bits of the case level, `NORM_IGNOREWIDTH` the width bit,
  `NORM_IGNORENONSPACE` drops the diacritic level and the "small kana" part
  of level 4, `NORM_IGNORESYMBOLS` drops symbols and punctuation from every
  level, `NORM_IGNOREKANATYPE` the katakana/hiragana part. Since the flags
  shape the key, `CompareString` and `LCMapString(LCMAP_SORTKEY)` with the
  same flags always agree, and OTW implements the first as `memcmp` of
  two keys built by the second.
- **Numbers come in 19-digit pieces.** With `SORT_DIGITSASNUMBERS`, a run of
  digits becomes one element: its count of significant digits, the digits
  packed two to a byte, then `0xFE` minus the number of leading zeros (so
  `"a01"` sorts before `"a1"`). After 19 digits a new number starts, so a
  30-digit number compares by its first 19 digits first.
- **Kana have their own level.** Hiragana and katakana share primary
  weights; whether a kana is small, katakana or hiragana, and half or full
  width, is compared after case, in that order. Wine's tests pin each
  ordering ("small before width", "kana type before width", "case before
  kana type").

## What it teaches

If code has to sort like Windows, outside Windows (a cross-platform file
manager that should match Explorer, a server that must order names the way
a Windows client does, a test oracle), no case fold or code-unit compare
gets there; the structure has to be levelled. The Unicode Collation
Algorithm is the nearest standard: its "shifted" variable weighting also
pushes punctuation to a late level, but it shifts *all* punctuation and
spaces, where Windows' word sort shifts only hyphens, apostrophes and
control characters and keeps `"."`, `"_"` and `" "` as primary symbols
(which is why `"_Property"` sorts before `"EndDialog"` on Windows). Treat
NUL as ignorable, sum accents rather than comparing them in order, and put
case after accents.

And the method generalises: when an emulator has to match an API's
observable behaviour, the best oracle is a test suite that runs on the
real thing. Wine's tests are exactly that for Win32. Turning them into a
guest program, running it before any change (161 failures), and then
turning each behaviour into a unit test of the comparison itself, made
the rewrite safe for every program that sorts.
