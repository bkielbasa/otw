/* What Windows answers for functions of NTDLL and KERNEL32 a conformance
 * run found OTW lacking (#2255, #2260): NTDLL's counted strings, integer
 * conversions, GUID text, code page conversions, CRC, random numbers,
 * bitmaps, time fields, environments, DOS path conversions, loader
 * queries, timer resolution, completion ports, thread suspend counts and
 * the worker pool's Rtl names; KERNEL32's _hread, date and time format
 * enumeration, FoldString, idle cycle times, DefineDosDevice, comm
 * configuration, resource updates, ReplaceFile and a few that only fail.
 *
 * Each line is `section name case: values`. Nothing that changes from run
 * to run is printed (handles, addresses, times): only whether they are
 * what they should be.
 *
 * cl /nologo /W3 /MT conf2255.c   (x64 and x86)
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <string.h>

#pragma comment(lib, "advapi32.lib")

typedef LONG NTSTATUS;
typedef struct { USHORT Length, MaximumLength; char *Buffer; } ASTR;
typedef struct { USHORT Length, MaximumLength; WCHAR *Buffer; } USTR;
typedef struct { ULONG SizeOfBitMap; ULONG *Buffer; } BITMAP_;
typedef struct { ULONG Start, Count; } RUN;
typedef struct { short Year, Month, Day, Hour, Minute, Second, Milliseconds, Weekday; } FIELDS;

static HMODULE ntdll, kernel32;
/* A call's result, taken before the line that prints it and what the call wrote. */
static ULONG st;
static int rc;
#define NT(ret, name, args) ret (NTAPI *name) args = (ret (NTAPI *) args)GetProcAddress(ntdll, #name)
#define K32(ret, name, args) ret (WINAPI *p##name) args = (ret (WINAPI *) args)GetProcAddress(kernel32, #name)

/* A buffer's characters: printable ASCII as they are, others \xNN / \uNNNN. */
static void bytes(const char *p, int n)
{
    int i;
    for (i = 0; i < n; i++) {
        unsigned char c = (unsigned char)p[i];
        if (c >= 0x20 && c < 0x7F && c != '\\') putchar(c); else printf("\\x%02X", c);
    }
}
static void wides(const WCHAR *p, int n)
{
    int i;
    for (i = 0; i < n; i++) {
        if (p[i] >= 0x20 && p[i] < 0x7F && p[i] != '\\') putchar((char)p[i]); else printf("\\u%04X", p[i]);
    }
}
static void ustr(USTR *u, const WCHAR *text)
{
    u->Buffer = (WCHAR *)text;
    u->Length = (USHORT)(lstrlenW(text) * 2);
    u->MaximumLength = u->Length + 2;
}

/* ── counted strings, integers, GUIDs, code pages, CRC, random ───────── */

static void str(void)
{
    NT(void, RtlInitString, (ASTR *, const char *));
    NT(NTSTATUS, RtlInitUnicodeStringEx, (USTR *, const WCHAR *));
    NT(LONG, RtlCompareString, (const ASTR *, const ASTR *, BOOLEAN));
    NT(char, RtlUpperChar, (char));
    NT(void, RtlUpperString, (ASTR *, const ASTR *));
    NT(void, RtlCopyString, (ASTR *, const ASTR *));
    NT(NTSTATUS, RtlAppendAsciizToString, (ASTR *, const char *));
    NT(NTSTATUS, RtlAppendStringToString, (ASTR *, const ASTR *));
    NT(BOOLEAN, RtlCreateUnicodeString, (USTR *, const WCHAR *));
    NT(void, RtlFreeUnicodeString, (USTR *));
    NT(NTSTATUS, RtlCharToInteger, (const char *, ULONG, ULONG *));
    NT(NTSTATUS, RtlIntegerToChar, (ULONG, ULONG, LONG, char *));
    NT(NTSTATUS, RtlIntegerToUnicodeString, (ULONG, ULONG, USTR *));
    NT(NTSTATUS, RtlInt64ToUnicodeString, (ULONGLONG, ULONG, USTR *));
    NT(NTSTATUS, RtlUnicodeStringToInteger, (const USTR *, ULONG, ULONG *));
    NT(NTSTATUS, RtlMultiByteToUnicodeN, (WCHAR *, ULONG, ULONG *, const char *, ULONG));
    NT(NTSTATUS, RtlUnicodeToMultiByteN, (char *, ULONG, ULONG *, const WCHAR *, ULONG));
    NT(WCHAR, RtlAnsiCharToUnicodeChar, (char **));
    NT(NTSTATUS, RtlGUIDFromString, (const USTR *, GUID *));
    NT(NTSTATUS, RtlStringFromGUID, (const GUID *, USTR *));
    NT(SIZE_T, RtlCompareMemoryUlong, (const void *, SIZE_T, ULONG));
    NT(ULONG, RtlComputeCrc32, (ULONG, const void *, ULONG));
    NT(ULONG, RtlUniform, (ULONG *));
    NT(ULONG, RtlRandom, (ULONG *));
    NT(BOOLEAN, RtlAreAllAccessesGranted, (ULONG, ULONG));
    NT(BOOLEAN, RtlAreAnyAccessesGranted, (ULONG, ULONG));
    NT(ULONG, RtlNtStatusToDosErrorNoTeb, (NTSTATUS));
    NT(ULONG, RtlGetNtGlobalFlags, (void));
    ASTR a, b;
    USTR u;
    char buf[64];
    WCHAR wbuf[64];
    ULONG value, got;
    int i;

    RtlInitString(&a, "hello");
    printf("str RtlInitString hello: %u %u same=%d\n", a.Length, a.MaximumLength, a.Buffer != NULL);
    a.Length = 7; a.MaximumLength = 9;
    RtlInitString(&a, NULL);
    printf("str RtlInitString null: %u %u null=%d\n", a.Length, a.MaximumLength, a.Buffer == NULL);
    RtlInitString(&a, "");
    printf("str RtlInitString empty: %u %u\n", a.Length, a.MaximumLength);
    st = (ULONG)RtlInitUnicodeStringEx(&u, L"abc");
    printf("str RtlInitUnicodeStringEx abc: %08lX %u %u\n", st, u.Length, u.MaximumLength);
    u.Length = 7;
    st = (ULONG)RtlInitUnicodeStringEx(&u, NULL);
    printf("str RtlInitUnicodeStringEx null: %08lX %u %u null=%d\n", st, u.Length, u.MaximumLength, u.Buffer == NULL);
    {
        static const char *pairs[][2] = {{"abc", "abd"}, {"abc", "ABC"}, {"abc", "abcd"}, {"b", "abc"}, {"", "a"}, {"same", "same"}, {"a\xE9", "a\xC9"}, {"Zeta", "alpha"}};
        for (i = 0; i < 8; i++) {
            RtlInitString(&a, pairs[i][0]);
            RtlInitString(&b, pairs[i][1]);
            printf("str RtlCompareString %d: %ld %ld\n", i, RtlCompareString(&a, &b, FALSE), RtlCompareString(&a, &b, TRUE));
        }
    }
    {
        static const unsigned char chars[] = {'a', 'z', 'A', '1', '{', 0xE9, 0xFF, 0xDF, 0xB5, 0x9A};
        printf("str RtlUpperChar:");
        for (i = 0; i < 10; i++) printf(" %02X", (unsigned char)RtlUpperChar((char)chars[i]));
        printf("\n");
    }
    RtlInitString(&b, "hello\xE9");
    memset(buf, '#', sizeof buf);
    a.Buffer = buf; a.Length = 1; a.MaximumLength = 3;
    RtlUpperString(&a, &b);
    printf("str RtlUpperString short: %u %u ", a.Length, a.MaximumLength); bytes(buf, 8); printf("\n");
    memset(buf, '#', sizeof buf);
    a.Length = 0; a.MaximumLength = 10;
    RtlUpperString(&a, &b);
    printf("str RtlUpperString room: %u %u ", a.Length, a.MaximumLength); bytes(buf, 8); printf("\n");
    memset(buf, '#', sizeof buf);
    a.Length = 1; a.MaximumLength = 3;
    RtlCopyString(&a, &b);
    printf("str RtlCopyString short: %u ", a.Length); bytes(buf, 8); printf("\n");
    memset(buf, '#', sizeof buf);
    a.Length = 2; a.MaximumLength = 10;
    RtlCopyString(&a, &b);
    printf("str RtlCopyString room: %u ", a.Length); bytes(buf, 8); printf("\n");
    a.Length = 2;
    RtlCopyString(&a, NULL);
    printf("str RtlCopyString null: %u\n", a.Length);
    {
        static const char *adds[] = {"cd", "cde", "", NULL};
        for (i = 0; i < 4; i++) {
            memset(buf, '#', sizeof buf);
            memcpy(buf, "ab", 2);
            a.Buffer = buf; a.Length = 2; a.MaximumLength = 4;
            st = (ULONG)RtlAppendAsciizToString(&a, adds[i]);
            printf("str RtlAppendAsciizToString %d: %08lX %u ", i, st, a.Length); bytes(buf, 6); printf("\n");
            if (adds[i]) {
                memset(buf, '#', sizeof buf);
                memcpy(buf, "ab", 2);
                a.Length = 2;
                RtlInitString(&b, adds[i]);
                st = (ULONG)RtlAppendStringToString(&a, &b);
                printf("str RtlAppendStringToString %d: %08lX %u ", i, st, a.Length); bytes(buf, 6); printf("\n");
            }
        }
    }
    st = RtlCreateUnicodeString(&u, L"abc");
    printf("str RtlCreateUnicodeString abc: %lu %u %u text=", st, u.Length, u.MaximumLength); wides(u.Buffer, 4); printf("\n");
    RtlFreeUnicodeString(&u);
    printf("str RtlFreeUnicodeString: %u %u null=%d\n", u.Length, u.MaximumLength, u.Buffer == NULL);
    st = RtlCreateUnicodeString(&u, L"");
    printf("str RtlCreateUnicodeString empty: %lu %u %u\n", st, u.Length, u.MaximumLength);
    RtlFreeUnicodeString(&u);
    {
        static const struct { const char *text; ULONG base; } cases[] = {
            {"123", 0}, {"  -42", 0}, {"0x1F", 0}, {"0o17", 0}, {"0b101", 0}, {"+7", 0}, {"12abc", 0}, {"ff", 16}, {"zz", 0}, {"", 0},
            {"077", 0}, {"077", 8}, {"12", 7}, {"4294967296", 0}, {"-", 0}, {"0x", 0}, {"\t\n 9", 0}, {"1 2", 0}, {"0X1f", 0}, {"19", 8},
            {"0x10", 16}, {"-0x10", 0}, {"2147483648", 10}, {"101", 2}, {"G", 16},
        };
        for (i = 0; i < 25; i++) {
            value = 0xDEAD;
            st = (ULONG)RtlCharToInteger(cases[i].text, cases[i].base, &value);
            printf("str RtlCharToInteger %d %lu: %08lX %lu\n", i, cases[i].base, st, value);
        }
        printf("str RtlCharToInteger novalue: %08lX\n", (ULONG)RtlCharToInteger("12", 0, NULL));
    }
    {
        static const struct { ULONG value, base; LONG length; } cases[] = {
            {123, 10, 10}, {255, 16, 10}, {5, 2, 10}, {0, 10, 10}, {123, 10, 3}, {123, 10, 2}, {123, 0, 10}, {123, 7, 10},
            {0xFFFFFFFF, 10, 20}, {0xFFFFFFFF, 16, 8}, {64, 8, 10}, {123, 10, 0}, {35, 36, 10},
        };
        for (i = 0; i < 13; i++) {
            memset(buf, '#', sizeof buf);
            printf("str RtlIntegerToChar %lu %lu %ld: %08lX ", cases[i].value, cases[i].base, cases[i].length, (ULONG)RtlIntegerToChar(cases[i].value, cases[i].base, cases[i].length, buf));
            bytes(buf, 12); printf("\n");
        }
        printf("str RtlIntegerToChar nobuffer: %08lX\n", (ULONG)RtlIntegerToChar(1, 10, 4, NULL));
    }
    {
        static const struct { ULONG value, base; USHORT room; } cases[] = {{123, 10, 16}, {123, 10, 6}, {123, 10, 4}, {255, 16, 16}, {7, 2, 16}, {9, 3, 16}, {0, 0, 16}, {123, 10, 8}};
        for (i = 0; i < 8; i++) {
            NTSTATUS status;
            memset(wbuf, 0x23, sizeof wbuf);
            u.Buffer = wbuf; u.Length = 0; u.MaximumLength = cases[i].room;
            status = RtlIntegerToUnicodeString(cases[i].value, cases[i].base, &u);
            printf("str RtlIntegerToUnicodeString %lu %lu room %u: %08lX %u ", cases[i].value, cases[i].base, cases[i].room, (ULONG)status, u.Length); wides(wbuf, 5); printf("\n");
        }
        memset(wbuf, 0x23, sizeof wbuf);
        u.Buffer = wbuf; u.Length = 0; u.MaximumLength = 60;
        st = (ULONG)RtlInt64ToUnicodeString(0x123456789ABCDEFull, 16, &u);
        printf("str RtlInt64ToUnicodeString big: %08lX %u ", st, u.Length); wides(wbuf, 16); printf("\n");
        u.Length = 0;
        st = (ULONG)RtlInt64ToUnicodeString(0xFFFFFFFFFFFFFFFFull, 0, &u);
        printf("str RtlInt64ToUnicodeString max: %08lX %u ", st, u.Length); wides(wbuf, 21); printf("\n");
    }
    {
        static const struct { const WCHAR *text; ULONG base; } cases[] = {
            {L"123", 0}, {L" -0x1f", 0}, {L"0b11", 0}, {L"12z", 0}, {L"", 0}, {L"ff", 16}, {L"0o17", 0}, {L"12", 7}, {L"+5", 10}, {L"z", 0},
        };
        for (i = 0; i < 10; i++) {
            ustr(&u, cases[i].text);
            value = 0xDEAD;
            st = (ULONG)RtlUnicodeStringToInteger(&u, cases[i].base, &value);
            printf("str RtlUnicodeStringToInteger %d %lu: %08lX %lu\n", i, cases[i].base, st, value);
        }
    }
    {
        static const ULONG rooms[] = {20, 6, 4, 3, 0};
        for (i = 0; i < 5; i++) {
            memset(wbuf, 0x23, sizeof wbuf);
            got = 0xDEAD;
            st = (ULONG)RtlMultiByteToUnicodeN(wbuf, rooms[i], &got, "ab\x80", 3);
            printf("str RtlMultiByteToUnicodeN room %lu: %08lX %lu ", rooms[i], st, got); wides(wbuf, 4); printf("\n");
        }
        printf("str RtlMultiByteToUnicodeN nosize: %08lX ", (ULONG)RtlMultiByteToUnicodeN(wbuf, 20, NULL, "xy", 2)); wides(wbuf, 3); printf("\n");
        for (i = 0; i < 5; i++) {
            static const ULONG narrow[] = {10, 3, 2, 1, 0};
            memset(buf, '#', sizeof buf);
            got = 0xDEAD;
            st = (ULONG)RtlUnicodeToMultiByteN(buf, narrow[i], &got, L"a\x20AC\x4E00", 6);
            printf("str RtlUnicodeToMultiByteN room %lu: %08lX %lu ", narrow[i], st, got); bytes(buf, 4); printf("\n");
        }
        memset(buf, '#', sizeof buf);
        got = 0xDEAD;
        st = (ULONG)RtlUnicodeToMultiByteN(buf, 10, &got, L"abc", 5);
        printf("str RtlUnicodeToMultiByteN odd: %08lX %lu ", st, got); bytes(buf, 4); printf("\n");
    }
    {
        char text[] = "A\xE9";
        char *at = text;
        WCHAR first = RtlAnsiCharToUnicodeChar(&at);
        WCHAR second = RtlAnsiCharToUnicodeChar(&at);
        printf("str RtlAnsiCharToUnicodeChar: %04X %04X moved=%d\n", first, second, (int)(at - text));
    }
    {
        static const WCHAR *texts[] = {
            L"{01234567-89AB-CDEF-0123-456789ABCDEF}", L"{01234567-89ab-cdef-0123-456789abcdef}", L"01234567-89AB-CDEF-0123-456789ABCDEF",
            L"{01234567-89AB-CDEF-0123-456789ABCDE}", L"{0123456G-89AB-CDEF-0123-456789ABCDEF}", L"{01234567-89AB-CDEF-0123-456789ABCDEF}x",
            L"{01234567 89AB-CDEF-0123-456789ABCDEF}", L"",
        };
        GUID guid;
        for (i = 0; i < 8; i++) {
            NTSTATUS status;
            memset(&guid, 0x11, sizeof guid);
            ustr(&u, texts[i]);
            status = RtlGUIDFromString(&u, &guid);
            printf("str RtlGUIDFromString %d: %08lX ", i, (ULONG)status); bytes((char *)&guid, 16); printf("\n");
        }
        ustr(&u, texts[0]);
        RtlGUIDFromString(&u, &guid);
        u.Buffer = NULL; u.Length = u.MaximumLength = 0;
        st = (ULONG)RtlStringFromGUID(&guid, &u);
        printf("str RtlStringFromGUID: %08lX %u %u ", st, u.Length, u.MaximumLength);
        if (u.Buffer) wides(u.Buffer, u.Length / 2);
        printf("\n");
        RtlFreeUnicodeString(&u);
    }
    {
        ULONG block[5] = {0x11223344, 0x11223344, 0x11223344, 0x11223345, 0x11223344};
        static const SIZE_T lengths[] = {16, 12, 8, 7, 5, 4, 3, 0, 20};
        for (i = 0; i < 9; i++) printf("str RtlCompareMemoryUlong %u: %u\n", (unsigned)lengths[i], (unsigned)RtlCompareMemoryUlong(block, lengths[i], 0x11223344));
        printf("str RtlCompareMemoryUlong other: %u\n", (unsigned)RtlCompareMemoryUlong(block, 16, 0x44332211));
    }
    printf("str RtlComputeCrc32 empty: %08lX\n", RtlComputeCrc32(0, "", 0));
    printf("str RtlComputeCrc32 a: %08lX\n", RtlComputeCrc32(0, "a", 1));
    printf("str RtlComputeCrc32 abc: %08lX\n", RtlComputeCrc32(0, "abc", 3));
    printf("str RtlComputeCrc32 digits: %08lX\n", RtlComputeCrc32(0, "123456789", 9));
    printf("str RtlComputeCrc32 chained: %08lX whole: %08lX\n", RtlComputeCrc32(RtlComputeCrc32(0, "abc", 3), "def", 3), RtlComputeCrc32(0, "abcdef", 6));
    printf("str RtlComputeCrc32 seeded: %08lX\n", RtlComputeCrc32(0xFFFFFFFF, "abc", 3));
    {
        static const ULONG seeds[] = {0, 1, 2, 3, 0x7FFFFFFF, 0x80000000, 0xFFFFFFFF, 12345, 0x7FFFFFFE, 0x12345678, 0x7FFFFFFD, 0x40000000};
        for (i = 0; i < 12; i++) {
            ULONG seed = seeds[i], result = RtlUniform(&seed);
            printf("str RtlUniform %08lX: %08lX seed %08lX\n", seeds[i], result, seed);
        }
        value = 1;
        got = RtlRandom(&value);
        printf("str RtlRandom: below=%d changed=%d\n", got < 0x7FFFFFFF, value != 1);
    }
    printf("str RtlAreAllAccessesGranted: %u %u %u %u\n", RtlAreAllAccessesGranted(3, 1), RtlAreAllAccessesGranted(1, 3), RtlAreAllAccessesGranted(0, 0), RtlAreAllAccessesGranted(3, 0));
    printf("str RtlAreAnyAccessesGranted: %u %u %u %u\n", RtlAreAnyAccessesGranted(3, 4), RtlAreAnyAccessesGranted(3, 1), RtlAreAnyAccessesGranted(0, 0), RtlAreAnyAccessesGranted(3, 0));
    printf("str RtlNtStatusToDosErrorNoTeb: %lu %lu %lu %lu\n", RtlNtStatusToDosErrorNoTeb((NTSTATUS)0xC0000034), RtlNtStatusToDosErrorNoTeb(0), RtlNtStatusToDosErrorNoTeb((NTSTATUS)0xC0000022), RtlNtStatusToDosErrorNoTeb((NTSTATUS)0x80000005));
    printf("str RtlGetNtGlobalFlags: %lX\n", RtlGetNtGlobalFlags());
}

/* ── bitmaps ──────────────────────────────────────────────────────────── */

static void bits(void)
{
    NT(ULONG, RtlNumberOfClearBits, (BITMAP_ *));
    NT(ULONG, RtlNumberOfSetBits, (BITMAP_ *));
    NT(char, RtlFindMostSignificantBit, (ULONGLONG));
    NT(char, RtlFindLeastSignificantBit, (ULONGLONG));
    NT(ULONG, RtlFindSetBitsAndClear, (BITMAP_ *, ULONG, ULONG));
    NT(ULONG, RtlFindLongestRunClear, (BITMAP_ *, ULONG *));
    NT(ULONG, RtlFindNextForwardRunClear, (BITMAP_ *, ULONG, ULONG *));
    NT(ULONG, RtlFindClearRuns, (BITMAP_ *, RUN *, ULONG, BOOLEAN));
    /* Bits 0-3 set, 4-9 clear, 10-11 set, 12-31 clear, 32-39 set, 40-41 clear, 42-59 set, 60-63 clear (60 of 64 used). */
    ULONG words[2];
    BITMAP_ map;
    RUN runs[4];
    ULONG start, count;
    int i;
    static const ULONGLONG values[] = {0, 1, 0x8000000000000000ull, 0x10000, 0xFFFFFFFFFFFFFFFFull, 0x100000000ull, 6};

    words[0] = 0x00000C0F; words[1] = 0x0FFFFCFF;
    map.SizeOfBitMap = 60; map.Buffer = words;
    printf("bits RtlNumberOfClearBits: %lu\n", RtlNumberOfClearBits(&map));
    printf("bits RtlNumberOfSetBits: %lu\n", RtlNumberOfSetBits(&map));
    for (i = 0; i < 7; i++)
        printf("bits significant %08lX%08lX: most %d least %d\n", (ULONG)(values[i] >> 32), (ULONG)values[i], RtlFindMostSignificantBit(values[i]), RtlFindLeastSignificantBit(values[i]));
    start = 0xDEAD;
    count = RtlFindLongestRunClear(&map, &start);
    printf("bits RtlFindLongestRunClear: %lu at %lu\n", count, start);
    {
        static const ULONG from[] = {0, 4, 5, 10, 30, 40, 42, 59, 60, 100};
        for (i = 0; i < 10; i++) {
            start = 0xDEAD;
            count = RtlFindNextForwardRunClear(&map, from[i], &start);
            printf("bits RtlFindNextForwardRunClear %lu: %lu at %lu\n", from[i], count, start);
        }
    }
    for (i = 0; i < 2; i++) {
        ULONG n, j;
        memset(runs, 0xEE, sizeof runs);
        n = RtlFindClearRuns(&map, runs, 2, (BOOLEAN)i);
        printf("bits RtlFindClearRuns 2 longest=%d: %lu", i, n);
        for (j = 0; j < n && j < 4; j++) printf(" %lu+%lu", runs[j].Start, runs[j].Count);
        printf("\n");
        memset(runs, 0xEE, sizeof runs);
        n = RtlFindClearRuns(&map, runs, 4, (BOOLEAN)i);
        printf("bits RtlFindClearRuns 4 longest=%d: %lu", i, n);
        for (j = 0; j < n && j < 4; j++) printf(" %lu+%lu", runs[j].Start, runs[j].Count);
        printf("\n");
    }
    {
        static const ULONG asks[][2] = {{2, 0}, {8, 0}, {4, 34}, {3, 50}, {19, 0}, {0, 0}, {1, 59}, {1, 200}};
        for (i = 0; i < 8; i++) {
            ULONG at;
            words[0] = 0x00000C0F; words[1] = 0x0FFFFCFF;
            at = RtlFindSetBitsAndClear(&map, asks[i][0], asks[i][1]);
            printf("bits RtlFindSetBitsAndClear %lu hint %lu: %ld map %08lX %08lX\n", asks[i][0], asks[i][1], (LONG)at, words[0], words[1]);
        }
    }
}

/* ── time fields, timer resolution, counters ──────────────────────────── */

static void timef(void)
{
    NT(void, RtlTimeToTimeFields, (const LARGE_INTEGER *, FIELDS *));
    NT(BOOLEAN, RtlTimeFieldsToTime, (FIELDS *, LARGE_INTEGER *));
    NT(NTSTATUS, NtQueryTimerResolution, (ULONG *, ULONG *, ULONG *));
    NT(NTSTATUS, NtSetTimerResolution, (ULONG, BOOLEAN, ULONG *));
    NT(NTSTATUS, NtQueryPerformanceCounter, (LARGE_INTEGER *, LARGE_INTEGER *));
    NT(ULONG, NtGetTickCount, (void));
    NT(BOOLEAN, RtlQueryPerformanceFrequency, (LARGE_INTEGER *));
    NT(BOOLEAN, RtlQueryUnbiasedInterruptTime, (ULONGLONG *));
    static const LONGLONG times[] = {0, 864000000000ll, 132223104000000000ll, 132223104000000000ll + 37230005ll * 10000, 0x7FFFFFFFFFFFFFFFll, 125911584000000000ll, 127252512000000000ll, 9999};
    static const short fields[][7] = {
        {2020, 1, 1, 0, 0, 0, 0}, {2000, 2, 29, 23, 59, 59, 999}, {1900, 2, 29, 0, 0, 0, 0}, {1601, 1, 1, 0, 0, 0, 0}, {1600, 12, 31, 0, 0, 0, 0},
        {2020, 13, 1, 0, 0, 0, 0}, {2020, 0, 1, 0, 0, 0, 0}, {2020, 4, 31, 0, 0, 0, 0}, {2020, 1, 0, 0, 0, 0, 0}, {2020, 1, 1, 24, 0, 0, 0},
        {2020, 1, 1, 0, 60, 0, 0}, {2020, 1, 1, 0, 0, 60, 0}, {2020, 1, 1, 0, 0, 0, 1000}, {30827, 12, 31, 23, 59, 59, 999}, {30828, 1, 1, 0, 0, 0, 0},
        {2020, 1, 1, -1, 0, 0, 0}, {2100, 2, 29, 0, 0, 0, 0}, {2400, 2, 29, 0, 0, 0, 0},
    };
    LARGE_INTEGER t, f, f2;
    FIELDS tf;
    ULONG lowest = 0, highest = 0, current = 0, now = 0;
    ULONGLONG unbiased = 0;
    NTSTATUS status;
    int i;

    for (i = 0; i < 8; i++) {
        t.QuadPart = times[i];
        memset(&tf, 0x7F, sizeof tf);
        RtlTimeToTimeFields(&t, &tf);
        printf("time RtlTimeToTimeFields %08lX%08lX: %d-%d-%d %d:%d:%d.%d weekday %d\n", (ULONG)t.HighPart, t.LowPart, tf.Year, tf.Month, tf.Day, tf.Hour, tf.Minute, tf.Second, tf.Milliseconds, tf.Weekday);
    }
    for (i = 0; i < 18; i++) {
        BOOLEAN ok;
        memcpy(&tf, fields[i], sizeof fields[i]);
        tf.Weekday = 9;
        t.QuadPart = 0x1111111111111111ll;
        ok = RtlTimeFieldsToTime(&tf, &t);
        printf("time RtlTimeFieldsToTime %d-%d-%d %d:%d:%d.%d: %u %08lX%08lX\n", fields[i][0], fields[i][1], fields[i][2], fields[i][3], fields[i][4], fields[i][5], fields[i][6], ok, (ULONG)t.HighPart, t.LowPart);
    }
    status = NtQueryTimerResolution(&lowest, &highest, &current);
    printf("time NtQueryTimerResolution: %08lX coarse %lu fine %lu current within=%d\n", (ULONG)status, lowest, highest, current <= lowest && current >= highest);
    now = 0xDEAD;
    status = NtSetTimerResolution(lowest, FALSE, &now);
    printf("time NtSetTimerResolution unset: %08lX wrote=%d\n", (ULONG)status, now != 0xDEAD);
    now = 0xDEAD;
    status = NtSetTimerResolution(20000, TRUE, &now);
    printf("time NtSetTimerResolution set 2ms: %08lX within=%d\n", (ULONG)status, now <= lowest && now >= highest);
    status = NtSetTimerResolution(20000, FALSE, &now);
    printf("time NtSetTimerResolution release: %08lX\n", (ULONG)status);
    status = NtSetTimerResolution(0, TRUE, &now);
    printf("time NtSetTimerResolution set 0: %08lX fine=%d\n", (ULONG)status, now == highest);
    NtSetTimerResolution(0, FALSE, &now);
    status = NtSetTimerResolution(0xFFFFFFFF, TRUE, &now);
    printf("time NtSetTimerResolution set max: %08lX coarse=%d\n", (ULONG)status, now == lowest);
    NtSetTimerResolution(0xFFFFFFFF, FALSE, &now);
    QueryPerformanceFrequency(&f2);
    t.QuadPart = 0; f.QuadPart = 0;
    status = NtQueryPerformanceCounter(&t, &f);
    printf("time NtQueryPerformanceCounter: %08lX counter=%d frequency same=%d\n", (ULONG)status, t.QuadPart != 0, f.QuadPart == f2.QuadPart);
    status = NtQueryPerformanceCounter(&t, NULL);
    printf("time NtQueryPerformanceCounter nofrequency: %08lX\n", (ULONG)status);
    status = NtQueryPerformanceCounter(NULL, NULL);
    printf("time NtQueryPerformanceCounter nocounter: %08lX\n", (ULONG)status);
    {
        ULONG a = GetTickCount(), b = NtGetTickCount();
        printf("time NtGetTickCount: near=%d\n", b - a < 1000);
    }
    f.QuadPart = 0;
    st = RtlQueryPerformanceFrequency(&f);
    printf("time RtlQueryPerformanceFrequency: %lu same=%d\n", st, f.QuadPart == f2.QuadPart);
    st = RtlQueryUnbiasedInterruptTime(&unbiased);
    printf("time RtlQueryUnbiasedInterruptTime: %lu set=%d\n", st, unbiased != 0);
}

/* ── native calls over KERNEL32's ─────────────────────────────────────── */

static HANDLE done;
static LONG calls, timed_out;
static DWORD WINAPI parked(void *arg) { (void)arg; Sleep(INFINITE); return 0; }
static DWORD WINAPI work(void *arg) { InterlockedExchange(&calls, (LONG)(LONG_PTR)arg); SetEvent(done); return 0; }
static void NTAPI waited(void *arg, BOOLEAN timeout) { InterlockedExchange(&calls, (LONG)(LONG_PTR)arg); InterlockedExchange(&timed_out, timeout); SetEvent(done); }

static void nt(void)
{
    NT(NTSTATUS, NtSuspendThread, (HANDLE, ULONG *));
    NT(NTSTATUS, NtResumeThread, (HANDLE, ULONG *));
    NT(NTSTATUS, NtTerminateThread, (HANDLE, NTSTATUS));
    NT(NTSTATUS, NtDeleteFile, (void *));
    NT(NTSTATUS, NtUnlockFile, (HANDLE, void *, LARGE_INTEGER *, LARGE_INTEGER *, ULONG));
    NT(NTSTATUS, NtCreateIoCompletion, (HANDLE *, ULONG, void *, ULONG));
    NT(NTSTATUS, NtSetIoCompletion, (HANDLE, ULONG_PTR, ULONG_PTR, NTSTATUS, SIZE_T));
    NT(NTSTATUS, NtRemoveIoCompletion, (HANDLE, ULONG_PTR *, ULONG_PTR *, void *, LARGE_INTEGER *));
    NT(NTSTATUS, NtFlushProcessWriteBuffers, (void));
    NT(ULONG, NtGetCurrentProcessorNumber, (void));
    NT(NTSTATUS, LdrLockLoaderLock, (ULONG, ULONG *, ULONG_PTR *));
    NT(NTSTATUS, LdrUnlockLoaderLock, (ULONG, ULONG_PTR));
    NT(NTSTATUS, LdrAddRefDll, (ULONG, HMODULE));
    NT(NTSTATUS, LdrFindEntryForAddress, (const void *, void **));
    NT(NTSTATUS, LdrGetDllHandle, (const WCHAR *, ULONG *, const USTR *, HMODULE *));
    NT(NTSTATUS, RtlQueueWorkItem, (LPTHREAD_START_ROUTINE, void *, ULONG));
    NT(NTSTATUS, RtlRegisterWait, (HANDLE *, HANDLE, void *, void *, ULONG, ULONG));
    NT(NTSTATUS, RtlDeregisterWait, (HANDLE));
    NT(NTSTATUS, RtlDeregisterWaitEx, (HANDLE, HANDLE));
    NT(NTSTATUS, RtlAllocateAndInitializeSid, (SID_IDENTIFIER_AUTHORITY *, BYTE, ULONG, ULONG, ULONG, ULONG, ULONG, ULONG, ULONG, ULONG, PSID *));
    NT(void *, RtlFreeSid, (PSID));
    NT(BOOLEAN, RtlValidSecurityDescriptor, (void *));
    NT(NTSTATUS, RtlMakeSelfRelativeSD, (void *, void *, ULONG *));
    NT(NTSTATUS, RtlAbsoluteToSelfRelativeSD, (void *, void *, ULONG *));
    NT(void *, RtlGetCurrentPeb, (void));
    NT(ULONG, RtlGetThreadErrorMode, (void));
    NT(NTSTATUS, RtlSetThreadErrorMode, (ULONG, ULONG *));
    NT(NTSTATUS, RtlWow64EnableFsRedirection, (BOOLEAN));
    NT(NTSTATUS, RtlWow64EnableFsRedirectionEx, (ULONG, ULONG *));
    NT(NTSTATUS, RtlLcidToLocaleName, (LCID, USTR *, ULONG, BOOLEAN));
    NT(NTSTATUS, RtlLocaleNameToLcid, (const WCHAR *, LCID *, ULONG));
    NT(void, RtlFillMemory, (void *, SIZE_T, BYTE));
    NT(void, RtlZeroMemory, (void *, SIZE_T));
    NT(void, RtlMoveMemory, (void *, const void *, SIZE_T));
    HANDLE thread, port = NULL, file, wait = NULL;
    ULONG count, state;
    ULONG_PTR cookie, key, value;
    NTSTATUS status;
    WCHAR path[MAX_PATH], ntpath[MAX_PATH + 8], wbuf[32];
    USTR u;
    struct { USTR *name_dummy; } unused;
    struct { ULONG Length; HANDLE Root; USTR *Name; ULONG Attributes; void *Sd, *Qos; } oa;
    struct { ULONG_PTR Status; ULONG_PTR Information; } iosb;
    LARGE_INTEGER offset, length, zero;
    HMODULE module;
    void *entry;
    char block[16];
    (void)unused;

    thread = CreateThread(NULL, 0, parked, NULL, CREATE_SUSPENDED, NULL);
    count = 0xDEAD; status = NtSuspendThread(thread, &count);
    printf("nt NtSuspendThread: %08lX previous %lu\n", (ULONG)status, count);
    count = 0xDEAD; status = NtResumeThread(thread, &count);
    printf("nt NtResumeThread: %08lX previous %lu\n", (ULONG)status, count);
    count = 0xDEAD; status = NtResumeThread(thread, &count);
    printf("nt NtResumeThread again: %08lX previous %lu\n", (ULONG)status, count);
    count = 0xDEAD; status = NtResumeThread(thread, &count);
    printf("nt NtResumeThread running: %08lX previous %lu\n", (ULONG)status, count);
    printf("nt NtSuspendThread nocount: %08lX\n", (ULONG)NtSuspendThread(thread, NULL));
    printf("nt NtResumeThread nocount: %08lX\n", (ULONG)NtResumeThread(thread, NULL));
    count = 0xDEAD; status = NtSuspendThread(NULL, &count);
    printf("nt NtSuspendThread null: %08lX wrote=%d\n", (ULONG)status, count != 0xDEAD);
    count = 0xDEAD; status = NtResumeThread((HANDLE)(ULONG_PTR)0xABCDE0, &count);
    printf("nt NtResumeThread bad: %08lX wrote=%d\n", (ULONG)status, count != 0xDEAD);
    status = NtTerminateThread(thread, 77);
    WaitForSingleObject(thread, 5000);
    GetExitCodeThread(thread, &count);
    printf("nt NtTerminateThread: %08lX exit code %lu\n", (ULONG)status, count);
    printf("nt NtTerminateThread ended: %08lX\n", (ULONG)NtTerminateThread(thread, 1));
    CloseHandle(thread);
    printf("nt NtTerminateThread closed: %08lX\n", (ULONG)NtTerminateThread((HANDLE)(ULONG_PTR)0xABCDE0, 1));

    GetTempPathW(MAX_PATH, path);
    lstrcatW(path, L"conf2255-nt.tmp");
    lstrcpyW(ntpath, L"\\??\\");
    lstrcatW(ntpath, path);
    ustr(&u, ntpath);
    memset(&oa, 0, sizeof oa);
    oa.Length = sizeof oa; oa.Name = &u; oa.Attributes = 0x40;
    DeleteFileW(path);
    printf("nt NtDeleteFile absent: %08lX\n", (ULONG)NtDeleteFile(&oa));
    file = CreateFileW(path, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(file, "0123456789", 10, &count, NULL);
    offset.QuadPart = 2; length.QuadPart = 4;
    printf("nt NtUnlockFile unlocked: %08lX\n", (ULONG)NtUnlockFile(file, &iosb, &offset, &length, 0));
    LockFile(file, 2, 0, 4, 0);
    memset(&iosb, 0x55, sizeof iosb);
    status = NtUnlockFile(file, &iosb, &offset, &length, 0);
    printf("nt NtUnlockFile locked: %08lX iosb %08lX\n", (ULONG)status, (ULONG)iosb.Status);
    printf("nt NtUnlockFile twice: %08lX\n", (ULONG)NtUnlockFile(file, &iosb, &offset, &length, 0));
    printf("nt NtUnlockFile bad: %08lX\n", (ULONG)NtUnlockFile((HANDLE)(ULONG_PTR)0xABCDE0, &iosb, &offset, &length, 0));
    CloseHandle(file);
    st = (ULONG)NtDeleteFile(&oa);
    printf("nt NtDeleteFile present: %08lX gone=%d\n", st, GetFileAttributesW(path) == INVALID_FILE_ATTRIBUTES);
    oa.Name = NULL;
    printf("nt NtDeleteFile noname: %08lX\n", (ULONG)NtDeleteFile(&oa));

    status = NtCreateIoCompletion(&port, 0x1F0003, NULL, 0);
    printf("nt NtCreateIoCompletion: %08lX handle=%d\n", (ULONG)status, port != NULL);
    printf("nt NtSetIoCompletion: %08lX\n", (ULONG)NtSetIoCompletion(port, 0x1234, 0x5678, 0x103, 42));
    key = value = 0; memset(&iosb, 0x55, sizeof iosb); zero.QuadPart = 0;
    status = NtRemoveIoCompletion(port, &key, &value, &iosb, &zero);
    printf("nt NtRemoveIoCompletion: %08lX key %lX value %lX status %08lX information %lu\n", (ULONG)status, (ULONG)key, (ULONG)value, (ULONG)iosb.Status, (ULONG)iosb.Information);
    key = value = 0xDEAD;
    status = NtRemoveIoCompletion(port, &key, &value, &iosb, &zero);
    printf("nt NtRemoveIoCompletion empty: %08lX key %lX\n", (ULONG)status, (ULONG)key);
    printf("nt NtRemoveIoCompletion bad: %08lX\n", (ULONG)NtRemoveIoCompletion((HANDLE)(ULONG_PTR)0xABCDE0, &key, &value, &iosb, &zero));
    printf("nt NtSetIoCompletion bad: %08lX\n", (ULONG)NtSetIoCompletion(NULL, 1, 2, 0, 0));
    printf("nt NtCreateIoCompletion nohandle: %08lX\n", (ULONG)NtCreateIoCompletion(NULL, 0x1F0003, NULL, 0));
    CloseHandle(port);
    printf("nt NtFlushProcessWriteBuffers: %08lX\n", (ULONG)NtFlushProcessWriteBuffers());
    printf("nt NtGetCurrentProcessorNumber: same=%d\n", NtGetCurrentProcessorNumber() < 256);

    state = 0xDEAD; cookie = 0;
    status = LdrLockLoaderLock(0, &state, &cookie);
    printf("nt LdrLockLoaderLock: %08lX state %lX cookie=%d\n", (ULONG)status, state, cookie != 0);
    printf("nt LdrUnlockLoaderLock: %08lX\n", (ULONG)LdrUnlockLoaderLock(0, cookie));
    state = 0xDEAD; cookie = 0;
    status = LdrLockLoaderLock(2, &state, &cookie);
    printf("nt LdrLockLoaderLock try: %08lX state %lX cookie=%d\n", (ULONG)status, state, cookie != 0);
    LdrUnlockLoaderLock(0, cookie);
    cookie = 0;
    status = LdrLockLoaderLock(0, NULL, &cookie);
    printf("nt LdrLockLoaderLock nostate: %08lX cookie=%d\n", (ULONG)status, cookie != 0);
    LdrUnlockLoaderLock(0, cookie);
    printf("nt LdrLockLoaderLock nocookie: %08lX\n", (ULONG)LdrLockLoaderLock(0, &state, NULL));
    printf("nt LdrLockLoaderLock badflags: %08lX\n", (ULONG)LdrLockLoaderLock(8, &state, &cookie));
    printf("nt LdrUnlockLoaderLock zero: %08lX\n", (ULONG)LdrUnlockLoaderLock(0, 0));
    printf("nt LdrUnlockLoaderLock badflags: %08lX\n", (ULONG)LdrUnlockLoaderLock(8, 0));

    printf("nt LdrAddRefDll: %08lX\n", (ULONG)LdrAddRefDll(0, kernel32));
    printf("nt LdrAddRefDll pin: %08lX\n", (ULONG)LdrAddRefDll(1, kernel32));
    printf("nt LdrAddRefDll nomodule: %08lX\n", (ULONG)LdrAddRefDll(0, (HMODULE)(ULONG_PTR)0x12340000));
    printf("nt LdrAddRefDll badflags: %08lX\n", (ULONG)LdrAddRefDll(2, kernel32));
    entry = NULL;
    status = LdrFindEntryForAddress((const char *)kernel32 + 0x1000, &entry);
    /* LDR_DATA_TABLE_ENTRY: DllBase after three LIST_ENTRYs. */
    printf("nt LdrFindEntryForAddress inside: %08lX base same=%d\n", (ULONG)status, entry && *(void **)((char *)entry + 6 * sizeof(void *)) == (void *)kernel32);
    entry = (void *)(ULONG_PTR)0xDEAD;
    status = LdrFindEntryForAddress((void *)(ULONG_PTR)0x1000, &entry);
    printf("nt LdrFindEntryForAddress outside: %08lX entry kept=%d\n", (ULONG)status, entry == (void *)(ULONG_PTR)0xDEAD);
    ustr(&u, L"kernel32.dll"); module = NULL;
    status = LdrGetDllHandle(NULL, NULL, &u, &module);
    printf("nt LdrGetDllHandle kernel32.dll: %08lX same=%d\n", (ULONG)status, module == kernel32);
    ustr(&u, L"KERNEL32"); module = NULL;
    status = LdrGetDllHandle(NULL, NULL, &u, &module);
    printf("nt LdrGetDllHandle KERNEL32: %08lX same=%d\n", (ULONG)status, module == kernel32);
    ustr(&u, L"conf2255-none.dll"); module = (HMODULE)(ULONG_PTR)0xDEAD;
    status = LdrGetDllHandle(NULL, NULL, &u, &module);
    printf("nt LdrGetDllHandle absent: %08lX module %lX\n", (ULONG)status, (ULONG)(ULONG_PTR)module);

    done = CreateEventW(NULL, FALSE, FALSE, NULL);
    calls = 0;
    status = RtlQueueWorkItem(work, (void *)(LONG_PTR)7, 0);
    rc = WaitForSingleObject(done, 5000) == WAIT_OBJECT_0;
    printf("nt RtlQueueWorkItem: %08lX ran=%d with %ld\n", (ULONG)status, rc, calls);
    {
        HANDLE signal = CreateEventW(NULL, FALSE, FALSE, NULL);
        calls = 0; timed_out = 9;
        status = RtlRegisterWait(&wait, signal, waited, (void *)(LONG_PTR)8, 5000, 8 /* WT_EXECUTEONLYONCE */);
        printf("nt RtlRegisterWait: %08lX handle=%d\n", (ULONG)status, wait != NULL);
        SetEvent(signal);
        rc = WaitForSingleObject(done, 5000) == WAIT_OBJECT_0;
        printf("nt RtlRegisterWait signalled: ran=%d with %ld timeout %ld\n", rc, calls, timed_out);
        printf("nt RtlDeregisterWaitEx blocking: %08lX\n", (ULONG)RtlDeregisterWaitEx(wait, INVALID_HANDLE_VALUE));
        calls = 0; timed_out = 9; wait = NULL;
        status = RtlRegisterWait(&wait, signal, waited, (void *)(LONG_PTR)9, 50, 8);
        rc = WaitForSingleObject(done, 5000) == WAIT_OBJECT_0;
        printf("nt RtlRegisterWait timeout: %08lX ran=%d with %ld timeout %ld\n", (ULONG)status, rc, calls, timed_out);
        printf("nt RtlDeregisterWait: %08lX\n", (ULONG)RtlDeregisterWait(wait));
        CloseHandle(signal);
    }
    {
        SID_IDENTIFIER_AUTHORITY authority = {{0, 0, 0, 0, 0, 5}};
        PSID sid = NULL;
        SECURITY_DESCRIPTOR absolute;
        char relative[128];
        ULONG size;
        status = RtlAllocateAndInitializeSid(&authority, 2, 32, 544, 3, 4, 5, 6, 7, 8, &sid);
        printf("nt RtlAllocateAndInitializeSid: %08lX ", (ULONG)status); bytes((char *)sid, 16); printf("\n");
        InitializeSecurityDescriptor(&absolute, 1);
        SetSecurityDescriptorOwner(&absolute, sid, FALSE);
        printf("nt RtlValidSecurityDescriptor absolute: %u\n", RtlValidSecurityDescriptor(&absolute));
        size = 0;
        st = (ULONG)RtlMakeSelfRelativeSD(&absolute, relative, &size);
        printf("nt RtlMakeSelfRelativeSD nosize: %08lX needs %lu\n", st, size);
        size = 10;
        st = (ULONG)RtlAbsoluteToSelfRelativeSD(&absolute, relative, &size);
        printf("nt RtlAbsoluteToSelfRelativeSD small: %08lX needs %lu\n", st, size);
        size = sizeof relative; memset(relative, 0x77, sizeof relative);
        status = RtlAbsoluteToSelfRelativeSD(&absolute, relative, &size);
        printf("nt RtlAbsoluteToSelfRelativeSD: %08lX size %lu ", (ULONG)status, size); bytes(relative, 36); printf("\n");
        printf("nt RtlValidSecurityDescriptor relative: %u\n", RtlValidSecurityDescriptor(relative));
        {
            char again[128];
            size = sizeof again;
            printf("nt RtlAbsoluteToSelfRelativeSD of relative: %08lX\n", (ULONG)RtlAbsoluteToSelfRelativeSD(relative, again, &size));
            size = sizeof again; memset(again, 0x77, sizeof again);
            status = RtlMakeSelfRelativeSD(relative, again, &size);
            printf("nt RtlMakeSelfRelativeSD of relative: %08lX size %lu same=%d\n", (ULONG)status, size, memcmp(relative, again, 36) == 0);
        }
        relative[0] = 2;
        printf("nt RtlValidSecurityDescriptor revision 2: %u\n", RtlValidSecurityDescriptor(relative));
        printf("nt RtlFreeSid: null=%d\n", RtlFreeSid(sid) == NULL);
    }
#ifdef _WIN64
    printf("nt RtlGetCurrentPeb: same=%d\n", RtlGetCurrentPeb() == (void *)__readgsqword(0x60));
#else
    printf("nt RtlGetCurrentPeb: same=%d\n", RtlGetCurrentPeb() == (void *)__readfsdword(0x30));
#endif
    printf("nt RtlGetThreadErrorMode: %lX\n", RtlGetThreadErrorMode());
    state = 0xDEAD; status = RtlSetThreadErrorMode(0x30, &state);
    printf("nt RtlSetThreadErrorMode 30: %08lX old %lX now %lX win32 %lX\n", (ULONG)status, state, RtlGetThreadErrorMode(), GetThreadErrorMode());
    state = 0xDEAD; status = RtlSetThreadErrorMode(0x10, NULL);
    printf("nt RtlSetThreadErrorMode 10: %08lX now %lX win32 %lX\n", (ULONG)status, RtlGetThreadErrorMode(), GetThreadErrorMode());
    state = 0xDEAD; status = RtlSetThreadErrorMode(0x100, &state);
    printf("nt RtlSetThreadErrorMode 100: %08lX old %lX now %lX\n", (ULONG)status, state, RtlGetThreadErrorMode());
    RtlSetThreadErrorMode(0, NULL);
    printf("nt RtlWow64EnableFsRedirection off: %08lX\n", (ULONG)RtlWow64EnableFsRedirection(FALSE));
    printf("nt RtlWow64EnableFsRedirection on: %08lX\n", (ULONG)RtlWow64EnableFsRedirection(TRUE));
    state = 0xDEAD; status = RtlWow64EnableFsRedirectionEx(1, &state);
    printf("nt RtlWow64EnableFsRedirectionEx 1: %08lX old %lX\n", (ULONG)status, state);
    state = 0xDEAD; status = RtlWow64EnableFsRedirectionEx(0, &state);
    printf("nt RtlWow64EnableFsRedirectionEx 0: %08lX old %lX\n", (ULONG)status, state);
    u.Buffer = wbuf; u.Length = 0; u.MaximumLength = sizeof wbuf;
    status = RtlLcidToLocaleName(0x409, &u, 0, FALSE);
    printf("nt RtlLcidToLocaleName 409: %08lX %u ", (ULONG)status, u.Length); wides(wbuf, u.Length / 2); printf("\n");
    u.Length = 0;
    status = RtlLcidToLocaleName(0x415, &u, 0, FALSE);
    printf("nt RtlLcidToLocaleName 415: %08lX %u ", (ULONG)status, u.Length); wides(wbuf, u.Length / 2); printf("\n");
    u.Length = 0;
    printf("nt RtlLcidToLocaleName bad: %08lX\n", (ULONG)RtlLcidToLocaleName(0x12345, &u, 0, FALSE));
    u.MaximumLength = 4; u.Length = 0;
    printf("nt RtlLcidToLocaleName small: %08lX\n", (ULONG)RtlLcidToLocaleName(0x409, &u, 0, FALSE));
    state = 0xDEAD; status = RtlLocaleNameToLcid(L"en-US", &state, 0);
    printf("nt RtlLocaleNameToLcid en-US: %08lX %lX\n", (ULONG)status, state);
    state = 0xDEAD; status = RtlLocaleNameToLcid(L"pl-PL", &state, 0);
    printf("nt RtlLocaleNameToLcid pl-PL: %08lX %lX\n", (ULONG)status, state);
    state = 0xDEAD; status = RtlLocaleNameToLcid(L"xx-YY", &state, 0);
    printf("nt RtlLocaleNameToLcid bad: %08lX %lX\n", (ULONG)status, state);
    state = 0xDEAD; status = RtlLocaleNameToLcid(L"de", &state, 0);
    printf("nt RtlLocaleNameToLcid neutral: %08lX %lX\n", (ULONG)status, state);
    state = 0xDEAD; status = RtlLocaleNameToLcid(L"de", &state, 2);
    printf("nt RtlLocaleNameToLcid neutral allowed: %08lX %lX\n", (ULONG)status, state);
    memset(block, '#', sizeof block);
    RtlFillMemory(block + 1, 3, 'x'); RtlZeroMemory(block + 6, 2); RtlMoveMemory(block + 10, block, 4);
    printf("nt memory: "); bytes(block, 16); printf("\n");
}

/* ── environments ─────────────────────────────────────────────────────── */

static void env(void)
{
    NT(NTSTATUS, RtlQueryEnvironmentVariable_U, (WCHAR *, const USTR *, USTR *));
    NT(NTSTATUS, RtlSetEnvironmentVariable, (WCHAR **, const USTR *, const USTR *));
    NT(NTSTATUS, RtlCreateEnvironment, (BOOLEAN, WCHAR **));
    NT(NTSTATUS, RtlDestroyEnvironment, (WCHAR *));
    NT(NTSTATUS, RtlExpandEnvironmentStrings_U, (const WCHAR *, const USTR *, USTR *, ULONG *));
    WCHAR buf[64], *block = NULL;
    USTR name, value, text;
    NTSTATUS status;
    ULONG needed;
    int i;

    SetEnvironmentVariableW(L"OTWX", L"value one");
    SetEnvironmentVariableW(L"OTWEMPTY", L"");
    {
        static const struct { const WCHAR *name; USHORT room; } cases[] = {{L"OTWX", 60}, {L"otwx", 60}, {L"OTWX", 18}, {L"OTWX", 20}, {L"OTWX", 4}, {L"OTWX", 0}, {L"OTWNONE", 60}, {L"OTWEMPTY", 60}, {L"", 60}, {L"=OTW", 60}};
        for (i = 0; i < 10; i++) {
            ustr(&name, cases[i].name);
            memset(buf, 0x23, sizeof buf);
            value.Buffer = buf; value.Length = 0x77; value.MaximumLength = cases[i].room;
            status = RtlQueryEnvironmentVariable_U(NULL, &name, &value);
            printf("env RtlQueryEnvironmentVariable_U %d room %u: %08lX %u ", i, cases[i].room, (ULONG)status, value.Length); wides(buf, 11); printf("\n");
        }
    }
    status = RtlCreateEnvironment(FALSE, &block);
    printf("env RtlCreateEnvironment empty: %08lX first %04X %04X\n", (ULONG)status, block[0], block[1]);
    ustr(&name, L"OTWX");
    value.Buffer = buf; value.Length = 0; value.MaximumLength = 60;
    printf("env query in empty: %08lX\n", (ULONG)RtlQueryEnvironmentVariable_U(block, &name, &value));
    ustr(&name, L"Beta"); ustr(&text, L"two");
    printf("env RtlSetEnvironmentVariable Beta: %08lX\n", (ULONG)RtlSetEnvironmentVariable(&block, &name, &text));
    ustr(&name, L"alpha"); ustr(&text, L"one");
    printf("env RtlSetEnvironmentVariable alpha: %08lX\n", (ULONG)RtlSetEnvironmentVariable(&block, &name, &text));
    ustr(&name, L"Gamma"); ustr(&text, L"");
    printf("env RtlSetEnvironmentVariable Gamma empty: %08lX\n", (ULONG)RtlSetEnvironmentVariable(&block, &name, &text));
    ustr(&name, L"BETA"); ustr(&text, L"second");
    printf("env RtlSetEnvironmentVariable BETA again: %08lX\n", (ULONG)RtlSetEnvironmentVariable(&block, &name, &text));
    ustr(&name, L"a=b"); ustr(&text, L"x");
    printf("env RtlSetEnvironmentVariable a=b: %08lX\n", (ULONG)RtlSetEnvironmentVariable(&block, &name, &text));
    ustr(&name, L"=C:"); ustr(&text, L"C:\\x");
    printf("env RtlSetEnvironmentVariable =C:: %08lX\n", (ULONG)RtlSetEnvironmentVariable(&block, &name, &text));
    ustr(&name, L"");
    printf("env RtlSetEnvironmentVariable noname: %08lX\n", (ULONG)RtlSetEnvironmentVariable(&block, &name, &text));
    {
        WCHAR *at = block;
        printf("env block:");
        while (*at) { printf(" ["); wides(at, lstrlenW(at)); printf("]"); at += lstrlenW(at) + 1; }
        printf("\n");
    }
    ustr(&name, L"alpha");
    printf("env RtlSetEnvironmentVariable delete: %08lX\n", (ULONG)RtlSetEnvironmentVariable(&block, &name, NULL));
    printf("env RtlSetEnvironmentVariable delete absent: %08lX\n", (ULONG)RtlSetEnvironmentVariable(&block, &name, NULL));
    {
        WCHAR *at = block;
        printf("env block after:");
        while (*at) { printf(" ["); wides(at, lstrlenW(at)); printf("]"); at += lstrlenW(at) + 1; }
        printf("\n");
    }
    {
        static const struct { const WCHAR *text; USHORT room; } cases[] = {{L"a%Beta%z", 60}, {L"%nope%", 60}, {L"%Beta", 60}, {L"%%", 60}, {L"a%Beta%z", 8}, {L"a%Beta%z", 0}, {L"", 60}, {L"%beta%%Gamma%!", 60}};
        for (i = 0; i < 8; i++) {
            ustr(&text, cases[i].text);
            memset(buf, 0x23, sizeof buf);
            value.Buffer = buf; value.Length = 0x77; value.MaximumLength = cases[i].room;
            needed = 0xDEAD;
            status = RtlExpandEnvironmentStrings_U(block, &text, &value, &needed);
            printf("env RtlExpandEnvironmentStrings_U %d room %u: %08lX %u needs %lu ", i, cases[i].room, (ULONG)status, value.Length, needed); wides(buf, 10); printf("\n");
        }
    }
    printf("env RtlDestroyEnvironment: %08lX\n", (ULONG)RtlDestroyEnvironment(block));
    block = NULL;
    status = RtlCreateEnvironment(TRUE, &block);
    ustr(&name, L"OTWX");
    value.Buffer = buf; value.Length = 0; value.MaximumLength = 60;
    printf("env RtlCreateEnvironment copy: %08lX has OTWX: %08lX\n", (ULONG)status, (ULONG)RtlQueryEnvironmentVariable_U(block, &name, &value));
    RtlDestroyEnvironment(block);
}

/* ── DOS paths ────────────────────────────────────────────────────────── */

static void path(void)
{
    NT(BOOLEAN, RtlDosPathNameToNtPathName_U, (const WCHAR *, USTR *, WCHAR **, void *));
    NT(NTSTATUS, RtlDosPathNameToNtPathName_U_WithStatus, (const WCHAR *, USTR *, WCHAR **, void *));
    NT(ULONG, RtlGetFullPathName_U, (const WCHAR *, ULONG, WCHAR *, WCHAR **));
    NT(ULONG, RtlDetermineDosPathNameType_U, (const WCHAR *));
    NT(ULONG, RtlIsDosDeviceName_U, (const WCHAR *));
    NT(void, RtlFreeUnicodeString, (USTR *));
    static const WCHAR *paths[] = {
        L"C:\\a\\b.txt", L"C:\\", L"C:\\a\\", L"\\\\server\\share\\x", L"\\\\.\\pipe\\x", L"\\\\?\\C:\\a\\..\\b", L"C:\\a\\..\\b\\.\\c", L"nul",
        L"C:/a/b", L"", L"rel\\x", L"C:\\a. \\b. ", L"COM1", L"C:\\dir\\con", L"\\top", L"C:rel", L"..\\up", L".", L"C:\\a\\..\\..\\..\\b", L"\\\\server",
        L"\\\\server\\share", L"C:\\a\\\\b", L"\\??\\C:\\a", L"\\\\.\\C:", L"C:\\a\\b\\", L"C:", L"D:\\x", L"lpt1:", L"C:\\nul.txt", L"x ",
        L"\\\\?\\", L"\\\\.\\", L"C:\\a\\...\\b", L"C:\\a\\b..",
    };
    WCHAR buf[128], *part;
    USTR u;
    int i;

    SetCurrentDirectoryW(L"C:\\Windows");
    for (i = 0; i < 34; i++) {
        BOOLEAN ok;
        ULONG size;
        NTSTATUS status;
        u.Buffer = NULL; u.Length = u.MaximumLength = 0; part = NULL;
        ok = RtlDosPathNameToNtPathName_U(paths[i], &u, &part, NULL);
        printf("path nt %d [", i); wides(paths[i], lstrlenW(paths[i])); printf("]: %u ", ok);
        if (ok) { wides(u.Buffer, u.Length / 2); printf(" max+%d part %d", u.MaximumLength - u.Length, part ? (int)(part - u.Buffer) : -1); RtlFreeUnicodeString(&u); }
        u.Buffer = NULL;
        status = RtlDosPathNameToNtPathName_U_WithStatus(paths[i], &u, NULL, NULL);
        printf(" status %08lX\n", (ULONG)status);
        if (!status) RtlFreeUnicodeString(&u);
        memset(buf, 0x23, sizeof buf); part = (WCHAR *)(ULONG_PTR)0xDEAD;
        size = RtlGetFullPathName_U(paths[i], sizeof buf, buf, &part);
        printf("path full %d: %lu ", i, size);
        if (size && size < sizeof buf) wides(buf, size / 2);
        printf(" part %d type %lu device %08lX\n", part == (WCHAR *)(ULONG_PTR)0xDEAD ? -2 : part ? (int)(part - buf) : -1, RtlDetermineDosPathNameType_U(paths[i]), RtlIsDosDeviceName_U(paths[i]));
    }
    memset(buf, 0x23, sizeof buf);
    printf("path full small: %lu ", RtlGetFullPathName_U(L"C:\\abc\\def", 8, buf, NULL)); wides(buf, 6); printf("\n");
    printf("path full exact: %lu\n", RtlGetFullPathName_U(L"C:\\abc", 12, buf, NULL));
    printf("path full fits: %lu\n", RtlGetFullPathName_U(L"C:\\abc", 14, buf, NULL));
    printf("path full null: %lu\n", RtlGetFullPathName_U(NULL, sizeof buf, buf, NULL));
    {
        static const WCHAR *devices[] = {L"nul", L"NUL", L"C:\\x\\con", L"con.txt", L"lpt1:", L"aux  ", L"C:\\nul\\x", L"prn", L"com9", L"com0", L"lpt10", L"conin$", L"CONOUT$", L"\\\\.\\nul", L"nul:", L"nul.", L"C:nul", L"x\\aux.a.b", L"com\x00B9", L"clock$"};
        for (i = 0; i < 20; i++) { printf("path device ["); wides(devices[i], lstrlenW(devices[i])); printf("]: %08lX\n", RtlIsDosDeviceName_U(devices[i])); }
    }
}

/* ── KERNEL32 ─────────────────────────────────────────────────────────── */

static BOOL CALLBACK formats_a(char *text) { printf(" ["); bytes(text, lstrlenA(text)); printf("]"); return TRUE; }
static BOOL CALLBACK formats_w(WCHAR *text) { printf(" ["); wides(text, lstrlenW(text)); printf("]"); return TRUE; }
static BOOL CALLBACK first_a(char *text) { printf(" ["); bytes(text, lstrlenA(text)); printf("]"); return FALSE; }
static BOOL CALLBACK formats_exex(WCHAR *text, CALID calendar, LPARAM param) { printf(" ["); wides(text, lstrlenW(text)); printf("]%lu/%ld", calendar, (long)param); return TRUE; }

static void k32(void)
{
    K32(long, _hread, (HFILE, void *, long));
    K32(BOOL, EnumDateFormatsExEx, (void *, const WCHAR *, DWORD, LPARAM));
    K32(BOOL, QueryIdleProcessorCycleTime, (ULONG *, ULONG64 *));
    K32(BOOL, QueryIdleProcessorCycleTimeEx, (USHORT, ULONG *, ULONG64 *));
    K32(BOOL, CloseConsoleHandle, (HANDLE));
    K32(HANDLE, DuplicateConsoleHandle, (HANDLE, DWORD, BOOL, DWORD));
    K32(HANDLE, GetConsoleInputWaitHandle, (void));
    K32(BOOL, GetFileMUIInfo, (DWORD, const WCHAR *, void *, DWORD *));
    K32(BOOL, ZombifyActCtx, (HANDLE));
    K32(BOOL, FindActCtxSectionGuid, (DWORD, const GUID *, ULONG, const GUID *, void *));
    K32(BOOL, SetUserGeoID, (GEOID));
    K32(BOOL, CheckNameLegalDOS8Dot3A, (const char *, char *, DWORD, BOOL *, BOOL *));
    char temp[MAX_PATH], other[MAX_PATH], buf[64];
    WCHAR wbuf[32];
    HANDLE file;
    DWORD got, size;
    int i, n;

    GetTempPathA(MAX_PATH, temp); lstrcatA(temp, "conf2255-k32.tmp");
    GetTempPathA(MAX_PATH, other); lstrcatA(other, "conf2255-k32b.tmp");
    file = CreateFileA(temp, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(file, "0123456789", 10, &got, NULL);
    SetFilePointer(file, 0, NULL, FILE_BEGIN);
    memset(buf, '#', sizeof buf);
    printf("k32 _hread 4: %ld ", p_hread((HFILE)(ULONG_PTR)file, buf, 4)); bytes(buf, 6); printf("\n");
    printf("k32 _hread 20: %ld\n", p_hread((HFILE)(ULONG_PTR)file, buf, 20));
    printf("k32 _hread end: %ld\n", p_hread((HFILE)(ULONG_PTR)file, buf, 4));
    SetLastError(0xBEEF);
    rc = (int)p_hread((HFILE)0xABCDE0, buf, 4);
    printf("k32 _hread bad: %d error %lu\n", rc, GetLastError());
    CloseHandle(file);

    {
        static const DWORD flags[] = {0, 2 /* TIME_NOSECONDS */, 1, 0x80000000 /* LOCALE_USE_CP_ACP */, 4};
        for (i = 0; i < 5; i++) {
            BOOL ok;
            printf("k32 EnumTimeFormatsA %lX:", flags[i]); SetLastError(0xBEEF);
            ok = EnumTimeFormatsA(formats_a, 0x409, flags[i]);
            printf(" = %d error %lu\n", ok, GetLastError());
            printf("k32 EnumTimeFormatsW %lX:", flags[i]); SetLastError(0xBEEF);
            ok = EnumTimeFormatsW(formats_w, 0x409, flags[i]);
            printf(" = %d error %lu\n", ok, GetLastError());
        }
        printf("k32 EnumTimeFormatsA stop:"); SetLastError(0xBEEF);
        n = EnumTimeFormatsA(first_a, 0x409, 0);
        printf(" = %d error %lu\n", n, GetLastError());
        SetLastError(0xBEEF);
        n = EnumTimeFormatsA(NULL, 0x409, 0);
        printf("k32 EnumTimeFormatsA nocallback: %d error %lu\n", n, GetLastError());
        printf("k32 EnumTimeFormatsA pl:"); SetLastError(0xBEEF);
        n = EnumTimeFormatsA(formats_a, 0x415, 0);
        printf(" = %d error %lu\n", n, GetLastError());
        SetLastError(0xBEEF);
        n = EnumTimeFormatsA(formats_a, 0x12345, 0);
        printf("k32 EnumTimeFormatsA badlocale: %d error %lu\n", n, GetLastError());
    }
    {
        static const DWORD flags[] = {0, 1 /* DATE_SHORTDATE */, 2 /* DATE_LONGDATE */, 8 /* DATE_YEARMONTH */, 3, 4, 0x10, 0x20 /* DATE_MONTHDAY */};
        for (i = 0; i < 8; i++) {
            BOOL ok;
            printf("k32 EnumDateFormatsA %lX:", flags[i]); SetLastError(0xBEEF);
            ok = EnumDateFormatsA(formats_a, 0x409, flags[i]);
            printf(" = %d error %lu\n", ok, GetLastError());
        }
        printf("k32 EnumDateFormatsA pl short:"); SetLastError(0xBEEF);
        n = EnumDateFormatsA(formats_a, 0x415, 1);
        printf(" = %d error %lu\n", n, GetLastError());
        printf("k32 EnumDateFormatsA pl long:"); SetLastError(0xBEEF);
        n = EnumDateFormatsA(formats_a, 0x415, 2);
        printf(" = %d error %lu\n", n, GetLastError());
        if (pEnumDateFormatsExEx) {
            printf("k32 EnumDateFormatsExEx short:"); SetLastError(0xBEEF);
            n = pEnumDateFormatsExEx(formats_exex, L"en-US", 1, 77);
            printf(" = %d error %lu\n", n, GetLastError());
            printf("k32 EnumDateFormatsExEx yearmonth:"); SetLastError(0xBEEF);
            n = pEnumDateFormatsExEx(formats_exex, L"en-US", 8, 78);
            printf(" = %d error %lu\n", n, GetLastError());
            SetLastError(0xBEEF);
            n = pEnumDateFormatsExEx(formats_exex, L"xx-YY", 1, 0);
            printf("k32 EnumDateFormatsExEx badlocale: %d error %lu\n", n, GetLastError());
        }
    }
    {
        static const struct { DWORD flags; const WCHAR *text; int room; } cases[] = {
            {0x80, L"\x0661\x0662\xFF11\x00B2x", 16}, {0x10, L"\xFF21\xFB01\x2460\x00B5", 16}, {0x20, L"e\x0301o\x0308z", 16}, {0x40, L"\x00E9\x00C5z", 16},
            {0x2000, L"\x00C6\xFB01\x0153\x00DFz", 16}, {0, L"abc", 16}, {0x60, L"abc", 16}, {0x80, L"abc", 0}, {0x80, L"abcd", 2}, {0x90, L"\xFF11\xFF21", 16},
            {0x2010, L"\xFB01", 16}, {0x1, L"abc", 16}, {0x80, L"", 16}, {0x40, L"\x00E9", 0}, {0x2000, L"\x00C6", 1}, {0x30, L"\xFF21", 16}, {0x50, L"\xFF21", 16},
        };
        for (i = 0; i < 17; i++) {
            memset(wbuf, 0x23, sizeof wbuf); SetLastError(0xBEEF);
            n = FoldStringW(cases[i].flags, cases[i].text, -1, wbuf, cases[i].room);
            printf("k32 FoldStringW %lX %d room %d: %d error %lu ", cases[i].flags, i, cases[i].room, n, GetLastError()); wides(wbuf, 9); printf("\n");
        }
        memset(wbuf, 0x23, sizeof wbuf); SetLastError(0xBEEF);
        n = FoldStringW(0x80, L"\x0661xyz", 2, wbuf, 16);
        printf("k32 FoldStringW counted: %d error %lu ", n, GetLastError()); wides(wbuf, 4); printf("\n");
        lstrcpyW(wbuf, L"abc"); SetLastError(0xBEEF);
        rc = FoldStringW(0x80, wbuf, -1, wbuf, 16);
        printf("k32 FoldStringW inplace: %d error %lu\n", rc, GetLastError());
        SetLastError(0xBEEF);
        rc = FoldStringW(0x80, NULL, -1, wbuf, 16);
        printf("k32 FoldStringW nosource: %d error %lu\n", rc, GetLastError());
        SetLastError(0xBEEF);
        rc = FoldStringW(0x80, L"abc", 0, wbuf, 16);
        printf("k32 FoldStringW zerocount: %d error %lu\n", rc, GetLastError());
        memset(buf, '#', sizeof buf); SetLastError(0xBEEF);
        n = FoldStringA(0x80, "a\xB2\xB9z", -1, buf, 16);
        printf("k32 FoldStringA digits: %d error %lu ", n, GetLastError()); bytes(buf, 6); printf("\n");
        memset(buf, '#', sizeof buf); SetLastError(0xBEEF);
        n = FoldStringA(0x40, "\xE9z", -1, buf, 16);
        printf("k32 FoldStringA composite: %d error %lu ", n, GetLastError()); bytes(buf, 6); printf("\n");
        SetLastError(0xBEEF);
        rc = FoldStringA(0x80, "abc", -1, NULL, 0);
        printf("k32 FoldStringA size: %d error %lu\n", rc, GetLastError());
        SetLastError(0xBEEF);
        rc = FoldStringA(0, "abc", -1, buf, 16);
        printf("k32 FoldStringA noflags: %d error %lu\n", rc, GetLastError());
    }
    if (pQueryIdleProcessorCycleTime) {
        ULONG64 cycles[256];
        SYSTEM_INFO info;
        ULONG length = 0;
        BOOL ok;
        GetSystemInfo(&info);
        SetLastError(0xBEEF);
        ok = pQueryIdleProcessorCycleTime(&length, NULL);
        printf("k32 QueryIdleProcessorCycleTime size: %d error %lu per processor %lu\n", ok, GetLastError(), length / info.dwNumberOfProcessors);
        length = 4; SetLastError(0xBEEF);
        ok = pQueryIdleProcessorCycleTime(&length, cycles);
        printf("k32 QueryIdleProcessorCycleTime small: %d error %lu per processor %lu\n", ok, GetLastError(), length / info.dwNumberOfProcessors);
        length = sizeof cycles; cycles[0] = 0; SetLastError(0xBEEF);
        ok = pQueryIdleProcessorCycleTime(&length, cycles);
        printf("k32 QueryIdleProcessorCycleTime: %d error %lu per processor %lu counted=%d\n", ok, GetLastError(), length / info.dwNumberOfProcessors, cycles[0] != 0);
        length = sizeof cycles; SetLastError(0xBEEF);
        ok = pQueryIdleProcessorCycleTimeEx(0, &length, cycles);
        printf("k32 QueryIdleProcessorCycleTimeEx 0: %d error %lu per processor %lu\n", ok, GetLastError(), length / info.dwNumberOfProcessors);
        length = sizeof cycles; SetLastError(0xBEEF);
        ok = pQueryIdleProcessorCycleTimeEx(9, &length, cycles);
        printf("k32 QueryIdleProcessorCycleTimeEx 9: %d error %lu length %lu\n", ok, GetLastError(), length);
    }
    {
        LDT_ENTRY entry;
        BOOL (WINAPI *GetThreadSelectorEntry)(HANDLE, DWORD, LDT_ENTRY *) = (BOOL (WINAPI *)(HANDLE, DWORD, LDT_ENTRY *))GetProcAddress(kernel32, "GetThreadSelectorEntry");
        memset(&entry, 0x55, sizeof entry); SetLastError(0xBEEF);
        n = GetThreadSelectorEntry(GetCurrentThread(), 0x23, &entry);
        printf("k32 GetThreadSelectorEntry 23: %d error %lu limit %04X base %04X type %X dpl %X pres %X\n", n, GetLastError(), entry.LimitLow, entry.BaseLow, entry.HighWord.Bits.Type, entry.HighWord.Bits.Dpl, entry.HighWord.Bits.Pres);
        SetLastError(0xBEEF);
        n = GetThreadSelectorEntry(GetCurrentThread(), 0xFFF8, &entry);
        printf("k32 GetThreadSelectorEntry fff8: %d error %lu\n", n, GetLastError());
        SetLastError(0xBEEF);
        n = GetThreadSelectorEntry(NULL, 0x23, &entry);
        printf("k32 GetThreadSelectorEntry nothread: %d error %lu\n", n, GetLastError());
    }
    {
        char target[64];
        SetLastError(0xBEEF);
        n = DefineDosDeviceA(0, "OTWX:", "C:\\Windows");
        printf("k32 DefineDosDeviceA: %d error %lu\n", n, GetLastError());
        memset(target, 0, sizeof target); SetLastError(0xBEEF);
        got = QueryDosDeviceA("OTWX:", target, sizeof target);
        printf("k32 QueryDosDeviceA defined: %lu error %lu ", got, GetLastError()); bytes(target, lstrlenA(target)); printf("\n");
        printf("k32 defined drive: attributes dir=%d\n", (GetFileAttributesA("OTWX:\\System32") & FILE_ATTRIBUTE_DIRECTORY) != 0 && GetFileAttributesA("OTWX:\\System32") != INVALID_FILE_ATTRIBUTES);
        SetLastError(0xBEEF);
        n = DefineDosDeviceA(DDD_REMOVE_DEFINITION, "OTWX:", NULL);
        printf("k32 DefineDosDeviceA remove: %d error %lu\n", n, GetLastError());
        SetLastError(0xBEEF);
        got = QueryDosDeviceA("OTWX:", target, sizeof target);
        printf("k32 QueryDosDeviceA removed: %lu error %lu\n", got, GetLastError());
        SetLastError(0xBEEF);
        n = DefineDosDeviceA(DDD_REMOVE_DEFINITION, "OTWX:", NULL);
        printf("k32 DefineDosDeviceA remove absent: %d error %lu\n", n, GetLastError());
        SetLastError(0xBEEF);
        n = DefineDosDeviceW(0, NULL, L"C:\\Windows");
        printf("k32 DefineDosDeviceW noname: %d error %lu\n", n, GetLastError());
        SetLastError(0xBEEF);
        n = DefineDosDeviceW(0x100, L"OTWX:", L"C:\\Windows");
        printf("k32 DefineDosDeviceW badflags: %d error %lu\n", n, GetLastError());
    }
    {
        struct { COMMCONFIG config; char more[64]; } cc;
        DCB dcb;
        COMMTIMEOUTS timeouts;
        static const char *specs[] = {"baud=9600 parity=N data=8 stop=1", "COM1:9600,n,8,1", "bogus", "baud=1200 parity=E data=7 stop=2 xon=on odsr=on octs=on dtr=hs rts=tg idsr=on", "96,o,7,1.5", "baud=115200", "", "COM1: baud=300", "9600,n,8,1,x", "9600,n,8,1,p", "baud=19200 parity=M stop=1.5", "data=9"};
        size = sizeof cc; memset(&cc, 0, sizeof cc); SetLastError(0xBEEF);
        n = GetDefaultCommConfigA("COM1", &cc.config, &size);
        printf("k32 GetDefaultCommConfigA COM1: %d error %lu\n", n, GetLastError());
        size = sizeof cc; SetLastError(0xBEEF);
        n = GetDefaultCommConfigA("OTWNONE", &cc.config, &size);
        printf("k32 GetDefaultCommConfigA none: %d error %lu\n", n, GetLastError());
        size = 4; SetLastError(0xBEEF);
        n = GetDefaultCommConfigA("COM1", &cc.config, &size);
        printf("k32 GetDefaultCommConfigA small: %d error %lu size %lu\n", n, GetLastError(), size);
        for (i = 0; i < 12; i++) {
            memset(&dcb, 0, sizeof dcb); dcb.DCBlength = sizeof dcb; dcb.BaudRate = 1; dcb.ByteSize = 1; dcb.Parity = 9; dcb.StopBits = 9;
            SetLastError(0xBEEF);
            n = BuildCommDCBA(specs[i], &dcb);
            printf("k32 BuildCommDCBA %d: %d error %lu baud %lu size %u parity %u stop %u flags %08lX xon %u xoff %u\n", i, n, GetLastError(), dcb.BaudRate, dcb.ByteSize, dcb.Parity, dcb.StopBits, ((DWORD *)&dcb)[2], (unsigned char)dcb.XonChar, (unsigned char)dcb.XoffChar);
        }
        for (i = 0; i < 3; i++) {
            static const char *with[] = {"baud=1200 to=on", "baud=1200 to=off", "baud=1200"};
            memset(&dcb, 0, sizeof dcb); dcb.DCBlength = sizeof dcb; memset(&timeouts, 0x11, sizeof timeouts);
            SetLastError(0xBEEF);
            n = BuildCommDCBAndTimeoutsA(with[i], &dcb, &timeouts);
            printf("k32 BuildCommDCBAndTimeoutsA %d: %d error %lu baud %lu timeouts %lX %lX %lX %lX %lX\n", i, n, GetLastError(), dcb.BaudRate, timeouts.ReadIntervalTimeout, timeouts.ReadTotalTimeoutMultiplier, timeouts.ReadTotalTimeoutConstant, timeouts.WriteTotalTimeoutMultiplier, timeouts.WriteTotalTimeoutConstant);
        }
        memset(&dcb, 0, sizeof dcb); SetLastError(0xBEEF);
        n = BuildCommDCBW(L"baud=2400 parity=O data=5 stop=1", &dcb);
        printf("k32 BuildCommDCBW: %d error %lu baud %lu size %u parity %u stop %u length %lu\n", n, GetLastError(), dcb.BaudRate, dcb.ByteSize, dcb.Parity, dcb.StopBits, dcb.DCBlength);
        got = 0xDEAD; SetLastError(0xBEEF);
        n = WaitCommEvent(INVALID_HANDLE_VALUE, &got, NULL);
        printf("k32 WaitCommEvent invalid: %d error %lu\n", n, GetLastError());
        file = CreateFileA(temp, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
        SetLastError(0xBEEF);
        n = WaitCommEvent(file, &got, NULL);
        printf("k32 WaitCommEvent file: %d error %lu\n", n, GetLastError());
        {
            FILE_SEGMENT_ELEMENT segments[2];
            OVERLAPPED overlapped;
            memset(segments, 0, sizeof segments); memset(&overlapped, 0, sizeof overlapped);
            SetLastError(0xBEEF);
            n = ReadFileScatter(file, segments, 4096, NULL, &overlapped);
            printf("k32 ReadFileScatter buffered: %d error %lu\n", n, GetLastError());
            SetLastError(0xBEEF);
            n = ReadFileScatter(INVALID_HANDLE_VALUE, segments, 4096, NULL, &overlapped);
            printf("k32 ReadFileScatter invalid: %d error %lu\n", n, GetLastError());
            SetLastError(0xBEEF);
            n = WriteFileGather(file, segments, 4096, NULL, &overlapped);
            printf("k32 WriteFileGather buffered: %d error %lu\n", n, GetLastError());
            SetLastError(0xBEEF);
            n = WriteFileGather(INVALID_HANDLE_VALUE, segments, 4096, NULL, &overlapped);
            printf("k32 WriteFileGather invalid: %d error %lu\n", n, GetLastError());
        }
        CloseHandle(file);
    }
    {
        HANDLE update;
        char self[MAX_PATH], copy[MAX_PATH];
        HMODULE loaded;
        GetModuleFileNameA(NULL, self, MAX_PATH);
        GetTempPathA(MAX_PATH, copy); lstrcatA(copy, "conf2255-res.exe");
        CopyFileA(self, copy, FALSE);
        SetLastError(0xBEEF);
        update = BeginUpdateResourceA("C:\\conf2255-none.exe", FALSE);
        printf("k32 BeginUpdateResourceA absent: %d error %lu\n", update != NULL, GetLastError());
        SetLastError(0xBEEF);
        update = BeginUpdateResourceA(temp, FALSE);
        printf("k32 BeginUpdateResourceA notimage: %d error %lu\n", update != NULL, GetLastError());
        if (update) EndUpdateResourceA(update, TRUE);
        SetLastError(0xBEEF);
        update = BeginUpdateResourceA(copy, FALSE);
        printf("k32 BeginUpdateResourceA: %d error %lu\n", update != NULL, GetLastError());
        SetLastError(0xBEEF);
        n = UpdateResourceA(update, MAKEINTRESOURCEA(10), MAKEINTRESOURCEA(7), 0x409, "payload", 7);
        printf("k32 UpdateResourceA add: %d error %lu\n", n, GetLastError());
        SetLastError(0xBEEF);
        n = EndUpdateResourceA(update, TRUE);
        printf("k32 EndUpdateResourceA discard: %d error %lu\n", n, GetLastError());
        loaded = LoadLibraryExA(copy, NULL, LOAD_LIBRARY_AS_DATAFILE);
        printf("k32 discarded: found=%d\n", FindResourceA(loaded, MAKEINTRESOURCEA(7), MAKEINTRESOURCEA(10)) != NULL);
        FreeLibrary(loaded);
        update = BeginUpdateResourceA(copy, FALSE);
        UpdateResourceA(update, MAKEINTRESOURCEA(10), MAKEINTRESOURCEA(7), 0x409, "payload", 7);
        SetLastError(0xBEEF);
        n = EndUpdateResourceA(update, FALSE);
        printf("k32 EndUpdateResourceA write: %d error %lu\n", n, GetLastError());
        loaded = LoadLibraryExA(copy, NULL, LOAD_LIBRARY_AS_DATAFILE);
        {
            HRSRC found = FindResourceA(loaded, MAKEINTRESOURCEA(7), MAKEINTRESOURCEA(10));
            printf("k32 written: found=%d size %lu\n", found != NULL, found ? SizeofResource(loaded, found) : 0);
        }
        FreeLibrary(loaded);
        SetLastError(0xBEEF);
        n = EndUpdateResourceA(NULL, FALSE);
        printf("k32 EndUpdateResourceA null: %d error %lu\n", n, GetLastError());
        SetLastError(0xBEEF);
        n = UpdateResourceA(NULL, MAKEINTRESOURCEA(10), MAKEINTRESOURCEA(7), 0x409, "payload", 7);
        printf("k32 UpdateResourceA null: %d error %lu\n", n, GetLastError());
        DeleteFileA(copy);
    }
    SetLastError(0xBEEF);
    n = ReplaceFileA("C:\\conf2255-none1", "C:\\conf2255-none2", NULL, 0, NULL, NULL);
    printf("k32 ReplaceFileA absent: %d error %lu\n", n, GetLastError());
    file = CreateFileA(other, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(file, "new", 3, &got, NULL);
    CloseHandle(file);
    SetLastError(0xBEEF);
    n = ReplaceFileA(temp, "C:\\conf2255-none2", NULL, 0, NULL, NULL);
    printf("k32 ReplaceFileA noreplacement: %d error %lu\n", n, GetLastError());
    SetLastError(0xBEEF);
    n = ReplaceFileA(temp, other, NULL, 0, NULL, NULL);
    st = GetLastError();
    printf("k32 ReplaceFileA: %d error %lu replaced there=%d replacement gone=%d\n", n, st, GetFileAttributesA(temp) != INVALID_FILE_ATTRIBUTES, GetFileAttributesA(other) == INVALID_FILE_ATTRIBUTES);
    DeleteFileA(temp); DeleteFileA(other);
    SetLastError(0xBEEF);
    n = SetLocaleInfoA(0x409, LOCALE_SDATE, NULL);
    printf("k32 SetLocaleInfoA nodata: %d error %lu\n", n, GetLastError());
    SetLastError(0xBEEF);
    n = SetLocaleInfoA(0x409, 0x7FFF, "x");
    printf("k32 SetLocaleInfoA badtype: %d error %lu\n", n, GetLastError());
    SetLastError(0xBEEF);
    n = SetLocaleInfoW(0x409, LOCALE_SENGLANGUAGE, L"x");
    printf("k32 SetLocaleInfoW readonly: %d error %lu\n", n, GetLastError());
    if (pSetUserGeoID) {
        SetLastError(0xBEEF);
        n = pSetUserGeoID(0x12345);
        printf("k32 SetUserGeoID bad: %d error %lu\n", n, GetLastError());
    }
    if (pFindActCtxSectionGuid) {
        GUID guid = {0x12345678, 1, 2, {3, 4, 5, 6, 7, 8, 9, 10}};
        struct { ULONG cbSize; char rest[128]; } data;
        memset(&data, 0, sizeof data); data.cbSize = 64;
        SetLastError(0xBEEF);
        n = pFindActCtxSectionGuid(0, NULL, 4 /* COM server redirection */, &guid, &data);
        printf("k32 FindActCtxSectionGuid: %d error %lu\n", n, GetLastError());
        SetLastError(0xBEEF);
        n = pFindActCtxSectionGuid(0, NULL, 4, NULL, &data);
        printf("k32 FindActCtxSectionGuid noguid: %d error %lu\n", n, GetLastError());
    }
    if (pZombifyActCtx) {
        SetLastError(0xBEEF);
        n = pZombifyActCtx(NULL);
        printf("k32 ZombifyActCtx null: %d error %lu\n", n, GetLastError());
        SetLastError(0xBEEF);
        n = pZombifyActCtx(INVALID_HANDLE_VALUE);
        printf("k32 ZombifyActCtx invalid: %d error %lu\n", n, GetLastError());
    }
    if (pGetFileMUIInfo) {
        size = 0; SetLastError(0xBEEF);
        n = pGetFileMUIInfo(0, L"C:\\Windows\\notepad.exe", NULL, &size);
        printf("k32 GetFileMUIInfo size: %d error %lu size=%d\n", n, GetLastError(), size != 0);
        size = 0; SetLastError(0xBEEF);
        n = pGetFileMUIInfo(0, L"C:\\conf2255-none.exe", NULL, &size);
        printf("k32 GetFileMUIInfo absent: %d error %lu\n", n, GetLastError());
        SetLastError(0xBEEF);
        n = pGetFileMUIInfo(0, NULL, NULL, &size);
        printf("k32 GetFileMUIInfo nopath: %d error %lu\n", n, GetLastError());
    }
    printf("k32 console exports: close=%d duplicate=%d wait=%d\n", pCloseConsoleHandle != NULL, pDuplicateConsoleHandle != NULL, pGetConsoleInputWaitHandle != NULL);
    if (pCloseConsoleHandle) {
        SetLastError(0xBEEF);
        n = pCloseConsoleHandle((HANDLE)(ULONG_PTR)0xABCDE0);
        printf("k32 CloseConsoleHandle bad: %d error %lu\n", n, GetLastError());
    }
    if (pDuplicateConsoleHandle) {
        HANDLE copy;
        SetLastError(0xBEEF);
        copy = pDuplicateConsoleHandle((HANDLE)(ULONG_PTR)0xABCDE0, 0, FALSE, DUPLICATE_SAME_ACCESS);
        printf("k32 DuplicateConsoleHandle bad: %d error %lu\n", copy != NULL && copy != INVALID_HANDLE_VALUE, GetLastError());
    }
    SetLastError(0xBEEF);
    n = SetVolumeMountPointA("C:\\conf2255-none\\", "\\\\?\\Volume{00000000-0000-0000-0000-000000000000}\\");
    printf("k32 SetVolumeMountPointA absent: %d error %lu\n", n, GetLastError());
    SetLastError(0xBEEF);
    n = DeleteVolumeMountPointA("C:\\conf2255-none\\");
    printf("k32 DeleteVolumeMountPointA absent: %d error %lu\n", n, GetLastError());
    SetLastError(0xBEEF);
    n = DeleteVolumeMountPointA("C:\\Windows\\");
    printf("k32 DeleteVolumeMountPointA folder: %d error %lu\n", n, GetLastError());
    if (pCheckNameLegalDOS8Dot3A) {
        static const char *names[] = {"abc.txt", "abcdefghi.txt", "a b.txt", "abc.text", ".txt", "a.b.c", "ABC", "a+b.txt", "", "abc.", "\xE9.txt", "a*b"};
        for (i = 0; i < 12; i++) {
            BOOL spaces = 9, legal = 9;
            SetLastError(0xBEEF);
            n = pCheckNameLegalDOS8Dot3A(names[i], NULL, 0, &spaces, &legal);
            printf("k32 CheckNameLegalDOS8Dot3A %d: %d error %lu spaces %d legal %d\n", i, n, GetLastError(), spaces, legal);
        }
    }
    {
        HMODULE advapi = LoadLibraryA("advapi32.dll"), msvcrt = LoadLibraryA("msvcrt.dll");
        BOOL (WINAPI *impersonate)(HANDLE) = (BOOL (WINAPI *)(HANDLE))GetProcAddress(advapi, "ImpersonateNamedPipeClient");
        unsigned (__cdecl *statusfp)(void) = (unsigned (__cdecl *)(void))GetProcAddress(msvcrt, "_statusfp");
        unsigned (__cdecl *clearfp)(void) = (unsigned (__cdecl *)(void))GetProcAddress(msvcrt, "_clearfp");
        WCHAR *(__cdecl *wcstok_)(WCHAR *, const WCHAR *) = (WCHAR *(__cdecl *)(WCHAR *, const WCHAR *))GetProcAddress(msvcrt, "wcstok");
        volatile double zero = 0.0, one = 1.0, three = 3.0, result;
        WCHAR text[] = L",a,,b c;", *token;
        SetLastError(0xBEEF);
        n = impersonate(INVALID_HANDLE_VALUE);
        printf("k32 ImpersonateNamedPipeClient invalid: %d error %lu\n", n, GetLastError());
        file = CreateFileA("NUL", GENERIC_READ, 0, NULL, OPEN_EXISTING, 0, NULL);
        SetLastError(0xBEEF);
        n = impersonate(file);
        printf("k32 ImpersonateNamedPipeClient file: %d error %lu\n", n, GetLastError());
        CloseHandle(file);
        clearfp();
        printf("k32 _statusfp clear: %X\n", statusfp());
        result = one / three;
        printf("k32 _statusfp inexact: %X\n", statusfp());
        result = one / zero;
        printf("k32 _statusfp zerodivide: %X\n", statusfp());
        printf("k32 _clearfp: %X then %X\n", clearfp(), statusfp());
        (void)result;
        printf("k32 wcstok:");
        for (token = wcstok_(text, L", "); token; token = wcstok_(NULL, L", ")) { printf(" ["); wides(token, lstrlenW(token)); printf("]@%d", (int)(token - text)); }
        printf("\n");
    }
}

int main(int argc, char **argv)
{
    const char *section = argc > 1 ? argv[1] : "";
    ntdll = GetModuleHandleA("ntdll.dll");
    kernel32 = GetModuleHandleA("kernel32.dll");
    setvbuf(stdout, NULL, _IONBF, 0);
    __try {
        if (!strcmp(section, "str")) str();
        else if (!strcmp(section, "bits")) bits();
        else if (!strcmp(section, "time")) timef();
        else if (!strcmp(section, "nt")) nt();
        else if (!strcmp(section, "env")) env();
        else if (!strcmp(section, "path")) path();
        else if (!strcmp(section, "k32")) k32();
        else { printf("usage: conf2255 str|bits|time|nt|env|path|k32\n"); return 2; }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("\n%s fault %08lX\n", section, GetExceptionCode());
        return 3;
    }
    return 0;
}
