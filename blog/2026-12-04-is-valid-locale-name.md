---
title: "IsValidLocaleName and FlsGetValue2: which locale names Windows knows, and a getter that leaves the last error alone"
date: 2026-12-04
issue: [114]
tags: [firefox, kernel32, unicode, testing]
description: "Two more functions Firefox looks up late in its start. One needed data: the 1,086 locale names Windows 10 knows are CLDR's, generated into a sorted table from the Unicode consortium's JSON. The other is FlsGetValue minus one instruction."
---

OTW is an operating system that runs unmodified Windows programs on its own
kernel by reimplementing the Win32 API. After #108 added the functions
Firefox looks up with `GetProcAddress` at start, a longer run (150 seconds,
`OTW_TRACE_MODULES=1`) showed two more, asked for later:

```
1 GetProcAddress(0xfff10000, IsValidLocaleName) not found
1 GetProcAddress(0xfff10000, FlsGetValue2) not found
```

Both have fallbacks in Firefox, so nothing visibly broke. Both are cheap to
add badly and worth adding well.

## FlsGetValue2: the last error is part of the contract

`FlsGetValue2` arrived in Windows 11 24H2. It is `FlsGetValue` that does
not write the thread's last error. That sounds like nothing, but it is the
reason the function exists: code that reads a fiber-local value in the
middle of reporting a failure (a CRT's `errno` machinery, a logging hook)
must not wipe the `GetLastError` value it is about to report. `FlsGetValue`
sets the last error to 0 on success; `FlsGetValue2` leaves it.

In a 64-bit OTW process the TLS getters are not system calls at all: they
are a few bytes of machine code bound into the program's import table, reading
the slot from the TEB (`gs:[0x1480 + index*8]`) and writing the last error
at `gs:[0x68]`. `FlsGetValue2` is the same code without the two stores:

```mermaid
flowchart LR
    A[index < 64?] -- yes --> B["rax = gs:[0x1480 + index*8]"]
    B --> C1["FlsGetValue: gs:[0x68] = 0"] --> R[ret]
    B --> R2[FlsGetValue2: ret]
    A -- no --> D1["FlsGetValue: gs:[0x68] = 87, rax = 0"] --> R
    A -- no --> D2[FlsGetValue2: rax = 0] --> R2
```

A unit test runs both under an emulated CPU, sets the TEB's last error to
99 first, and checks that `FlsGetValue2` leaves 99 there both for a good
index and for a bad one.

## IsValidLocaleName: "valid" needs a list

`IsValidLocaleName(L"pl-PL")` is TRUE. (Correction: this post first said
that `IsValidLocaleName(L"pl_PL")` and `IsValidLocaleName(L"xx-YY")` are
FALSE, which is wrong: measured later on Windows Server 2025 and 2022
(2026-12-25), both are TRUE: `pl_PL` is taken as `pl-PL`, and
any well-formed name is a valid locale there, with the identifier `0x1000`.
What Windows refuses is a name that is not well formed, such as one with a
space in it.) A function that said TRUE to
everything would let a program pick a locale Windows would have refused,
and one that knew only `en-US` would push every non-English user to a
fallback. OTW had neither the list nor the data: `LocaleNameToLCID` answered
`0x409` for any name.

Where does Windows' list come from? Since Windows 10, the locales Windows
knows are the Unicode consortium's CLDR (Common Locale Data Repository)
locales, plus a few Windows-specific names that Microsoft's [MS-LCID]
specification lists: alternate sort orders (`de-DE_phoneb`,
`zh-TW_radstr`), pseudo-locales for localization testing (`qps-ploc`), and
Chinese locales named by region only (`zh-CN` rather than `zh-Hans-CN`).

So the table is generated, not typed. `scripts/gen-locale-names.py`
downloads three files from a pinned CLDR JSON release (46.0.0) and its
license (Unicode License v3, permissive and GPL-compatible, whose notice
goes into the generated file):

```mermaid
flowchart TB
    A["availableLocales.json (full):<br/>en, en-GB, zh-Hans, sr-Latn, ..."] --> U[union]
    D["defaultContent.json:<br/>en-US, de-DE, zh-Hans-CN, ..."] --> U
    U --> Z["zh-Script-RR → zh-RR<br/>when RR's likely script is Script<br/>(likelySubtags.json)"]
    W["[MS-LCID]: sort orders,<br/>pseudo-locales"] --> S
    Z --> S["sorted without case,<br/>root / und removed"]
    S --> F["src/win32/nt6/locale_names.rs<br/>1,086 names, 13 KB"]
```

The second file is the one that is easy to miss. CLDR does not list
`en-US` among its available locales: `en-US` has no data of its own, it is
the *default content* of `en`. The same holds for `de-DE`, `fr-FR` and
hundreds more, exactly the names programs ask about most. Without
`defaultContent.json`, `IsValidLocaleName(L"en-US")` would have been FALSE.

The lookup is a binary search with ASCII case folding over the table,
which is sorted the same way (locale names are case-insensitive on Windows:
`EN-us` is valid). `""`, `LOCALE_NAME_INVARIANT`, is valid; a NULL pointer is
not; the last error is not touched. Unit tests pin the table's order and
the answers for names Windows knows (`es-419`, `ca-ES-valencia`,
`sr-Latn-RS`, `de-DE_phoneb`) and does not (`en_US`, `en-XX`, `root`).

## What it teaches

"Is this a valid X" is a data question dressed as a function. The right
answer is usually an open dataset and a small generator kept next to the
code, so that the table can be regenerated and checked against its source
rather than trusted. For locales that dataset is CLDR, and reading it
correctly means knowing that its list of "available" locales leaves out the
most common names on purpose.
