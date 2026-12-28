/* What NTDLL answers for the C runtime functions it exports (#2489), next
 * to msvcrt.dll and ucrtbase.dll, and what of ucrtbase.dll, msvcp60.dll
 * and msvcirt.dll is another runtime's function.
 *
 *   ntcrt2489 calls P [N]   every case of `run`, from the Nth on; one that
 *                           ends the process left its number in next.txt
 *   ntcrt2489 classes P     the character classes and cases
 *   ntcrt2489 x87 P         _CI*, _ftol*, _libm_sse2_*_precise (32-bit)
 *   ntcrt2489 other P       addresses, setjmp, the exception class
 *
 * P: n ntdll.dll, m msvcrt.dll, u ucrtbase.dll, p msvcp60.dll,
 * i msvcirt.dll. A case prints
 *   BITS P CALL => ret=R [errno=E] [invalid=N] [error=E] [buf=HEX] ...
 * as crt2256.c does: a field that kept what it had before the call is
 * left out, a buffer's is cut before its fill of 'x'. `errno` is the
 * DLL's own, `error` the thread's last error (77 before the call).
 *
 * Build: cl /nologo /W3 /MT ntcrt2489.c    (x64 and x86)
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <float.h>
#include <locale.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#pragma warning(disable : 4113 4047 4024 4133 4020 4029 4305 4244 4793 4723)

typedef intptr_t (__cdecl *FP)();
typedef __int64 (__cdecl *FQ)();
typedef double (__cdecl *FD)();

#define Z(n) ((size_t)(n))
#define Q(n) ((__int64)(n))
#define BITS ((int)sizeof(void *) * 8)

static HMODULE dll, msvcrt;
static char who;

static void *get(const char *name)
{
    return (void *)GetProcAddress(dll, name);
}

static char buf[64], str[64], up[64], ja[64];
static wchar_t wbuf[64], wstr[32], wup[32];
static int ipv, *ip = &ipv;
static size_t zpv, *zp = &zpv;
static int arr[8], un[8];
static int k5v = 5, *k5 = &k5v, k4v = 4, *k4 = &k4v;
static unsigned npv, *np = &npv;
static double dv, *dp = &dv;
static intptr_t va_v[4] = { 42, 7, 0, 0 };
static void *va_n = va_v;
static int compared;
static int order[64];

static int __cdecl cb(const void *a, const void *b)
{
    if (compared < 32) {
        order[2 * compared] = *(int *)a;
        order[2 * compared + 1] = *(int *)b;
    }
    compared++;
    return memcmp(a, b, 4);
}

static int __cdecl cbs(void *context, const void *a, const void *b)
{
    if (context)
        *(int *)context = 1;
    return cb(a, b);
}

static int invalid;

static void __cdecl on_invalid(const wchar_t *e, const wchar_t *f, const wchar_t *file, unsigned line, uintptr_t r)
{
    invalid++;
}

static void prepare(void)
{
    static const int sorted[8] = { 1, 3, 5, 7, 9, 0x78787878, 0x78787878, 0x78787878 };
    static const int unsorted[8] = { 9, 1, 7, 3, 5, 0x78787878, 0x78787878, 0x78787878 };
    int i;
    memset(buf, 'x', 64);
    memset(str, 'x', 64);
    memcpy(str, "abc", 4);
    memset(up, 'x', 64);
    memcpy(up, "AbC1", 5);
    memset(ja, 'x', 64);
    for (i = 0; i < 64; i++)
        wbuf[i] = L'x';
    for (i = 0; i < 32; i++)
        wstr[i] = wup[i] = L'x';
    memcpy(wstr, L"abc", 8);
    memcpy(wup, L"AbC1", 10);
    ipv = 119;
    zpv = 0;
    npv = 5;
    dv = 0.5;
    memcpy(arr, sorted, sizeof arr);
    memcpy(un, unsorted, sizeof un);
    invalid = compared = 0;
}

/* (ANSI_STRING and UNICODE_STRING.) */
static struct { unsigned short length, room; const void *text; } counted = { 3, 4, "xyz" }, wcounted = { 4, 6, L"uvw" };

static char *high(int c)
{
    up[1] = (char)c;
    return up;
}

static wchar_t *whigh(int c)
{
    wup[1] = (wchar_t)c;
    return wup;
}

static const char *label;
static char kind;
static int absent;
static intptr_t rp;
static __int64 rq;
static double rd;
static const char *locale;

/* k: i an int, q a 64-bit integer, d a double, p a pointer, z a size_t,
 * v nothing. */
#define CASE(k, where, called, text, ...) \
    case __COUNTER__ - FIRST: \
        label = text; \
        kind = k; \
        locale = where; \
        if (dry) break; \
        fn = get(called); \
        if (!fn) { absent = 1; break; } \
        if (k == 'd') rd = ((FD)fn)(__VA_ARGS__); \
        else if (k == 'q') rq = ((FQ)fn)(__VA_ARGS__); \
        else rp = ((FP)fn)(__VA_ARGS__); \
        break;
#define T(k, name, ...) CASE(k, NULL, #name, #name "(" #__VA_ARGS__ ")", __VA_ARGS__)
/* The same with msvcrt.dll's locale set. */
#define E(k, name, ...) CASE(k, ".1252", #name, "1252:" #name "(" #__VA_ARGS__ ")", __VA_ARGS__)
#define J(k, name, ...) CASE(k, ".932", #name, "932:" #name "(" #__VA_ARGS__ ")", __VA_ARGS__)

enum { FIRST = __COUNTER__ + 1 };

static void run(int n, int dry)
{
    void *fn;
    label = NULL;
    switch (n) {
    /* ── Integers ── */
    T('i', labs, -5)
    T('i', labs, 7)
    T('i', labs, 0x80000000)
    T('p', _ltoa, -255, buf, 10)
    T('p', _ltoa, -255, buf, 16)
    T('p', _ltoa, 0, buf, 2)
    T('p', _ltoa, 5, buf, 37)
    T('p', _ultoa, -1, buf, 10)
    T('p', _ultoa, 35, buf, 36)
    T('p', _ltow, -255, wbuf, 10)
    T('p', _ltow, -1, wbuf, 2)
    T('p', _ultow, -1, wbuf, 10)
    T('p', _i64tow, Q(-1234567890123), wbuf, 10)
    T('p', _i64tow, Q(-1), wbuf, 16)
    T('p', _ui64tow, Q(-1), wbuf, 10)
    T('i', _i64toa_s, Q(-1234567890123), buf, Z(32), 10)
    T('i', _i64toa_s, Q(-1), buf, Z(32), 16)
    T('i', _i64toa_s, Q(-5), buf, Z(2), 10)
    T('i', _i64toa_s, Q(12345), buf, Z(3), 10)
    T('i', _i64toa_s, Q(5), buf, Z(8), 1)
    T('i', _i64toa_s, Q(5), buf, Z(8), 37)
    T('i', _i64toa_s, Q(5), buf, Z(0), 10)
    T('i', _i64toa_s, Q(5), NULL, Z(8), 10)
    T('i', _ui64toa_s, Q(-1), buf, Z(32), 10)
    T('i', _ui64toa_s, Q(-1), buf, Z(20), 10)
    T('i', _ui64toa_s, Q(5), NULL, Z(8), 10)
    T('i', _ultoa_s, -1, buf, Z(32), 10)
    T('i', _ultoa_s, -1, buf, Z(10), 10)
    T('i', _ultoa_s, 5, buf, Z(8), 1)
    T('i', _ultoa_s, 5, NULL, Z(8), 10)
    T('i', _ltoa_s, -5, buf, Z(2), 10)
    T('i', _itow_s, -5, wbuf, Z(2), 10)
    T('q', _wtoi64, L" -5000000000x")
    T('q', _wtoi64, L"99999999999999999999")
    T('q', _wtoi64, L"-99999999999999999999")
    T('q', _wtoi64, L"")
    T('q', _wtoi64, L"+7")
    T('q', _wtoi64, L"\t\n 12")
    T('q', _wtoi64, L"0x10")
    T('q', _wtoi64, NULL)
    /* ── Strings ── */
    T('p', _memccpy, buf, "abcd", 99, Z(4))
    T('p', _memccpy, buf, "abcd", 122, Z(3))
    T('p', _memccpy, buf, "abcd", 97, Z(0))
    T('i', memmove_s, buf, Z(8), "abcd", Z(4))
    T('i', memmove_s, buf, Z(4), "abcd", Z(0))
    T('i', memmove_s, NULL, Z(0), NULL, Z(0))
    T('i', memmove_s, buf, Z(4), NULL, Z(0))
    T('i', memmove_s, buf, Z(2), "abcd", Z(4))
    T('i', memmove_s, buf, Z(4), NULL, Z(2))
    T('i', memmove_s, NULL, Z(4), "ab", Z(2))
    T('i', _strlwr_s, up, Z(8))
    T('i', _strlwr_s, up, Z(5))
    T('i', _strlwr_s, up, Z(4))
    T('i', _strlwr_s, up, Z(0))
    T('i', _strlwr_s, NULL, Z(0))
    T('i', _strlwr_s, NULL, Z(4))
    T('i', _strupr_s, up, Z(8))
    T('i', _strupr_s, up, Z(4))
    T('i', _strupr_s, up, Z(0))
    T('i', _strupr_s, NULL, Z(4))
    T('i', _wcslwr_s, wup, Z(8))
    T('i', _wcslwr_s, wup, Z(4))
    T('i', _wcslwr_s, wup, Z(0))
    T('i', _wcslwr_s, NULL, Z(4))
    T('i', _strset_s, up, Z(8), 122)
    T('i', _strset_s, up, Z(5), 122)
    T('i', _strset_s, up, Z(4), 122)
    T('i', _strset_s, up, Z(0), 122)
    T('i', _strset_s, NULL, Z(0), 122)
    T('i', _strset_s, NULL, Z(4), 122)
    T('i', _strnset_s, up, Z(8), 122, Z(2))
    T('i', _strnset_s, up, Z(8), 122, Z(9))
    T('i', _strnset_s, up, Z(4), 122, Z(9))
    T('i', _strnset_s, up, Z(4), 122, Z(2))
    T('i', _strnset_s, up, Z(0), 122, Z(2))
    T('i', _strnset_s, NULL, Z(0), 122, Z(0))
    T('i', _strnset_s, NULL, Z(4), 122, Z(1))
    T('i', _wcsset_s, wup, Z(8), 122)
    T('i', _wcsset_s, wup, Z(4), 122)
    T('i', _wcsset_s, NULL, Z(4), 122)
    T('i', _wcsset_s, wup, Z(0), 122)
    T('i', _wcsnset_s, wup, Z(8), 122, Z(2))
    T('i', _wcsnset_s, wup, Z(8), 122, Z(9))
    T('i', _wcsnset_s, wup, Z(4), 122, Z(2))
    T('i', _wcsnset_s, NULL, Z(0), 122, Z(0))
    T('i', _wcsnset_s, NULL, Z(4), 122, Z(1))
    T('v', _splitpath, "c:\\dir\\sub\\file.tar.gz", buf, up, str, ja)
    T('v', _splitpath, "file", buf, up, str, ja)
    T('v', _splitpath, "d:x/y.z\\", buf, up, str, ja)
    T('v', _splitpath, ".git", buf, up, str, ja)
    T('v', _splitpath, "", buf, up, str, ja)
    T('v', _splitpath, "c:\\dir\\file.ext", NULL, NULL, str, NULL)
    T('v', _splitpath, "\\\\srv\\share\\a.b", buf, up, str, ja)
    T('v', _splitpath, NULL, buf, up, str, ja)
    T('i', _wmakepath_s, wbuf, Z(30), L"c", L"dir", L"name", L"ext")
    T('i', _wmakepath_s, wbuf, Z(30), NULL, NULL, NULL, NULL)
    T('i', _wmakepath_s, wbuf, Z(15), L"c", L"dir", L"name", L"ext")
    T('i', _wmakepath_s, wbuf, Z(14), L"c", L"dir", L"name", L"ext")
    T('i', _wmakepath_s, wbuf, Z(30), L"c:", L"dir\\", L"name", L".ext")
    T('i', _wmakepath_s, wbuf, Z(30), L"", L"", L"name", L"")
    T('i', _wmakepath_s, wbuf, Z(30), L"c", L"dir/", L"name", L".")
    T('i', _wmakepath_s, NULL, Z(8), L"c", NULL, NULL, NULL)
    T('i', _wmakepath_s, wbuf, Z(0), L"c", NULL, NULL, NULL)
    /* ── Search and sort ── */
    T('p', bsearch_s, k5, arr, Z(5), Z(4), cbs, ip)
    T('p', bsearch_s, k4, arr, Z(5), Z(4), cbs, ip)
    T('p', bsearch_s, k5, arr, Z(5), Z(4), cbs, NULL)
    T('p', bsearch_s, k5, arr, Z(0), Z(4), cbs, NULL)
    T('p', bsearch_s, k5, NULL, Z(0), Z(4), cbs, NULL)
    T('p', bsearch_s, k5, NULL, Z(5), Z(4), cbs, NULL)
    T('p', bsearch_s, NULL, arr, Z(0), Z(4), cbs, NULL)
    T('p', bsearch_s, k5, arr, Z(5), Z(0), cbs, NULL)
    T('p', bsearch_s, k5, arr, Z(5), Z(4), NULL, NULL)
    T('v', qsort_s, un, Z(5), Z(4), cbs, ip)
    T('v', qsort_s, un, Z(5), Z(4), cbs, NULL)
    T('v', qsort_s, un, Z(1), Z(4), cbs, ip)
    T('v', qsort_s, un, Z(0), Z(4), cbs, ip)
    T('v', qsort_s, NULL, Z(0), Z(4), cbs, NULL)
    T('v', qsort_s, NULL, Z(5), Z(4), cbs, NULL)
    T('v', qsort_s, un, Z(5), Z(0), cbs, NULL)
    T('v', qsort_s, un, Z(5), Z(4), NULL, NULL)
    T('v', qsort_s, un, Z(0), Z(4), NULL, NULL)
    T('p', _lfind, k5, arr, np, 4, cb)
    T('p', _lfind, k4, arr, np, 4, cb)
    T('p', _lfind, k5, arr, np, 0, cb)
    T('p', _lfind, k5, NULL, np, 4, cb)
    T('p', _lfind, k5, arr, np, 4, NULL)
    T('p', _lfind, k5, arr, NULL, 4, cb)
    /* ── printf and scanf with sizes ── */
    T('i', sprintf_s, buf, Z(8), "%d-%s", 42, "ab")
    T('i', sprintf_s, buf, Z(6), "%d-%s", 42, "ab")
    T('i', sprintf_s, buf, Z(5), "%d-%s", 42, "ab")
    T('i', sprintf_s, buf, Z(3), "%d-%s", 42, "ab")
    T('i', sprintf_s, NULL, Z(3), "a")
    T('i', sprintf_s, buf, Z(0), "a")
    T('i', sprintf_s, buf, Z(8), NULL)
    T('i', sprintf_s, buf, Z(40), "%I64d|%5x|%-4u|%c", Q(-5000000000), 255, 7, 65)
    T('i', sprintf_s, buf, Z(40), "%lld|%hd|%#o|%+d", Q(5000000000), 70000, 8, 3)
    T('i', sprintf_s, buf, Z(40), "%ls|%S|%.2s", L"ab", L"cd", "efg")
    T('i', sprintf_s, buf, Z(40), "%s|%d", NULL, 5)
    T('i', sprintf_s, buf, Z(60), "%f|%.3e|%g", 1.5, 1234.5678, 0.0001)
    T('i', sprintf_s, buf, Z(40), "%.0f|%.1f", 2.5, 0.25)
    T('i', sprintf_s, buf, Z(40), "%5%|%y|%d", 5)
    T('i', sprintf_s, buf, Z(40), "%*d|%.*s", 5, 42, 2, "abcd")
    T('i', sprintf_s, buf, Z(40), "%p", 0x1234)
    T('i', vsprintf_s, buf, Z(8), "%d", va_n)
    T('i', vsprintf_s, buf, Z(2), "%d", va_n)
    T('i', vsprintf_s, NULL, Z(2), "%d", va_n)
    T('i', swprintf_s, wbuf, Z(8), L"%d-%s", 42, L"ab")
    T('i', swprintf_s, wbuf, Z(6), L"%d-%s", 42, L"ab")
    T('i', swprintf_s, wbuf, Z(3), L"%d-%s", 42, L"ab")
    T('i', swprintf_s, wbuf, Z(40), L"%hs|%S|%c|%g", "ab", "cd", 65, 0.5)
    T('i', swprintf_s, NULL, Z(3), L"a")
    T('i', swprintf_s, wbuf, Z(3), NULL)
    T('i', vswprintf_s, wbuf, Z(8), L"%d", va_n)
    T('i', vswprintf_s, wbuf, Z(2), L"%d", va_n)
    T('i', _snprintf_s, buf, Z(8), Z(3), "%s", "abcdef")
    T('i', _snprintf_s, buf, Z(3), Z(9), "%s", "abcdef")
    T('i', _snprintf_s, buf, Z(3), Z(-1), "%s", "abcdef")
    T('i', _snprintf_s, buf, Z(8), Z(6), "%s", "abcdef")
    T('i', _snprintf_s, buf, Z(8), Z(7), "%s", "abcdef")
    T('i', _snprintf_s, buf, Z(8), Z(0), "%s", "abcdef")
    T('i', _snprintf_s, NULL, Z(0), Z(0), "%s", "a")
    T('i', _snprintf_s, NULL, Z(3), Z(1), "%s", "a")
    T('i', _snprintf_s, buf, Z(0), Z(1), "%s", "a")
    T('i', _snprintf_s, buf, Z(8), Z(4), NULL)
    T('i', _vsnprintf_s, buf, Z(8), Z(1), "%d", va_n)
    T('i', _vsnprintf_s, buf, Z(8), Z(5), "%d", va_n)
    T('i', _vsnprintf_s, buf, Z(2), Z(5), "%d", va_n)
    T('i', _snwprintf_s, wbuf, Z(8), Z(3), L"%s", L"abcdef")
    T('i', _snwprintf_s, wbuf, Z(3), Z(-1), L"%s", L"abcdef")
    T('i', _snwprintf_s, wbuf, Z(3), Z(9), L"%s", L"abcdef")
    T('i', _snwprintf_s, wbuf, Z(8), Z(6), L"%s", L"abcdef")
    T('i', _vsnwprintf_s, wbuf, Z(8), Z(5), L"%d", va_n)
    T('i', _vsnwprintf_s, wbuf, Z(8), Z(1), L"%d", va_n)
    T('i', _vsnwprintf_s, wbuf, Z(2), Z(5), L"%d", va_n)
    T('i', sscanf_s, "ab 12", "%s %d", buf, 8, ip)
    T('i', sscanf_s, "abcdef 12", "%s %d", buf, 4, ip)
    T('i', sscanf_s, "abc 12", "%s %d", buf, 4, ip)
    T('i', sscanf_s, "abc 12", "%s %d", buf, 3, ip)
    T('i', sscanf_s, "0x1F", "%x", ip)
    T('i', sscanf_s, "2.5", "%lf", dp)
    T('i', sscanf_s, "xy", "%c", buf, 1)
    T('i', sscanf_s, "ab-c", "%[a-z]-%d", buf, 8, ip)
    T('i', sscanf_s, "", "%d", ip)
    T('i', sscanf_s, "z", "%d", ip)
    T('i', sscanf_s, NULL, "%d", ip)
    T('i', sscanf_s, "1", NULL, ip)
    T('i', swscanf_s, L"ab 12", L"%s %d", wbuf, 8, ip)
    T('i', swscanf_s, L"abcdef 12", L"%s %d", wbuf, 4, ip)
    T('i', swscanf_s, L"7", L"%d", ip)
    T('i', swscanf_s, L"", L"%d", ip)
    T('i', _snscanf_s, "1234", Z(2), "%d", ip)
    T('i', _snscanf_s, "ab 12", Z(9), "%s %d", buf, 8, ip)
    T('i', _snscanf_s, "1234", Z(0), "%d", ip)
    T('i', _snwscanf_s, L"1234", Z(2), L"%d", ip)
    T('i', _snwscanf_s, L"ab 12", Z(9), L"%s %d", wbuf, 8, ip)
    /* (What was there before, for the same formats.) */
    T('i', _snprintf, buf, Z(3), "%s", "abcdef")
    T('i', _snprintf, buf, Z(3), "%s", "abc")
    T('i', _snwprintf, wbuf, Z(3), L"%s", L"abcdef")
    T('i', _snprintf, NULL, Z(0), "%s", "abc")
    T('i', sprintf, buf, "%f|%g", 1.5, 0.0001)
    T('i', _vscprintf, "%d-", va_n)
    T('i', _vscwprintf, L"%d-", va_n)
    T('i', _vscprintf, NULL, va_n)
    T('i', _vswprintf, wbuf, L"%d-", va_n)
    T('i', sscanf, "ab 12", "%s %d", buf, ip)
    T('i', sprintf, buf, "%5%|%y|%d", 5)
    T('i', sprintf, buf, "%-5.2f|%Lg|%E|%a|%d", 0.5, 0.5, 0.5, 0.5, 7)
    T('i', sprintf, buf, NULL)
    T('i', sprintf, buf, "ab%n", ip)
    T('i', sprintf, buf, "ab%")
    T('i', sprintf_s, buf, Z(20), "ab%n", ip)
    T('i', sprintf_s, buf, Z(20), "ab%")
    T('i', sprintf_s, buf, Z(20), "ab%%")
    T('i', sprintf_s, buf, Z(20), "ab%d%y", 5)
    T('i', sprintf_s, buf, Z(20), "%zu|%td", Z(5), Z(6))
    T('i', sprintf_s, buf, Z(20), "%jd", Q(5))
    T('i', sprintf_s, buf, Z(20), "%hhd", 300)
    T('i', sprintf_s, buf, Z(20), "%I32d|%Id", 5, Z(6))
    T('i', sprintf_s, buf, Z(20), "%C|%hc|%lc", 0x41, 0x42, 0x43)
    T('i', sprintf_s, buf, Z(20), "%ws|%hs", L"ab", "cd")
    T('i', sprintf_s, buf, Z(20), "%S", L"\xe9\x20ac")
    T('i', sprintf_s, buf, Z(20), "%S", L"\x3042")
    T('i', sprintf_s, buf, Z(20), "%C", 0x20ac)
    T('i', sprintf_s, buf, Z(20), "%Z|%d", &counted, 5)
    T('i', sprintf_s, buf, Z(20), "%wZ|%d", &wcounted, 5)
    T('i', sprintf, buf, "%Z|%wZ", &counted, &wcounted)
    T('i', sprintf, buf, "%S", L"\xe9\x20ac")
    T('i', swprintf, wbuf, L"%hs", "\xe9\x80")
    T('i', swprintf, wbuf, L"%Z|%wZ", &counted, &wcounted)
    T('i', swprintf, wbuf, L"%f", 1.5)
    T('i', swprintf_s, wbuf, Z(20), L"%hs", "\xe9\x80")
    T('i', swprintf_s, wbuf, Z(20), L"%s|%ls|%d", NULL, L"ab", 3)
    T('i', _snprintf, buf, Z(3), NULL)
    T('i', _snprintf, NULL, Z(3), "ab")
    T('i', _snprintf, buf, Z(0), "ab")
    T('i', _snwprintf, wbuf, Z(9), L"%d", 5)
    T('i', _vsnprintf, buf, Z(2), "%d", va_n)
    T('i', _vsnwprintf, wbuf, Z(1), L"%d", va_n)
    T('i', _snprintf_s, buf, Z(8), Z(-1), "%s", "abc")
    T('i', _snprintf_s, buf, Z(8), Z(9), "%s", "abc")
    T('i', _snprintf_s, buf, Z(8), Z(3), "a%y")
    T('i', _snprintf_s, buf, Z(8), Z(-1), "abc%y")
    T('i', _snprintf_s, buf, Z(8), Z(0), "")
    T('i', _snwprintf_s, wbuf, Z(8), Z(-1), L"%s", L"abc")
    T('i', sscanf, "2.5 7", "%f %d", dp, ip)
    T('i', sscanf, "", "%f", dp)
    T('i', sscanf, "7 2.5", "%d %lf", ip, dp)
    T('i', sscanf, "ab7", "ab%d%n", ip, np)
    T('i', sscanf_s, "5 6", "%*d %d", ip)
    T('i', swscanf_s, L"7 2.5", L"%d %g", ip, dp)
    T('i', swscanf_s, L"ab", L"%hs", buf, 8)
    T('i', _snwscanf_s, L"1234", Z(0), L"%d", ip)
    T('i', sscanf_s, "\xe9", "%ls", wbuf, 8)
    /* ── What was there: errno, refusals, bytes above 7F ── */
    T('i', atoi, "99999999999")
    T('i', atoi, NULL)
    T('i', atol, "-99999999999")
    T('q', _atoi64, "99999999999999999999")
    T('q', _atoi64, NULL)
    T('i', _wtoi, L"99999999999")
    T('i', _wtoi, NULL)
    T('i', _wtol, L"99999999999")
    T('i', strtol, "99999999999", NULL, 10)
    T('i', strtol, "12", NULL, 1)
    T('i', strtol, NULL, NULL, 10)
    T('i', strtoul, "99999999999", NULL, 10)
    T('i', wcstol, L"99999999999", NULL, 10)
    T('i', wcstoul, L"99999999999", NULL, 10)
    T('q', _wcstoi64, L"99999999999999999999", NULL, 10)
    T('q', _wcstoui64, L"99999999999999999999", NULL, 10)
    T('i', strcpy_s, buf, Z(2), "abc")
    T('i', strcpy_s, NULL, Z(2), "abc")
    T('i', strcat_s, str, Z(4), "d")
    T('i', strncpy_s, buf, Z(3), "abcd", Z(-1))
    T('i', wcscpy_s, wbuf, Z(2), L"abc")
    T('i', memcpy_s, buf, Z(2), "abcd", Z(4))
    T('i', _makepath_s, buf, Z(2), NULL, NULL, "abcdef", NULL)
    T('i', _splitpath_s, "c:\\dir\\file.ext", NULL, Z(0), NULL, Z(0), buf, Z(2), NULL, Z(0))
    T('p', strtok_s, NULL, ",", NULL)
    T('p', bsearch, k5, arr, Z(5), Z(0), cb)
    T('v', qsort, un, Z(5), Z(4), NULL)
    T('z', mbstowcs, wbuf, "a\xe9\x80", Z(9))
    T('z', mbstowcs, NULL, "a\xe9\x80", Z(0))
    T('z', wcstombs, buf, L"a\xe9\x20ac", Z(9))
    T('z', wcstombs, buf, L"a\x3042", Z(9))
    T('z', wcstombs, NULL, L"a\xe9", Z(0))
    T('p', _strlwr, "\xc9" "A")
    T('i', _strlwr_s, high(0xc9), Z(8))
    T('i', _strupr_s, high(0xe9), Z(8))
    T('p', _strupr, high(0xe9))
    T('p', _strlwr, high(0xc9))
    T('p', _wcslwr, whigh(0xc9))
    T('i', _wcslwr_s, whigh(0xc9), Z(8))
    T('p', _wcsupr, whigh(0xe9))
    T('i', _wcsupr_s, whigh(0xe9), Z(8))
    T('i', _wcsnicmp, L"\xc9", L"\xe9", Z(1))
    T('i', _memicmp, "\xc9", "\xe9", Z(1))
    T('i', _stricmp, "ABC", "abd")
    T('i', _strnicmp, "ABC", "abd", Z(3))
    T('i', _wcsicmp, L"ABC", L"abd")
    T('i', _memicmp, "ABC", "abd", Z(3))
    T('i', strcmp, "a", "c")
    T('i', wcscmp, L"a", L"c")
    T('i', strncmp, "a", "c", Z(1))
    T('i', wcsncmp, L"a", L"c", Z(1))
    T('i', iswctype, 0x3042, 0x103)
    /* ── Maths ── */
    T('d', atan, 0.5)
    T('d', atan, -1e300)
    T('d', atan2, 1.0, -2.0)
    T('d', atan2, 0.0, 0.0)
    T('d', atan2, -0.0, -1.0)
    T('d', ceil, 1.25)
    T('d', ceil, -0.5)
    T('d', ceil, 1e300)
    T('d', floor, 1.75)
    T('d', floor, -0.5)
    T('d', fabs, -2.5)
    T('d', fabs, -0.0)
    T('d', cos, 1.0)
    T('d', cos, 100.0)
    T('d', cos, 1e22)
    T('d', sin, 1.0)
    T('d', sin, 100.0)
    T('d', sin, -0.0)
    T('d', tan, 1.0)
    T('d', tan, 100.0)
    T('d', log, 10.0)
    T('d', log, 0.5)
    T('d', log, 0.0)
    T('d', log, -1.0)
    T('d', pow, 2.0, 10.0)
    T('d', pow, 2.5, 0.5)
    T('d', pow, -8.0, 3.0)
    T('d', pow, -8.0, 0.5)
    T('d', pow, 0.0, -1.0)
    T('d', pow, 10.0, 400.0)
    T('d', pow, 10.0, -400.0)
    T('d', pow, 5.0, 0.0)
    T('d', sqrt, 2.0)
    T('d', sqrt, -1.0)
    T('d', sqrt, 0.0)
    /* ── Characters and states, with a locale of msvcrt.dll's ── */
    T('i', btowc, 65)
    T('i', btowc, 233)
    T('i', btowc, -1)
    E('i', btowc, 233)
    E('i', btowc, 128)
    J('i', btowc, 130)
    T('i', wctob, 65)
    T('i', wctob, 233)
    T('i', wctob, 0x20ac)
    E('i', wctob, 0x20ac)
    J('i', wctob, 0x3042)
    T('z', mbrlen, "ab", Z(2), zp)
    T('z', mbrlen, "", Z(1), zp)
    T('z', mbrlen, NULL, Z(0), zp)
    J('z', mbrlen, "\x82\xa0", Z(2), zp)
    J('z', mbrlen, "\x82\xa0", Z(1), zp)
    T('z', mbrtowc, wbuf, "ab", Z(2), zp)
    T('z', mbrtowc, wbuf, "ab", Z(0), zp)
    T('z', mbrtowc, wbuf, "\xe9", Z(1), zp)
    E('z', mbrtowc, wbuf, "\x80", Z(1), zp)
    J('z', mbrtowc, wbuf, "\x82\xa0", Z(2), zp)
    J('z', mbrtowc, wbuf, "\x82\xa0", Z(1), zp)
    J('z', mbrtowc, wbuf, "\x82", Z(2), zp)
    T('z', wcrtomb, buf, 65, zp)
    T('z', wcrtomb, buf, 233, zp)
    T('z', wcrtomb, buf, 0x20ac, zp)
    E('z', wcrtomb, buf, 0x20ac, zp)
    J('z', wcrtomb, buf, 0x3042, zp)
    T('z', wcrtomb, NULL, 65, zp)
    T('i', towctrans, 65, 1)
    T('i', towctrans, 65, 2)
    T('i', towctrans, 98, 1)
    T('i', towctrans, 98, 2)
    T('i', towctrans, 98, 0)
    T('i', towctrans, 98, 3)
    T('i', towctrans, 0xe9, 1)
    E('i', towctrans, 0xe9, 1)
    E('i', towctrans, 0xc9, 2)
    T('i', wctrans, "")
    T('i', wctype, "")
    T('i', wctrans, "tolower")
    T('i', wctrans, "toupper")
    T('i', wctrans, "other")
    T('i', wctype, "alnum")
    T('i', wctype, "alpha")
    T('i', wctype, "cntrl")
    T('i', wctype, "digit")
    T('i', wctype, "graph")
    T('i', wctype, "lower")
    T('i', wctype, "print")
    T('i', wctype, "punct")
    T('i', wctype, "space")
    T('i', wctype, "upper")
    T('i', wctype, "xdigit")
    T('i', wctype, "blank")
    T('i', wctype, "other")
    }
}

static int fault_filter(unsigned code, unsigned *out)
{
    *out = code;
    return EXCEPTION_EXECUTE_HANDLER;
}

static unsigned guarded(int n)
{
    unsigned fault = 0;
    __try {
        run(n, 0);
    } __except (fault_filter(GetExceptionCode(), &fault)) {
    }
    return fault;
}

static void pointer(char *out, intptr_t p)
{
#define IN(name) \
    if (p >= (intptr_t)name && p < (intptr_t)name + (intptr_t)sizeof name) { \
        sprintf(out, #name "+%d", (int)(p - (intptr_t)name)); \
        return; \
    }
    IN(buf) IN(str) IN(up) IN(ja) IN(wbuf) IN(wstr) IN(wup) IN(arr)
    strcpy(out, p ? "ptr" : "NULL");
}

/* ` NAME=HEX` when the buffer is not what `prepare` left. */
static void field(const char *name, const void *now, const void *before, int size, int wide)
{
    const unsigned char *b = now;
    int i, end = size;
    if (!memcmp(now, before, size))
        return;
    if (wide) {
        const wchar_t *w = now;
        for (end = size / 2; end > 0 && w[end - 1] == L'x'; end--)
            ;
        printf(" %s=", name);
        for (i = 0; i < end; i++)
            printf(i ? ",%04x" : "%04x", w[i]);
        return;
    }
    while (end > 0 && b[end - 1] == 'x')
        end--;
    printf(" %s=", name);
    for (i = 0; i < end; i++)
        printf("%02x", b[i]);
}

static void calls(int start)
{
    static char buf0[64], str0[64], up0[64], ja0[64];
    static wchar_t wbuf0[64], wstr0[32], wup0[32];
    FP errno_ = (FP)get("_errno"), set = (FP)get("_set_invalid_parameter_handler");
    FP own_errno = (FP)GetProcAddress(msvcrt, "_errno"), setlocale_ = (FP)GetProcAddress(msvcrt, "setlocale");
    int n, i, none = 0;
    if (set && who == 'u')
        set(on_invalid);
    if (who == 'n' && errno_)
        printf("%d n errno is msvcrt's: %d\n", BITS, errno_() == own_errno());
    for (n = start; n < 2000; n++) {
        unsigned fault, e, other, error;
        int un0[8];
        FILE *next = fopen("next.txt", "w");
        if (next) {
            fprintf(next, "%d", n);
            fclose(next);
        }
        absent = 0;
        run(n, 1);
        if (!label)
            break;
        prepare();
        memcpy(buf0, buf, sizeof buf);
        memcpy(str0, str, sizeof str);
        memcpy(up0, up, sizeof up);
        memcpy(ja0, ja, sizeof ja);
        memcpy(wbuf0, wbuf, sizeof wbuf);
        memcpy(wstr0, wstr, sizeof wstr);
        memcpy(wup0, wup, sizeof wup);
        memcpy(un0, un, sizeof un);
        setlocale_(LC_ALL, locale ? locale : "C");
        *(errno_ ? (int *)errno_() : &none) = 0;
        *(int *)own_errno() = 0;
        SetLastError(77);
        fault = guarded(n);
        error = GetLastError();
        e = *(errno_ ? (int *)errno_() : &none);
        other = *(int *)own_errno();
        if (absent)
            continue;
        printf("%d %c %s => ", BITS, who, label);
        if (fault) {
            printf("fault=%x\n", fault);
            continue;
        }
        switch (kind) {
        case 'i': printf("ret=%d", (int)rp); break;
        case 'q': printf("ret=%lld", rq); break;
        case 'd': printf("ret=%.17g", rd); break;
        case 'p': {
            char text[40];
            pointer(text, rp);
            printf("ret=%s", text);
            break;
        }
        case 'z': printf("ret=%Id", rp); break;
        default: printf("ret=void"); break;
        }
        if (e)
            printf(" errno=%d", e);
        if (other && who != 'm')
            printf(" msvcrt=%d", other);
        if (invalid)
            printf(" invalid=%d", invalid);
        if (error != 77)
            printf(" error=%u", error);
        field("buf", buf, buf0, sizeof buf, 0);
        field("str", str, str0, sizeof str, 0);
        field("up", up, up0, sizeof up, 0);
        field("ja", ja, ja0, sizeof ja, 0);
        field("wbuf", wbuf, wbuf0, sizeof wbuf, 1);
        field("wstr", wstr, wstr0, sizeof wstr, 1);
        field("wup", wup, wup0, sizeof wup, 1);
        if (ipv != 119)
            printf(" ip=%d", ipv);
        if (zpv)
            printf(" zp=%Iu", zpv);
        if (npv != 5)
            printf(" np=%u", npv);
        if (dv != 0.5)
            printf(" dp=%.17g", dv);
        if (memcmp(un, un0, sizeof un)) {
            printf(" un=");
            for (i = 0; i < 5; i++)
                printf(i ? ",%d" : "%d", un[i]);
        }
        if (compared) {
            printf(" compared=");
            for (i = 0; i < compared && i < 32; i++)
                printf("%s%d:%d", i ? "," : "", order[2 * i], order[2 * i + 1]);
        }
        printf("\n");
    }
}

/* ── The classes ── */

static unsigned hash, members;

static void begin(void)
{
    hash = 2166136261u, members = 0;
}

static void add(unsigned c, unsigned v)
{
    if (!v)
        return;
    members++;
    hash = (hash ^ c) * 16777619u;
    hash = (hash ^ v) * 16777619u;
}

static void classes(void)
{
    static const char *narrow[] = { "isalnum", "isalpha", "iscntrl", "isdigit", "isgraph", "islower", "isprint", "ispunct",
        "isspace", "isupper", "isxdigit", "__isascii", "__iscsym", "__iscsymf", "__toascii", "tolower", "toupper" };
    static const char *wide[] = { "iswalnum", "iswalpha", "iswascii", "iswdigit", "iswgraph", "iswlower", "iswprint",
        "iswspace", "iswxdigit", "towlower", "towupper" };
    static const char *locales[] = { "C", ".1252" };
    FP fn, setlocale_ = (FP)GetProcAddress(msvcrt, "setlocale");
    int i, j;
    unsigned c, from;
    for (j = 0; j < 2; j++) {
        setlocale_(LC_ALL, locales[j]);
        for (i = 0; i < sizeof narrow / sizeof *narrow; i++) {
            if (!(fn = (FP)get(narrow[i])))
                continue;
            begin();
            for (c = 0; c < 256; c++)
                add(c, (int)fn(c));
            printf("%d %c class %s %s count=%u hash=%08x A=%x above=%x\n", BITS, who, narrow[i], locales[j], members, hash,
                   (int)fn('A'), who == 'n' ? (int)fn(0x141) : 0);
        }
        for (i = 0; i < sizeof wide / sizeof *wide; i++) {
            if (!(fn = (FP)get(wide[i])))
                continue;
            begin();
            for (c = 0; c < 65536; c++)
                add(c, (int)fn(c) & 0xffff);
            printf("%d %c class %s %s count=%u hash=%08x A=%x\n", BITS, who, wide[i], locales[j], members, hash, (int)fn('A'));
            if (j)
                continue;
            /* The runs of characters it answers for (the first 60). */
            printf("%d %c runs %s", BITS, who, wide[i]);
            if (strncmp(wide[i], "tow", 3)) {
                int runs = 0;
                for (c = 0; c < 65536 && runs < 60; c++) {
                    if (!fn(c))
                        continue;
                    for (from = c; c + 1 < 65536 && fn(c + 1); c++)
                        ;
                    printf(from == c ? " %x" : " %x-%x", from, c);
                    runs++;
                }
            } else {
                int changed = 0;
                for (c = 0; c < 65536; c++)
                    if (((int)fn(c) & 0xffff) != (int)c && ++changed <= 60)
                        printf(" %x>%x", c, (int)fn(c) & 0xffff);
                printf(" changed=%d", changed);
            }
            printf("\n");
        }
        /* What each bit of iswctype is. */
        if ((fn = (FP)get("iswctype"))) {
            unsigned bit;
            if (!j) {
                printf("%d %c table iswctype", BITS, who);
                for (c = 0; c < 256; c++)
                    printf(" %x", (int)fn(c, 0xffff));
                printf("\n");
            }
            for (bit = 1; bit < 0x10000; bit <<= 1) {
                begin();
                for (c = 0; c < 65536; c++)
                    add(c, fn(c, bit) != 0);
                printf("%d %c class iswctype-%x %s count=%u hash=%08x\n", BITS, who, bit, locales[j], members, hash);
            }
        }
        if (who == 'n') {
            FP lower = (FP)get("_strlwr"), upper = (FP)get("_wcsupr"), compare = (FP)get("_stricmp"), wcompare = (FP)get("_wcsicmp");
            char text[2] = { (char)0xC9, 0 };
            wchar_t wtext[2] = { 0xE9, 0 };
            lower(text);
            upper(wtext);
            printf("%d n %s _strlwr c9=%02x _wcsupr e9=%04x _stricmp=%d _wcsicmp=%d\n", BITS, locales[j], (unsigned char)text[0], wtext[0],
                   (int)compare("\xC9", "\xE9"), (int)wcompare(L"\xC9", L"\xE9"));
        }
    }
}

/* ── What a 32-bit compiler calls ── */

#ifdef _M_IX86
static void one(const char *name, double x, double y, int two)
{
    void *fn = get(name);
    double r = 0;
    unsigned before = 0x12345678, after = 0;
    unsigned short tags[14];
    if (!fn)
        return;
    __asm {
        fninit
        mov ecx, before
        fld x
        cmp two, 0
        je go
        fld y
    go:
        call fn
        mov after, ecx
        fstp r
        fnstenv tags
        fldenv tags
    }
    _fpreset();
    printf("%d %c x87 %s(%.17g", BITS, who, name, x);
    if (two)
        printf(",%.17g", y);
    printf(")=%.17g ecx=%s tags=%x\n", r, after == before ? "kept" : "changed", tags[4]);
}

static void to_integer(const char *name, double x, unsigned short control)
{
    void *fn = get(name);
    unsigned lo = 0, hi = 0, before = 0x12345678, after = 0;
    unsigned short tags[14], left = 0;
    if (!fn)
        return;
    __asm {
        fninit
        fldcw control
        fld x
        mov ecx, before
        mov edx, 0x55555555
        call fn
        mov lo, eax
        mov hi, edx
        mov after, ecx
        fnstcw left
        fnstenv tags
        fldenv tags
    }
    _fpreset();
    printf("%d %c x87 %s(%.17g)=%08x:%08x ecx=%s control=%s tags=%x\n", BITS, who, name, x, hi, lo,
           after == before ? "kept" : "changed", left == control ? "kept" : "changed", tags[4]);
}

static void sse2(const char *name, double x)
{
    void *fn = get(name);
    double r = 0;
    if (!fn)
        return;
    __asm {
        movsd xmm0, x
        call fn
        movsd r, xmm0
    }
    printf("%d %c x87 %s(%.17g)=%.17g\n", BITS, who, name, x, r);
}
#endif

static void x87(void)
{
#ifdef _M_IX86
    static const char *ones[] = { "_CIcos", "_CIlog", "_CIsin", "_CIsqrt" };
    static const char *to[] = { "_ftol", "_ftol2", "_ftol2_sse" };
    static const char *precise[] = { "_libm_sse2_cos_precise", "_libm_sse2_sin_precise", "_libm_sse2_sqrt_precise" };
    static const double values[] = { 1.5, -1.5, 2.999, 4294967296.5, -4294967297.5, 1e30, -0.25, 3000000000.0 };
    static const double some[] = { 0.5, 2.0, 100.0, -4.0 };
    int i, j;
    for (i = 0; i < 4; i++) {
        one(ones[i], 0.5, 0, 0);
        one(ones[i], -4.0, 0, 0);
    }
    one("_CIpow", 7.5, 2.0, 1);
    one("_CIpow", -1.0, 3.0, 1);
    one("_CIpow", -1.0, 0.5, 1);
    for (i = 0; i < 3; i++)
        for (j = 0; j < 8; j++)
            to_integer(to[i], values[j], 0x27f);
    for (i = 0; i < 3; i++)
        for (j = 0; j < 4; j++)
            sse2(precise[i], some[j]);
#endif
}

/* ── What is another DLL's function, setjmp, the exception class ── */

static void same(void)
{
    static const char *names[] = { "btowc", "mbrlen", "mbrtowc", "mbsrtowcs", "wcrtomb", "wcsrtombs", "wctob", "towctrans",
        "wctrans", "wctype", "__C_specific_handler", "setjmp", "_setjmp", "__intrinsic_setjmp", "__intrinsic_setjmpex", "_mbcasemap", "_wctype",
#ifdef _WIN64
        "??0exception@@QEAA@AEBQEBD@Z", "??0exception@@QEAA@AEBV0@@Z", "??0exception@@QEAA@XZ", "??1exception@@UEAA@XZ",
        "??4exception@@QEAAAEAV0@AEBV0@@Z", "?what@exception@@UEBAPEBDXZ",
#else
        "??0exception@@QAE@ABQBD@Z", "??0exception@@QAE@ABV0@@Z", "??0exception@@QAE@XZ", "??1exception@@UAE@XZ",
        "??4exception@@QAEAAV0@ABV0@@Z", "??_Eexception@@UAEPAXI@Z", "??_Gexception@@UAEPAXI@Z", "?what@exception@@UBEPBDXZ",
#endif
        "??_7exception@@6B@", "sin", "_errno" };
    static const char *others[] = { "ntdll.dll", "msvcrt.dll", "ucrtbase.dll" };
    int i, j;
    for (i = 0; i < sizeof names / sizeof *names; i++) {
        void *own = get(names[i]);
        HMODULE in = NULL;
        char path[MAX_PATH] = "";
        if (!own)
            continue;
        GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, own, &in);
        GetModuleFileNameA(in, path, sizeof path);
        printf("%d %c at %s in=%s same=", BITS, who, names[i], strrchr(path, '\\') ? strrchr(path, '\\') + 1 : path);
        for (j = 0; j < 3; j++)
            if (own == (void *)GetProcAddress(LoadLibraryA(others[j]), names[i]))
                printf("%s,", others[j]);
        printf("\n");
    }
}

#ifdef _WIN64
typedef struct {
    ULONG64 ControlPc, ImageBase;
    void *FunctionEntry;
    ULONG64 EstablisherFrame, TargetIp;
    void *ContextRecord, *LanguageHandler, *HandlerData, *HistoryTable;
    ULONG ScopeIndex, Fill0;
} DISPATCHER;

static int filters;

static LONG WINAPI go_on(EXCEPTION_POINTERS *p, void *frame)
{
    filters++;
    return EXCEPTION_CONTINUE_EXECUTION;
}

static LONG WINAPI search_on(EXCEPTION_POINTERS *p, void *frame)
{
    filters++;
    return EXCEPTION_CONTINUE_SEARCH;
}

static void WINAPI finally_(BOOLEAN abnormal, void *frame)
{
    filters += 100 + abnormal;
}

static void handler(void)
{
    typedef int (WINAPI *HANDLER_)(EXCEPTION_RECORD *, void *, CONTEXT *, DISPATCHER *);
    HANDLER_ fn = (HANDLER_)get("__C_specific_handler");
    static struct { ULONG count, from, to, handler, target; } table;
    static const char *names[] = { "none", "go on", "search on", "finally" };
    ULONG64 base = (ULONG64)GetModuleHandle(NULL);
    void *filter[] = { NULL, go_on, search_on, finally_ };
    CONTEXT context = { 0 };
    int i, unwinding;
    if (!fn)
        return;
    for (i = 0; i < 4; i++)
        for (unwinding = 0; unwinding < 2; unwinding++) {
            EXCEPTION_RECORD record = { 0xE0000001, unwinding ? 2 : 0 };
            DISPATCHER d = { 0 };
            d.ImageBase = base;
            d.ControlPc = base + 0x1010;
            d.HandlerData = &table;
            table.count = i != 0;
            table.from = 0x1000;
            table.to = 0x1020;
            table.handler = i ? (ULONG)((ULONG64)filter[i] - base) : 0;
            table.target = i == 3 ? 0 : 0x1030;
            filters = 0;
            if ((i == 1 || i == 2) && unwinding)
                continue;
            if (i == 3 && !unwinding)
                continue;
            printf("%d %c __C_specific_handler %s unwinding=%d: ", BITS, who, names[i], unwinding);
            printf("%d ran=%d index=%u\n", fn(&record, (void *)0x1000, &context, &d), filters, d.ScopeIndex);
        }
}
#endif

static __declspec(align(16)) unsigned __int64 jump[64];

static void jumps(void)
{
#ifdef _WIN64
    static const char *names[] = { "setjmp", "_setjmp", "_setjmpex", "__intrinsic_setjmp", "__intrinsic_setjmpex" };
    int i, j;
    for (i = 0; i < 5; i++) {
        FP fn = (FP)get(names[i]);
        int answer;
        if (!fn)
            continue;
        memset(jump, 0xCC, sizeof jump);
        answer = (int)fn(jump, (void *)0x1234);
        printf("%d %c jump %s=%d frame=%llx sp=%lld ip=%lld control=%llx last=%d\n", BITS, who, names[i], answer, jump[0],
               (long long)(jump[2] - (ULONG64)&i) / 0x10000, (long long)(jump[10] - (ULONG64)jumps) / 0x10000, jump[11],
               (int)(jump[32] == 0xCCCCCCCCCCCCCCCCull));
        for (j = 0; j < 33 && jump[j] != 0xCCCCCCCCCCCCCCCCull; j++)
            ;
        printf("%d %c jump %s written=%d\n", BITS, who, names[i], j);
    }
#endif
}

static void tables(void)
{
    unsigned char *cases = get("_mbcasemap");
    unsigned short *types = get("_wctype");
    FP cases_ = (FP)get("__p__mbcasemap"), types_ = (FP)get("__pwctype_func");
    int c;
    if (cases) {
        if (cases_)
            printf("%d %c _mbcasemap: the variable is what __p__ gives=%d, holds it=%d\n", BITS, who, (void *)cases_() == cases,
                   *(void **)cases == (void *)cases_());
        begin();
        for (c = 0; c < 256; c++)
            add(c, cases[c]);
        printf("%d %c _mbcasemap count=%u hash=%08x A=%x a=%x\n", BITS, who, members, hash, cases['A'], cases['a']);
    }
    if (types) {
        if (types_)
            printf("%d %c _wctype: func-variable=%d\n", BITS, who, (int)((unsigned short *)types_() - types));
        begin();
        for (c = 0; c < 257; c++)
            add(c, types[c]);
        printf("%d %c _wctype first=%x,%x A=%x count=%u hash=%08x\n", BITS, who, types[0], types['A'], types['A' + 1], members, hash);
    }
}

#ifdef _WIN64
#define THIS(fn) ((intptr_t (*)(void *, const void *))(fn))
#define CALLT(fn, self, arg) THIS(fn)(self, arg)
#define NAMED "??0exception@@QEAA@AEBQEBD@Z"
#define COPIED "??0exception@@QEAA@AEBV0@@Z"
#define EMPTY "??0exception@@QEAA@XZ"
#define GONE "??1exception@@UEAA@XZ"
#define ASSIGN "??4exception@@QEAAAEAV0@AEBV0@@Z"
#define WHAT "?what@exception@@UEBAPEBDXZ"
#else
/* (thiscall: `this` in ECX, the argument on the stack, taken off by the
 * function where it has one.) */
#define CALLT(fn, self, arg) ((intptr_t (__fastcall *)(void *, int, const void *))(fn))(self, 0, arg)
#define CALLT0(fn, self) ((intptr_t (__fastcall *)(void *, int))(fn))(self, 0)
#define NAMED "??0exception@@QAE@ABQBD@Z"
#define COPIED "??0exception@@QAE@ABV0@@Z"
#define EMPTY "??0exception@@QAE@XZ"
#define GONE "??1exception@@UAE@XZ"
#define ASSIGN "??4exception@@QAEAAV0@ABV0@@Z"
#define WHAT "?what@exception@@UBEPBDXZ"
#endif
#ifndef CALLT0
#define CALLT0(fn, self) THIS(fn)(self, NULL)
#endif

static void shown(const char *when, void **object, const char *text, void *vtable)
{
    const char *said = (const char *)CALLT0(get(WHAT), object);
    printf("%d %c exception %s: vtable=%d text=%s owned=%x beyond=%d what=\"%s\"\n", BITS, who, when, object[0] == vtable,
           !object[1] ? "NULL" : object[1] == (void *)text ? "given" : "copy", *(int *)&object[2], object[3] == (void *)0x77, said ? said : "(null)");
}

static void exceptions(void)
{
    static const char *text = "said";
    void *a[4] = { (void *)0x77, (void *)0x77, (void *)0x77, (void *)0x77 }, *b[4] = { (void *)0x77, (void *)0x77, (void *)0x77, (void *)0x77 };
    void *c[4] = { (void *)0x77, (void *)0x77, (void *)0x77, (void *)0x77 };
    void *vtable = get("??_7exception@@6B@");
    intptr_t r;
    if (!get(NAMED))
        return;
    r = CALLT(get(NAMED), a, &text);
    printf("%d %c exception named: returns this=%d\n", BITS, who, r == (intptr_t)a);
    shown("named", a, text, vtable);
    r = CALLT0(get(EMPTY), b);
    printf("%d %c exception empty: returns this=%d\n", BITS, who, r == (intptr_t)b);
    shown("empty", b, text, vtable);
    r = CALLT(get(COPIED), c, a);
    printf("%d %c exception copied: returns this=%d shares=%d\n", BITS, who, r == (intptr_t)c, c[1] == a[1]);
    shown("copied", c, text, vtable);
    r = CALLT(get(ASSIGN), b, a);
    printf("%d %c exception assigned: returns this=%d shares=%d\n", BITS, who, r == (intptr_t)b, b[1] == a[1]);
    shown("assigned", b, text, vtable);
    CALLT0(get(GONE), c);
    printf("%d %c exception gone: vtable=%d text=%d owned=%x\n", BITS, who, c[0] == vtable, c[1] != NULL, *(int *)&c[2]);
    printf("%d %c exception vtable: what=%d\n", BITS, who, ((void **)vtable)[1] == get(WHAT));
}

int main(int argc, char **argv)
{
    if (argc < 3)
        return 2;
    setvbuf(stdout, NULL, _IONBF, 0);
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    who = argv[2][0];
    msvcrt = LoadLibraryA("msvcrt.dll");
    dll = LoadLibraryA(who == 'n' ? "ntdll.dll" : who == 'm' ? "msvcrt.dll" : who == 'u' ? "ucrtbase.dll" : who == 'p' ? "msvcp60.dll" : "msvcirt.dll");
    if (!dll) {
        printf("%d %c is not there\n", BITS, who);
        return 1;
    }
    if (!strcmp(argv[1], "calls"))
        calls(argc > 3 ? atoi(argv[3]) : 0);
    else if (!strcmp(argv[1], "classes"))
        classes();
    else if (!strcmp(argv[1], "x87"))
        x87();
    else {
        same();
        jumps();
        tables();
        exceptions();
#ifdef _WIN64
        handler();
#endif
    }
    printf("%d %c %s end\n", BITS, who, argv[1]);
    fflush(stdout);
    TerminateProcess(GetCurrentProcess(), 0);
    return 0;
}
