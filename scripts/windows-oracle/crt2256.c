/* What msvcrt.dll and ucrtbase.dll answer for the exports OTW still
 * lacked of them (#2256, #2257): the functions, MSVCRT's variables and
 * the helpers a 32-bit compiler calls.
 *
 *   crt2256 calls DLL [N] every case of `run`, from the Nth on; one that
 *                         ends the process left its number in next.txt
 *   crt2256 classes DLL   the character classes over every character
 *   crt2256 data DLL      the variables (MSVCRT.DLL)
 *   crt2256 x87 DLL       _CI*, _ftol* (32-bit)
 *
 * A case prints
 *   BITS DLL CALL => ret=R [errno=E] [invalid=N] [buf=HEX] [wbuf=UNITS]
 *       [str=] [up=] [wup=] [ja=] [ip=] [zp=] [pp=] [fault=CODE]
 * where a field that kept what it had before the call is left out, a
 * buffer's is cut before its fill of 'x', and a pointer into one of the
 * buffers is NAME+BYTES. `932:` before a call: made after _setmbcp(932).
 *
 * Build: cl /nologo /W3 /MT crt2256.c    (x64 and x86)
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

#pragma warning(disable : 4113 4047 4024 4133 4020 4029 4305 4244 4793)

typedef intptr_t (__cdecl *FP)();
typedef __int64 (__cdecl *FQ)();
typedef double (__cdecl *FD)();
typedef void (__cdecl *Handler)(const wchar_t *, const wchar_t *, const wchar_t *, unsigned, uintptr_t);

#define Z(n) ((size_t)(n))
#define Q(n) ((__int64)(n))
#define BITS ((int)sizeof(void *) * 8)

static HMODULE crt;
static char short_name;

static void *get(const char *name)
{
    return (void *)GetProcAddress(crt, name);
}

static char buf[64], str[64], up[64], ja[64], big[300];
static wchar_t wbuf[64], wstr[32], wup[32];
static int ipv, *ip = &ipv, ip2v, *ip2 = &ip2v;
static size_t zpv, *zp = &zpv;
static void *ppv, **pp = &ppv;
static void *fs, *loc1252, *loc932, *locc;
static int arr[8];
static int k5v = 5, *k5 = &k5v, k4v = 4, *k4 = &k4v;
static unsigned npv, *np = &npv;
static __int64 tv = 86400;
static __int64 *t1 = &tv;
static intptr_t va_v[4] = { 42, 7, 0, 0 };
static void *va_n = va_v;

static int __cdecl cbs(void *context, const void *a, const void *b)
{
    if (context)
        *(int *)context = 1;
    return memcmp(a, b, 4);
}

static int invalid;

static void __cdecl on_invalid(const wchar_t *e, const wchar_t *f, const wchar_t *file, unsigned line, uintptr_t r)
{
    invalid++;
}

static void prepare(void)
{
    static const int sorted[8] = { 1, 3, 5, 7, 9, 0, 0, 0 };
    int i;
    memset(buf, 'x', 64);
    memset(str, 'x', 64);
    memcpy(str, "abc", 4);
    memset(up, 'x', 64);
    memcpy(up, "AbC1", 5);
    memset(ja, 'x', 64);
    /* (HIRAGANA A, 'a', HIRAGANA I, 'B'.) */
    memcpy(ja, "\x82\xa0" "a" "\x82\xa2" "B", 7);
    for (i = 0; i < 64; i++)
        wbuf[i] = L'x';
    for (i = 0; i < 32; i++)
        wstr[i] = wup[i] = L'x';
    memcpy(wstr, L"abc", 8);
    memcpy(wup, L"AbC1", 10);
    ipv = ip2v = 119;
    zpv = 119;
    ppv = (void *)(intptr_t)0x11;
    npv = 5;
    memcpy(arr, sorted, sizeof arr);
    invalid = 0;
}

static const char *label;
static char kind;
static int absent;
static intptr_t rp;
static __int64 rq;
static double rd;

/* k: i an int, q a 64-bit integer, d a double, p a pointer, s and w the
 * text it points at, z a size_t, h whether it is one, v nothing. */
#define T(k, name, ...) \
    case __COUNTER__ - FIRST: \
        label = #name "(" #__VA_ARGS__ ")"; \
        kind = k; \
        page = 0; \
        if (dry) break; \
        fn = get(#name); \
        if (!fn) { absent = 1; break; } \
        if (k == 'd') rd = ((FD)fn)(__VA_ARGS__); \
        else if (k == 'q') rq = ((FQ)fn)(__VA_ARGS__); \
        else rp = ((FP)fn)(__VA_ARGS__); \
        break;
/* The same with _setmbcp(932). */
#define J(k, name, ...) \
    case __COUNTER__ - FIRST: \
        label = "932:" #name "(" #__VA_ARGS__ ")"; \
        kind = k; \
        page = 932; \
        if (dry) break; \
        fn = get(#name); \
        if (!fn) { absent = 1; break; } \
        rp = ((FP)fn)(__VA_ARGS__); \
        break;

static int page;
enum { FIRST = __COUNTER__ + 1 };

static void run(int n, int dry)
{
    void *fn;
    label = NULL;
    switch (n) {
    /* ── Integers ── */
    T('i', labs, -5)
    T('i', labs, 7)
    T('q', _abs64, Q(-5000000000))
    T('q', imaxabs, Q(-5))
    T('q', ldiv, -7, 2)
    T('q', atoll, " -12x")
    T('q', atoll, "99999999999999999999")
    T('q', atoll, NULL)
    T('q', _wtoll, L" -12x")
    T('p', _ltoa, -255, buf, 10)
    T('p', _ltoa, -255, buf, 16)
    T('p', _ultoa, -1, buf, 10)
    T('p', _ultoa, 35, buf, 36)
    T('p', _ltow, -255, wbuf, 10)
    T('p', _ultow, -1, wbuf, 10)
    T('p', _i64tow, Q(-1234567890123), wbuf, 10)
    T('p', _i64tow, Q(-1), wbuf, 16)
    T('p', _ui64tow, Q(-1), wbuf, 10)
    T('i', _rotr, 1, 1)
    T('i', _rotr, 6, 33)
    T('i', _lrotl, 1, 33)
    T('i', _lrotr, 6, 1)
    T('q', _rotl64, Q(1), 65)
    T('q', _rotr64, Q(1), 1)
    T('i', _byteswap_ushort, 0x1234)
    T('i', _byteswap_ulong, 0x12345678)
    T('q', _byteswap_uint64, Q(0x0102030405060708))
    T('q', strtoimax, "-12x", pp, 0)
    T('q', strtoumax, "-1", pp, 10)
    T('q', wcstoimax, L"0x1f", pp, 0)
    T('q', wcstoumax, L"77", pp, 8)
    T('i', _atoi_l, " 12x", locc)
    T('i', _atoi_l, "12", NULL)
    T('i', _atoi_l, NULL, locc)
    T('i', _atol_l, "-7", locc)
    T('q', _atoi64_l, "-5000000000", locc)
    T('q', _atoll_l, "5000000000", locc)
    T('i', _wtoi_l, L"12", locc)
    T('i', _wtol_l, L"-12", locc)
    T('q', _wtoi64_l, L"5000000000", locc)
    T('q', _wtoll_l, L"5000000000", locc)
    T('i', _strtol_l, "99999999999", pp, 10, locc)
    T('i', _strtol_l, "zz", pp, 36, locc)
    T('i', _strtol_l, "12", pp, 1, locc)
    T('i', _strtoul_l, "4294967295", pp, 10, locc)
    T('q', _strtoi64_l, "-5000000000", pp, 10, locc)
    T('q', _strtoui64_l, "0xffffffffffffffff", pp, 0, locc)
    T('q', _strtoll_l, "-5", pp, 10, locc)
    T('q', _strtoull_l, "5", pp, 10, locc)
    T('q', _strtoimax_l, "-5", pp, 10, locc)
    T('q', _strtoumax_l, "5", pp, 10, locc)
    T('i', _wcstol_l, L"-5", pp, 10, locc)
    T('i', _wcstoul_l, L"5", pp, 10, locc)
    T('q', _wcstoi64_l, L"-5000000000", pp, 10, locc)
    T('q', _wcstoui64_l, L"5000000000", pp, 10, locc)
    T('q', _wcstoll_l, L"-5", pp, 10, locc)
    T('q', _wcstoull_l, L"5", pp, 10, locc)
    T('q', _wcstoimax_l, L"-5", pp, 10, locc)
    T('q', _wcstoumax_l, L"5", pp, 10, locc)
    T('d', _wtof_l, L" -0.25x", locc)
    T('d', strtold, "1.5e2x", pp)
    T('d', _strtold_l, "2.5", pp, locc)
    T('d', wcstold, L"1.5e2x", pp)
    T('d', _wcstold_l, L"2.5", pp, locc)
    /* ── Strings ── */
    T('p', _strset, up, 122)
    T('p', _strset, NULL, 122)
    T('p', _strnset, up, 122, Z(2))
    T('p', _strnset, up, 122, Z(9))
    T('p', _strnset, NULL, 122, Z(0))
    T('p', _strrev, up)
    T('p', _strrev, "")
    T('p', _strrev, NULL)
    T('p', _wcsset, wup, 122)
    T('p', _wcsset, NULL, 122)
    T('p', _wcsnset, wup, 122, Z(2))
    T('p', _wcsnset, wup, 122, Z(9))
    T('p', _wcsrev, wup)
    T('p', _wcsrev, NULL)
    T('z', __wcsncnt, wup, Z(9))
    T('z', __wcsncnt, wup, Z(2))
    T('p', _memccpy, buf, "abcd", 99, Z(4))
    T('p', _memccpy, buf, "abcd", 122, Z(3))
    T('p', _memccpy, buf, "abcd", 97, Z(0))
    T('p', _memccpy, NULL, "abcd", 97, Z(1))
    T('i', _stricmp_l, "ABC", "abd", locc)
    T('i', _stricmp_l, "ABC", "abc", NULL)
    T('i', _stricmp_l, NULL, "abc", locc)
    T('i', _wcsnicmp_l, L"ABC", L"abd", Z(2), locc)
    T('i', _wcsnicmp_l, L"ABC", L"abd", Z(3), locc)
    T('p', _strlwr_l, up, locc)
    T('p', _strupr_l, up, locc)
    T('i', _strlwr_s_l, up, Z(5), locc)
    T('i', _strupr_s_l, up, Z(5), locc)
    T('i', _strupr_s_l, up, Z(3), locc)
    T('p', _wcslwr_l, wup, locc)
    T('p', _wcsupr_l, wup, locc)
    T('i', _wcslwr_s_l, wup, Z(5), locc)
    T('i', _wcsupr_s_l, wup, Z(5), locc)
    T('z', _strxfrm_l, buf, "abc", Z(8), locc)
    T('z', _strxfrm_l, buf, "abc", Z(2), locc)
    T('z', _wcsxfrm_l, wbuf, L"abc", Z(8), locc)
    T('p', _lfind_s, k5, arr, np, Z(4), cbs, ip)
    T('p', _lfind_s, k4, arr, np, Z(4), cbs, ip)
    T('p', _lfind_s, k5, NULL, np, Z(4), cbs, ip)
    T('p', _lsearch_s, k5, arr, np, Z(4), cbs, ip)
    T('p', _lsearch_s, k4, arr, np, Z(4), cbs, ip)
    /* ── Multibyte strings ── */
    T('p', _mbschr, str, 98)
    T('p', _mbsrchr, str, 122)
    T('p', _mbsstr, str, "bc")
    T('p', _mbsstr, str, "")
    T('p', _mbschr, NULL, 98)
    T('s', _mbsdup, "abc")
    T('p', _mbslwr, up)
    T('p', _mbsupr, up)
    T('i', _mbsncmp, "abc", "abd", Z(2))
    T('i', _mbsncmp, "abc", "abd", Z(3))
    T('i', _mbsnbicmp, "ABC", "abd", Z(2))
    T('i', _mbsnbicmp, "ABC", "abd", Z(3))
    T('i', _mbsnbicmp, "ab", "abc", Z(9))
    J('p', _mbschr, ja, 0x82a2)
    J('p', _mbschr, ja, 0xa2)
    J('p', _mbschr, ja, 66)
    J('p', _mbsrchr, ja, 0x82a0)
    J('p', _mbsrchr, ja, 97)
    J('p', _mbslwr, ja)
    J('p', _mbsupr, ja)
    J('p', _mbsset, ja, 0x82a4)
    J('p', _mbsset, ja, 122)
    J('p', _mbsnset, ja, 122, Z(2))
    J('p', _mbsnset, ja, 0x82a4, Z(2))
    J('p', _mbsnbset, ja, 122, Z(3))
    J('p', _mbsnbset, ja, 0x82a4, Z(3))
    J('p', _mbsnbset, ja, 122, Z(1))
    J('i', _mbsset_s, ja, Z(7), 122)
    J('i', _mbsset_s, ja, Z(4), 122)
    J('i', _mbsnset_s, ja, Z(7), 122, Z(2))
    J('i', _mbsnbset_s, ja, Z(7), 122, Z(3))
    J('p', _mbsncat, str, ja, Z(2))
    J('p', _mbsncat, str, ja, Z(9))
    J('p', _mbsnbcat, str, ja, Z(3))
    J('p', _mbsnbcat, str, ja, Z(4))
    J('i', _mbsncat_s, str, Z(8), ja, Z(2))
    J('i', _mbsncat_s, str, Z(5), ja, Z(2))
    J('z', _mbsnccnt, ja, Z(3))
    J('z', _mbsnccnt, ja, Z(4))
    J('z', _mbsnccnt, ja, Z(99))
    J('z', _mbsnbcnt, ja, Z(2))
    J('z', _mbsnbcnt, ja, Z(99))
    J('i', _mbsncmp, ja, ja, Z(4))
    J('i', _mbscoll, "abc", "abd")
    J('i', _mbscoll, "B", "a")
    J('i', _mbsncoll, "abc", "abd", Z(2))
    J('i', _mbsncoll, "abc", "abd", Z(3))
    J('i', _mbsnicoll, "ABC", "abc", Z(3))
    J('i', _mbsnbcoll, "abc", "abd", Z(3))
    J('i', _mbsnbicoll, "ABC", "abd", Z(3))
    T('z', _mbslen_l, ja, loc932)
    T('z', _mbslen_l, ja, locc)
    T('p', _mbschr_l, ja, 0x82a2, loc932)
    T('p', _mbsrev_l, ja, loc932)
    T('p', _mbsinc_l, ja, loc932)
    T('p', _mbsinc_l, ja, locc)
    T('i', _mbsicmp_l, "ABC", "abd", loc932)
    T('p', _mbslwr_l, ja, loc932)
    T('i', _mbslwr_s_l, ja, Z(7), loc932)
    T('i', _ismbblead_l, 0x82, loc932)
    T('i', _ismbblead_l, 0x82, locc)
    T('i', _ismbbtrail_l, 0x82, loc932)
    T('i', _ismbslead_l, ja, ja, loc932)
    T('i', _ismbchira_l, 0x82a0, loc932)
    T('i', _mbctokata_l, 0x82a0, loc932)
    T('i', _mbbtombc_l, 65, loc932)
    /* ── Conversions ── */
    T('i', wctob, 65)
    T('i', wctob, 0x20ac)
    T('i', wctob, 0xffff)
    T('i', wctrans, "tolower")
    T('i', wctrans, "toupper")
    T('i', wctrans, "x")
    T('i', towctrans, 65, 1)
    T('i', towctrans, 97, 0)
    T('i', towctrans, 65, 0)
    T('z', wcsrtombs, buf, pp, Z(9), NULL)
    T('i', isleadbyte, 0x82)
    T('i', _isleadbyte_l, 0x82, loc932)
    T('i', _isleadbyte_l, 0x82, locc)
    T('i', __isascii, 0x7f)
    T('i', __isascii, 0x80)
    T('i', __toascii, 0xc1)
    T('i', __iscsym, 95)
    T('i', __iscsym, 45)
    T('i', __iscsymf, 49)
    T('i', __iscsymf, 65)
    T('i', __iswcsym, 95)
    T('i', __iswcsymf, 49)
    /* ── Errors ── */
    T('s', _strerror, "said")
    T('s', _strerror, NULL)
    T('i', _strerror_s, buf, Z(40), "said")
    T('i', _strerror_s, buf, Z(4), "said")
    T('i', _strerror_s, NULL, Z(4), "said")
    T('w', _wcserror, 2)
    T('w', __wcserror, L"said")
    T('w', __wcserror, NULL)
    T('i', __wcserror_s, wbuf, Z(40), L"said")
    /* ── Formatted ── */
    T('i', sprintf_s, buf, Z(8), "%d-%s", 42, "ab")
    T('i', sprintf_s, buf, Z(3), "%d-%s", 42, "ab")
    T('i', sprintf_s, NULL, Z(3), "a")
    T('i', sprintf_s, buf, Z(0), "a")
    T('i', sprintf_s, buf, Z(8), NULL)
    T('i', vsprintf_s, buf, Z(8), "%d", va_n)
    T('i', vsprintf_s, buf, Z(2), "%d", va_n)
    T('i', swprintf_s, wbuf, Z(8), L"%d-%s", 42, L"ab")
    T('i', swprintf_s, wbuf, Z(3), L"%d-%s", 42, L"ab")
    T('i', vswprintf_s, wbuf, Z(8), L"%d", va_n)
    T('i', _snprintf_s, buf, Z(8), Z(3), "%s", "abcdef")
    T('i', _snprintf_s, buf, Z(3), Z(9), "%s", "abcdef")
    T('i', _snprintf_s, buf, Z(3), Z(-1), "%s", "abcdef")
    T('i', _snprintf_s, buf, Z(8), Z(6), "%s", "abcdef")
    T('i', _snprintf_s, NULL, Z(0), Z(0), "%s", "a")
    T('i', _vsnprintf_s, buf, Z(8), Z(1), "%d", va_n)
    T('i', _vsnprintf_s, buf, Z(8), Z(5), "%d", va_n)
    T('i', _snwprintf_s, wbuf, Z(8), Z(3), L"%s", L"abcdef")
    T('i', _snwprintf_s, wbuf, Z(3), Z(-1), L"%s", L"abcdef")
    T('i', _vsnwprintf_s, wbuf, Z(8), Z(5), L"%d", va_n)
    T('i', _snprintf_c, buf, Z(8), "%s", "abc")
    T('i', _snprintf_c, buf, Z(3), "%s", "abc")
    T('i', _snprintf_c, buf, Z(2), "%s", "abc")
    T('i', _vsnprintf_c, buf, Z(8), "%d", va_n)
    T('i', _swprintf_c, wbuf, Z(8), L"%s", L"abc")
    T('i', _swprintf_c, wbuf, Z(3), L"%s", L"abc")
    T('i', _vsprintf_p, buf, Z(8), "%2$d-%1$d", va_n)
    T('i', _printf_l, "", locc)
    T('i', printf_s, "")
    T('i', printf_s, NULL)
    T('i', fprintf_s, fs, "%d-%s", 42, "ab")
    T('i', fwprintf_s, fs, L"%d-%s", 42, L"ab")
    T('i', vfprintf_s, fs, "%d", va_n)
    T('i', _fprintf_p, fs, "%2$d-%1$d", 1, 2)
    T('i', _cprintf, "")
    T('i', sscanf_s, "ab 12", "%s %d", buf, 8, ip)
    T('i', sscanf_s, "abcdef 12", "%s %d", buf, 4, ip)
    T('i', sscanf_s, "abc 12", "%s %d", buf, 4, ip)
    T('i', sscanf_s, "abc 12", "%s %d", buf, 3, ip)
    T('i', sscanf_s, "xy", "%c%c", buf, 1, ip, 1)
    T('i', sscanf_s, "xy", "%2c", buf, 1)
    T('i', sscanf_s, "12", "%d", ip)
    T('i', sscanf_s, "ab12", "%[a-z]%d", buf, 8, ip)
    T('i', swscanf_s, L"ab 12", L"%s %d", wbuf, 8, ip)
    T('i', swscanf_s, L"abcdef 12", L"%s %d", wbuf, 4, ip)
    T('i', _snscanf, "1234", Z(2), "%d", ip)
    T('i', _snscanf_s, "ab 1234", Z(4), "%s %d", buf, 8, ip)
    T('i', _snwscanf, L"1234", Z(2), L"%d", ip)
    T('i', _sscanf_l, "12", "%d", locc, ip)
    T('i', _sscanf_s_l, "ab 12", "%s %d", locc, buf, 8, ip)
    T('i', _swscanf_l, L"12", L"%d", locc, ip)
    /* ── Streams ── */
    T('h', tmpfile)
    T('i', _rmtmp)
    T('i', _fseek_nolock, fs, 0, 0)
    T('i', _ftell_nolock, fs)
    T('q', _ftelli64_nolock, fs)
    T('i', _fseeki64_nolock, fs, Q(0), 0)
    T('i', _fputwc_nolock, 65, fs)
    T('i', _putwc_nolock, 65, fs)
    T('i', _fgetwc_nolock, fs)
    T('i', _getwc_nolock, fs)
    T('i', _ungetc_nolock, 65, fs)
    T('i', _ungetwc_nolock, 65, fs)
    T('i', _wfreopen_s, pp, NULL, L"r", fs)
    /* ── Times ── */
    T('d', difftime, 5, 3)
    T('d', _difftime32, 5, 3)
    T('d', _difftime32, 5, -1)
    T('w', _wctime, t1)
    T('w', _wctime32, t1)
    T('i', _wctime32_s, wbuf, Z(26), t1)
    T('i', _wctime32_s, wbuf, Z(25), t1)
    T('w', _wctime32, NULL)
    T('z', _strftime_l, buf, Z(8), "%Y", NULL, locc)
    T('i', _ftime32_s, NULL)
    T('i', _timespec64_get, buf, 0)
    T('i', _timespec64_get, big, 1)
    T('i', _timespec32_get, big, 1)
    /* ── Control ── */
    T('v', _set_controlfp, 0x100, 0x300)
    T('i', _controlfp, 0, 0)
    T('i', _heapchk)
    T('i', _getdiskfree, 99, buf)
    T('v', _seterrormode, 1)
    /* ── Maths ── */
    T('d', fdim, 3.5, 1.25)
    T('d', fdim, 1.25, 3.5)
    T('d', tgamma, 5.0)
    T('d', tgamma, 0.5)
    T('d', tgamma, -1.5)
    T('d', tgamma, -1.0)
    T('d', tgamma, 0.0)
    T('d', tgamma, 200.0)
    T('d', remquo, 7.5, 2.0, ip)
    T('d', remquo, -7.5, 2.0, ip)
    T('d', remquo, 29.0, 3.0, ip)
    T('d', scalbln, 1.5, 4)
    T('d', scalblnl, 1.5, 4)
    T('d', scalbnl, 1.5, -1)
    T('d', logbl, 10.0)
    T('d', _chgsign, 1.5)
    T('d', _nextafter, 1.0, 2.0)
    T('d', nextafterl, 1.0, 0.5)
    T('d', nexttowardl, 1.0, 2.0)
    T('d', copysignl, 1.5, -2.0)
    T('d', fmal, 2.0, 3.0, 4.0)
    T('d', fmaxl, 2.0, 3.0)
    T('d', fminl, 2.0, 3.0)
    T('d', remainderl, 7.5, 2.0)
    T('d', cbrtl, 27.0)
    T('d', exp2l, 3.0)
    T('d', log2l, 8.0)
    T('d', roundl, 2.5)
    T('d', truncl, -2.5)
    T('d', rintl, 2.5)
    T('d', nearbyintl, 3.5)
    T('i', lrintl, 2.5)
    T('i', lroundl, 2.5)
    T('q', llrintl, 3.5)
    T('i', ilogbl, 10.0)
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
    FP errno_ = (FP)get("_errno"), setmbcp = (FP)get("_setmbcp"), create = (FP)get("_create_locale");
    FP fopen_ = (FP)get("fopen"), set = (FP)get("_set_invalid_parameter_handler");
    char ret[2000];
    int n, i;
    /* (msvcrt.dll exports it too and calls nothing of ours.) */
    if (set && short_name == 'u')
        set(on_invalid);
    loc1252 = (void *)create(0, ".1252");
    loc932 = (void *)create(0, ".932");
    locc = (void *)create(0, "C");
    for (n = start; n < 2000; n++) {
        unsigned fault;
        int e;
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
        fs = (void *)fopen_("crt2256.tmp", "w+");
        ppv = (void *)(intptr_t)0x11;
        if (strstr(label, "wcsrtombs"))
            ppv = wstr;
        memcpy(buf0, buf, sizeof buf);
        memcpy(str0, str, sizeof str);
        memcpy(up0, up, sizeof up);
        memcpy(ja0, ja, sizeof ja);
        memcpy(wbuf0, wbuf, sizeof wbuf);
        memcpy(wstr0, wstr, sizeof wstr);
        memcpy(wup0, wup, sizeof wup);
        setmbcp(page);
        *(int *)errno_() = 0;
        fault = guarded(n);
        e = *(int *)errno_();
        setmbcp(0);
        if (absent)
            continue;
        printf("%d %c %s => ", BITS, short_name, label);
        if (fault) {
            printf("fault=%x\n", fault);
            continue;
        }
        switch (kind) {
        case 'i': sprintf(ret, "%d", (int)rp); break;
        case 'q': sprintf(ret, "%lld", rq); break;
        case 'd': sprintf(ret, "%.17g", rd); break;
        case 'p': pointer(ret, rp); break;
        case 'z': sprintf(ret, "%Id", rp); break;
        case 'h': strcpy(ret, rp ? "ptr" : "NULL"); break;
        case 's':
            strcpy(ret, "\"");
            for (i = 0; rp && ((char *)rp)[i] && i < 200; i++)
                sprintf(ret + strlen(ret), "%02x", (unsigned char)((char *)rp)[i]);
            break;
        case 'w':
            strcpy(ret, "\"");
            for (i = 0; rp && ((wchar_t *)rp)[i] && i < 200; i++)
                sprintf(ret + strlen(ret), "%04x", ((wchar_t *)rp)[i]);
            break;
        default: strcpy(ret, "void"); break;
        }
        printf("ret=%s", ret);
        if (e)
            printf(" errno=%d", e);
        if (invalid)
            printf(" invalid=%d", invalid);
        field("buf", buf, buf0, sizeof buf, 0);
        field("str", str, str0, sizeof str, 0);
        field("up", up, up0, sizeof up, 0);
        field("ja", ja, ja0, sizeof ja, 0);
        field("wbuf", wbuf, wbuf0, sizeof wbuf, 1);
        field("wstr", wstr, wstr0, sizeof wstr, 1);
        field("wup", wup, wup0, sizeof wup, 1);
        if (ipv != 119)
            printf(" ip=%d", ipv);
        if (npv != 5)
            printf(" np=%u", npv);
        if (ppv == NULL)
            printf(" pp=NULL");
        else if (ppv != (void *)(intptr_t)0x11 && ppv != wstr)
            printf(" pp=set");
        if (strstr(label, "(fs, ") && strstr(label, "printf")) {
            FP rewind_ = (FP)get("rewind"), fgetc_ = (FP)get("fgetc");
            int c;
            rewind_(fs);
            printf(" file=");
            while ((c = (int)fgetc_(fs)) != -1)
                printf("%02x", c);
        }
        printf("\n");
    }
}

/* ── The classes ── */

static unsigned hash, members, runs, last;
static char ranges[200];
static unsigned from;

static void begin(void)
{
    hash = 2166136261u, members = runs = 0, last = 0xffffffff, ranges[0] = 0;
}

static void close_run(void)
{
    if (runs && runs <= 8)
        sprintf(ranges + strlen(ranges), "%s%x-%x", runs > 1 ? "," : "", from, last);
}

/* The answer `r` for character `c`, in the hash with all its bits
 * (`bits`) or as yes or no. */
static void add(unsigned c, int r, int bits)
{
    unsigned v = bits ? (unsigned)r : r != 0;
    if (!v)
        return;
    members++;
    hash = (hash ^ c) * 16777619u;
    hash = (hash ^ v) * 16777619u;
    if (last == 0xffffffff || c != last + 1) {
        close_run();
        runs++;
        from = c;
    }
    last = c;
}

static void done(const char *name, const char *of)
{
    close_run();
    printf("%d %c class %s %s count=%u hash=%08x", BITS, short_name, name, of, members, hash);
    if (runs <= 8)
        printf(" ranges=%s", ranges);
    printf("\n");
}

static void classes(void)
{
    static const char *narrow[] = { "_isalnum_l", "_isalpha_l", "_iscntrl_l", "_isdigit_l", "_isgraph_l", "_islower_l",
        "_isprint_l", "_ispunct_l", "_isspace_l", "_isupper_l", "_isxdigit_l", "_isleadbyte_l", "_tolower_l", "_toupper_l" };
    static const char *wide[] = { "iswcntrl", "iswgraph", "iswprint", "iswpunct", "iswxdigit", "__iswcsym", "__iswcsymf",
        "iswalpha", "iswalnum", "iswdigit", "iswspace", "iswupper", "iswlower" };
    static const char *bytes[] = { "_ismbbalnum", "_ismbbalpha", "_ismbbblank", "_ismbbgraph", "_ismbbkalnum", "_ismbbkana",
        "_ismbbkprint", "_ismbbkpunct", "_ismbbprint", "_ismbbpunct" };
    static const char *chars[] = { "_ismbcalnum", "_ismbcalpha", "_ismbcblank", "_ismbcdigit", "_ismbcgraph", "_ismbclower",
        "_ismbcprint", "_ismbcpunct", "_ismbcspace", "_ismbcsymbol", "_ismbcupper" };
    static const int pages[] = { 0, 932, 936, 949, 950 };
    FP setmbcp = (FP)get("_setmbcp"), create = (FP)get("_create_locale"), fn, table;
    void *locales[3];
    static const char *names[] = { "C", ".1252", ".932" };
    int i, j;
    unsigned c;
    char of[40];
    for (i = 0; i < 3; i++)
        locales[i] = (void *)create(0, names[i]);
    for (i = 0; i < sizeof narrow / sizeof *narrow; i++) {
        if (!(fn = (FP)get(narrow[i])))
            continue;
        for (j = 0; j < 3; j++) {
            begin();
            for (c = 0; c < 256; c++)
                add(c, (int)fn(c, locales[j]), 1);
            done(narrow[i], names[j]);
        }
    }
    for (i = 0; i < sizeof wide / sizeof *wide; i++) {
        if (!(fn = (FP)get(wide[i])))
            continue;
        begin();
        for (c = 0; c < 65536; c++)
            add(c, (int)fn(c), 1);
        done(wide[i], "all");
    }
    for (j = 0; j < 5; j++) {
        setmbcp(pages[j]);
        sprintf(of, "page%d", pages[j]);
        for (i = 0; i < sizeof bytes / sizeof *bytes; i++) {
            if (!(fn = (FP)get(bytes[i])))
                continue;
            begin();
            for (c = 0; c < 256; c++)
                add(c, (int)fn(c), 0);
            done(bytes[i], of);
        }
        for (i = 0; i < sizeof chars / sizeof *chars; i++) {
            if (!(fn = (FP)get(chars[i])))
                continue;
            begin();
            for (c = 0; c < 65536; c++)
                add(c, (int)fn(c), 0);
            done(chars[i], of);
        }
    }
    setmbcp(0);
    /* The tables. */
    for (i = 0; i < 2; i++) {
        static const char *tables[] = { "__pctype_func", "__pwctype_func" };
        if (!(table = (FP)get(tables[i])))
            continue;
        begin();
        for (c = 0; c < 256; c++)
            add(c, ((unsigned short *)table())[c], 1);
        done(tables[i], "C");
        printf("%d %c table %s", BITS, short_name, tables[i]);
        for (c = 0; c < 128; c++)
            printf(" %x", ((unsigned short *)table())[c]);
        printf("\n");
    }
}

/* ── The variables ── */

#define ADDRESS(name) ((char *)get(name))

static void variables(const char *when)
{
    static const char *ints[] = { "_timezone", "_daylight", "_dstbias", "_fileinfo", "__lc_codepage", "__lc_collate_cp",
        "__setlc_active", "__unguarded_readlc_active", "__mb_cur_max", "_adjust_fdiv", "_commode", "_fmode" };
    int i;
    char *p;
    for (i = 0; i < sizeof ints / sizeof *ints; i++)
        if ((p = ADDRESS(ints[i])))
            printf("%d %c %s %s=%d\n", BITS, short_name, when, ints[i], *(int *)p);
    if ((p = ADDRESS("_HUGE")))
        printf("%d %c %s _HUGE=%016llx\n", BITS, short_name, when, *(unsigned __int64 *)p);
    if ((p = ADDRESS("_tzname")))
        printf("%d %c %s _tzname=%s,%s\n", BITS, short_name, when, ((char **)p)[0], ((char **)p)[1]);
    if ((p = ADDRESS("_aexit_rtn")))
        printf("%d %c %s _aexit_rtn=%s\n", BITS, short_name, when, *(void **)p ? "set" : "NULL");
    if ((p = ADDRESS("__lc_handle"))) {
        printf("%d %c %s __lc_handle=", BITS, short_name, when);
        for (i = 0; i < 6; i++)
            printf("%x,", ((unsigned *)p)[i]);
        printf("\n");
    }
    if (ADDRESS("_ctype") && ADDRESS("_pctype")) {
        unsigned short *own = (unsigned short *)ADDRESS("_ctype"), *now = *(unsigned short **)ADDRESS("_pctype");
        printf("%d %c %s _pctype=%s func=%d first=%x A=%x space=%x e9=%x\n", BITS, short_name, when,
               now == own + 1 ? "_ctype+1" : "other", now == (unsigned short *)((FP)get("__pctype_func"))(), own[0],
               now['A'], now[' '], now[0xe9]);
        printf("%d %c %s _ctype A=%x space=%x e9=%x\n", BITS, short_name, when, own['A' + 1], own[' ' + 1], own[0xe9 + 1]);
    }
    if (ADDRESS("_wctype") && ADDRESS("_pwctype")) {
        unsigned short *own = (unsigned short *)ADDRESS("_wctype"), *now = *(unsigned short **)ADDRESS("_pwctype");
        printf("%d %c %s _pwctype=_wctype+%d first=%x,%x A=%x space=%x e9=%x\n", BITS, short_name, when, (int)(now - own),
               own[0], own[1], now['A'], now[' '], now[0xe9]);
    }
    if ((p = ADDRESS("_mbcasemap"))) {
        begin();
        for (i = 0; i < 256; i++)
            add(i, ((unsigned char *)p)[i], 1);
        printf("%d %c %s _mbcasemap count=%u hash=%08x A=%x a=%x\n", BITS, short_name, when, members, hash,
               ((unsigned char *)p)['A'], ((unsigned char *)p)['a']);
    }
}

static void data(void)
{
    static const char *pairs[] = { "_timezone", "_daylight", "_dstbias", "_tzname", "_osver", "_winver", "_winmajor",
        "_winminor", "_fileinfo", "_iob", "_pwctype", "_pctype", "_mbcasemap", "_mbctype", "_amblksiz", "_environ", "_fmode" };
    int i;
    char name[40], *p;
    FP f;
    variables("start");
    if ((p = ADDRESS("_iob"))) {
        FP function = (FP)get("__iob_func"), fileno_ = (FP)get("_fileno");
        int size = BITS == 64 ? 48 : 32;
        printf("%d %c _iob=func:%d fileno=%d,%d,%d\n", BITS, short_name, (char *)function() == p, (int)fileno_(p),
               (int)fileno_(p + size), (int)fileno_(p + 2 * size));
    }
    for (i = 0; i < sizeof pairs / sizeof *pairs; i++) {
        sprintf(name, "__p_%s", pairs[i]);
        if ((f = (FP)get(name)))
            printf("%d %c %s=%s value=%d\n", BITS, short_name, name,
                   !ADDRESS(pairs[i]) ? "no variable" : (char *)f() == ADDRESS(pairs[i]) ? "the variable" : "other",
                   i < 4 || i == 9 || i > 9 ? 0 : *(int *)f());
        if ((f = (FP)get("_set_fileinfo")) && !strcmp(pairs[i], "_fileinfo")) {
            f(1);
            printf("%d %c _set_fileinfo(1): %d\n", BITS, short_name, *(int *)ADDRESS("_fileinfo"));
        }
    }
    if ((f = (FP)get("_tzset")))
        f();
    variables("tzset");
    ((FP)get("setlocale"))(LC_ALL, ".1252");
    variables(".1252");
    ((FP)get("setlocale"))(LC_ALL, ".932");
    variables(".932");
    ((FP)get("setlocale"))(LC_ALL, "C");
    variables("C");
    _putenv("TZ=EST5EDT");
    ((FP)get("_putenv"))("TZ=EST5EDT");
    ((FP)get("_tzset"))();
    variables("EST5EDT");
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
    printf("%d %c %s(%.17g%s", BITS, short_name, name, x, "");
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
        call fn
        mov lo, eax
        mov hi, edx
        mov after, ecx
        fnstcw left
        fnstenv tags
        fldenv tags
    }
    _fpreset();
    printf("%d %c %s(%.17g)=%08x:%08x ecx=%s control=%s tags=%x\n", BITS, short_name, name, x, hi, lo,
           after == before ? "kept" : "changed", left == control ? "kept" : "changed", tags[4]);
}
#endif

static void x87(void)
{
#ifdef _M_IX86
    static const char *ones[] = { "_CIacos", "_CIasin", "_CIatan", "_CIcos", "_CIcosh", "_CIexp", "_CIlog", "_CIlog10",
        "_CIsin", "_CIsinh", "_CIsqrt", "_CItan", "_CItanh" };
    static const char *twos[] = { "_CIatan2", "_CIfmod", "_CIpow" };
    static const char *to[] = { "_ftol", "_ftol2", "_ftol2_sse", "_ftol2_sse_excpt" };
    static const double values[] = { 1.5, -1.5, 2.999, 4294967296.5, -4294967297.5, 1e30, -0.25 };
    int i, j;
    for (i = 0; i < sizeof ones / sizeof *ones; i++) {
        one(ones[i], 0.5, 0, 0);
        one(ones[i], -4.0, 0, 0);
    }
    for (i = 0; i < 3; i++) {
        one(twos[i], 7.5, 2.0, 1);
        one(twos[i], -1.0, 3.0, 1);
    }
    for (i = 0; i < 4; i++)
        for (j = 0; j < 7; j++)
            to_integer(to[i], values[j], 0x27f);
#endif
}

int main(int argc, char **argv)
{
    if (argc < 3)
        return 2;
    setvbuf(stdout, NULL, _IONBF, 0);
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    crt = LoadLibraryA(argv[2]);
    if (!crt)
        return 1;
    short_name = argv[2][0];
    if (!strcmp(argv[1], "calls"))
        calls(argc > 3 ? atoi(argv[3]) : 0);
    else if (!strcmp(argv[1], "classes"))
        classes();
    else if (!strcmp(argv[1], "data"))
        data();
    else
        x87();
    printf("%d %c %s end\n", BITS, short_name, argv[1]);
    fflush(stdout);
    TerminateProcess(GetCurrentProcess(), 0);
    return 0;
}
