/* What Windows answers for the functions of NTDLL OTW still lacked after
 * conf2255 (#2255, round 2): UTF-8, OEM and size conversions, counted
 * string comparisons and hashes (str), access control lists, security
 * descriptors, privileges and tokens (sec), registry helpers (key), time,
 * CRC, bits and compression (num), the loader, atoms, jobs, locks, ports,
 * threads and pointers (obj).
 *
 * Each line is `section name case: values`. Nothing that changes from run
 * to run is printed (handles, addresses, times): only whether they are
 * what they should be.
 *
 * cl /nologo /W3 /MT ntdll2255.c   (x64 and x86); ntdll2255 SECTION
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <string.h>

#pragma comment(lib, "advapi32.lib")
#pragma comment(lib, "user32.lib")

typedef LONG NTSTATUS;
typedef struct { USHORT Length, MaximumLength; char *Buffer; } ASTR;
typedef struct { USHORT Length, MaximumLength; WCHAR *Buffer; } USTR;
typedef struct { ULONG Length; HANDLE Root; USTR *Name; ULONG Attributes; void *Security, *Quality; } OBJ;
typedef struct { union { NTSTATUS Status; void *Pointer; } u; ULONG_PTR Information; } IOSB_;
typedef struct { ULONG SizeOfBitMap; ULONG *Buffer; } BITMAP_;

static HMODULE ntdll;
static ULONG st;
#define NT(ret, name, args) ret (NTAPI *name) args = (ret (NTAPI *) args)GetProcAddress(ntdll, #name)
#define ST(name, args) NT(NTSTATUS, name, args)

static void hexes(const void *p, int n)
{
    int i;
    for (i = 0; i < n; i++) printf("%02X", ((const unsigned char *)p)[i]);
}
static void units(const WCHAR *p, int n)
{
    int i;
    for (i = 0; i < n; i++) printf("%04X", p[i]);
}
static USTR *ustr(USTR *u, const WCHAR *text)
{
    u->Buffer = (WCHAR *)text;
    u->Length = (USHORT)(lstrlenW(text) * 2);
    u->MaximumLength = u->Length + 2;
    return u;
}
static ASTR *astr(ASTR *a, const char *text)
{
    a->Buffer = (char *)text;
    a->Length = (USHORT)strlen(text);
    a->MaximumLength = a->Length + 1;
    return a;
}

/* ── strings and code pages ──────────────────────────────────────────── */

static void str(void)
{
    ST(RtlUTF8ToUnicodeN, (WCHAR *, ULONG, ULONG *, const char *, ULONG));
    ST(RtlUnicodeToUTF8N, (char *, ULONG, ULONG *, const WCHAR *, ULONG));
    ST(RtlMultiByteToUnicodeSize, (ULONG *, const char *, ULONG));
    ST(RtlUnicodeToMultiByteSize, (ULONG *, const WCHAR *, ULONG));
    ST(RtlUpcaseUnicodeToMultiByteN, (char *, ULONG, ULONG *, const WCHAR *, ULONG));
    ST(RtlOemToUnicodeN, (WCHAR *, ULONG, ULONG *, const char *, ULONG));
    ST(RtlUnicodeToOemN, (char *, ULONG, ULONG *, const WCHAR *, ULONG));
    ST(RtlUpcaseUnicodeToOemN, (char *, ULONG, ULONG *, const WCHAR *, ULONG));
    ST(RtlOemStringToUnicodeString, (USTR *, const ASTR *, BOOLEAN));
    ST(RtlUnicodeStringToOemString, (ASTR *, const USTR *, BOOLEAN));
    ST(RtlUpcaseUnicodeStringToOemString, (ASTR *, const USTR *, BOOLEAN));
    ST(RtlUpcaseUnicodeStringToAnsiString, (ASTR *, const USTR *, BOOLEAN));
    ST(RtlUnicodeStringToCountedOemString, (ASTR *, const USTR *, BOOLEAN));
    ST(RtlUpcaseUnicodeStringToCountedOemString, (ASTR *, const USTR *, BOOLEAN));
    ST(RtlUTF8StringToUnicodeString, (USTR *, const ASTR *, BOOLEAN));
    ST(RtlUnicodeStringToUTF8String, (ASTR *, const USTR *, BOOLEAN));
    NT(ULONG, RtlxAnsiStringToUnicodeSize, (const ASTR *));
    NT(ULONG, RtlxUnicodeStringToAnsiSize, (const USTR *));
    NT(ULONG, RtlxOemStringToUnicodeSize, (const ASTR *));
    NT(ULONG, RtlxUnicodeStringToOemSize, (const USTR *));
    NT(BOOLEAN, RtlEqualString, (const ASTR *, const ASTR *, BOOLEAN));
    NT(BOOLEAN, RtlPrefixString, (const ASTR *, const ASTR *, BOOLEAN));
    NT(LONG, RtlCompareUnicodeStrings, (const WCHAR *, SIZE_T, const WCHAR *, SIZE_T, BOOLEAN));
    ST(RtlHashUnicodeString, (const USTR *, BOOLEAN, ULONG, ULONG *));
    NT(WCHAR, RtlDowncaseUnicodeChar, (WCHAR));
    ST(RtlValidateUnicodeString, (ULONG, const USTR *));
    ST(RtlInitAnsiStringEx, (ASTR *, const char *));
    ST(RtlInitUTF8StringEx, (ASTR *, const char *));
    ST(RtlFindCharInUnicodeString, (ULONG, const USTR *, const USTR *, USHORT *));
    NT(BOOLEAN, RtlIsNameLegalDOS8Dot3, (const USTR *, ASTR *, BOOLEAN *));
    ST(RtlIdnToAscii, (DWORD, const WCHAR *, LONG, WCHAR *, LONG *));
    ST(RtlIdnToUnicode, (DWORD, const WCHAR *, LONG, WCHAR *, LONG *));
    ST(RtlNormalizeString, (ULONG, const WCHAR *, LONG, WCHAR *, LONG *));
    ST(RtlIsNormalizedString, (ULONG, const WCHAR *, LONG, BOOLEAN *));
    WCHAR w[64];
    char b[64];
    ULONG got;
    int i;
    {
        static const struct { const char *name, *text; int n, room; } c[] = {
            {"ascii", "abc", 3, 64}, {"two", "\xC5\xBB", 2, 64}, {"three", "\xE2\x82\xAC", 3, 64}, {"four", "\xF0\x9F\x98\x80", 4, 64},
            {"ff", "a\xFF" "b", 3, 64}, {"cut", "a\xE2\x82", 3, 64}, {"cutmid", "\xE2\x82" "bc", 4, 64}, {"surrogate", "\xED\xA0\x80", 3, 64}, {"overlong", "\xC0\x80", 2, 64},
            {"cutfour", "\xF0\x9F\x98", 3, 64}, {"short", "abc", 3, 4}, {"odd", "abc", 3, 5}, {"pair", "\xF0\x9F\x98\x80", 4, 2}, {"empty", "", 0, 64}, {"shortbad", "\xFF" "bc", 3, 4}};
        for (i = 0; i < 15; i++) {
            memset(w, 0x23, sizeof w);
            got = 77;
            st = (ULONG)RtlUTF8ToUnicodeN(w, c[i].room, &got, c[i].text, c[i].n);
            printf("str RtlUTF8ToUnicodeN %s: %08lX %lu ", c[i].name, st, got); units(w, 5);
            got = 77;
            st = (ULONG)RtlUTF8ToUnicodeN(NULL, 0, &got, c[i].text, c[i].n);
            printf(" size %08lX %lu\n", st, got);
        }
        st = (ULONG)RtlUTF8ToUnicodeN(w, 64, &got, NULL, 0);
        printf("str RtlUTF8ToUnicodeN nosource: %08lX\n", st);
        st = (ULONG)RtlUTF8ToUnicodeN(NULL, 0, NULL, "a", 1);
        printf("str RtlUTF8ToUnicodeN nothing: %08lX\n", st);
        st = (ULONG)RtlUTF8ToUnicodeN(w, 64, NULL, "a", 1);
        printf("str RtlUTF8ToUnicodeN nosize: %08lX\n", st);
    }
    {
        static const WCHAR t0[] = {'a', 0x17B, 0x20AC, 0xD83D, 0xDE00}, t1[] = {'a', 0xD83D, 'b'}, t2[] = {0xDE00, 'b'}, t3[] = {'a', 0xD83D};
        static const struct { const char *name; const WCHAR *text; int n, room; } c[] = {
            {"all", t0, 10, 64}, {"high", t1, 6, 64}, {"low", t2, 4, 64}, {"end", t3, 4, 64}, {"short", t0, 10, 5}, {"shortpair", t0, 10, 8}, {"odd", t0, 3, 64}, {"empty", t0, 0, 64}, {"shorthigh", t1, 6, 3}};
        for (i = 0; i < 9; i++) {
            memset(b, '#', sizeof b);
            got = 77;
            st = (ULONG)RtlUnicodeToUTF8N(b, c[i].room, &got, c[i].text, c[i].n);
            printf("str RtlUnicodeToUTF8N %s: %08lX %lu ", c[i].name, st, got); hexes(b, 12);
            got = 77;
            st = (ULONG)RtlUnicodeToUTF8N(NULL, 0, &got, c[i].text, c[i].n);
            printf(" size %08lX %lu\n", st, got);
        }
        st = (ULONG)RtlUnicodeToUTF8N(b, 64, &got, NULL, 0);
        printf("str RtlUnicodeToUTF8N nosource: %08lX\n", st);
    }
    {
        static const WCHAR t[] = {'a', 0xE9, 0x20AC, 0x142, 0x416};
        static const char o[] = "a\x82\xE1\xC4";
        st = (ULONG)RtlMultiByteToUnicodeSize(&got, "a\xE9z", 3);
        printf("str RtlMultiByteToUnicodeSize: %08lX %lu\n", st, got);
        st = (ULONG)RtlUnicodeToMultiByteSize(&got, t, 10);
        printf("str RtlUnicodeToMultiByteSize: %08lX %lu\n", st, got);
        memset(b, '#', sizeof b);
        st = (ULONG)RtlUpcaseUnicodeToMultiByteN(b, 64, &got, t, 10);
        printf("str RtlUpcaseUnicodeToMultiByteN: %08lX %lu ", st, got); hexes(b, 6); printf("\n");
        memset(b, '#', sizeof b);
        st = (ULONG)RtlUnicodeToOemN(b, 64, &got, t, 10);
        printf("str RtlUnicodeToOemN: %08lX %lu ", st, got); hexes(b, 6); printf("\n");
        memset(b, '#', sizeof b);
        st = (ULONG)RtlUnicodeToOemN(b, 2, &got, t, 10);
        printf("str RtlUnicodeToOemN short: %08lX %lu ", st, got); hexes(b, 6); printf("\n");
        memset(b, '#', sizeof b);
        st = (ULONG)RtlUpcaseUnicodeToOemN(b, 64, &got, t, 10);
        printf("str RtlUpcaseUnicodeToOemN: %08lX %lu ", st, got); hexes(b, 6); printf("\n");
        memset(w, 0x23, sizeof w);
        st = (ULONG)RtlOemToUnicodeN(w, 64, &got, o, 4);
        printf("str RtlOemToUnicodeN: %08lX %lu ", st, got); units(w, 5); printf("\n");
        memset(w, 0x23, sizeof w);
        st = (ULONG)RtlOemToUnicodeN(w, 5, &got, o, 4);
        printf("str RtlOemToUnicodeN short: %08lX %lu ", st, got); units(w, 5); printf("\n");
    }
    {
        USTR u, in;
        ASTR a, oem;
        const struct { const char *name; NTSTATUS (NTAPI *f)(ASTR *, const USTR *, BOOLEAN); } c[] = {
            {"RtlUnicodeStringToOemString", RtlUnicodeStringToOemString}, {"RtlUpcaseUnicodeStringToOemString", RtlUpcaseUnicodeStringToOemString},
            {"RtlUpcaseUnicodeStringToAnsiString", RtlUpcaseUnicodeStringToAnsiString},
            {"RtlUnicodeStringToCountedOemString", RtlUnicodeStringToCountedOemString}, {"RtlUpcaseUnicodeStringToCountedOemString", RtlUpcaseUnicodeStringToCountedOemString},
            {"RtlUnicodeStringToUTF8String", RtlUnicodeStringToUTF8String}};
        static const WCHAR *texts[] = {L"ab\xE9", L"", L"a\x416"};
        static const char *names[] = {"text", "empty", "unmapped"};
        int k, room;
        for (i = 0; i < 6; i++) {
            if (!c[i].f) { printf("str %s: not there\n", c[i].name); continue; }
            for (k = 0; k < 3; k++) {
                memset(&a, 0, sizeof a);
                st = (ULONG)c[i].f(&a, ustr(&in, texts[k]), TRUE);
                printf("str %s %s: %08lX %u %u ", c[i].name, names[k], st, a.Length, a.MaximumLength);
                if (a.Buffer) hexes(a.Buffer, a.MaximumLength); else printf("none");
                printf("\n");
            }
            ustr(&in, texts[0]);
            for (room = 2; room <= 4; room++) {
                memset(b, '#', sizeof b);
                a.Buffer = b; a.Length = 1; a.MaximumLength = (USHORT)room;
                st = (ULONG)c[i].f(&a, &in, FALSE);
                printf("str %s room%d: %08lX %u %u ", c[i].name, room, st, a.Length, a.MaximumLength); hexes(b, 5); printf("\n");
            }
        }
        for (i = 0; i < 2; i++) {
            NTSTATUS (NTAPI *f)(USTR *, const ASTR *, BOOLEAN) = i ? RtlUTF8StringToUnicodeString : RtlOemStringToUnicodeString;
            const char *name = i ? "RtlUTF8StringToUnicodeString" : "RtlOemStringToUnicodeString";
            if (!f) { printf("str %s: not there\n", name); continue; }
            astr(&oem, i ? "ab\xC3\xA9" : "ab\x82");
            st = (ULONG)f(&u, &oem, TRUE);
            printf("str %s text: %08lX %u %u ", name, st, u.Length, u.MaximumLength); units(u.Buffer, 4); printf("\n");
            memset(w, 0x23, sizeof w);
            u.Buffer = w; u.Length = 2; u.MaximumLength = 6;
            st = (ULONG)f(&u, &oem, FALSE);
            printf("str %s room6: %08lX %u %u ", name, st, u.Length, u.MaximumLength); units(w, 4); printf("\n");
        }
        printf("str sizes: %lu %lu %lu %lu\n", RtlxAnsiStringToUnicodeSize(astr(&a, "abc")), RtlxUnicodeStringToAnsiSize(ustr(&u, L"abc")), RtlxOemStringToUnicodeSize(astr(&a, "abc")), RtlxUnicodeStringToOemSize(ustr(&u, L"abc")));
    }
    {
        ASTR a, x;
        USTR u;
        static const WCHAR *t[] = {L"abc", L"ABC", L"abd", L"ab", L"", L"\xE9", L"\xC9"};
        printf("str RtlEqualString: %d %d %d\n", RtlEqualString(astr(&a, "abc"), astr(&x, "ABC"), FALSE), RtlEqualString(&a, &x, TRUE), RtlEqualString(astr(&a, "\xE9"), astr(&x, "\xC9"), TRUE));
        printf("str RtlPrefixString: %d %d %d %d\n", RtlPrefixString(astr(&a, "ab"), astr(&x, "ABC"), FALSE), RtlPrefixString(&a, &x, TRUE), RtlPrefixString(&x, &a, TRUE), RtlPrefixString(astr(&a, ""), &x, FALSE));
        printf("str RtlCompareUnicodeStrings:");
        for (i = 1; i < 7; i++) printf(" %ld/%ld", RtlCompareUnicodeStrings(t[i - 1], lstrlenW(t[i - 1]), t[i], lstrlenW(t[i]), FALSE), RtlCompareUnicodeStrings(t[i - 1], lstrlenW(t[i - 1]), t[i], lstrlenW(t[i]), TRUE));
        printf("\n");
        for (i = 0; i < 3; i++) {
            got = 77;
            st = (ULONG)RtlHashUnicodeString(ustr(&u, L"Kernel32.dll"), FALSE, i, &got);
            printf("str RtlHashUnicodeString %d: %08lX %08lX", i, st, got);
            got = 77;
            st = (ULONG)RtlHashUnicodeString(&u, TRUE, i, &got);
            printf(" folded %08lX %08lX\n", st, got);
        }
        st = (ULONG)RtlHashUnicodeString(&u, TRUE, 0, NULL);
        printf("str RtlHashUnicodeString none: %08lX\n", st);
        printf("str RtlDowncaseUnicodeChar: %04X %04X %04X %04X %04X\n", RtlDowncaseUnicodeChar('A'), RtlDowncaseUnicodeChar('z'), RtlDowncaseUnicodeChar(0xC9), RtlDowncaseUnicodeChar(0x416), RtlDowncaseUnicodeChar(0x130));
        printf("str RtlValidateUnicodeString: %08lX", (ULONG)RtlValidateUnicodeString(0, &u));
        printf(" %08lX", (ULONG)RtlValidateUnicodeString(1, &u));
        printf(" %08lX", (ULONG)RtlValidateUnicodeString(0, NULL));
        u.Length = 3; printf(" %08lX", (ULONG)RtlValidateUnicodeString(0, &u));
        u.Length = 4; u.MaximumLength = 2; printf(" %08lX", (ULONG)RtlValidateUnicodeString(0, &u));
        u.Length = 2; u.MaximumLength = 3; printf(" %08lX", (ULONG)RtlValidateUnicodeString(0, &u));
        u.MaximumLength = 4; u.Buffer = NULL; printf(" %08lX", (ULONG)RtlValidateUnicodeString(0, &u));
        u.Length = 0; u.MaximumLength = 0; printf(" %08lX\n", (ULONG)RtlValidateUnicodeString(0, &u));
        a.Length = 9;
        st = (ULONG)RtlInitAnsiStringEx(&a, "abc"); printf("str RtlInitAnsiStringEx: %08lX %u %u", st, a.Length, a.MaximumLength);
        st = (ULONG)RtlInitAnsiStringEx(&a, NULL); printf(" null %08lX %u %u %d\n", st, a.Length, a.MaximumLength, a.Buffer == NULL);
        if (RtlInitUTF8StringEx) { st = (ULONG)RtlInitUTF8StringEx(&a, "abc"); printf("str RtlInitUTF8StringEx: %08lX %u %u\n", st, a.Length, a.MaximumLength); }
    }
    {
        USTR in, set;
        ULONG flags;
        for (flags = 0; flags < 8; flags++) {
            USHORT at = 0x7777;
            st = (ULONG)RtlFindCharInUnicodeString(flags, ustr(&in, L"C:\\dir\\File.txt"), ustr(&set, L"\\F"), &at);
            printf("str RtlFindCharInUnicodeString %lu: %08lX %04X", flags, st, at);
            at = 0x7777;
            st = (ULONG)RtlFindCharInUnicodeString(flags, ustr(&in, L"xyz"), ustr(&set, L"q"), &at);
            printf(" none %08lX %04X\n", st, at);
        }
    }
    {
        static const WCHAR *t[] = {L"FILE.TXT", L"file.txt", L"LONGNAME1.TXT", L"A B.TXT", L"A.B.C", L".A", L"A.", L"", L".", L"..", L"A+B", L"NAME.LONG", L"A*B", L"\x416.TXT"};
        for (i = 0; i < 14; i++) {
            USTR u;
            ASTR a;
            BOOLEAN spaces = 9, legal;
            memset(b, '#', sizeof b);
            a.Buffer = b; a.Length = 0; a.MaximumLength = 12;
            legal = RtlIsNameLegalDOS8Dot3(ustr(&u, t[i]), &a, &spaces);
            printf("str RtlIsNameLegalDOS8Dot3 %d: %d spaces %d %u\n", i, legal, spaces, a.Length);
        }
    }
    {
        static const WCHAR *hosts[] = {L"example.com", L"b\xFC" L"cher.example", L"xn--bcher-kva.example", L"a..b", L""};
        LONG n;
        for (i = 0; i < 5; i++) {
            memset(w, 0x23, sizeof w);
            n = 64;
            st = (ULONG)RtlIdnToAscii(0, hosts[i], -1, w, &n);
            printf("str RtlIdnToAscii %d: %08lX %ld", i, st, n);
            if (!st) { printf(" "); units(w, n > 24 ? 24 : n); }
            memset(w, 0x23, sizeof w);
            n = 64;
            st = (ULONG)RtlIdnToUnicode(0, hosts[i], -1, w, &n);
            printf(" unicode %08lX %ld", st, n);
            if (!st) { printf(" "); units(w, n > 24 ? 24 : n); }
            printf("\n");
        }
        n = 4;
        st = (ULONG)RtlIdnToAscii(0, hosts[0], -1, w, &n);
        printf("str RtlIdnToAscii short: %08lX %ld\n", st, n);
        n = 0;
        st = (ULONG)RtlIdnToAscii(0, hosts[1], -1, NULL, &n);
        printf("str RtlIdnToAscii size: %08lX %ld\n", st, n);
        n = 64;
        st = (ULONG)RtlNormalizeString(1, L"e\x301x", -1, w, &n);
        printf("str RtlNormalizeString c: %08lX %ld ", st, n); units(w, 3); printf("\n");
        n = 64;
        st = (ULONG)RtlNormalizeString(1, L"e\x301x", 3, w, &n);
        printf("str RtlNormalizeString counted: %08lX %ld\n", st, n);
        n = 1;
        st = (ULONG)RtlNormalizeString(2, L"\xE9x", 2, w, &n);
        printf("str RtlNormalizeString short: %08lX %ld\n", st, n);
        n = 0;
        st = (ULONG)RtlNormalizeString(1, L"e\x301x", 3, NULL, &n);
        printf("str RtlNormalizeString size: %08lX %ld\n", st, n);
        n = 64;
        st = (ULONG)RtlNormalizeString(1, L"a\xD800z", 3, w, &n);
        printf("str RtlNormalizeString lone: %08lX %ld\n", st, n);
        n = 64;
        st = (ULONG)RtlNormalizeString(3, L"a", 1, w, &n);
        printf("str RtlNormalizeString form: %08lX %ld\n", st, n);
        {
            BOOLEAN yes = 9;
            st = (ULONG)RtlIsNormalizedString(1, L"e\x301x", 3, &yes);
            printf("str RtlIsNormalizedString: %08lX %d", st, yes);
            st = (ULONG)RtlIsNormalizedString(2, L"e\x301x", 3, &yes);
            printf(" %08lX %d", st, yes);
            yes = 9;
            st = (ULONG)RtlIsNormalizedString(1, L"a\xD800z", 3, &yes);
            printf(" lone %08lX %d\n", st, yes);
        }
    }
}

/* ── security ────────────────────────────────────────────────────────── */

static void sec(void)
{
    ST(RtlCreateAcl, (ACL *, ULONG, ULONG));
    ST(RtlAddAce, (ACL *, ULONG, ULONG, void *, ULONG));
    ST(RtlDeleteAce, (ACL *, ULONG));
    ST(RtlAddAccessDeniedAce, (ACL *, ULONG, ACCESS_MASK, SID *));
    ST(RtlAddAuditAccessAce, (ACL *, ULONG, ACCESS_MASK, SID *, BOOLEAN, BOOLEAN));
    ST(RtlAddAuditAccessAceEx, (ACL *, ULONG, ULONG, ACCESS_MASK, SID *, BOOLEAN, BOOLEAN));
    ST(RtlAddMandatoryAce, (ACL *, ULONG, ULONG, SID *, ULONG, ACCESS_MASK));
    ST(RtlQueryInformationAcl, (ACL *, void *, ULONG, ULONG));
    NT(BOOLEAN, RtlValidSid, (void *));
    NT(ULONG, RtlLengthSecurityDescriptor, (void *));
    NT(void, RtlMapGenericMask, (ACCESS_MASK *, GENERIC_MAPPING *));
    NT(void, RtlCopyLuid, (LUID *, LUID *));
    ST(RtlGetSaclSecurityDescriptor, (void *, BOOLEAN *, ACL **, BOOLEAN *));
    ST(RtlSetSaclSecurityDescriptor, (void *, BOOLEAN, ACL *, BOOLEAN));
    ST(RtlSelfRelativeToAbsoluteSD, (void *, void *, ULONG *, ACL *, ULONG *, ACL *, ULONG *, SID *, ULONG *, SID *, ULONG *));
    ST(RtlAbsoluteToSelfRelativeSD, (void *, void *, ULONG *));
    NT(BOOLEAN, RtlValidRelativeSecurityDescriptor, (void *, ULONG, ULONG));
    ST(RtlCreateServiceSid, (USTR *, SID *, ULONG *));
    ST(RtlCreateVirtualAccountSid, (const USTR *, ULONG, SID *, ULONG *));
    ST(RtlAdjustPrivilege, (ULONG, BOOLEAN, BOOLEAN, BOOLEAN *));
    ST(NtDuplicateToken, (HANDLE, ACCESS_MASK, OBJ *, BOOLEAN, ULONG, HANDLE *));
    ST(NtPrivilegeCheck, (HANDLE, PRIVILEGE_SET *, BOOLEAN *));
    ST(NtFilterToken, (HANDLE, ULONG, void *, void *, void *, HANDLE *));
    ST(RtlImpersonateSelf, (ULONG));
    ST(RtlCheckTokenMembership, (HANDLE, SID *, BOOLEAN *));
    static SID everyone = {1, 1, {0, 0, 0, 0, 0, 1}, {0}}, medium = {1, 1, {0, 0, 0, 0, 0, 16}, {0x2000}};
    union { ACL acl; char room[128]; } a, x, dst;
    ULONG info[8];
    int i;
    memset(&a, 0, sizeof a);
    RtlCreateAcl(&a.acl, 64, 2);
    st = (ULONG)RtlAddAccessDeniedAce(&a.acl, 2, 0x11, &everyone);
    printf("sec RtlAddAccessDeniedAce: %08lX ", st); hexes(&a, 28); printf("\n");
    st = (ULONG)RtlAddAuditAccessAce(&a.acl, 2, 0x22, &everyone, TRUE, FALSE);
    printf("sec RtlAddAuditAccessAce: %08lX ", st); hexes(a.room + 28, 20); printf("\n");
    st = (ULONG)RtlAddAuditAccessAceEx(&a.acl, 2, 3, 0x22, &everyone, FALSE, TRUE);
    printf("sec RtlAddAuditAccessAceEx full: %08lX count %u\n", st, a.acl.AceCount);
    memset(&x, 0, sizeof x);
    RtlCreateAcl(&x.acl, 100, 2);
    st = (ULONG)RtlAddAuditAccessAceEx(&x.acl, 2, 3, 0x22, &everyone, TRUE, TRUE);
    printf("sec RtlAddAuditAccessAceEx: %08lX ", st); hexes(x.room + 8, 20); printf("\n");
    st = (ULONG)RtlAddMandatoryAce(&x.acl, 2, 0, &medium, 0x11, 1);
    printf("sec RtlAddMandatoryAce: %08lX ", st); hexes(x.room + 28, 20); printf("\n");
    st = (ULONG)RtlAddMandatoryAce(&x.acl, 2, 0, &medium, 0x12, 1);
    printf("sec RtlAddMandatoryAce type: %08lX\n", st);
    memset(&dst, 0, sizeof dst);
    RtlCreateAcl(&dst.acl, 72, 2);
    st = (ULONG)RtlAddAce(&dst.acl, 2, 0, a.room + 8, 20);
    printf("sec RtlAddAce first: %08lX count %u\n", st, dst.acl.AceCount);
    st = (ULONG)RtlAddAce(&dst.acl, 2, 0, a.room + 28, 20);
    printf("sec RtlAddAce front: %08lX count %u masks %02X %02X\n", st, dst.acl.AceCount, dst.room[12], dst.room[32]);
    st = (ULONG)RtlAddAce(&dst.acl, 2, 0xFFFFFFFF, x.room + 28, 20);
    printf("sec RtlAddAce end: %08lX count %u masks %02X %02X %02X\n", st, dst.acl.AceCount, dst.room[12], dst.room[32], dst.room[52]);
    st = (ULONG)RtlAddAce(&dst.acl, 2, 0xFFFFFFFF, x.room + 28, 20);
    printf("sec RtlAddAce full: %08lX count %u\n", st, dst.acl.AceCount);
    st = (ULONG)RtlDeleteAce(&dst.acl, 1);
    printf("sec RtlDeleteAce: %08lX count %u masks %02X %02X\n", st, dst.acl.AceCount, dst.room[12], dst.room[32]);
    st = (ULONG)RtlAddAce(&dst.acl, 2, 0xFFFFFFFF, x.room + 28, 19);
    printf("sec RtlAddAce badlength: %08lX count %u\n", st, dst.acl.AceCount);
    st = (ULONG)RtlAddAce(&dst.acl, 4, 9, x.room + 28, 20);
    printf("sec RtlAddAce past: %08lX count %u revision %u masks %02X %02X %02X\n", st, dst.acl.AceCount, dst.acl.AclRevision, dst.room[12], dst.room[32], dst.room[52]);
    st = (ULONG)RtlDeleteAce(&dst.acl, 5);
    printf("sec RtlDeleteAce past: %08lX\n", st);
    for (i = 0; i < 4; i++) {
        memset(info, 0x11, sizeof info);
        st = (ULONG)RtlQueryInformationAcl(&a.acl, info, i == 3 ? 8 : 12, i == 3 ? 2 : i);
        printf("sec RtlQueryInformationAcl %d: %08lX %lX %lX %lX\n", i, st, info[0], info[1], info[2]);
    }
    {
        SID bad = everyone, many = everyone;
        bad.Revision = 2; many.SubAuthorityCount = 16;
        printf("sec RtlValidSid: %d %d %d %d\n", RtlValidSid(&everyone), RtlValidSid(&bad), RtlValidSid(&many), RtlValidSid(NULL));
    }
    {
        GENERIC_MAPPING map = {1, 2, 4, 0xF};
        ACCESS_MASK mask = 0xC0000100;
        LUID from = {5, 6}, to = {0, 0};
        RtlMapGenericMask(&mask, &map);
        RtlCopyLuid(&to, &from);
        printf("sec RtlMapGenericMask: %lX luid %lX %lX\n", mask, to.LowPart, to.HighPart);
    }
    {
        SECURITY_DESCRIPTOR sd, out;
        union { SECURITY_DESCRIPTOR_RELATIVE sd; char room[256]; } rel;
        BOOLEAN present = 9, defaulted = 9;
        ACL *acl = (ACL *)1;
        ULONG sizes[5] = {0}, n = sizeof rel;
        char dacl[128], sacl[128], owner[64], group[64];
        InitializeSecurityDescriptor(&sd, 1);
        printf("sec RtlLengthSecurityDescriptor empty: %lu\n", RtlLengthSecurityDescriptor(&sd) == sizeof sd);
        st = (ULONG)RtlGetSaclSecurityDescriptor(&sd, &present, &acl, &defaulted);
        printf("sec RtlGetSaclSecurityDescriptor none: %08lX %d %d %d\n", st, present, acl == (ACL *)1, defaulted);
        st = (ULONG)RtlSetSaclSecurityDescriptor(&sd, TRUE, &x.acl, TRUE);
        printf("sec RtlSetSaclSecurityDescriptor: %08lX control %04X\n", st, sd.Control);
        st = (ULONG)RtlGetSaclSecurityDescriptor(&sd, &present, &acl, &defaulted);
        printf("sec RtlGetSaclSecurityDescriptor: %08lX %d %d %d\n", st, present, acl == &x.acl, defaulted);
        SetSecurityDescriptorDacl(&sd, TRUE, &dst.acl, FALSE);
        SetSecurityDescriptorOwner(&sd, &everyone, FALSE);
        SetSecurityDescriptorGroup(&sd, &medium, TRUE);
        st = (ULONG)RtlAbsoluteToSelfRelativeSD(&sd, &rel, &n);
        printf("sec relative: %08lX length %lu control %04X\n", st, RtlLengthSecurityDescriptor(&rel), rel.sd.Control);
        printf("sec RtlValidRelativeSecurityDescriptor: %d %d %d %d %d\n", RtlValidRelativeSecurityDescriptor(&rel, 236, 0), RtlValidRelativeSecurityDescriptor(&rel, 236, 7),
            RtlValidRelativeSecurityDescriptor(&rel, 40, 0), RtlValidRelativeSecurityDescriptor(&rel, 19, 0), RtlValidRelativeSecurityDescriptor(&sd, sizeof sd, 0));
        st = (ULONG)RtlSetSaclSecurityDescriptor(&rel, TRUE, &x.acl, TRUE);
        printf("sec RtlSetSaclSecurityDescriptor relative: %08lX\n", st);
        st = (ULONG)RtlSelfRelativeToAbsoluteSD(&rel, NULL, &sizes[0], NULL, &sizes[1], NULL, &sizes[2], NULL, &sizes[3], NULL, &sizes[4]);
        printf("sec RtlSelfRelativeToAbsoluteSD sizes: %08lX %d %lu %lu %lu %lu\n", st, sizes[0] == sizeof sd, sizes[1], sizes[2], sizes[3], sizes[4]);
        st = (ULONG)RtlSelfRelativeToAbsoluteSD(&rel, &out, &sizes[0], (ACL *)dacl, &sizes[1], (ACL *)sacl, &sizes[2], (SID *)owner, &sizes[3], (SID *)group, &sizes[4]);
        printf("sec RtlSelfRelativeToAbsoluteSD: %08lX control %04X %d %d %d %d\n", st, out.Control, out.Dacl == (ACL *)dacl, out.Sacl == (ACL *)sacl, out.Owner == (SID *)owner, out.Group == (SID *)group);
        printf("sec RtlSelfRelativeToAbsoluteSD parts: "); hexes(owner, 12); printf(" "); hexes(group, 12); printf("\n");
        sizes[3] = 5;
        st = (ULONG)RtlSelfRelativeToAbsoluteSD(&rel, &out, &sizes[0], (ACL *)dacl, &sizes[1], (ACL *)sacl, &sizes[2], (SID *)owner, &sizes[3], (SID *)group, &sizes[4]);
        printf("sec RtlSelfRelativeToAbsoluteSD short: %08lX %lu\n", st, sizes[3]);
        st = (ULONG)RtlSelfRelativeToAbsoluteSD(&sd, &out, &sizes[0], (ACL *)dacl, &sizes[1], (ACL *)sacl, &sizes[2], (SID *)owner, &sizes[3], (SID *)group, &sizes[4]);
        printf("sec RtlSelfRelativeToAbsoluteSD absolute: %08lX\n", st);
    }
    {
        USTR name;
        char sid[68];
        ULONG n = 0;
        st = (ULONG)RtlCreateServiceSid(ustr(&name, L"OtwProbe"), (SID *)sid, &n);
        printf("sec RtlCreateServiceSid size: %08lX %lu\n", st, n);
        n = 68;
        st = (ULONG)RtlCreateServiceSid(&name, (SID *)sid, &n);
        printf("sec RtlCreateServiceSid: %08lX %lu ", st, n); hexes(sid, n); printf("\n");
        n = 68;
        st = (ULONG)RtlCreateServiceSid(ustr(&name, L"oTWpROBE"), (SID *)sid, &n);
        printf("sec RtlCreateServiceSid case: %08lX ", st); hexes(sid + 12, 8); printf("\n");
        n = 68;
        st = (ULONG)RtlCreateServiceSid(ustr(&name, L""), (SID *)sid, &n);
        printf("sec RtlCreateServiceSid empty: %08lX %lu ", st, n); hexes(sid + 12, 8); printf("\n");
        n = 68;
        st = (ULONG)RtlCreateVirtualAccountSid(ustr(&name, L"OtwProbe"), 90, (SID *)sid, &n);
        printf("sec RtlCreateVirtualAccountSid: %08lX %lu ", st, n); hexes(sid, n); printf("\n");
    }
    {
        BOOLEAN was = 9;
        HANDLE token, copy = (HANDLE)1, filtered = (HANDLE)1;
        PRIVILEGE_SET set = {1, 1, {{{23, 0}, 0}}};
        OBJ obj = {sizeof obj};
        SECURITY_QUALITY_OF_SERVICE quality = {sizeof quality, SecurityIdentification, FALSE, FALSE};
        BOOLEAN yes = 9;
        TOKEN_TYPE type = 0;
        DWORD level = 99, got;
        st = (ULONG)RtlAdjustPrivilege(23, TRUE, FALSE, &was);
        printf("sec RtlAdjustPrivilege notify: %08lX %d", st, was);
        st = (ULONG)RtlAdjustPrivilege(23, FALSE, FALSE, &was);
        printf(" off %08lX %d", st, was);
        st = (ULONG)RtlAdjustPrivilege(23, TRUE, FALSE, &was);
        printf(" on %08lX %d\n", st, was);
        was = 9;
        st = (ULONG)RtlAdjustPrivilege(99, TRUE, FALSE, &was);
        printf("sec RtlAdjustPrivilege unknown: %08lX %d\n", st, was);
        was = 9;
        st = (ULONG)RtlAdjustPrivilege(23, TRUE, TRUE, &was);
        printf("sec RtlAdjustPrivilege thread: %08lX %d\n", st, was);
        OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &token);
        st = (ULONG)NtPrivilegeCheck(token, &set, &yes);
        printf("sec NtPrivilegeCheck primary: %08lX %d attributes %lX\n", st, yes, set.Privilege[0].Attributes);
        obj.Quality = &quality;
        st = (ULONG)NtDuplicateToken(token, TOKEN_ALL_ACCESS, &obj, FALSE, TokenImpersonation, &copy);
        GetTokenInformation(copy, TokenType, &type, sizeof type, &got);
        GetTokenInformation(copy, TokenImpersonationLevel, &level, sizeof level, &got);
        printf("sec NtDuplicateToken: %08lX type %d level %lu\n", st, type, level);
        yes = 9;
        st = (ULONG)NtPrivilegeCheck(copy, &set, &yes);
        printf("sec NtPrivilegeCheck identification: %08lX %d\n", st, yes);
        obj.Quality = NULL;
        st = (ULONG)NtDuplicateToken(token, TOKEN_ALL_ACCESS, &obj, FALSE, TokenImpersonation, &copy);
        level = 99;
        GetTokenInformation(copy, TokenImpersonationLevel, &level, sizeof level, &got);
        printf("sec NtDuplicateToken noquality: %08lX level %lu\n", st, level);
        st = (ULONG)NtDuplicateToken(token, 0, NULL, FALSE, TokenPrimary, &copy);
        printf("sec NtDuplicateToken primary: %08lX\n", st);
        st = (ULONG)NtDuplicateToken(token, 0, NULL, FALSE, 3, &copy);
        printf("sec NtDuplicateToken type: %08lX\n", st);
        st = (ULONG)NtDuplicateToken((HANDLE)0x7770, 0, NULL, FALSE, 1, &copy);
        printf("sec NtDuplicateToken handle: %08lX\n", st);
        set.Privilege[0].Luid.LowPart = 99; set.Privilege[0].Attributes = 0;
        st = (ULONG)NtFilterToken(token, 1, NULL, NULL, NULL, &filtered);
        printf("sec NtFilterToken: %08lX %d\n", st, filtered != (HANDLE)1);
        if (RtlImpersonateSelf) {
            st = (ULONG)RtlImpersonateSelf(2);
            printf("sec RtlImpersonateSelf: %08lX %d\n", st, OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, TRUE, &copy));
            RevertToSelf();
        }
        if (RtlCheckTokenMembership) {
            BOOLEAN in = 9;
            st = (ULONG)RtlCheckTokenMembership(NULL, &everyone, &in);
            printf("sec RtlCheckTokenMembership: %08lX %d\n", st, in);
        }
    }
}

/* ── the registry ────────────────────────────────────────────────────── */

static int calls;
static NTSTATUS NTAPI on_value(const WCHAR *name, ULONG type, void *data, ULONG length, void *context, void *entry)
{
    printf("key callback %d: ", calls++);
    if (name) units(name, lstrlenW(name)); else printf("null");
    printf(" type %lu length %lu data ", type, length);
    if (data) hexes(data, length > 24 ? 24 : length); else printf("null");
    printf(" context %d entry %d\n", (int)(INT_PTR)context, (int)(INT_PTR)entry);
    return 0;
}

typedef struct { NTSTATUS (NTAPI *Routine)(const WCHAR *, ULONG, void *, ULONG, void *, void *); ULONG Flags; const WCHAR *Name; void *Context; ULONG DefaultType; void *DefaultData; ULONG DefaultLength; } QUERY;

static void key(void)
{
    ST(RtlCheckRegistryKey, (ULONG, const WCHAR *));
    ST(RtlCreateRegistryKey, (ULONG, WCHAR *));
    ST(RtlWriteRegistryValue, (ULONG, const WCHAR *, const WCHAR *, ULONG, void *, ULONG));
    ST(RtlDeleteRegistryValue, (ULONG, const WCHAR *, const WCHAR *));
    ST(RtlQueryRegistryValues, (ULONG, const WCHAR *, QUERY *, void *, void *));
    ST(NtDeleteValueKey, (HANDLE, USTR *));
    ST(NtFlushKey, (HANDLE));
    ST(NtRenameKey, (HANDLE, USTR *));
    const WCHAR *path = L"Software\\otw2255";
    HKEY h;
    DWORD n = 7;
    USTR name;
    QUERY q[4];
    int i;
    RegDeleteTreeW(HKEY_CURRENT_USER, path);
    printf("key RtlCheckRegistryKey none: %08lX\n", (ULONG)RtlCheckRegistryKey(5, path));
    printf("key RtlCreateRegistryKey: %08lX", (ULONG)RtlCreateRegistryKey(5, (WCHAR *)path));
    printf(" again %08lX", (ULONG)RtlCreateRegistryKey(5, (WCHAR *)path));
    printf(" check %08lX\n", (ULONG)RtlCheckRegistryKey(5, path));
    printf("key RtlCheckRegistryKey services: %08lX %08lX\n", (ULONG)RtlCheckRegistryKey(1, L"Tcpip"), (ULONG)RtlCheckRegistryKey(1, L"NoSuchService"));
    printf("key RtlCheckRegistryKey others: %08lX %08lX %08lX %08lX\n", (ULONG)RtlCheckRegistryKey(2, L"Session Manager"), (ULONG)RtlCheckRegistryKey(3, L"Fonts"),
        (ULONG)RtlCheckRegistryKey(0, L"\\Registry\\Machine\\Software"), (ULONG)RtlCheckRegistryKey(9, L"x"));
    printf("key RtlWriteRegistryValue: %08lX", (ULONG)RtlWriteRegistryValue(5, path, L"number", REG_DWORD, &n, 4));
    printf(" text %08lX", (ULONG)RtlWriteRegistryValue(5, path, L"text", REG_SZ, L"hello", 12));
    printf(" expand %08lX", (ULONG)RtlWriteRegistryValue(5, path, L"expand", REG_EXPAND_SZ, L"%OTW2255%!", 22));
    printf(" multi %08lX", (ULONG)RtlWriteRegistryValue(5, path, L"multi", REG_MULTI_SZ, L"a\0bc\0", 14));
    printf(" nokey %08lX\n", (ULONG)RtlWriteRegistryValue(5, L"Software\\otw2255no", L"text", REG_SZ, L"hello", 12));
    RegDeleteKeyW(HKEY_CURRENT_USER, L"Software\\otw2255no");
    SetEnvironmentVariableW(L"OTW2255", L"value");
    {
        static const struct { const char *what; const WCHAR *name; ULONG flags; } c[] = {
            {"number", L"number", 0}, {"text", L"text", 0}, {"expand", L"expand", 0}, {"noexpand", L"expand", 0x10}, {"multi", L"multi", 0}, {"multinoexpand", L"multi", 0x10},
            {"missing", L"nothere", 0}, {"required", L"nothere", 4}, {"novalue", NULL, 8}, {"every", NULL, 0}, {"delete", L"number", 0x40}, {"deleted", L"number", 4}};
        for (i = 0; i < 12; i++) {
            memset(q, 0, sizeof q);
            q[0].Routine = on_value; q[0].Flags = c[i].flags; q[0].Name = c[i].name; q[0].Context = (void *)42;
            printf("key query %s:\n", c[i].what);
            st = (ULONG)RtlQueryRegistryValues(5, path, q, (void *)7, NULL);
            printf("key query %s status: %08lX\n", c[i].what, st);
        }
        memset(q, 0, sizeof q);
        q[0].Routine = on_value; q[0].Name = L"nothere"; q[0].DefaultType = REG_DWORD; q[0].DefaultData = &n; q[0].DefaultLength = 4;
        st = (ULONG)RtlQueryRegistryValues(5, path, q, NULL, NULL);
        printf("key query default status: %08lX\n", st);
        q[0].DefaultType = REG_SZ; q[0].DefaultData = L"dflt"; q[0].DefaultLength = 0;
        st = (ULONG)RtlQueryRegistryValues(5, path, q, NULL, NULL);
        printf("key query defaulttext status: %08lX\n", st);
        st = (ULONG)RtlQueryRegistryValues(5, L"Software\\otw2255no", q, NULL, NULL);
        printf("key query nokey status: %08lX\n", st);
    }
    {
        ULONG number = 0x11111111;
        WCHAR room[32];
        USTR text = {0};
        n = 9;
        RtlWriteRegistryValue(5, path, L"number", REG_DWORD, &n, 4);
        memset(q, 0, sizeof q);
        q[0].Flags = 0x20; q[0].Name = L"number"; q[0].Context = &number;
        st = (ULONG)RtlQueryRegistryValues(5, path, q, NULL, NULL);
        printf("key direct number: %08lX %lX\n", st, number);
        q[0].Name = L"text"; q[0].Context = &text;
        st = (ULONG)RtlQueryRegistryValues(5, path, q, NULL, NULL);
        printf("key direct text: %08lX %u %u ", st, text.Length, text.MaximumLength); if (text.Buffer) units(text.Buffer, text.MaximumLength / 2); printf("\n");
        memset(room, 0x23, sizeof room);
        text.Buffer = room; text.Length = 0; text.MaximumLength = 64;
        st = (ULONG)RtlQueryRegistryValues(5, path, q, NULL, NULL);
        printf("key direct room: %08lX %u %u ", st, text.Length, text.MaximumLength); units(room, 7); printf("\n");
        text.Length = 0; text.MaximumLength = 6;
        st = (ULONG)RtlQueryRegistryValues(5, path, q, NULL, NULL);
        printf("key direct small: %08lX %u %u\n", st, text.Length, text.MaximumLength);
        q[0].Name = L"nothere"; q[0].Context = &number;
        st = (ULONG)RtlQueryRegistryValues(5, path, q, NULL, NULL);
        printf("key direct missing: %08lX %lX\n", st, number);
        q[0].Name = L"subkey"; q[0].Flags = 0x24;
        st = (ULONG)RtlQueryRegistryValues(5, path, q, NULL, NULL);
        printf("key direct required: %08lX\n", st);
    }
    printf("key RtlDeleteRegistryValue: %08lX", (ULONG)RtlDeleteRegistryValue(5, path, L"text"));
    printf(" again %08lX", (ULONG)RtlDeleteRegistryValue(5, path, L"text"));
    printf(" nokey %08lX\n", (ULONG)RtlDeleteRegistryValue(5, L"Software\\otw2255no", L"text"));
    RegOpenKeyExW(HKEY_CURRENT_USER, path, 0, KEY_ALL_ACCESS, &h);
    printf("key NtDeleteValueKey: %08lX", (ULONG)NtDeleteValueKey(h, ustr(&name, L"multi")));
    printf(" again %08lX", (ULONG)NtDeleteValueKey(h, &name));
    printf(" handle %08lX\n", (ULONG)NtDeleteValueKey((HANDLE)0x7770, &name));
    printf("key NtFlushKey: %08lX %08lX\n", (ULONG)NtFlushKey(h), (ULONG)NtFlushKey((HANDLE)0x7770));
    printf("key NtRenameKey: %08lX", (ULONG)NtRenameKey(h, ustr(&name, L"otw2255new")));
    printf(" old %08lX new %08lX", (ULONG)RtlCheckRegistryKey(5, path), (ULONG)RtlCheckRegistryKey(5, L"Software\\otw2255new"));
    printf(" path %08lX", (ULONG)NtRenameKey(h, ustr(&name, L"a\\b")));
    printf(" empty %08lX", (ULONG)NtRenameKey(h, ustr(&name, L"")));
    printf(" taken %08lX", (ULONG)NtRenameKey(h, ustr(&name, L"Microsoft")));
    printf(" handle %08lX\n", (ULONG)NtRenameKey((HANDLE)0x7770, ustr(&name, L"x")));
    RegCloseKey(h);
    RegOpenKeyExW(HKEY_CURRENT_USER, L"Software\\otw2255new", 0, KEY_READ, &h);
    printf("key read only: delete %08lX rename %08lX flush %08lX\n", (ULONG)NtDeleteValueKey(h, ustr(&name, L"expand")), (ULONG)NtRenameKey(h, &name), (ULONG)NtFlushKey(h));
    RegCloseKey(h);
    RegDeleteTreeW(HKEY_CURRENT_USER, path);
    RegDeleteTreeW(HKEY_CURRENT_USER, L"Software\\otw2255new");
}

/* ── numbers ─────────────────────────────────────────────────────────── */

static void num(void)
{
    NT(BOOLEAN, RtlTimeToSecondsSince1970, (LARGE_INTEGER *, ULONG *));
    NT(BOOLEAN, RtlTimeToSecondsSince1980, (LARGE_INTEGER *, ULONG *));
    NT(void, RtlSecondsSince1970ToTime, (ULONG, LARGE_INTEGER *));
    NT(void, RtlSecondsSince1980ToTime, (ULONG, LARGE_INTEGER *));
    NT(ULONG, RtlRandomEx, (ULONG *));
    NT(ULONG, RtlCrc32, (const void *, SIZE_T, ULONG));
    NT(ULONGLONG, RtlCrc64, (const void *, SIZE_T, ULONGLONG));
    NT(void, RtlSetBit, (BITMAP_ *, ULONG));
    NT(void, RtlClearBit, (BITMAP_ *, ULONG));
    NT(BOOLEAN, RtlTestBit, (BITMAP_ *, ULONG));
    NT(ULONG, RtlFindSetBits, (BITMAP_ *, ULONG, ULONG));
    NT(ULONG, RtlFindLastBackwardRunClear, (BITMAP_ *, ULONG, ULONG *));
    NT(ULONG, RtlNumberOfSetBitsUlongPtr, (ULONG_PTR));
    ST(RtlGetCompressionWorkSpaceSize, (USHORT, ULONG *, ULONG *));
    ST(RtlCompressBuffer, (USHORT, void *, ULONG, void *, ULONG, ULONG, ULONG *, void *));
    ST(RtlDecompressBuffer, (USHORT, void *, ULONG, void *, ULONG, ULONG *));
    ST(RtlDecompressFragment, (USHORT, void *, ULONG, void *, ULONG, ULONG, ULONG *, void *));
    NT(BOOLEAN, RtlGetNtProductType, (ULONG *));
    static unsigned char data[8192], packed[16384], out[16384], work[0x40000];
    ULONG got, more;
    int i;
    {
        static const LONGLONG t[] = {0, 116444735999999999, 116444736000000000, 116444736010000001, 159393432950000000, 159393408960000000, 119600063999999999, 119600064000000000, 162548737000000000, -1};
        for (i = 0; i < 10; i++) {
            LARGE_INTEGER at;
            BOOLEAN r;
            at.QuadPart = t[i];
            got = 77;
            r = RtlTimeToSecondsSince1970(&at, &got);
            printf("num seconds %d: %d %lu", i, r, got);
            got = 77;
            r = RtlTimeToSecondsSince1980(&at, &got);
            printf(" %d %lu\n", r, got);
        }
        for (i = 0; i < 3; i++) {
            LARGE_INTEGER at;
            static const ULONG s[] = {0, 1, 0xFFFFFFFF};
            RtlSecondsSince1970ToTime(s[i], &at); printf("num time %d: %lld", i, at.QuadPart);
            RtlSecondsSince1980ToTime(s[i], &at); printf(" %lld\n", at.QuadPart);
        }
    }
    {
        ULONG seed = 1, r = RtlRandomEx(&seed);
        printf("num RtlRandomEx: %d %d\n", r < 0x7FFFFFFF, seed != 1);
        printf("num RtlCrc32: %08lX %08lX %08lX\n", RtlCrc32("123456789", 9, 0), RtlCrc32("56789", 5, RtlCrc32("1234", 4, 0)), RtlCrc32("", 0, 5));
        printf("num RtlCrc64: %016llX %016llX %016llX\n", RtlCrc64("123456789", 9, 0), RtlCrc64("56789", 5, RtlCrc64("1234", 4, 0)), RtlCrc64("", 0, 5));
        printf("num RtlNumberOfSetBitsUlongPtr: %lu %lu\n", RtlNumberOfSetBitsUlongPtr(0xF0F1), RtlNumberOfSetBitsUlongPtr((ULONG_PTR)-1) == sizeof(void *) * 8);
    }
    {
        ULONG bits[2] = {0, 0}, start;
        BITMAP_ map = {40, bits};
        RtlSetBit(&map, 3); RtlSetBit(&map, 4); RtlSetBit(&map, 5); RtlSetBit(&map, 33); RtlSetBit(&map, 34);
        RtlClearBit(&map, 3);
        printf("num bits: %08lX %08lX test %d %d\n", bits[0], bits[1], RtlTestBit(&map, 4), RtlTestBit(&map, 3));
        printf("num RtlFindSetBits: %lX %lX %lX %lX %lX\n", RtlFindSetBits(&map, 2, 0), RtlFindSetBits(&map, 2, 10), RtlFindSetBits(&map, 3, 0), RtlFindSetBits(&map, 1, 35), RtlFindSetBits(&map, 0, 9));
        for (i = 0; i < 5; i++) {
            static const ULONG from[] = {39, 34, 32, 5, 2};
            start = 77;
            got = RtlFindLastBackwardRunClear(&map, from[i], &start);
            printf("num RtlFindLastBackwardRunClear %lu: %lu %lu\n", from[i], got, start);
        }
    }
    for (i = 0; i < 8; i++) {
        static const USHORT f[] = {0, 1, 2, 3, 4, 5, 0x102, 0x202};
        got = more = 77;
        st = (ULONG)RtlGetCompressionWorkSpaceSize(f[i], &got, &more);
        printf("num RtlGetCompressionWorkSpaceSize %X: %08lX %d %lX\n", f[i], st, got != 77 && got != 0, st ? 0 : more);
    }
    {
        static const struct { const char *name; const char *text; int n; } c[] = {{"abc", "abcabcabcabc", 12}, {"noise", "qwertyuiop", 10}, {"empty", "", 0}, {"one", "x", 1}};
        for (i = 0; i < 4; i++) {
            memset(packed, 0x23, 64);
            got = 77;
            st = (ULONG)RtlCompressBuffer(2, (void *)c[i].text, c[i].n, packed, 64, 4096, &got, work);
            printf("num RtlCompressBuffer %s: %08lX %lu ", c[i].name, st, got); hexes(packed, 24); printf("\n");
        }
        for (i = 0; i < 8192; i++) data[i] = (unsigned char)(i < 4096 ? i / 512 : 'z');
        got = 77;
        st = (ULONG)RtlCompressBuffer(2, data, 8192, packed, sizeof packed, 4096, &got, work);
        memset(out, 0, sizeof out);
        more = 77;
        printf("num RtlCompressBuffer chunks: %08lX back", st);
        st = (ULONG)RtlDecompressBuffer(2, out, sizeof out, packed, got, &more);
        printf(" %08lX %lu %d\n", st, more, !memcmp(out, data, 8192));
        st = (ULONG)RtlDecompressBuffer(2, out, 5000, packed, got, &more);
        printf("num RtlDecompressBuffer small: %08lX %lu\n", st, more);
        for (i = 0; i < 4; i++) {
            static const ULONG from[] = {0, 100, 4096, 9000};
            more = 77;
            memset(out, 0, 64);
            st = (ULONG)RtlDecompressFragment(2, out, 50, packed, got, from[i], &more, work);
            printf("num RtlDecompressFragment %lu: %08lX %lu %d\n", from[i], st, more, more <= 50 && !memcmp(out, data + from[i], more));
        }
        st = (ULONG)RtlCompressBuffer(2, "abcabcabcabc", 12, packed, 4, 4096, &got, work);
        printf("num RtlCompressBuffer small: %08lX\n", st);
        st = (ULONG)RtlCompressBuffer(0, "abc", 3, packed, 64, 4096, &got, work);
        printf("num RtlCompressBuffer formats: %08lX", st);
        st = (ULONG)RtlCompressBuffer(1, "abc", 3, packed, 64, 4096, &got, work);
        printf(" %08lX", st);
        st = (ULONG)RtlCompressBuffer(7, "abc", 3, packed, 64, 4096, &got, work);
        printf(" %08lX\n", st);
        st = (ULONG)RtlDecompressBuffer(0, out, 64, packed, 8, &got);
        printf("num RtlDecompressBuffer formats: %08lX", st);
        st = (ULONG)RtlDecompressBuffer(1, out, 64, packed, 8, &got);
        printf(" %08lX", st);
        st = (ULONG)RtlDecompressBuffer(7, out, 64, packed, 8, &got);
        printf(" %08lX\n", st);
    }
    {
        static const struct { const char *name; unsigned char d[12]; int n; } c[] = {
            {"known", {0x05, 0xB0, 0x08, 'a', 'b', 'c', 0x06, 0x20}, 8}, {"stored", {0x02, 0x30, 'a', 'b', 'c'}, 5}, {"end", {0x02, 0x30, 'a', 'b', 'c', 0, 0}, 7},
            {"before", {0x02, 0xB0, 0x01, 0x00, 0x10}, 5}, {"cut", {0xFF, 0xBF, 0x00}, 3}, {"zeros", {0, 0}, 2}, {"nothing", {0}, 0}, {"onebyte", {5}, 1}, {"signature", {0x02, 0x00, 'a', 'b', 'c'}, 5}};
        for (i = 0; i < 9; i++) {
            memset(out, 0x23, 64);
            got = 77;
            st = (ULONG)RtlDecompressBuffer(2, out, 64, (void *)c[i].d, c[i].n, &got);
            printf("num RtlDecompressBuffer %s: %08lX %lu ", c[i].name, st, got); hexes(out, 14); printf("\n");
        }
    }
    got = 77;
    i = RtlGetNtProductType(&got);
    printf("num RtlGetNtProductType: %d %d\n", i, got == 1 || got == 3);
}

/* ── the loader, atoms, jobs, files, threads ─────────────────────────── */

static DWORD WINAPI worker(void *p) { *(volatile LONG *)p += 5; return 33; }

static void obj(void)
{
    ST(LdrGetProcedureAddress, (HMODULE, ASTR *, ULONG, void **));
    ST(LdrDisableThreadCalloutsForDll, (HMODULE));
    ST(LdrGetDllHandleEx, (ULONG, const WCHAR *, ULONG *, USTR *, void **));
    ST(LdrGetDllFullName, (HMODULE, USTR *));
    ST(LdrFindResource_U, (HMODULE, ULONG_PTR *, ULONG, void **));
    ST(LdrFindResourceDirectory_U, (HMODULE, ULONG_PTR *, ULONG, void **));
    ST(LdrAccessResource, (HMODULE, void *, void **, ULONG *));
    ST(NtAddAtom, (const WCHAR *, ULONG, ATOM *));
    ST(NtFindAtom, (const WCHAR *, ULONG, ATOM *));
    ST(NtDeleteAtom, (ATOM));
    ST(NtQueryInformationAtom, (ATOM, ULONG, void *, ULONG, ULONG *));
    ST(NtLockFile, (HANDLE, HANDLE, void *, void *, IOSB_ *, LARGE_INTEGER *, LARGE_INTEGER *, ULONG, BOOLEAN, BOOLEAN));
    ST(NtCancelIoFile, (HANDLE, IOSB_ *));
    ST(NtCompareObjects, (HANDLE, HANDLE));
    ST(NtMakeTemporaryObject, (HANDLE));
    ST(NtQueryDefaultLocale, (BOOLEAN, ULONG *));
    ST(NtQueryDefaultUILanguage, (USHORT *));
    ST(NtQueryInstallUILanguage, (USHORT *));
    ST(NtSetThreadExecutionState, (ULONG, ULONG *));
    ST(NtPowerInformation, (ULONG, void *, ULONG, void *, ULONG));
    ST(NtLockVirtualMemory, (HANDLE, void **, SIZE_T *, ULONG));
    ST(NtUnlockVirtualMemory, (HANDLE, void **, SIZE_T *, ULONG));
    ST(NtFlushVirtualMemory, (HANDLE, void **, SIZE_T *, IOSB_ *));
    ST(NtCreateJobObject, (HANDLE *, ACCESS_MASK, OBJ *));
    ST(NtOpenJobObject, (HANDLE *, ACCESS_MASK, OBJ *));
    ST(NtQueryInformationJobObject, (HANDLE, ULONG, void *, ULONG, ULONG *));
    ST(NtSetInformationJobObject, (HANDLE, ULONG, void *, ULONG));
    ST(NtIsProcessInJob, (HANDLE, HANDLE));
    ST(NtAssignProcessToJobObject, (HANDLE, HANDLE));
    ST(NtTerminateJobObject, (HANDLE, NTSTATUS));
    ST(NtOpenTimer, (HANDLE *, ACCESS_MASK, OBJ *));
    ST(NtQueryIoCompletion, (HANDLE, ULONG, void *, ULONG, ULONG *));
    ST(NtCreateThreadEx, (HANDLE *, ACCESS_MASK, OBJ *, HANDLE, void *, void *, ULONG, SIZE_T, SIZE_T, SIZE_T, void *));
    ST(RtlCreateUserThread, (HANDLE, void *, BOOLEAN, ULONG, SIZE_T, SIZE_T, void *, void *, HANDLE *, void *));
    NT(void *, RtlEncodePointer, (void *));
    NT(void *, RtlDecodePointer, (void *));
    NT(void *, RtlEncodeSystemPointer, (void *));
    NT(void *, RtlDecodeSystemPointer, (void *));
    ST(RtlFlsAlloc, (void *, ULONG *));
    ST(RtlFlsFree, (ULONG));
    NT(ULONG, RtlGetCurrentDirectory_U, (ULONG, WCHAR *));
    NT(BOOLEAN, RtlDoesFileExists_U, (const WCHAR *));
    ST(DbgQueryDebugFilterState, (ULONG, ULONG));
    ST(DbgSetDebugFilterState, (ULONG, ULONG, BOOLEAN));
    NT(void *, RtlImageRvaToSection, (void *, HMODULE, ULONG));
    NT(void *, RtlImageRvaToVa, (void *, HMODULE, ULONG, void **));
    NT(IMAGE_NT_HEADERS *, RtlImageNtHeader, (HMODULE));
    ST(RtlImageNtHeaderEx, (ULONG, HMODULE, ULONGLONG, IMAGE_NT_HEADERS **));
    ST(RtlExpandEnvironmentStrings, (const WCHAR *, const WCHAR *, SIZE_T, WCHAR *, SIZE_T, SIZE_T *));
    ST(RtlQueryEnvironmentVariable, (const WCHAR *, const WCHAR *, SIZE_T, WCHAR *, SIZE_T, SIZE_T *));
    HMODULE k = GetModuleHandleW(L"kernel32.dll");
    void *at;
    int i;
    {
        ASTR a;
        at = (void *)1;
        st = (ULONG)LdrGetProcedureAddress(ntdll, astr(&a, "NtClose"), 0, &at);
        printf("obj LdrGetProcedureAddress: %08lX %d", st, at == (void *)GetProcAddress(ntdll, "NtClose"));
        st = (ULONG)LdrGetProcedureAddress(k, NULL, 5, &at);
        printf(" ordinal %08lX %d", st, at == (void *)GetProcAddress(k, (char *)5));
        at = (void *)1;
        st = (ULONG)LdrGetProcedureAddress(ntdll, astr(&a, "NoSuchFunction"), 0, &at);
        printf(" noname %08lX %p", st, at);
        at = (void *)1;
        st = (ULONG)LdrGetProcedureAddress(ntdll, NULL, 60000, &at);
        printf(" noordinal %08lX %p", st, at);
        st = (ULONG)LdrGetProcedureAddress(ntdll, NULL, 0, &at);
        printf(" zero %08lX", st);
        st = (ULONG)LdrGetProcedureAddress((HMODULE)0x10000, astr(&a, "NtClose"), 0, &at);
        printf(" nomodule %08lX\n", st);
    }
    printf("obj LdrDisableThreadCalloutsForDll: %08lX %08lX %08lX\n", (ULONG)LdrDisableThreadCalloutsForDll(k), (ULONG)LdrDisableThreadCalloutsForDll((HMODULE)0x10000), (ULONG)LdrDisableThreadCalloutsForDll(GetModuleHandleW(NULL)));
    {
        USTR u;
        WCHAR w[300];
        at = (void *)1;
        st = (ULONG)LdrGetDllHandleEx(0, NULL, NULL, ustr(&u, L"kernel32.dll"), &at); printf("obj LdrGetDllHandleEx: %08lX %d", st, at == k);
        at = (void *)1;
        st = (ULONG)LdrGetDllHandleEx(1, NULL, NULL, ustr(&u, L"kernel32"), &at); printf(" unchanged %08lX %d", st, at == k);
        at = (void *)1;
        st = (ULONG)LdrGetDllHandleEx(1, NULL, NULL, ustr(&u, L"nosuch.dll"), &at); printf(" none %08lX %p", st, at);
        st = (ULONG)LdrGetDllHandleEx(3, NULL, NULL, ustr(&u, L"kernel32.dll"), &at); printf(" both %08lX", st);
        st = (ULONG)LdrGetDllHandleEx(8, NULL, NULL, ustr(&u, L"kernel32.dll"), &at); printf(" flag %08lX\n", st);
        u.Buffer = w; u.Length = 0; u.MaximumLength = 600;
        st = (ULONG)LdrGetDllFullName(k, &u);
        printf("obj LdrGetDllFullName: %08lX %d", st, u.Length > 24 && !_wcsnicmp(w + u.Length / 2 - 13, L"\\kernel32.dll", 13));
        u.Length = 0; u.MaximumLength = 6;
        st = (ULONG)LdrGetDllFullName(k, &u); printf(" small %08lX %u", st, u.Length);
        u.MaximumLength = 600;
        st = (ULONG)LdrGetDllFullName((HMODULE)0x10000, &u); printf(" none %08lX\n", st);
    }
    {
        static const ULONG_PTR ids[][3] = {{16, 1, 0x409}, {16, 1, 0}, {16, 1, 0x415}, {16, 99, 0}, {99, 1, 0}};
        for (i = 0; i < 5; i++) {
            ULONG size = 0;
            void *data = NULL;
            at = (void *)1;
            st = (ULONG)LdrFindResource_U(k, (ULONG_PTR *)ids[i], 3, &at);
            printf("obj LdrFindResource_U %d: %08lX %d", i, st, at != (void *)1 && at != NULL);
            if (!st) { st = (ULONG)LdrAccessResource(k, at, &data, &size); printf(" access %08lX %d %d", st, data == LockResource(LoadResource(k, (HRSRC)at)), size == SizeofResource(k, (HRSRC)at)); }
            printf("\n");
        }
        for (i = 0; i < 4; i++) {
            at = (void *)1;
            st = (ULONG)LdrFindResource_U(k, (ULONG_PTR *)ids[0], i == 3 ? 4 : i, &at);
            printf("obj LdrFindResource_U level %d: %08lX\n", i == 3 ? 4 : i, st);
        }
        st = (ULONG)LdrFindResourceDirectory_U(k, (ULONG_PTR *)ids[0], 2, &at);
        printf("obj LdrFindResourceDirectory_U: %08lX %d\n", st, st ? 0 : ((IMAGE_RESOURCE_DIRECTORY *)at)->NumberOfIdEntries > 0);
    }
    {
        ATOM atom = 0, other = 0;
        struct { ULONG usage; USHORT flags, length; WCHAR name[40]; } info;
        ULONG got = 77;
        st = (ULONG)NtAddAtom(L"otw2255atom", 22, &atom);
        printf("obj NtAddAtom: %08lX %d", st, atom >= 0xC000);
        st = (ULONG)NtFindAtom(L"OTW2255ATOM", 22, &other); printf(" find %08lX %d", st, other == atom);
        st = (ULONG)NtFindAtom(L"otw2255none", 22, &other); printf(" none %08lX", st);
        st = (ULONG)NtAddAtom(L"", 0, &other); printf(" empty %08lX", st);
        st = (ULONG)NtAddAtom(L"#123", 8, &other); printf(" number %08lX %u", st, other);
        st = (ULONG)NtAddAtom((WCHAR *)0x55, 0, &other); printf(" integer %08lX %u\n", st, other);
        memset(&info, 0, sizeof info);
        st = (ULONG)NtQueryInformationAtom(atom, 0, &info, sizeof info, &got);
        printf("obj NtQueryInformationAtom: %08lX %lu %u %u got %lu ", st, info.usage, info.flags, info.length, got); units(info.name, 12); printf("\n");
        st = (ULONG)NtQueryInformationAtom(atom, 0, &info, 12, &got); printf("obj NtQueryInformationAtom small: %08lX %lu\n", st, got);
        st = (ULONG)NtQueryInformationAtom(123, 0, &info, sizeof info, &got); printf("obj NtQueryInformationAtom number: %08lX %lu %u %u ", st, info.usage, info.flags, info.length); units(info.name, 5); printf("\n");
        printf("obj NtDeleteAtom: %08lX", (ULONG)NtDeleteAtom(atom)); printf(" again %08lX number %08lX zero %08lX\n", (ULONG)NtDeleteAtom(atom), (ULONG)NtDeleteAtom(123), (ULONG)NtDeleteAtom(0));
    }
    {
        WCHAR dir[MAX_PATH], file[MAX_PATH];
        HANDLE f, g;
        IOSB_ io;
        LARGE_INTEGER off, len;
        OVERLAPPED o = {0};
        GetTempPathW(MAX_PATH, dir); GetTempFileNameW(dir, L"otw", 0, file);
        f = CreateFileW(file, GENERIC_READ | GENERIC_WRITE, 3, NULL, OPEN_EXISTING, 0, NULL);
        g = CreateFileW(file, GENERIC_READ | GENERIC_WRITE, 3, NULL, OPEN_EXISTING, FILE_FLAG_DELETE_ON_CLOSE, NULL);
        off.QuadPart = 4; len.QuadPart = 8;
        memset(&io, 0x11, sizeof io);
        st = (ULONG)NtLockFile(f, NULL, NULL, NULL, &io, &off, &len, 0, TRUE, TRUE); printf("obj NtLockFile: %08lX %08lX %d", st, (ULONG)io.u.Status, (int)io.Information);
        memset(&io, 0x11, sizeof io);
        st = (ULONG)NtLockFile(g, NULL, NULL, NULL, &io, &off, &len, 0, TRUE, TRUE); printf(" taken %08lX %08lX", st, (ULONG)io.u.Status);
        o.Offset = 4; printf(" win32 %d", LockFileEx(g, 3, 0, 8, 0, &o));
        st = (ULONG)NtLockFile((HANDLE)0x7770, NULL, NULL, NULL, &io, &off, &len, 0, TRUE, TRUE); printf(" handle %08lX\n", st);
        memset(&io, 0x11, sizeof io);
        st = (ULONG)NtCancelIoFile(f, &io); printf("obj NtCancelIoFile: %08lX %08lX", st, (ULONG)io.u.Status);
        st = (ULONG)NtCancelIoFile((HANDLE)0x7770, &io); printf(" handle %08lX\n", st);
        CloseHandle(f); CloseHandle(g);
    }
    {
        HANDLE e = CreateEventW(NULL, 0, 0, NULL), d, x = CreateEventW(NULL, 0, 0, NULL), t, h = NULL;
        USTR u;
        OBJ o = {sizeof o};
        ULONG got = 77;
        WCHAR path[80];
        DWORD session;
        DuplicateHandle(GetCurrentProcess(), e, GetCurrentProcess(), &d, 0, FALSE, DUPLICATE_SAME_ACCESS);
        printf("obj NtCompareObjects: %08lX %08lX %08lX\n", (ULONG)NtCompareObjects(e, d), (ULONG)NtCompareObjects(e, x), (ULONG)NtCompareObjects(e, (HANDLE)0x7770));
        printf("obj NtMakeTemporaryObject: %08lX %08lX\n", (ULONG)NtMakeTemporaryObject(e), (ULONG)NtMakeTemporaryObject((HANDLE)0x7770));
        ProcessIdToSessionId(GetCurrentProcessId(), &session);
        wsprintfW(path, L"\\Sessions\\%lu\\BaseNamedObjects\\otw2255timer", session);
        if (!session) lstrcpyW(path, L"\\BaseNamedObjects\\otw2255timer");
        t = CreateWaitableTimerW(NULL, TRUE, L"Local\\otw2255timer");
        o.Name = ustr(&u, path);
        st = (ULONG)NtOpenTimer(&h, TIMER_ALL_ACCESS, &o); printf("obj NtOpenTimer: %08lX %d", st, h != NULL);
        lstrcatW(path, L"no"); ustr(&u, path);
        st = (ULONG)NtOpenTimer(&h, TIMER_ALL_ACCESS, &o); printf(" none %08lX\n", st);
        h = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 0);
        PostQueuedCompletionStatus(h, 1, 2, NULL); PostQueuedCompletionStatus(h, 1, 2, NULL);
        i = 77;
        st = (ULONG)NtQueryIoCompletion(h, 0, &i, 4, &got); printf("obj NtQueryIoCompletion: %08lX %d %lu", st, i, got);
        st = (ULONG)NtQueryIoCompletion(h, 0, &i, 3, &got); printf(" length %08lX", st);
        st = (ULONG)NtQueryIoCompletion(h, 1, &i, 4, &got); printf(" class %08lX", st);
        st = (ULONG)NtQueryIoCompletion(e, 0, &i, 4, &got); printf(" type %08lX\n", st);
        (void)t;
    }
    {
        ULONG lcid = 0, old = 77;
        USHORT ui = 0, install = 0;
        st = (ULONG)NtQueryDefaultLocale(TRUE, &lcid); printf("obj NtQueryDefaultLocale: %08lX %d", st, lcid == GetUserDefaultLCID());
        st = (ULONG)NtQueryDefaultLocale(FALSE, &lcid); printf(" %08lX %d\n", st, lcid == GetSystemDefaultLCID());
        st = (ULONG)NtQueryDefaultUILanguage(&ui); printf("obj NtQueryDefaultUILanguage: %08lX %d", st, ui == GetUserDefaultUILanguage());
        st = (ULONG)NtQueryInstallUILanguage(&install); printf(" install %08lX %d\n", st, install == GetSystemDefaultUILanguage());
        st = (ULONG)NtSetThreadExecutionState(0x80000001, &old); printf("obj NtSetThreadExecutionState: %08lX %08lX", st, old);
        st = (ULONG)NtSetThreadExecutionState(0x80000000, &old); printf(" %08lX %08lX", st, old);
        st = (ULONG)NtSetThreadExecutionState(0x40000000, &old); printf(" bad %08lX\n", st);
    }
    {
        SYSTEM_POWER_CAPABILITIES caps;
        st = (ULONG)NtPowerInformation(SystemPowerCapabilities, NULL, 0, &caps, sizeof caps); printf("obj NtPowerInformation: %08lX", st);
        st = (ULONG)NtPowerInformation(SystemPowerCapabilities, NULL, 0, &caps, 4); printf(" small %08lX", st);
        st = (ULONG)NtPowerInformation(999, NULL, 0, &caps, 4); printf(" level %08lX\n", st);
    }
    {
        char *page = VirtualAlloc(NULL, 8192, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        void *base = page + 100;
        SIZE_T size = 10;
        IOSB_ io;
        st = (ULONG)NtLockVirtualMemory(GetCurrentProcess(), &base, &size, 1); printf("obj NtLockVirtualMemory: %08lX %d %lu", st, base == page, (ULONG)size);
        base = page; size = 10;
        st = (ULONG)NtUnlockVirtualMemory(GetCurrentProcess(), &base, &size, 1); printf(" unlock %08lX %lu", st, (ULONG)size);
        base = page; size = 10;
        st = (ULONG)NtUnlockVirtualMemory(GetCurrentProcess(), &base, &size, 1); printf(" again %08lX", st);
        base = page; size = 10;
        st = (ULONG)NtLockVirtualMemory(GetCurrentProcess(), &base, &size, 0); printf(" type %08lX\n", st);
        base = page; size = 0;
        st = (ULONG)NtFlushVirtualMemory(GetCurrentProcess(), &base, &size, &io); printf("obj NtFlushVirtualMemory private: %08lX\n", st);
    }
    {
        HANDLE job = NULL, h = NULL;
        JOBOBJECT_BASIC_LIMIT_INFORMATION limit;
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION count;
        STARTUPINFOW si = {sizeof si};
        PROCESS_INFORMATION pi;
        WCHAR line[] = L"cmd.exe /c exit";
        DWORD code = 0, got = 77;
        st = (ULONG)NtCreateJobObject(&job, JOB_OBJECT_ALL_ACCESS, NULL); printf("obj NtCreateJobObject: %08lX %d\n", st, job != NULL);
        memset(&limit, 0, sizeof limit);
        limit.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS; limit.ActiveProcessLimit = 3;
        st = (ULONG)NtSetInformationJobObject(job, 2, &limit, sizeof limit); printf("obj NtSetInformationJobObject: %08lX", st);
        st = (ULONG)NtSetInformationJobObject(job, 2, &limit, 4); printf(" length %08lX", st);
        st = (ULONG)NtSetInformationJobObject(job, 99, &limit, sizeof limit); printf(" class %08lX\n", st);
        memset(&limit, 0, sizeof limit);
        st = (ULONG)NtQueryInformationJobObject(job, 2, &limit, sizeof limit, &got); printf("obj NtQueryInformationJobObject: %08lX %lX %lu %d", st, limit.LimitFlags, limit.ActiveProcessLimit, got == sizeof limit);
        st = (ULONG)NtQueryInformationJobObject(job, 2, &limit, 4, &got); printf(" length %08lX", st);
        st = (ULONG)NtQueryInformationJobObject(job, 99, &limit, sizeof limit, &got); printf(" class %08lX", st);
        st = (ULONG)NtQueryInformationJobObject((HANDLE)0x7770, 2, &limit, sizeof limit, &got); printf(" handle %08lX\n", st);
        CreateProcessW(NULL, line, NULL, NULL, FALSE, CREATE_SUSPENDED, NULL, NULL, &si, &pi);
        printf("obj NtIsProcessInJob: %08lX", (ULONG)NtIsProcessInJob(pi.hProcess, job));
        printf(" assign %08lX", (ULONG)NtAssignProcessToJobObject(job, pi.hProcess));
        printf(" then %08lX handle %08lX\n", (ULONG)NtIsProcessInJob(pi.hProcess, job), (ULONG)NtIsProcessInJob((HANDLE)0x7770, job));
        st = (ULONG)NtTerminateJobObject(job, 44);
        WaitForSingleObject(pi.hProcess, 10000);
        GetExitCodeProcess(pi.hProcess, &code);
        NtQueryInformationJobObject(job, 1, &count, sizeof count, &got);
        printf("obj NtTerminateJobObject: %08lX code %lu total %lu active %lu\n", st, code, count.TotalProcesses, count.ActiveProcesses);
        st = (ULONG)NtOpenJobObject(&h, JOB_OBJECT_ALL_ACCESS, NULL); printf("obj NtOpenJobObject noname: %08lX\n", st);
    }
    {
        volatile LONG ran = 0;
        HANDLE t = NULL;
        DWORD code = 0;
        struct { HANDLE p, t; } ids = {0};
        st = (ULONG)NtCreateThreadEx(&t, THREAD_ALL_ACCESS, NULL, GetCurrentProcess(), worker, (void *)&ran, 0, 0, 0, 0, NULL);
        WaitForSingleObject(t, 10000); GetExitCodeThread(t, &code);
        printf("obj NtCreateThreadEx: %08lX ran %ld code %lu", st, ran, code);
        st = (ULONG)NtCreateThreadEx(&t, THREAD_ALL_ACCESS, NULL, GetCurrentProcess(), worker, (void *)&ran, 1, 0, 0, 0, NULL);
        printf(" suspended %08lX %lu", st, ResumeThread(t));
        WaitForSingleObject(t, 10000);
        st = (ULONG)NtCreateThreadEx(&t, THREAD_ALL_ACCESS, NULL, (HANDLE)0x7770, worker, (void *)&ran, 0, 0, 0, 0, NULL);
        printf(" handle %08lX ran %ld\n", st, ran);
        st = (ULONG)RtlCreateUserThread(GetCurrentProcess(), NULL, TRUE, 0, 0, 0, worker, (void *)&ran, &t, &ids);
        printf("obj RtlCreateUserThread: %08lX ids %d %d count %lu", st, (DWORD)(ULONG_PTR)ids.p == GetCurrentProcessId(), (DWORD)(ULONG_PTR)ids.t == GetThreadId(t), ResumeThread(t));
        WaitForSingleObject(t, 10000);
        printf(" ran %ld\n", ran);
    }
    {
        void *p = &i;
        ULONG slot = 77;
        printf("obj pointers: %d %d %d %d %d\n", RtlDecodePointer(RtlEncodePointer(p)) == p, RtlEncodePointer(p) == EncodePointer(p), RtlDecodeSystemPointer(RtlEncodeSystemPointer(p)) == p,
            RtlEncodeSystemPointer(p) == EncodeSystemPointer(p), RtlEncodePointer(NULL) != NULL);
        if (RtlFlsAlloc) {
            st = (ULONG)RtlFlsAlloc(NULL, &slot); printf("obj RtlFlsAlloc: %08lX %d %d", st, slot != 77, FlsSetValue(slot, p) && FlsGetValue(slot) == p);
            printf(" free %08lX", (ULONG)RtlFlsFree(slot)); printf(" again %08lX\n", (ULONG)RtlFlsFree(slot));
        }
    }
    {
        WCHAR w[300], v[300];
        ULONG n = RtlGetCurrentDirectory_U(600, w), m = GetCurrentDirectoryW(300, v);
        printf("obj RtlGetCurrentDirectory_U: %d %d small %d\n", n == m * 2, !lstrcmpW(w, v), RtlGetCurrentDirectory_U(4, w) == m * 2 + 2);
        GetSystemDirectoryW(w, 300);
        printf("obj RtlDoesFileExists_U: %d", RtlDoesFileExists_U(w)); lstrcatW(w, L"\\ntdll.dll");
        printf(" %d", RtlDoesFileExists_U(w)); lstrcatW(w, L"x"); printf(" %d %d\n", RtlDoesFileExists_U(w), RtlDoesFileExists_U(L""));
        printf("obj DbgQueryDebugFilterState: %08lX %08lX set %08lX\n", (ULONG)DbgQueryDebugFilterState(0, 0), (ULONG)DbgQueryDebugFilterState(77, 3), (ULONG)DbgSetDebugFilterState(77, 3, TRUE));
    }
    {
        IMAGE_NT_HEADERS *nt = RtlImageNtHeader(ntdll), *ex = NULL;
        IMAGE_SECTION_HEADER *first = IMAGE_FIRST_SECTION(nt);
        void *last = NULL;
        printf("obj RtlImageRvaToSection: %d %d %d", RtlImageRvaToSection(nt, ntdll, first->VirtualAddress) == first, RtlImageRvaToSection(nt, ntdll, first->VirtualAddress + 5) == first, RtlImageRvaToSection(nt, ntdll, 0x10) == NULL);
        printf(" va %d %d", RtlImageRvaToVa(nt, ntdll, first->VirtualAddress + 5, &last) == (char *)ntdll + first->PointerToRawData + 5, last == first);
        printf(" none %d\n", RtlImageRvaToVa(nt, ntdll, 0x10, NULL) == NULL);
        st = (ULONG)RtlImageNtHeaderEx(0, ntdll, 0x100000, &ex); printf("obj RtlImageNtHeaderEx: %08lX %d", st, ex == nt);
        st = (ULONG)RtlImageNtHeaderEx(0, ntdll, 0x20, &ex); printf(" small %08lX", st);
        st = (ULONG)RtlImageNtHeaderEx(1, ntdll, 0, &ex); printf(" unchecked %08lX", st);
        st = (ULONG)RtlImageNtHeaderEx(0, (HMODULE)&st, 0x100000, &ex); printf(" none %08lX", st);
        st = (ULONG)RtlImageNtHeaderEx(4, ntdll, 0x100000, &ex); printf(" flag %08lX\n", st);
    }
    {
        static const WCHAR env[] = L"ONE=first\0TWO=2nd\0";
        WCHAR w[32];
        SIZE_T got = 77;
        memset(w, 0x23, sizeof w);
        st = (ULONG)RtlExpandEnvironmentStrings(env, L"<%one%>%no%", 11, w, 32, &got); printf("obj RtlExpandEnvironmentStrings: %08lX %d ", st, (int)got); units(w, 13); printf("\n");
        st = (ULONG)RtlExpandEnvironmentStrings(env, L"<%one%>%no%", 11, w, 5, &got); printf("obj RtlExpandEnvironmentStrings small: %08lX %d\n", st, (int)got);
        st = (ULONG)RtlExpandEnvironmentStrings(env, L"<%one%>%no%", 11, w, 12, &got); printf("obj RtlExpandEnvironmentStrings exact: %08lX %d\n", st, (int)got);
        memset(w, 0x23, sizeof w); got = 77;
        st = (ULONG)RtlQueryEnvironmentVariable(env, L"two", 3, w, 32, &got); printf("obj RtlQueryEnvironmentVariable: %08lX %d ", st, (int)got); units(w, 5); printf("\n");
        for (i = 0; i <= 3; i++) {
            memset(w, 0x23, sizeof w); got = 77;
            st = (ULONG)RtlQueryEnvironmentVariable(env, L"two", 3, w, i, &got); printf("obj RtlQueryEnvironmentVariable room%d: %08lX %d ", i, st, (int)got); units(w, 5); printf("\n");
        }
        got = 77;
        st = (ULONG)RtlQueryEnvironmentVariable(env, L"six", 3, w, 32, &got); printf("obj RtlQueryEnvironmentVariable none: %08lX %d\n", st, (int)got);
    }
}

int main(int argc, char **argv)
{
    const char *section = argc > 1 ? argv[1] : "";
    setvbuf(stdout, NULL, _IONBF, 0);
    ntdll = GetModuleHandleW(L"ntdll.dll");
    __try {
        if (!strcmp(section, "str")) str();
        if (!strcmp(section, "sec")) sec();
        if (!strcmp(section, "key")) key();
        if (!strcmp(section, "num")) num();
        if (!strcmp(section, "obj")) obj();
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("\n%s fault: %08lX\n", section, GetExceptionCode());
        return 3;
    }
    return 0;
}
