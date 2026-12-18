/* COLLATE.EXE (64-bit) and COLLATE32.EXE (32-bit): how Windows compares
 * and sorts text (#700). CompareStringW/A/Ex, lstrcmp(i)W/A,
 * CompareStringOrdinal, LCMapStringEx(LCMAP_SORTKEY), FindNLSString(Ex)
 * and the C runtime's collation functions in the "C" locale, with the
 * results Windows gives: the pairs are Wine's tests of these functions
 * that pass on Windows (dlls/kernel32/tests/locale.c) and the examples of
 * Microsoft's documentation of the flags.
 *
 * Built by scripts/build-collate-guest.sh with llvm-mingw. Each check
 * prints a line; a wrong one starts with FAIL. The exit code is the number
 * of wrong ones. OTW's unit tests hold the same tables and ask the same
 * functions without the program: `collate_guest_*` in
 * crates/otw-win32-core/src/win32/unicode.rs (nls_api_tests). Keep the two
 * alike.
 */
#define _WIN32_WINNT 0x0A00
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>
#include <windows.h>

#ifndef SORT_DIGITSASNUMBERS
#define SORT_DIGITSASNUMBERS 0x00000008
#endif
#ifndef LINGUISTIC_IGNORECASE
#define LINGUISTIC_IGNORECASE 0x00000010
#endif
#ifndef LINGUISTIC_IGNOREDIACRITIC
#define LINGUISTIC_IGNOREDIACRITIC 0x00000020
#endif

static int checks, failed;

static void check(const char *what, long got, long expected) {
    checks++;
    if (got != expected) {
        failed++;
        printf("FAIL %s: %ld, expected %ld\n", what, got, expected);
    } else {
        printf("ok %s: %ld\n", what, got);
    }
}

/* CompareStringW: Wine's comparestringa_data and test_CompareStringW,
 * Microsoft's flag examples, the issue's (#700). */
struct pair {
    DWORD flags;
    const WCHAR *a;
    int alen;
    const WCHAR *b;
    int blen;
    int expected;
    const char *what;
};

static const struct pair pairs[] = {
    {0, L"EndDialog", -1, L"_Property", -1, CSTR_GREATER_THAN, "EndDialog/_Property"},
    {0, L"osp_vba.sreg0070", -1, L"_IEWWBrowserComp", -1, CSTR_GREATER_THAN, "osp_vba/_IEWW"},
    {0, L"r", -1, L"\\", -1, CSTR_GREATER_THAN, "r/backslash"},
    {0, L"osp_vba.sreg0031", -1, L"OriginalDatabase", -1, CSTR_GREATER_THAN, "osp_vba/OriginalDatabase"},
    {0, L"AAA", -1, L"aaa", -1, CSTR_GREATER_THAN, "AAA/aaa"},
    {0, L"AAA", -1, L"aab", -1, CSTR_LESS_THAN, "AAA/aab"},
    {0, L"AAA", -1, L"Aab", -1, CSTR_LESS_THAN, "AAA/Aab"},
    {0, L".AAA", -1, L"Aab", -1, CSTR_LESS_THAN, ".AAA/Aab"},
    {0, L".AAA", -1, L"A.ab", -1, CSTR_LESS_THAN, ".AAA/A.ab"},
    {0, L"aa", -1, L"AB", -1, CSTR_LESS_THAN, "aa/AB"},
    {0, L"aa", -1, L"Aab", -1, CSTR_LESS_THAN, "aa/Aab"},
    {0, L"aB", -1, L"Aab", -1, CSTR_GREATER_THAN, "aB/Aab"},
    {0, L"Ba", -1, L"bab", -1, CSTR_LESS_THAN, "Ba/bab"},
    {0, L"{100}{83}{71}{71}{71}", -1, L"Global_DataAccess_JRO", -1, CSTR_LESS_THAN, "{100}/Global"},
    {0, L"a", -1, L"{", -1, CSTR_GREATER_THAN, "a/{"},
    {0, L"A", -1, L"{", -1, CSTR_GREATER_THAN, "A/{"},
    {0, L"3.5", 0, L"4.0", -1, CSTR_LESS_THAN, "empty/4.0"},
    {0, L"3.5", -1, L"4.0", -1, CSTR_LESS_THAN, "3.5/4.0"},
    {0, L"3.520.4403.2", -1, L"4.0.2927.10", -1, CSTR_LESS_THAN, "versions"},
    /* Hyphens and apostrophes: word sort leaves them to the end */
    {0, L"-o", -1, L"/m", -1, CSTR_GREATER_THAN, "-o//m"},
    {0, L"/m", -1, L"-o", -1, CSTR_LESS_THAN, "/m/-o"},
    {SORT_STRINGSORT, L"-o", -1, L"/m", -1, CSTR_LESS_THAN, "-o//m stringsort"},
    {SORT_STRINGSORT, L"/m", -1, L"-o", -1, CSTR_GREATER_THAN, "/m/-o stringsort"},
    {0, L"'o", -1, L"/m", -1, CSTR_GREATER_THAN, "'o//m"},
    {SORT_STRINGSORT, L"'o", -1, L"/m", -1, CSTR_LESS_THAN, "'o//m stringsort"},
    {0, L"'o", -1, L"-o", -1, CSTR_LESS_THAN, "'o/-o"},
    {SORT_STRINGSORT, L"'o", -1, L"-o", -1, CSTR_LESS_THAN, "'o/-o stringsort"},
    {0, L"'", -1, L"-", -1, CSTR_LESS_THAN, "'/-"},
    {0, L"`o", -1, L"/m", -1, CSTR_GREATER_THAN, "`o//m"},
    {SORT_STRINGSORT, L"`o", -1, L"/m", -1, CSTR_GREATER_THAN, "`o//m stringsort"},
    {0, L"`o", -1, L"-m", -1, CSTR_LESS_THAN, "`o/-m"},
    {SORT_STRINGSORT, L"`o", -1, L"-m", -1, CSTR_GREATER_THAN, "`o/-m stringsort"},
    {0, L"co-op", -1, L"coop", -1, CSTR_GREATER_THAN, "co-op/coop"},
    {0, L"co-op", -1, L"cop", -1, CSTR_LESS_THAN, "co-op/cop"},
    {SORT_STRINGSORT, L"co-op", -1, L"coop", -1, CSTR_LESS_THAN, "co-op/coop stringsort"},
    {0, L"don't", -1, L"dont", -1, CSTR_GREATER_THAN, "don't/dont"},
    /* Counted strings and NULs (nothing to sorting) */
    {0, L"aLuZkUtZ", 8, L"aLuZkUtZ", 9, CSTR_EQUAL, "counted with NUL"},
    {0, L"aLuZkUtZ", 7, L"aLuZkUtZ\0A", 10, CSTR_LESS_THAN, "counted shorter"},
    {0, L"a-", 3, L"a\0", 3, CSTR_GREATER_THAN, "a-/a"},
    {0, L"a'", 3, L"a\0", 3, CSTR_GREATER_THAN, "a'/a"},
    {SORT_STRINGSORT, L"a-", 3, L"a\0", 3, CSTR_GREATER_THAN, "a-/a stringsort"},
    {NORM_IGNORESYMBOLS, L"a.", 3, L"a\0", 3, CSTR_EQUAL, "a./a ignoresymbols"},
    {NORM_IGNORESYMBOLS, L"a ", 3, L"a\0", 3, CSTR_EQUAL, "a /a ignoresymbols"},
    {0, L"a", 1, L"a\0\0", 4, CSTR_EQUAL, "a/a NUL NUL"},
    {0, L"a\0\0", 4, L"a", 2, CSTR_EQUAL, "a NUL NUL/a"},
    {0, L"a", 1, L"a\0x", 4, CSTR_LESS_THAN, "a/a NUL x"},
    {0, L"a\0x", 4, L"a", 1, CSTR_GREATER_THAN, "a NUL x/a"},
    {0, L"ABC\0\xEE", 3, L"ABC\0\xFF", 3, CSTR_EQUAL, "ABC/ABC"},
    {0, L"ABC\0\xEE", 5, L"ABC\0\xFF", 3, CSTR_GREATER_THAN, "ABC i^/ABC"},
    {0, L"ABC\0\xEE", 5, L"ABC\0\xFF", 5, CSTR_LESS_THAN, "ABC i^/ABC y:"},
    /* Accents beside their letters, composed or not */
    {0, L"ABC\0\xEE", 4, L"\xC1" L"BC", 4, CSTR_LESS_THAN, "ABC/A'BC"},
    {0, L"ABC\0\xEE", 4, L"A\x301" L"BC", 5, CSTR_LESS_THAN, "ABC/A+'BC"},
    {0, L"\xC1" L"BC", 4, L"A\x301" L"BC", 5, CSTR_EQUAL, "A'BC/A+'BC"},
    {NORM_IGNORENONSPACE, L"ABC\0\xEE", 3, L"\xC1" L"BC", 4, CSTR_EQUAL, "ABC/A'BC ignorenonspace"},
    {NORM_IGNORENONSPACE, L"ABC\0\xEE", 4, L"A\x301" L"BC", 5, CSTR_EQUAL, "ABC/A+'BC ignorenonspace"},
    {0, L"ABC\0\xEE", 4, L"A\0BC", 4, CSTR_EQUAL, "ABC/A NUL BC"},
    {0, L"A\0BC", 4, L"\xC1" L"BC", 4, CSTR_LESS_THAN, "A NUL BC/A'BC"},
    {0, L"\xC9" L"clair", -1, L"zebra", -1, CSTR_LESS_THAN, "Eclair/zebra"},
    {NORM_IGNORECASE, L"\xC9" L"clair", -1, L"zebra", -1, CSTR_LESS_THAN, "Eclair/zebra ignorecase"},
    {0, L"resume", -1, L"r\xE9sum\xE9", -1, CSTR_LESS_THAN, "resume/résumé"},
    {0, L"a b", -1, L"\x103 a", -1, CSTR_GREATER_THAN, "letters before accents"},
    {0, L"a \x103", -1, L"A a", -1, CSTR_GREATER_THAN, "accents before case"},
    {0, L"c", -1, L"\x109", -1, CSTR_LESS_THAN, "c/c^"},
    {0, L"\xC6", -1, L"AE", -1, CSTR_EQUAL, "AE ligature"},
    {LINGUISTIC_IGNOREDIACRITIC, L"r\xE9sum\xE9", -1, L"resume", -1, CSTR_EQUAL, "résumé linguistic ignorediacritic"},
    {NORM_IGNORENONSPACE, L"r\xE9sum\xE9", -1, L"resume", -1, CSTR_EQUAL, "résumé ignorenonspace"},
    /* Case: small letters first, only where nothing else differs */
    {0, L"a", -1, L"A", -1, CSTR_LESS_THAN, "a/A"},
    {0, L"z", -1, L"Z", -1, CSTR_LESS_THAN, "z/Z"},
    {0, L"a", -1, L"B", -1, CSTR_LESS_THAN, "a/B"},
    {NORM_IGNORECASE, L"Salut", -1, L"SaLuT", -1, CSTR_EQUAL, "Salut/SaLuT ignorecase"},
    {NORM_IGNORECASE, L"Salut", -1, L"Salute", -1, CSTR_LESS_THAN, "Salut/Salute ignorecase"},
    {NORM_IGNORECASE, L"Salut", -1, L"hola", -1, CSTR_GREATER_THAN, "Salut/hola ignorecase"},
    {NORM_IGNORECASE, L"haha", -1, L"hoho", 0, CSTR_GREATER_THAN, "haha/empty ignorecase"},
    {NORM_IGNORECASE, L"#", -1, L".", -1, CSTR_LESS_THAN, "#/. ignorecase"},
    {NORM_IGNORECASE, L"_", -1, L".", -1, CSTR_GREATER_THAN, "_/. ignorecase"},
    {LINGUISTIC_IGNORECASE, L"i", -1, L"I", -1, CSTR_EQUAL, "i/I linguistic ignorecase"},
    {NORM_IGNORECASE, L"i", -1, L"\x130", -1, CSTR_LESS_THAN, "i/I-dot ignorecase"},
    {NORM_IGNORECASE, L"\x130", -1, L"\x131", -1, CSTR_GREATER_THAN, "I-dot/dotless i ignorecase"},
    {NORM_LINGUISTIC_CASING, L"NULL", -1, L"NULL", -1, CSTR_EQUAL, "linguistic casing"},
    /* Width and kana */
    {0, L"R", -1, L"\xFF32", -1, CSTR_LESS_THAN, "R/fullwidth R"},
    {NORM_IGNOREWIDTH, L"cat", -1, L"\xFF43\xFF41\xFF54", -1, CSTR_EQUAL, "cat/fullwidth cat ignorewidth"},
    {0, L"\x30d5", -1, L"\x3075", -1, CSTR_LESS_THAN, "katakana/hiragana fu"},
    {NORM_IGNOREKANATYPE, L"\x30d5", -1, L"\x3075", -1, CSTR_EQUAL, "fu ignorekanatype"},
    {0, L"\x30bf", -1, L"\xff80", -1, CSTR_GREATER_THAN, "ta/halfwidth ta"},
    {NORM_IGNOREWIDTH, L"\x30bf", -1, L"\xff80", -1, CSTR_EQUAL, "ta ignorewidth"},
    {0, L"\x31fb", -1, L"\x30e9", -1, CSTR_LESS_THAN, "small ra/ra"},
    {NORM_IGNORENONSPACE, L"\x31fb", -1, L"\x30e9", -1, CSTR_EQUAL, "small ra ignorenonspace"},
    {0, L"\x30d3", -1, L"\x30d4", -1, CSTR_LESS_THAN, "bi/pi"},
    {0, L"\x305a a", -1, L"\x30ba A", -1, CSTR_LESS_THAN, "case before kana type"},
    {0, L"\x30b1\x30f6", -1, L"\xff79\x30b1", -1, CSTR_LESS_THAN, "small before width"},
    {0, L"\x30a6\x30a8", -1, L"\xff73\x3048", -1, CSTR_LESS_THAN, "kana type before width"},
    /* Symbols and digits */
    {NORM_IGNORESYMBOLS, L"a-b c.d", -1, L"abcd", -1, CSTR_EQUAL, "ignoresymbols"},
    {0, L"1230", -1, L"321", -1, CSTR_LESS_THAN, "digits"},
    {SORT_DIGITSASNUMBERS, L"1230", -1, L"321", -1, CSTR_GREATER_THAN, "digits as numbers"},
    {SORT_DIGITSASNUMBERS, L"file2", -1, L"file10", -1, CSTR_LESS_THAN, "file2/file10 as numbers"},
    {0, L"file2", -1, L"file10", -1, CSTR_GREATER_THAN, "file2/file10"},
    {0, L"Stra\xDF" L"e", -1, L"Strasse", -1, CSTR_EQUAL, "sharp s"},
};

/* strings_sorted of Wine's test_sorting: lstrcmpA, CompareStringA and sort
 * keys all give it. */
static const char *const strings[] = {
    "C", "\"", "9", "'", "}", "-", "7", "+", "`", "1", "a", "5", "\\", "8",
    "B", "3", "_", "6", "{", "2", "c", "4", "!", "0", "A", ":", "b", "."};
static const char *const strings_sorted[] = {
    "'", "-", "!", "\"", ".", ":", "\\", "_", "`", "{", "}", "+",
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "a", "A", "b", "B", "c", "C"};

static int by_lstrcmp(const void *x, const void *y) {
    return lstrcmpA(*(const char *const *)x, *(const char *const *)y);
}

static int by_compare(const void *x, const void *y) {
    return CompareStringA(0, 0, *(const char *const *)x, -1, *(const char *const *)y, -1) - 2;
}

static int by_key(const void *x, const void *y) {
    char k1[256], k2[256];
    int l1 = LCMapStringA(0, LCMAP_SORTKEY, *(const char *const *)x, -1, k1, sizeof k1);
    int l2 = LCMapStringA(0, LCMAP_SORTKEY, *(const char *const *)y, -1, k2, sizeof k2);
    int r = memcmp(k1, k2, l1 < l2 ? l1 : l2);
    return r ? r : l1 - l2;
}

static void sorted_by(const char *what, int (*cmp)(const void *, const void *)) {
    const char *buf[sizeof strings / sizeof *strings];
    char name[64];
    int wrong = -1;
    memcpy(buf, strings, sizeof buf);
    qsort(buf, sizeof buf / sizeof *buf, sizeof *buf, cmp);
    for (int i = 0; i < (int)(sizeof buf / sizeof *buf); i++)
        if (strcmp(buf[i], strings_sorted[i])) {
            wrong = i;
            break;
        }
    snprintf(name, sizeof name, "sorted by %s: first wrong place", what);
    check(name, wrong, -1);
}

/* The sort key of each of two strings compares as CompareStringEx does. */
static void key_order(const WCHAR *a, const WCHAR *b, DWORD flags, int expected, const char *what) {
    BYTE k1[512], k2[512];
    int l1 = LCMapStringEx(LOCALE_NAME_USER_DEFAULT, LCMAP_SORTKEY | flags, a, -1, (WCHAR *)k1, sizeof k1, NULL, NULL, 0);
    int l2 = LCMapStringEx(LOCALE_NAME_USER_DEFAULT, LCMAP_SORTKEY | flags, b, -1, (WCHAR *)k2, sizeof k2, NULL, NULL, 0);
    int r = memcmp(k1, k2, l1 < l2 ? l1 : l2);
    if (!r) r = l1 - l2;
    check(what, r < 0 ? CSTR_LESS_THAN : r > 0 ? CSTR_GREATER_THAN : CSTR_EQUAL, expected);
}

struct find {
    DWORD flags;
    const WCHAR *src, *value;
    int expected, found;
};

/* Wine's test_FindNLSStringEx. */
static const struct find finds[] = {
    {FIND_FROMSTART, L"SimpleSimple", L"Simple", 0, 6},
    {FIND_FROMEND, L"SimpleSimple", L"Simp", 6, 4},
    {FIND_STARTSWITH, L"SimpleSimple", L"Simp", 0, 4},
    {FIND_ENDSWITH, L"SimpleSimple", L"Simple", 6, 6},
    {FIND_ENDSWITH, L"SimpleSimple", L"Simp", -1, -2},
    {FIND_FROMSTART, L"\x1e69ource", L"s\x323\x307ource", 0, 6},
    {FIND_FROMSTART, L"abq\x307\x323uote\n", L"q\x323\x307uote", 2, 7},
    {FIND_STARTSWITH, L"--Option", L"--", 0, 2},
    {FIND_ENDSWITH, L"Option--", L"--", 6, 2},
    {FIND_FROMSTART, L"----", L"--", 0, 2},
    {FIND_FROMEND, L"----", L"--", 2, 2},
    {FIND_FROMSTART, L"opt1--opt2--opt3", L"--", 4, 2},
    {FIND_FROMEND, L"opt1--opt2--opt3", L"--", 10, 2},
    {FIND_FROMSTART, L"x-oss-security", L"x-oss-", 0, 6},
    {FIND_FROMSTART, L"x-oss-security", L"-oss", 1, 4},
    {FIND_FROMSTART, L"x-oss-security", L"-oss--", -1, -2},
    {FIND_FROMEND, L"x-oss-oss2", L"-oss", 5, 4},
    {FIND_FROMSTART | NORM_IGNORECASE, L"Hello World", L"WORLD", 6, 5},
    {FIND_FROMSTART | NORM_IGNORENONSPACE, L"caf\xE9 noir", L"cafe", 0, 4},
};

int main(void) {
    char name[160];
    int r;
    printf("pointer size %d\n", (int)sizeof(void *));

    for (unsigned i = 0; i < sizeof pairs / sizeof *pairs; i++) {
        const struct pair *p = &pairs[i];
        snprintf(name, sizeof name, "CompareStringW(%#lx, %s)", (unsigned long)p->flags, p->what);
        SetLastError(0xdeadbeef);
        check(name, CompareStringW(LOCALE_USER_DEFAULT, p->flags, p->a, p->alen, p->b, p->blen), p->expected);
        snprintf(name, sizeof name, "CompareStringEx(%#lx, %s)", (unsigned long)p->flags, p->what);
        check(name, CompareStringEx(LOCALE_NAME_USER_DEFAULT, p->flags, p->a, p->alen, p->b, p->blen, NULL, NULL, 0), p->expected);
        /* The sort keys order the same way (NUL-terminated ones only). */
        if (p->alen == -1 && p->blen == -1) {
            snprintf(name, sizeof name, "sort keys(%#lx, %s)", (unsigned long)p->flags, p->what);
            key_order(p->a, p->b, p->flags, p->expected, name);
        }
    }
    check("CompareStringEx(invariant, a/B)", CompareStringEx(LOCALE_NAME_INVARIANT, 0, L"a", -1, L"B", -1, NULL, NULL, 0), CSTR_LESS_THAN);
    check("CompareStringEx(en-US, a/B)", CompareStringEx(L"en-US", 0, L"a", -1, L"B", -1, NULL, NULL, 0), CSTR_LESS_THAN);

    /* Wrong arguments */
    SetLastError(0xdeadbeef);
    r = CompareStringW(LOCALE_USER_DEFAULT, LCMAP_LOWERCASE, L"a", -1, L"b", -1);
    check("CompareStringW(LCMAP_LOWERCASE)", r, 0);
    check("  its last error", GetLastError(), ERROR_INVALID_FLAGS);
    SetLastError(0xdeadbeef);
    r = CompareStringW(LOCALE_USER_DEFAULT, 0, NULL, -1, L"b", -1);
    check("CompareStringW(NULL)", r, 0);
    check("  its last error", GetLastError(), ERROR_INVALID_PARAMETER);
    SetLastError(0xdeadbeef);
    check("CompareStringW(SORT_DIGITSASNUMBERS, NULL/NULL)", CompareStringW(LOCALE_USER_DEFAULT, SORT_DIGITSASNUMBERS, L"NULL", -1, L"NULL", -1), CSTR_EQUAL);
    check("  the last error stays", GetLastError(), 0xdeadbeef);

    /* CompareStringA */
    check("CompareStringA(a/B)", CompareStringA(LOCALE_USER_DEFAULT, 0, "a", -1, "B", -1), CSTR_LESS_THAN);
    check("CompareStringA(-o//m)", CompareStringA(LOCALE_SYSTEM_DEFAULT, 0, "-o", -1, "/m", -1), CSTR_GREATER_THAN);
    check("CompareStringA(a/a NUL x)", CompareStringA(LOCALE_SYSTEM_DEFAULT, 0, "a", 1, "a\0x", 4), CSTR_LESS_THAN);
    check("CompareStringA(\\xEE/\\xFF)", CompareStringA(LOCALE_USER_DEFAULT, 0, "ABC\0\xEE", 5, "ABC\0\xFF", 5), CSTR_LESS_THAN);
    check("CompareStringA(LOCALE_USE_CP_ACP)", CompareStringA(LOCALE_SYSTEM_DEFAULT, LOCALE_USE_CP_ACP, "NULL", -1, "NULL", -1), CSTR_EQUAL);
    SetLastError(0xdeadbeef);
    r = CompareStringA(LOCALE_SYSTEM_DEFAULT, SORT_DIGITSASNUMBERS, "NULL", -1, "NULL", -1);
    check("CompareStringA(SORT_DIGITSASNUMBERS)", r, 0);
    check("  its last error", GetLastError(), ERROR_INVALID_FLAGS);
    check("CompareStringA(Eclair/zebra)", CompareStringA(LOCALE_USER_DEFAULT, NORM_IGNORECASE, "\xC9" "clair", -1, "zebra", -1), CSTR_LESS_THAN);

    /* lstrcmp: CompareString's order, -1 0 1 */
    check("lstrcmpW(a, B)", lstrcmpW(L"a", L"B"), -1);
    check("lstrcmpW(B, a)", lstrcmpW(L"B", L"a"), 1);
    check("lstrcmpW(a, A)", lstrcmpW(L"a", L"A"), -1);
    check("lstrcmpW(abc, abc)", lstrcmpW(L"abc", L"abc"), 0);
    check("lstrcmpW(co-op, coop)", lstrcmpW(L"co-op", L"coop"), 1);
    check("lstrcmpiW(a, A)", lstrcmpiW(L"a", L"A"), 0);
    check("lstrcmpiW(a, B)", lstrcmpiW(L"a", L"B"), -1);
    check("lstrcmpiW(_, a)", lstrcmpiW(L"_", L"a"), -1);
    check("lstrcmpiW(\\xC9clair, zebra)", lstrcmpiW(L"\xC9" L"clair", L"zebra"), -1);
    check("lstrcmpW(NULL, NULL)", lstrcmpW(NULL, NULL), 0);
    check("lstrcmpW(\"\", NULL)", lstrcmpW(L"", NULL), 1);
    check("lstrcmpW(NULL, \"\")", lstrcmpW(NULL, L""), -1);
    check("lstrcmpA(a, B)", lstrcmpA("a", "B"), -1);
    check("lstrcmpA(\"\", \"\")", lstrcmpA("", ""), 0);
    check("lstrcmpA(\"\", NULL)", lstrcmpA("", NULL), 1);
    check("lstrcmpA(NULL, \"\")", lstrcmpA(NULL, ""), -1);
    check("lstrcmpiA(#, .)", lstrcmpiA("#", "."), -1);
    check("lstrcmpiA(a, B)", lstrcmpiA("a", "B"), -1);
    check("lstrcmpiA(_, a)", lstrcmpiA("_", "a"), -1);

    /* CompareStringOrdinal: code units, ignore case by upper case */
    check("CompareStringOrdinal(test, TeSt)", CompareStringOrdinal(L"test", -1, L"TeSt", -1, FALSE), CSTR_GREATER_THAN);
    check("CompareStringOrdinal(test, TeSt, ignore case)", CompareStringOrdinal(L"test", -1, L"TeSt", -1, TRUE), CSTR_EQUAL);
    check("CompareStringOrdinal(tes, TeSt, ignore case)", CompareStringOrdinal(L"test", 3, L"TeSt", -1, TRUE), CSTR_LESS_THAN);
    check("CompareStringOrdinal(a NUL a, a NUL b)", CompareStringOrdinal(L"a\0a", 3, L"a\0b", 3, FALSE), CSTR_LESS_THAN);
    check("CompareStringOrdinal(bill's, bills)", CompareStringOrdinal(L"bill's", -1, L"bills", -1, FALSE), CSTR_LESS_THAN);
    check("CompareStringOrdinal(coop, co-op)", CompareStringOrdinal(L"coop", -1, L"co-op", -1, FALSE), CSTR_GREATER_THAN);
    check("CompareStringOrdinal(a, B)", CompareStringOrdinal(L"a", -1, L"B", -1, FALSE), CSTR_GREATER_THAN);
    check("CompareStringOrdinal(_, a, ignore case)", CompareStringOrdinal(L"_", -1, L"a", -1, TRUE), CSTR_GREATER_THAN);
    check("CompareStringOrdinal(\\x102, \\x201, ignore case)", CompareStringOrdinal(L"\x102", -1, L"\x201", -1, TRUE), CSTR_LESS_THAN);
    SetLastError(0xdeadbeef);
    check("CompareStringOrdinal(NULL)", CompareStringOrdinal(NULL, 0, L"a", -1, FALSE), 0);
    check("  its last error", GetLastError(), ERROR_INVALID_PARAMETER);

    /* Sorting the same three ways */
    sorted_by("lstrcmpA", by_lstrcmp);
    sorted_by("CompareStringA", by_compare);
    sorted_by("sort keys", by_key);

    /* LCMapStringW(LCMAP_SORTKEY): the size asked for, then the key */
    {
        BYTE key[64];
        int need = LCMapStringW(LOCALE_USER_DEFAULT, LCMAP_SORTKEY, L"abc", -1, NULL, 0);
        int got = LCMapStringW(LOCALE_USER_DEFAULT, LCMAP_SORTKEY, L"abc", -1, (WCHAR *)key, sizeof key);
        check("LCMAP_SORTKEY: the size asked for is the size given", need, got);
        check("  it ends with a 0", got > 0 && key[got - 1] == 0, 1);
        SetLastError(0xdeadbeef);
        check("  in too small a buffer", LCMapStringW(LOCALE_USER_DEFAULT, LCMAP_SORTKEY, L"abc", -1, (WCHAR *)key, 2), 0);
        check("  its last error", GetLastError(), ERROR_INSUFFICIENT_BUFFER);
    }
    key_order(L"\xE9" L"clair", L"zebra", NORM_IGNORECASE, CSTR_LESS_THAN, "sort keys(ignorecase, Eclair/zebra)");
    key_order(L"ABC", L"abc", NORM_IGNORECASE, CSTR_EQUAL, "sort keys(ignorecase, ABC/abc)");

    /* FindNLSStringEx */
    for (unsigned i = 0; i < sizeof finds / sizeof *finds; i++) {
        const struct find *f = &finds[i];
        int found = -2;
        r = FindNLSStringEx(LOCALE_NAME_USER_DEFAULT, f->flags, f->src, -1, f->value, -1, &found, NULL, NULL, 0);
        snprintf(name, sizeof name, "FindNLSStringEx(%#lx, %d)", (unsigned long)f->flags, i);
        check(name, r, f->expected);
        snprintf(name, sizeof name, "  its length (%d)", i);
        check(name, found, f->found);
    }
    {
        int found = 0;
        check("FindNLSString(LCID, ignore case)", FindNLSString(LOCALE_USER_DEFAULT, FIND_FROMSTART | NORM_IGNORECASE, L"Hello World", -1, L"world", -1, &found), 6);
        check("  its length", found, 5);
    }

    /* The C runtime in the "C" locale: code units */
    check("wcscoll(a, B) > 0", wcscoll(L"a", L"B") > 0, 1);
    check("strcoll(a, B) > 0", strcoll("a", "B") > 0, 1);
    check("_wcsicoll(a, B) < 0", _wcsicoll(L"a", L"B") < 0, 1);
    check("_stricoll(_, a) < 0", _stricoll("_", "a") < 0, 1);
    check("_wcsicoll(ABC, abc)", _wcsicoll(L"ABC", L"abc"), 0);

    printf("collate: %d checks, %d failed\n", checks, failed);
    return failed > 255 ? 255 : failed;
}
