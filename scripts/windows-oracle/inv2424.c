/* What Windows' C runtimes (ucrtbase.dll, msvcrt.dll) do with an invalid
 * parameter (#2424): which functions call the handler a program set with
 * _set_invalid_parameter_handler for which bad arguments, the handler's
 * own arguments, the function's answer, errno and its buffers afterwards,
 * the thread's handler against the process's, and what becomes of a
 * program that set no handler.
 *
 * inv2424 all DLL MODE      every case, each in a process of its own
 * inv2424 one DLL MODE N    case N; MODE h: a handler is set, n: none,
 *                           f: none, with a vectored handler and an
 *                           unhandled-exception filter that print
 * inv2424 some DLL          a few cases without handler: with the
 *                           filters, and under this program as debugger
 * inv2424 handlers DLL      the process's and the thread's handler
 *
 * A case's line is
 *   inv DLL MODE N CALL: ret=.. errno=.. dos=.. invalid=.. eih=..
 *       args=.. buf=.. str=.. wbuf=.. wstr=.. ip=.. zp=.. pp=.. fault=..
 * (invalid: how often the handler ran; eih: errno when it first ran;
 * args: what it was given), and the parent adds `exit DLL MODE N
 * CALL=CODE`. In CALL, Z(n) is a size_t, Q(n) a 64-bit integer, and the
 * names are the scratch values set up in `prepare`.
 *
 * cl /nologo /W3 /MT inv2424.c   (x64 and x86)
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>

#pragma warning(disable : 4113 4047 4024 4133 4020 4029)

typedef intptr_t (__cdecl *FP)();
typedef __int64 (__cdecl *FQ)();
typedef double (__cdecl *FD)();
typedef int *(__cdecl *Errno)(void);
typedef void (__cdecl *Handler)(const wchar_t *, const wchar_t *, const wchar_t *, unsigned, uintptr_t);
typedef Handler (__cdecl *SetHandler)(Handler);
typedef Handler (__cdecl *GetHandler)(void);

#define Z(n) ((size_t)(n))
#define Q(n) ((__int64)(n))

static HMODULE crt;
static const char *dll;
static Errno errno_, doserrno_;

static void *get(const char *name)
{
    return (void *)GetProcAddress(crt, name);
}

/* ── The scratch values the cases name ── */

static char buf[64], str[64];
static wchar_t wbuf[32], wstr[32];
static int ipv, *ip = &ipv;
static size_t zpv, *zp = &zpv;
static void *ppv, **pp = &ppv, *pp0v, **pp0 = &pp0v;
static void *fs, *out;
static int fd, closed;
static __int64 t0v, tnegv = -1, tbigv = 0x7fffffffffffffffLL;
static __int64 *t0 = &t0v, *tneg = &tnegv, *tbig = &tbigv;
/* Saturday 1 January 2000, and a month and a weekday there are not. */
static int tmvv[9] = { 0, 0, 0, 1, 0, 100, 6, 0, 0 }, tmbadv[9] = { 0, 0, 0, 1, 99, 100, 99, 0, 0 };
static int *tmv = tmvv, *tmbad = tmbadv;
static intptr_t va_slots[4];
static void *va_ip = va_slots;

static int __cdecl cb(const void *a, const void *b)
{
    return memcmp(a, b, 4);
}

static void prepare(void)
{
    FP open_ = (FP)get("_open"), close_ = (FP)get("_close"), fopen_ = (FP)get("fopen");
    FP iob = (FP)get("__acrt_iob_func"), iob_old = (FP)get("__iob_func");
    int i;
    memset(buf, 'x', 63);
    memset(str, 'x', 63);
    memcpy(str, "abc", 4);
    for (i = 0; i < 31; i++)
        wbuf[i] = wstr[i] = L'x';
    memcpy(wstr, L"abc", 4 * sizeof(wchar_t));
    ipv = 0x77;
    zpv = 0x77;
    ppv = (void *)(intptr_t)0x11;
    va_slots[0] = (intptr_t)ip;
    if (fopen_)
        fs = (void *)fopen_("inv2424.tmp", "w+");
    if (open_ && close_) {
        /* (The closed one after the open one: a descriptor's number is
         * given again once it is closed.) */
        fd = (int)open_("inv2424b.tmp", 0x0102, 0x180);
        closed = (int)open_("inv2424c.tmp", 0x0102, 0x180);
        close_(closed);
    }
    if (iob)
        out = (void *)iob(1);
    else if (iob_old)
        out = (char *)iob_old() + (sizeof(void *) == 8 ? 0x30 : 0x20);
}

/* ── The handler ── */

static const char *label;
static int invalid, eih = -1;
static char hargs[200] = "none";

static void narrow(char *to, const wchar_t *w)
{
    int i;
    if (!w) {
        strcpy(to, "NULL");
        return;
    }
    to[0] = '"';
    for (i = 0; i < 40 && w[i]; i++)
        to[1 + i] = (char)w[i];
    to[1 + i] = '"';
    to[2 + i] = 0;
}

static void __cdecl on_invalid(const wchar_t *e, const wchar_t *f, const wchar_t *file, unsigned line, uintptr_t r)
{
    if (!invalid++) {
        char a[50], b[50], c[50];
        /* (A call that does not return: said at once.) */
        if (strstr(label, "noreturn") || strstr(label, "watson"))
            printf("inv %s h %s: the handler runs\n", dll, label);
        eih = *errno_();
        narrow(a, e);
        narrow(b, f);
        narrow(c, file);
        sprintf(hargs, "%s,%s,%s,%u,%Ix", a, b, c, line, (size_t)r);
    }
}

static LONG WINAPI vectored(EXCEPTION_POINTERS *p)
{
    printf("vectored handler: code=%lx\n", p->ExceptionRecord->ExceptionCode);
    return EXCEPTION_CONTINUE_SEARCH;
}

static LONG WINAPI unhandled(EXCEPTION_POINTERS *p)
{
    printf("unhandled filter: code=%lx\n", p->ExceptionRecord->ExceptionCode);
    return EXCEPTION_CONTINUE_SEARCH;
}

/* ── The cases ── */

static const char *label;
static char kind;
static int absent;
static intptr_t rp;
static __int64 rq;
static double rd;

#define T(k, name, ...) \
    case __COUNTER__ - FIRST: \
        label = #name "(" #__VA_ARGS__ ")"; \
        kind = k; \
        if (dry) break; \
        fn = get(#name); \
        if (!fn) { absent = 1; break; } \
        if (k == 'd') rd = ((FD)fn)(__VA_ARGS__); \
        else if (k == 'q') rq = ((FQ)fn)(__VA_ARGS__); \
        else rp = ((FP)fn)(__VA_ARGS__); \
        break;

enum { FIRST = __COUNTER__ + 1 };

static void run(int n, int dry)
{
    void *fn;
    label = NULL;
    switch (n) {
    /* The handler itself. */
    T('v', _invalid_parameter_noinfo)
    T('v', _invalid_parameter, NULL, NULL, NULL, 0, Z(0))
    T('v', _invalid_parameter, L"expr", L"func", L"file", 7, Z(9))
    T('v', _invalid_parameter_noinfo_noreturn)
    T('v', _invoke_watson, NULL, NULL, NULL, 0, Z(0))
    /* Bounded string functions. */
    T('i', strcpy_s, NULL, Z(4), "ab")
    T('i', strcpy_s, buf, Z(0), "ab")
    T('i', strcpy_s, buf, Z(4), NULL)
    T('i', strcpy_s, buf, Z(4), "abcdef")
    T('i', strcpy_s, buf, Z(4), "abc")
    T('i', strcat_s, NULL, Z(4), "ab")
    T('i', strcat_s, str, Z(0), "ab")
    T('i', strcat_s, str, Z(8), NULL)
    T('i', strcat_s, str, Z(5), "de")
    T('i', strcat_s, buf, Z(4), "a")
    T('i', strncpy_s, NULL, Z(4), "ab", Z(2))
    T('i', strncpy_s, buf, Z(0), "ab", Z(2))
    T('i', strncpy_s, buf, Z(4), NULL, Z(2))
    T('i', strncpy_s, buf, Z(4), "abcdef", Z(6))
    T('i', strncpy_s, buf, Z(4), "abcdef", Z(-1))
    T('i', strncpy_s, NULL, Z(0), NULL, Z(0))
    T('i', strncpy_s, buf, Z(4), NULL, Z(0))
    T('i', strncat_s, NULL, Z(4), "ab", Z(1))
    T('i', strncat_s, str, Z(5), "def", Z(3))
    T('i', strncat_s, str, Z(5), "def", Z(-1))
    T('i', wcscpy_s, NULL, Z(4), L"ab")
    T('i', wcscpy_s, wbuf, Z(0), L"ab")
    T('i', wcscpy_s, wbuf, Z(4), NULL)
    T('i', wcscpy_s, wbuf, Z(4), L"abcdef")
    T('i', wcscat_s, NULL, Z(4), L"ab")
    T('i', wcscat_s, wstr, Z(5), L"de")
    T('i', wcsncpy_s, NULL, Z(4), L"a", Z(1))
    T('i', wcsncpy_s, wbuf, Z(4), L"abcdef", Z(6))
    T('i', wcsncpy_s, wbuf, Z(4), L"abcdef", Z(-1))
    T('i', wcsncat_s, NULL, Z(4), L"a", Z(1))
    T('i', wcsncat_s, wstr, Z(5), L"def", Z(3))
    T('i', _mbscpy_s, NULL, Z(4), "a")
    T('i', _mbscpy_s, buf, Z(4), "abcdef")
    T('i', _mbscat_s, NULL, Z(4), "a")
    T('i', _mbscat_s, str, Z(5), "de")
    T('i', _mbsncpy_s, NULL, Z(4), "ab", Z(2))
    T('i', _mbsncpy_s, buf, Z(0), "ab", Z(2))
    T('i', _mbsncpy_s, buf, Z(4), NULL, Z(2))
    T('i', _mbsncpy_s, buf, Z(4), "abcdef", Z(6))
    T('i', _mbsncpy_s, buf, Z(4), "abcdef", Z(-1))
    T('i', _mbsnbcpy_s, NULL, Z(4), "ab", Z(2))
    T('i', _mbsnbcpy_s, buf, Z(4), NULL, Z(2))
    T('i', _mbsnbcpy_s, buf, Z(4), "abcdef", Z(6))
    T('i', _mbsnbcat_s, NULL, Z(4), "a", Z(1))
    T('i', _mbccpy_s, NULL, Z(2), ip, "a")
    T('i', _mbccpy_s, buf, Z(2), ip, NULL)
    T('i', _mbccpy_s, buf, Z(0), ip, "a")
    T('i', memcpy_s, NULL, Z(4), "ab", Z(2))
    T('i', memcpy_s, buf, Z(4), NULL, Z(2))
    T('i', memcpy_s, buf, Z(4), "abcdefgh", Z(8))
    T('i', memcpy_s, NULL, Z(0), NULL, Z(0))
    T('i', memcpy_s, buf, Z(4), NULL, Z(0))
    T('i', memmove_s, NULL, Z(4), "ab", Z(2))
    T('i', memmove_s, buf, Z(4), NULL, Z(2))
    T('i', memmove_s, buf, Z(4), "abcdefgh", Z(8))
    T('i', wmemcpy_s, NULL, Z(4), L"ab", Z(2))
    T('i', wmemcpy_s, wbuf, Z(2), L"abcdef", Z(6))
    T('i', wmemmove_s, wbuf, Z(2), L"abcdef", Z(6))
    T('p', strtok_s, NULL, ",", pp0)
    T('p', strtok_s, str, NULL, pp)
    T('p', strtok_s, str, ",", NULL)
    T('p', strtok, NULL, ",")
    T('p', strtok, str, NULL)
    T('p', wcstok_s, NULL, L",", pp0)
    T('p', wcstok_s, wstr, L",", NULL)
    T('p', _strlwr, NULL)
    T('p', _strupr, NULL)
    T('i', _strlwr_s, NULL, Z(4))
    T('i', _strlwr_s, str, Z(2))
    T('i', _strupr_s, NULL, Z(4))
    T('i', _strupr_s, str, Z(2))
    T('p', _wcslwr, NULL)
    T('p', _wcsupr, NULL)
    T('i', _wcslwr_s, NULL, Z(4))
    T('i', _wcsupr_s, wstr, Z(2))
    T('i', _mbslwr_s, NULL, Z(4))
    T('i', _mbsupr_s, str, Z(2))
    T('i', _strset_s, NULL, Z(4), 65)
    T('i', _strset_s, buf, Z(4), 65)
    T('i', _strnset_s, NULL, Z(4), 65, Z(1))
    T('i', _strnset_s, buf, Z(4), 65, Z(2))
    T('i', _wcsset_s, NULL, Z(4), 65)
    T('i', _wcsnset_s, wbuf, Z(4), 65, Z(2))
    T('p', _strdup, NULL)
    T('p', _wcsdup, NULL)
    T('i', strerror_s, NULL, Z(4), 2)
    T('i', strerror_s, buf, Z(0), 2)
    T('i', strerror_s, buf, Z(2), 2)
    T('i', _wcserror_s, NULL, Z(4), 2)
    T('v', _swab, NULL, buf, 4)
    T('v', _swab, buf, NULL, 4)
    T('v', _swab, buf, str, -1)
    /* Comparisons. */
    T('i', _stricmp, NULL, "a")
    T('i', _stricmp, "a", NULL)
    T('i', _strnicmp, NULL, "a", Z(1))
    T('i', _strnicmp, NULL, "a", Z(0))
    T('i', _strnicmp, "a", "b", Z(0x80000000))
    T('i', _wcsicmp, NULL, L"a")
    T('i', _wcsicmp, L"a", NULL)
    T('i', _wcsnicmp, NULL, L"a", Z(1))
    T('i', _wcsnicmp, NULL, L"a", Z(0))
    T('i', _memicmp, NULL, "a", Z(1))
    T('i', _memicmp, "a", NULL, Z(1))
    T('i', _memicmp, NULL, "a", Z(0))
    T('i', _memicmp_l, NULL, "a", Z(1), NULL)
    T('i', strcoll, NULL, "a")
    T('i', strcoll, "a", NULL)
    T('i', _stricoll, NULL, "a")
    T('i', wcscoll, NULL, L"a")
    T('i', _wcsicoll, NULL, L"a")
    T('i', _strncoll, NULL, "a", Z(1))
    T('i', _strncoll, NULL, "a", Z(0))
    T('i', _strnicoll, NULL, "a", Z(1))
    T('i', _strnicoll, "a", "b", Z(0x80000000))
    T('i', _wcsncoll, NULL, L"a", Z(1))
    T('i', _wcsnicoll, NULL, L"a", Z(1))
    T('i', _wcsncoll_l, NULL, L"a", Z(1), NULL)
    T('i', _wcsnicoll_l, NULL, L"a", Z(1), NULL)
    T('i', _mbsicmp, NULL, "a")
    T('i', _mbscmp, NULL, "a")
    T('i', _mbsnbcmp, NULL, "a", Z(1))
    T('i', _mbsnicmp, NULL, "a", Z(1))
    T('i', _mbsicoll, NULL, "a")
    T('u', strxfrm, NULL, "a", Z(4))
    T('u', strxfrm, buf, NULL, Z(4))
    T('u', strxfrm, buf, "a", Z(0x80000000))
    T('u', wcsxfrm, NULL, L"a", Z(4))
    /* Numbers from text and back. */
    T('i', strtol, NULL, NULL, 10)
    T('i', strtol, "12", NULL, 1)
    T('i', strtol, "12", NULL, 37)
    T('i', strtol, "12", NULL, -1)
    T('i', strtol, "99999999999", NULL, 10)
    T('i', strtoul, "12", NULL, 1)
    T('i', strtoul, NULL, NULL, 10)
    T('q', strtoll, "12", NULL, 37)
    T('q', strtoull, NULL, NULL, 10)
    T('q', _strtoi64, "12", NULL, 1)
    T('q', _strtoui64, NULL, NULL, 10)
    T('i', wcstol, NULL, NULL, 10)
    T('i', wcstol, L"12", NULL, 1)
    T('i', wcstoul, L"12", NULL, 37)
    T('q', wcstoll, L"12", NULL, 37)
    T('q', _wcstoi64, NULL, NULL, 10)
    T('q', _wcstoui64, L"12", NULL, 1)
    T('i', atoi, NULL)
    T('i', atol, NULL)
    T('q', _atoi64, NULL)
    T('i', _wtoi, NULL)
    T('i', _wtol, NULL)
    T('q', _wtoi64, NULL)
    T('d', atof, NULL)
    T('d', strtod, NULL, NULL)
    T('d', strtod, "1e999", NULL)
    T('d', wcstod, NULL, NULL)
    T('d', _wtof, NULL)
    T('i', _atodbl, NULL, "1")
    T('i', _atodbl, buf, NULL)
    T('i', _itoa_s, 5, NULL, Z(8), 10)
    T('i', _itoa_s, 5, buf, Z(0), 10)
    T('i', _itoa_s, 12345, buf, Z(3), 10)
    T('i', _itoa_s, -5, buf, Z(2), 10)
    T('i', _itoa_s, 5, buf, Z(8), 1)
    T('i', _itoa_s, 5, buf, Z(8), 37)
    T('p', _itoa, 5, NULL, 10)
    T('p', _itoa, 5, buf, 1)
    T('i', _ltoa_s, 5, NULL, Z(8), 10)
    T('i', _ltoa_s, 12345, buf, Z(3), 10)
    T('i', _ultoa_s, 5, buf, Z(1), 10)
    T('i', _ultoa_s, 5, buf, Z(8), 37)
    T('i', _i64toa_s, Q(5), NULL, Z(8), 10)
    T('i', _i64toa_s, Q(12345), buf, Z(3), 10)
    T('i', _ui64toa_s, Q(5), buf, Z(8), 99)
    T('i', _itow_s, 5, NULL, Z(8), 10)
    T('i', _itow_s, 12345, wbuf, Z(3), 10)
    T('i', _itow_s, 5, wbuf, Z(8), 1)
    T('i', _ltow_s, 5, wbuf, Z(0), 10)
    T('i', _ultow_s, 12345, wbuf, Z(3), 10)
    T('i', _i64tow_s, Q(5), wbuf, Z(1), 10)
    T('i', _ui64tow_s, Q(5), NULL, Z(8), 10)
    T('p', _itow, 5, NULL, 10)
    T('i', _ecvt_s, NULL, Z(8), 1.5, 3, ip, ip)
    T('i', _ecvt_s, buf, Z(2), 1.5, 5, ip, ip)
    T('i', _ecvt_s, buf, Z(8), 1.5, 3, NULL, ip)
    T('i', _fcvt_s, NULL, Z(8), 1.5, 3, ip, ip)
    T('i', _fcvt_s, buf, Z(2), 1.5, 5, ip, ip)
    T('i', _gcvt_s, NULL, Z(8), 1.5, 3)
    T('i', _gcvt_s, buf, Z(2), 1.5, 5)
    T('p', _gcvt, 1.5, 3, NULL)
    T('p', _ecvt, 1.5, 3, NULL, ip)
    T('i', wctomb_s, ip, buf, Z(0), 65)
    T('i', wctomb_s, ip, NULL, Z(4), 65)
    T('i', wctomb_s, ip, buf, Z(1), 0x3042)
    T('i', wctomb, NULL, 65)
    T('i', mbstowcs_s, zp, wbuf, Z(2), "abcdef", Z(6))
    T('i', mbstowcs_s, zp, wbuf, Z(2), "abcdef", Z(-1))
    T('i', mbstowcs_s, zp, NULL, Z(2), "ab", Z(2))
    T('i', mbstowcs_s, zp, wbuf, Z(8), NULL, Z(2))
    T('i', mbstowcs_s, zp, wbuf, Z(0), "ab", Z(2))
    T('i', mbstowcs_s, NULL, NULL, Z(0), "ab", Z(0))
    T('i', wcstombs_s, zp, buf, Z(2), L"abcdef", Z(6))
    T('i', wcstombs_s, zp, buf, Z(2), L"abcdef", Z(-1))
    T('i', wcstombs_s, zp, NULL, Z(2), L"ab", Z(2))
    T('i', wcstombs_s, zp, buf, Z(8), NULL, Z(2))
    T('u', mbstowcs, wbuf, NULL, Z(4))
    T('u', mbstowcs, NULL, NULL, Z(0))
    T('u', wcstombs, buf, NULL, Z(4))
    T('i', wcrtomb_s, zp, buf, Z(0), 65, NULL)
    /* Formatted output and input. */
    T('i', __stdio_common_vfprintf, Q(0), out, NULL, NULL, NULL)
    T('i', __stdio_common_vfprintf, Q(0), NULL, "x", NULL, NULL)
    T('i', __stdio_common_vfprintf_s, Q(0), out, NULL, NULL, NULL)
    T('i', __stdio_common_vfprintf_s, Q(0), NULL, "x", NULL, NULL)
    T('i', __stdio_common_vfprintf_p, Q(0), out, NULL, NULL, NULL)
    T('i', __stdio_common_vfwprintf, Q(0), out, NULL, NULL, NULL)
    T('i', __stdio_common_vfwprintf, Q(0), NULL, L"x", NULL, NULL)
    T('i', __stdio_common_vfwprintf_s, Q(0), out, NULL, NULL, NULL)
    T('i', __stdio_common_vsprintf, Q(0), NULL, Z(4), "x", NULL, NULL)
    T('i', __stdio_common_vsprintf, Q(0), buf, Z(4), NULL, NULL, NULL)
    T('i', __stdio_common_vsprintf, Q(0), buf, Z(4), "abcdef", NULL, NULL)
    T('i', __stdio_common_vsprintf, Q(1), buf, Z(4), "abcdef", NULL, NULL)
    T('i', __stdio_common_vsprintf, Q(2), buf, Z(4), "abcdef", NULL, NULL)
    T('i', __stdio_common_vsprintf, Q(0), NULL, Z(0), "abc", NULL, NULL)
    T('i', __stdio_common_vsprintf, Q(2), NULL, Z(0), NULL, NULL, NULL)
    T('i', __stdio_common_vsprintf, Q(0), buf, Z(8), "a%n", NULL, va_ip)
    T('i', __stdio_common_vsprintf_s, Q(0), NULL, Z(4), "x", NULL, NULL)
    T('i', __stdio_common_vsprintf_s, Q(0), buf, Z(0), "x", NULL, NULL)
    T('i', __stdio_common_vsprintf_s, Q(0), buf, Z(4), NULL, NULL, NULL)
    T('i', __stdio_common_vsprintf_s, Q(0), buf, Z(4), "abcdef", NULL, NULL)
    T('i', __stdio_common_vsnprintf_s, Q(0), buf, Z(4), Z(-1), "abcdef", NULL, NULL)
    T('i', __stdio_common_vsnprintf_s, Q(0), buf, Z(4), Z(6), "abcdef", NULL, NULL)
    T('i', __stdio_common_vsnprintf_s, Q(0), NULL, Z(4), Z(1), "x", NULL, NULL)
    T('i', __stdio_common_vswprintf, Q(0), NULL, Z(4), L"x", NULL, NULL)
    T('i', __stdio_common_vswprintf, Q(0), wbuf, Z(4), NULL, NULL, NULL)
    T('i', __stdio_common_vswprintf, Q(0), wbuf, Z(4), L"abcdef", NULL, NULL)
    T('i', __stdio_common_vswprintf_s, Q(0), wbuf, Z(4), L"abcdef", NULL, NULL)
    T('i', __stdio_common_vswprintf_s, Q(0), NULL, Z(4), L"x", NULL, NULL)
    T('i', __stdio_common_vsnwprintf_s, Q(0), wbuf, Z(4), Z(-1), L"abcdef", NULL, NULL)
    T('i', __stdio_common_vsscanf, Q(0), NULL, Z(-1), "x", NULL, NULL)
    T('i', __stdio_common_vsscanf, Q(0), "x", Z(-1), NULL, NULL, NULL)
    T('i', __stdio_common_vswscanf, Q(0), NULL, Z(-1), L"x", NULL, NULL)
    T('i', __stdio_common_vfscanf, Q(0), NULL, "x", NULL, NULL)
    T('i', __stdio_common_vfscanf, Q(0), fs, NULL, NULL, NULL)
    T('i', printf, NULL)
    T('i', wprintf, NULL)
    T('i', fprintf, out, NULL)
    T('i', fprintf, NULL, "x")
    T('i', fwprintf, NULL, L"x")
    T('i', sprintf, NULL, "x")
    T('i', sprintf, buf, NULL)
    T('i', sprintf, buf, "a%n", ip)
    T('i', _snprintf, buf, Z(4), "abcdef")
    T('i', _snprintf, NULL, Z(4), "x")
    T('i', _snprintf, buf, Z(4), NULL)
    T('i', sprintf_s, buf, Z(4), "abcdef")
    T('i', sprintf_s, NULL, Z(4), "x")
    T('i', sprintf_s, buf, Z(4), NULL)
    T('i', _snprintf_s, buf, Z(4), Z(-1), "abcdef")
    T('i', _snprintf_s, buf, Z(4), Z(6), "abcdef")
    T('i', swprintf_s, wbuf, Z(4), L"abcdef")
    T('i', _snwprintf, NULL, Z(4), L"x")
    T('i', _vsnprintf, buf, Z(4), NULL, NULL)
    T('i', _scprintf, NULL)
    T('i', _vscprintf, NULL, NULL)
    T('i', sscanf, NULL, "x")
    T('i', sscanf, "x", NULL)
    T('i', swscanf, NULL, L"x")
    T('i', fscanf, NULL, "x")
    T('i', _set_output_format, 99)
    /* Streams. */
    T('p', fopen, NULL, "r")
    T('p', fopen, "inv2424.tmp", NULL)
    T('p', fopen, "inv2424.tmp", "z")
    T('p', fopen, "inv2424.tmp", "")
    T('p', fopen, "", "r")
    T('p', fopen, "inv2424.tmp", "rz")
    T('p', fopen, "inv2424.tmp", "r, ccs=bogus")
    T('p', fopen, "inv2424-none.tmp", "r")
    T('p', _wfopen, NULL, L"r")
    T('p', _wfopen, L"inv2424.tmp", NULL)
    T('p', _wfopen, L"inv2424.tmp", L"z")
    T('p', _fsopen, NULL, "r", 0x40)
    T('p', _fsopen, "inv2424.tmp", "z", 0x40)
    T('p', _fsopen, "inv2424.tmp", "r", 0x1234)
    T('p', _wfsopen, NULL, L"r", 0x40)
    T('p', freopen, NULL, "r", fs)
    T('p', freopen, "inv2424.tmp", "z", fs)
    T('p', freopen, "inv2424.tmp", NULL, fs)
    T('p', freopen, "inv2424.tmp", "r", NULL)
    T('i', fopen_s, NULL, "inv2424.tmp", "r")
    T('i', fopen_s, pp, NULL, "r")
    T('i', fopen_s, pp, "inv2424.tmp", NULL)
    T('i', fopen_s, pp, "inv2424.tmp", "z")
    T('i', fopen_s, pp, "inv2424-none.tmp", "r")
    T('i', _wfopen_s, NULL, L"inv2424.tmp", L"r")
    T('i', _wfopen_s, pp, NULL, L"r")
    T('i', _wfopen_s, pp, L"inv2424.tmp", L"z")
    T('i', freopen_s, NULL, "inv2424.tmp", "r", fs)
    T('i', freopen_s, pp, "inv2424.tmp", "z", fs)
    T('i', freopen_s, pp, "inv2424.tmp", "r", NULL)
    T('p', _fdopen, -1, "r")
    T('p', _fdopen, fd, NULL)
    T('p', _fdopen, fd, "z")
    T('p', _fdopen, closed, "r")
    T('p', _fdopen, 9999, "r")
    T('p', _wfdopen, -1, L"r")
    T('i', tmpfile_s, NULL)
    T('i', tmpnam_s, NULL, Z(8))
    T('i', tmpnam_s, buf, Z(2))
    T('i', _wtmpnam_s, NULL, Z(8))
    T('i', fclose, NULL)
    T('i', fflush, NULL)
    T('i', _fclose_nolock, NULL)
    T('i', fgetc, NULL)
    T('i', getc, NULL)
    T('i', fputc, 65, NULL)
    T('i', putc, 65, NULL)
    T('i', ungetc, 65, NULL)
    T('i', fgetwc, NULL)
    T('i', fputwc, 65, NULL)
    T('i', ungetwc, 65, NULL)
    T('p', fgets, NULL, 4, fs)
    T('p', fgets, buf, 0, fs)
    T('p', fgets, buf, -1, fs)
    T('p', fgets, buf, 4, NULL)
    T('i', fputs, NULL, fs)
    T('i', fputs, "a", NULL)
    T('i', puts, NULL)
    T('p', fgetws, NULL, 4, fs)
    T('p', fgetws, wbuf, 4, NULL)
    T('i', fputws, NULL, fs)
    T('i', fputws, L"a", NULL)
    T('i', _putws, NULL)
    T('u', fread, NULL, Z(1), Z(4), fs)
    T('u', fread, buf, Z(1), Z(4), NULL)
    T('u', fread, NULL, Z(0), Z(4), fs)
    T('u', fread, NULL, Z(1), Z(0), NULL)
    T('u', fread_s, NULL, Z(4), Z(1), Z(4), fs)
    T('u', fread_s, buf, Z(2), Z(1), Z(4), fs)
    T('u', fread_s, buf, Z(8), Z(1), Z(4), NULL)
    T('u', _fread_nolock, NULL, Z(1), Z(4), fs)
    T('u', fwrite, NULL, Z(1), Z(4), fs)
    T('u', fwrite, "ab", Z(1), Z(2), NULL)
    T('u', fwrite, NULL, Z(0), Z(4), fs)
    T('u', fwrite, NULL, Z(1), Z(0), NULL)
    T('u', _fwrite_nolock, NULL, Z(1), Z(4), fs)
    T('i', fseek, NULL, 0, 0)
    T('i', fseek, fs, 0, 99)
    T('i', _fseeki64, NULL, Q(0), 0)
    T('i', _fseeki64, fs, Q(0), 99)
    T('i', ftell, NULL)
    T('q', _ftelli64, NULL)
    T('v', rewind, NULL)
    T('v', clearerr, NULL)
    T('i', clearerr_s, NULL)
    T('i', feof, NULL)
    T('i', ferror, NULL)
    T('i', _fileno, NULL)
    T('i', fgetpos, NULL, buf)
    T('i', fgetpos, fs, NULL)
    T('i', fsetpos, NULL, buf)
    T('i', fsetpos, fs, NULL)
    T('i', setvbuf, NULL, NULL, 4, Z(0))
    T('i', setvbuf, fs, NULL, 99, Z(0))
    T('i', setvbuf, fs, NULL, 0, Z(1))
    T('i', setvbuf, fs, NULL, 0, Z(0))
    T('i', setvbuf, fs, NULL, 0, Z(0x80000000))
    T('i', setvbuf, fs, NULL, 4, Z(0))
    T('v', setbuf, NULL, NULL)
    T('i', _getw, NULL)
    T('i', _putw, 1, NULL)
    T('p', gets_s, NULL, Z(4))
    T('p', gets_s, buf, Z(0))
    T('i', _setmaxstdio, 1)
    T('i', _setmaxstdio, 100000)
    T('i', _setmaxstdio, 2048)
    T('i', _get_stream_buffer_pointers, NULL, NULL, NULL, NULL)
    T('i', _get_fmode, NULL)
    T('i', _set_fmode, 1)
    T('i', _set_fmode, 0x8000)
    T('i', _cputs, NULL)
    T('i', _cputws, NULL)
    T('i', _cgets_s, NULL, Z(4), zp)
    /* Descriptors. */
    T('i', _close, -1)
    T('i', _close, -2)
    T('i', _close, 9999)
    T('i', _close, closed)
    T('i', _close, 0x7fffffff)
    T('i', _read, -1, buf, 4)
    T('i', _read, -2, buf, 4)
    T('i', _read, 9999, buf, 4)
    T('i', _read, closed, buf, 4)
    T('i', _read, fd, NULL, 4)
    T('i', _read, fd, buf, -1)
    T('i', _read, fd, NULL, 0)
    T('i', _write, -1, "a", 1)
    T('i', _write, -2, "a", 1)
    T('i', _write, 9999, "a", 1)
    T('i', _write, closed, "a", 1)
    T('i', _write, fd, NULL, 1)
    T('i', _write, fd, NULL, 0)
    T('i', _lseek, -1, 0, 0)
    T('i', _lseek, -2, 0, 0)
    T('i', _lseek, closed, 0, 0)
    T('i', _lseek, 9999, 0, 0)
    T('i', _lseek, fd, 0, 99)
    T('i', _lseek, fd, -5, 0)
    T('q', _lseeki64, -1, Q(0), 0)
    T('q', _lseeki64, closed, Q(0), 0)
    T('q', _lseeki64, fd, Q(0), 99)
    T('q', _lseeki64, fd, Q(-5), 0)
    T('i', _tell, -1)
    T('i', _tell, closed)
    T('q', _telli64, -1)
    T('q', _telli64, closed)
    T('i', _commit, -1)
    T('i', _commit, closed)
    T('i', _commit, 9999)
    T('i', _dup, -1)
    T('i', _dup, closed)
    T('i', _dup, 9999)
    T('i', _dup2, -1, 5)
    T('i', _dup2, closed, 5)
    T('i', _dup2, 9999, 5)
    T('i', _dup2, fd, -1)
    T('i', _dup2, fd, 9999)
    T('i', _eof, -1)
    T('i', _eof, closed)
    T('i', _eof, 9999)
    T('i', _filelength, -1)
    T('i', _filelength, closed)
    T('q', _filelengthi64, -1)
    T('q', _filelengthi64, closed)
    T('i', _isatty, -1)
    T('i', _isatty, -2)
    T('i', _isatty, closed)
    T('i', _isatty, 9999)
    T('i', _setmode, -1, 0x8000)
    T('i', _setmode, -2, 0x8000)
    T('i', _setmode, closed, 0x8000)
    T('i', _setmode, 9999, 0x8000)
    T('i', _setmode, fd, 0)
    T('i', _setmode, fd, 0x12345)
    T('h', _get_osfhandle, -1)
    T('h', _get_osfhandle, -2)
    T('h', _get_osfhandle, closed)
    T('h', _get_osfhandle, 9999)
    T('i', _open_osfhandle, Z(-1), 0)
    T('i', _open_osfhandle, Z(0), 0)
    T('i', _locking, -1, 0, 1)
    T('i', _locking, closed, 0, 1)
    T('i', _locking, fd, 99, 1)
    T('i', _chsize, -1, 0)
    T('i', _chsize, closed, 0)
    T('i', _chsize, fd, -1)
    T('i', _chsize_s, -1, Q(0))
    T('i', _chsize_s, closed, Q(0))
    T('i', _chsize_s, fd, Q(-1))
    T('i', _umask_s, 0x1234, ip)
    T('i', _umask_s, 0, NULL)
    T('i', _umask, 0x1234)
    T('i', _pipe, NULL, 512, 0)
    T('i', _fstat64, -1, buf)
    T('i', _fstat64, -2, buf)
    T('i', _fstat64, closed, buf)
    T('i', _fstat64, 9999, buf)
    T('i', _fstat64, fd, NULL)
    T('i', _fstat64i32, -1, buf)
    T('i', _fstat32, closed, buf)
    T('i', _stat64, NULL, buf)
    T('i', _stat64, "inv2424.tmp", NULL)
    T('i', _stat64i32, NULL, buf)
    T('i', _wstat64, NULL, buf)
    T('i', _wstat64, L"inv2424.tmp", NULL)
    T('i', _futime64, -1, NULL)
    T('i', _futime64, closed, NULL)
    T('i', _futime32, -1, NULL)
    T('i', _utime64, NULL, NULL)
    T('i', _wutime64, NULL, NULL)
    /* Files and folders by name. */
    T('i', _access, NULL, 0)
    T('i', _access, "inv2424.tmp", 99)
    T('i', _access_s, NULL, 0)
    T('i', _access_s, "inv2424.tmp", 99)
    T('i', _waccess, NULL, 0)
    T('i', _waccess_s, NULL, 0)
    T('i', _chmod, NULL, 0x80)
    T('i', _wchmod, NULL, 0x80)
    T('i', _unlink, NULL)
    T('i', _wunlink, NULL)
    T('i', remove, NULL)
    T('i', _wremove, NULL)
    T('i', rename, NULL, "a")
    T('i', rename, "inv2424-none.tmp", NULL)
    T('i', _wrename, NULL, L"a")
    T('i', _mkdir, NULL)
    T('i', _wmkdir, NULL)
    T('i', _rmdir, NULL)
    T('i', _chdir, NULL)
    T('i', _wchdir, NULL)
    T('i', _chdrive, 0)
    T('i', _chdrive, 99)
    T('p', _getcwd, buf, 1)
    T('p', _getcwd, buf, 0)
    T('p', _getcwd, buf, -1)
    T('p', _getdcwd, 99, buf, 60)
    T('p', _getdcwd, 0, buf, 1)
    T('p', _getdcwd, 0, buf, 0)
    T('p', _wgetcwd, wbuf, 1)
    T('p', _wgetcwd, wbuf, 0)
    T('p', _wgetdcwd, 99, wbuf, 30)
    T('p', _wgetdcwd, 0, wbuf, 1)
    T('p', _fullpath, buf, "x", Z(2))
    T('p', _fullpath, buf, NULL, Z(2))
    T('p', _wfullpath, wbuf, L"x", Z(2))
    T('i', _open, NULL, 0)
    T('i', _open, "inv2424.tmp", 3)
    T('i', _open, "inv2424-new.tmp", 0x0102, 0x1234)
    T('i', _wopen, NULL, 0)
    T('i', _creat, NULL, 0x80)
    T('i', _sopen_s, NULL, "inv2424.tmp", 0, 0x40, 0)
    T('i', _sopen_s, ip, NULL, 0, 0x40, 0)
    T('i', _sopen_s, ip, "inv2424-new.tmp", 0x0102, 0x40, 0x1234)
    T('i', _sopen_s, ip, "inv2424.tmp", 0, 0x1234, 0)
    T('i', _wsopen_s, ip, NULL, 0, 0x40, 0)
    T('p', _mktemp, NULL)
    T('p', _mktemp, str)
    T('i', _mktemp_s, NULL, Z(8))
    T('i', _mktemp_s, str, Z(4))
    T('i', _mktemp_s, buf, Z(4))
    T('p', _wmktemp, NULL)
    T('p', _wmktemp, wstr)
    T('i', _wmktemp_s, NULL, Z(8))
    T('i', _makepath_s, NULL, Z(8), NULL, NULL, "a", NULL)
    T('i', _makepath_s, buf, Z(0), NULL, NULL, "a", NULL)
    T('i', _makepath_s, buf, Z(2), NULL, NULL, "abcdef", NULL)
    T('i', _wmakepath_s, wbuf, Z(2), NULL, NULL, L"abcdef", NULL)
    T('i', _splitpath_s, NULL, NULL, Z(0), NULL, Z(0), NULL, Z(0), NULL, Z(0))
    T('i', _splitpath_s, "c:\\dir\\file.ext", NULL, Z(0), NULL, Z(0), buf, Z(2), NULL, Z(0))
    T('i', _splitpath_s, "a", NULL, Z(2), NULL, Z(0), NULL, Z(0), NULL, Z(0))
    T('i', _splitpath_s, "a", buf, Z(0), NULL, Z(0), NULL, Z(0), NULL, Z(0))
    T('i', _wsplitpath_s, NULL, NULL, Z(0), NULL, Z(0), NULL, Z(0), NULL, Z(0))
    T('i', _wsplitpath_s, L"c:\\dir\\file.ext", NULL, Z(0), NULL, Z(0), wbuf, Z(2), NULL, Z(0))
    T('v', _searchenv, NULL, "PATH", buf)
    T('v', _searchenv, "cmd.exe", NULL, buf)
    T('v', _searchenv, "cmd.exe", "PATH", NULL)
    T('i', _searchenv_s, NULL, "PATH", buf, Z(60))
    T('i', _searchenv_s, "cmd.exe", NULL, buf, Z(60))
    T('i', _searchenv_s, "cmd.exe", "PATH", NULL, Z(0))
    T('i', _searchenv_s, "cmd.exe", "PATH", buf, Z(0))
    T('i', _searchenv_s, "cmd.exe", "PATH", buf, Z(2))
    T('i', _searchenv_s, "inv2424-none.exe", "PATH", buf, Z(60))
    T('i', _wsearchenv_s, NULL, L"PATH", wbuf, Z(30))
    T('i', _wsearchenv_s, L"cmd.exe", L"PATH", wbuf, Z(2))
    /* The environment. */
    T('i', _putenv, NULL)
    T('i', _putenv, "INV2424NOEQ")
    T('i', _putenv, "=x")
    T('i', _wputenv, NULL)
    T('i', _wputenv, L"INV2424NOEQ")
    T('i', _putenv_s, NULL, "x")
    T('i', _putenv_s, "INV2424", NULL)
    T('i', _putenv_s, "", "x")
    T('i', _putenv_s, "A=B", "x")
    T('i', _wputenv_s, NULL, L"x")
    T('i', _wputenv_s, L"INV2424", NULL)
    T('p', getenv, NULL)
    T('p', getenv, "")
    T('p', _wgetenv, NULL)
    T('i', getenv_s, NULL, buf, Z(8), "PATH")
    T('i', getenv_s, zp, NULL, Z(8), "PATH")
    T('i', getenv_s, zp, buf, Z(0), "PATH")
    T('i', getenv_s, zp, buf, Z(2), "PATH")
    T('i', getenv_s, zp, buf, Z(8), NULL)
    T('i', getenv_s, zp, NULL, Z(0), "PATH")
    T('i', getenv_s, zp, NULL, Z(0), NULL)
    T('i', _wgetenv_s, zp, NULL, Z(8), L"PATH")
    T('i', _wgetenv_s, zp, wbuf, Z(2), L"PATH")
    T('i', _dupenv_s, NULL, zp, "PATH")
    T('i', _dupenv_s, pp, zp, NULL)
    T('i', _dupenv_s, pp, NULL, "PATH")
    T('i', _wdupenv_s, NULL, zp, L"PATH")
    T('i', _get_environ, NULL)
    T('i', _get_wenviron, NULL)
    T('i', _get_pgmptr, NULL)
    T('i', _get_wpgmptr, NULL)
    /* Time. */
    T('p', _gmtime64, NULL)
    T('p', _gmtime64, tneg)
    T('p', _gmtime64, tbig)
    T('p', _gmtime32, NULL)
    T('p', _gmtime32, tneg)
    T('p', _localtime64, NULL)
    T('p', _localtime64, tneg)
    T('p', _localtime64, tbig)
    T('p', _localtime32, NULL)
    T('p', _localtime32, tneg)
    T('p', gmtime, NULL)
    T('p', localtime, tneg)
    T('i', _gmtime64_s, NULL, t0)
    T('i', _gmtime64_s, buf, NULL)
    T('i', _gmtime64_s, buf, tneg)
    T('i', _gmtime64_s, buf, tbig)
    T('i', _gmtime32_s, NULL, t0)
    T('i', _gmtime32_s, buf, NULL)
    T('i', _gmtime32_s, buf, tneg)
    T('i', _localtime64_s, NULL, t0)
    T('i', _localtime64_s, buf, NULL)
    T('i', _localtime64_s, buf, tneg)
    T('i', _localtime32_s, NULL, t0)
    T('i', _localtime32_s, buf, NULL)
    T('i', _localtime32_s, buf, tneg)
    T('p', _ctime64, NULL)
    T('p', _ctime64, tneg)
    T('p', _ctime32, NULL)
    T('p', _ctime32, tneg)
    T('p', _wctime64, NULL)
    T('i', _ctime64_s, NULL, Z(30), t0)
    T('i', _ctime64_s, buf, Z(0), t0)
    T('i', _ctime64_s, buf, Z(4), t0)
    T('i', _ctime64_s, buf, Z(30), NULL)
    T('i', _ctime64_s, buf, Z(30), tneg)
    T('i', _ctime32_s, NULL, Z(30), t0)
    T('i', _ctime32_s, buf, Z(4), t0)
    T('i', _ctime32_s, buf, Z(30), tneg)
    T('i', _wctime64_s, NULL, Z(30), t0)
    T('p', asctime, NULL)
    T('p', asctime, tmbad)
    T('p', _wasctime, NULL)
    T('i', asctime_s, NULL, Z(30), tmv)
    T('i', asctime_s, buf, Z(0), tmv)
    T('i', asctime_s, buf, Z(4), tmv)
    T('i', asctime_s, buf, Z(30), NULL)
    T('i', asctime_s, buf, Z(30), tmbad)
    T('i', _wasctime_s, NULL, Z(30), tmv)
    T('q', _mktime64, NULL)
    T('q', _mkgmtime64, NULL)
    T('i', _mktime32, NULL)
    T('u', strftime, NULL, Z(8), "%Y", tmv)
    T('u', strftime, buf, Z(0), "%Y", tmv)
    T('u', strftime, buf, Z(8), NULL, tmv)
    T('u', strftime, buf, Z(8), "%Y", NULL)
    T('u', strftime, buf, Z(8), "abc", NULL)
    T('u', strftime, buf, Z(2), "%Y", tmv)
    T('u', strftime, buf, Z(30), "%Q", tmv)
    T('u', strftime, buf, Z(30), "%A", tmbad)
    T('u', wcsftime, NULL, Z(8), L"%Y", tmv)
    T('u', wcsftime, wbuf, Z(2), L"%Y", tmv)
    T('u', wcsftime, wbuf, Z(30), L"%Q", tmv)
    T('i', _strtime_s, NULL, Z(9))
    T('i', _strtime_s, buf, Z(0))
    T('i', _strtime_s, buf, Z(4))
    T('i', _strdate_s, NULL, Z(9))
    T('i', _strdate_s, buf, Z(4))
    T('i', _wstrtime_s, NULL, Z(9))
    T('i', _wstrtime_s, wbuf, Z(4))
    T('i', _wstrdate_s, NULL, Z(9))
    T('i', _wstrdate_s, wbuf, Z(4))
    T('p', _strtime, NULL)
    T('p', _strdate, NULL)
    T('p', _wstrdate, NULL)
    T('i', _get_timezone, NULL)
    T('i', _get_daylight, NULL)
    T('i', _get_dstbias, NULL)
    T('i', _get_tzname, NULL, buf, Z(30), 0)
    T('i', _get_tzname, zp, buf, Z(30), 5)
    T('i', _get_tzname, zp, buf, Z(1), 0)
    T('i', _get_tzname, zp, NULL, Z(8), 0)
    T('i', _get_tzname, zp, NULL, Z(0), 0)
    T('v', _ftime64, NULL)
    T('i', _ftime64_s, NULL)
    /* Processes, threads, sorting, memory, locales and the rest. */
    T('i', _get_errno, NULL)
    T('i', _get_doserrno, NULL)
    T('p', signal, 99, NULL)
    T('p', signal, 9, NULL)
    T('i', raise, 99)
    T('h', _beginthread, NULL, 0, NULL)
    T('h', _beginthreadex, NULL, 0, NULL, NULL, 0, NULL)
    T('h', _spawnv, 0, NULL, NULL)
    T('h', _spawnv, 0, "cmd.exe", NULL)
    T('h', _spawnv, 0, "", pp0)
    T('h', _spawnv, 0, "cmd.exe", pp0)
    T('h', _wspawnv, 0, NULL, NULL)
    T('h', _execv, NULL, NULL)
    T('h', _wexecv, NULL, NULL)
    T('p', _popen, NULL, "r")
    T('p', _popen, "cmd /c exit", NULL)
    T('p', _popen, "cmd /c exit", "z")
    T('p', _wpopen, NULL, L"r")
    T('i', _pclose, NULL)
    T('h', _cwait, NULL, Z(-1), 0)
    T('v', qsort, NULL, Z(2), Z(4), cb)
    T('v', qsort, buf, Z(2), Z(4), NULL)
    T('v', qsort, buf, Z(2), Z(0), cb)
    T('v', qsort, NULL, Z(0), Z(4), cb)
    T('v', qsort_s, NULL, Z(2), Z(4), cb, NULL)
    T('v', qsort_s, buf, Z(2), Z(4), NULL, NULL)
    T('p', bsearch, NULL, buf, Z(2), Z(4), cb)
    T('p', bsearch, "a", NULL, Z(2), Z(4), cb)
    T('p', bsearch, "a", buf, Z(2), Z(0), cb)
    T('p', bsearch, "a", buf, Z(2), Z(4), NULL)
    T('p', bsearch, "a", NULL, Z(0), Z(4), cb)
    T('p', bsearch_s, "a", NULL, Z(2), Z(4), cb, NULL)
    T('p', _lfind, NULL, buf, ip, 4, cb)
    T('p', _lfind, "a", NULL, ip, 4, cb)
    T('p', _lfind, "a", buf, NULL, 4, cb)
    T('p', _lfind, "a", buf, ip, 4, NULL)
    T('p', _lsearch, "a", NULL, ip, 4, cb)
    T('u', _msize, NULL)
    T('p', _aligned_malloc, Z(16), Z(3))
    T('p', _aligned_malloc, Z(16), Z(0))
    T('p', _aligned_realloc, NULL, Z(16), Z(3))
    T('u', _aligned_msize, NULL, Z(16), Z(0))
    T('p', _expand, NULL, Z(4))
    T('p', calloc, Z(-1), Z(2))
    T('p', malloc, Z(-1))
    T('p', realloc, NULL, Z(-1))
    T('p', _recalloc, NULL, Z(-1), Z(2))
    T('i', _heapwalk, NULL)
    T('i', rand_s, NULL)
    T('i', _set_error_mode, 99)
    T('i', _set_new_mode, 99)
    T('p', setlocale, 99, "C")
    T('p', setlocale, -1, NULL)
    T('p', setlocale, 0, "bogus-locale-name")
    T('p', _wsetlocale, 99, L"C")
    T('p', _create_locale, 99, "C")
    T('p', _create_locale, 0, NULL)
    T('i', _configthreadlocale, 99)
    T('i', _setmbcp, 12345678)
    T('i', _register_onexit_function, NULL, NULL)
    T('i', _execute_onexit_table, NULL)
    T('i', _initialize_onexit_table, NULL)
    T('i', _configure_narrow_argv, 99)
    T('i', _configure_wide_argv, 99)
    T('i', _crt_atexit, NULL)
    T('i', _controlfp_s, ip, 0x800, 0x800)
    T('i', _controlfp_s, NULL, 0, 0)
    }
}

enum { COUNT = __COUNTER__ - FIRST };

/* ── One case ── */

static void show_pointer(char *to, intptr_t p)
{
    if (!p) strcpy(to, "NULL");
    else if ((void *)p == (void *)buf) strcpy(to, "buf");
    else if ((void *)p == (void *)str) strcpy(to, "str");
    else if ((void *)p == (void *)wbuf) strcpy(to, "wbuf");
    else if ((void *)p == (void *)wstr) strcpy(to, "wstr");
    else if (p == -1) strcpy(to, "-1");
    else strcpy(to, "ptr");
}

static int guarded(int n)
{
    __try {
        run(n, 0);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return (int)GetExceptionCode();
    }
    return 0;
}

static void one(char mode, int n)
{
    char ret[64], line[1024];
    const unsigned char *b = (const unsigned char *)buf, *s = (const unsigned char *)str;
    unsigned fault;
    int e, d;
    run(n, 1);
    if (!label)
        return;
    prepare();
    if (mode == 'h') {
        SetHandler set = (SetHandler)get("_set_invalid_parameter_handler");
        if (!set) {
            printf("inv %s %c %d %s: no handler to set\n", dll, mode, n, label);
            return;
        }
        set(on_invalid);
    }
    if (mode == 'f') {
        AddVectoredExceptionHandler(1, vectored);
        SetUnhandledExceptionFilter(unhandled);
    }
    *errno_() = 0;
    if (doserrno_)
        *doserrno_() = 0;
    fault = (unsigned)guarded(n);
    e = *errno_();
    d = doserrno_ ? *doserrno_() : -1;
    if (absent) {
        printf("inv %s %c %d %s: absent\n", dll, mode, n, label);
        return;
    }
    switch (kind) {
    case 'i': sprintf(ret, "%d", (int)rp); break;
    case 'p': show_pointer(ret, rp); break;
    case 'h': if (rp >= -16 && rp <= 16) sprintf(ret, "%d", (int)rp); else strcpy(ret, "other"); break;
    case 'u': if ((size_t)rp == (size_t)-1) strcpy(ret, "-1"); else sprintf(ret, "%Iu", (size_t)rp); break;
    case 'q': sprintf(ret, "%lld", rq); break;
    case 'd': sprintf(ret, "%.17g", rd); break;
    default: strcpy(ret, "void"); break;
    }
    sprintf(line,
            "inv %s %c %d %s: ret=%s errno=%d dos=%d invalid=%d eih=%d args=%s buf=%02x%02x%02x%02x str=%02x%02x%02x%02x%02x%02x "
            "wbuf=%04x,%04x wstr=%04x,%04x,%04x,%04x,%04x ip=%d zp=%Iu pp=%s fault=%x\n",
            dll, mode, n, label, ret, e, d, invalid, eih, hargs, b[0], b[1], b[2], b[3], s[0], s[1], s[2], s[3], s[4], s[5],
            wbuf[0], wbuf[1], wstr[0], wstr[1], wstr[2], wstr[3], wstr[4], ipv, zpv,
            ppv == NULL ? "NULL" : ppv == (void *)(intptr_t)0x11 ? "kept" : "set", fault);
    fputs(line, stdout);
}

/* ── The parent: each case in a process of its own ── */

static char self[MAX_PATH];

static HANDLE start(const char *args, DWORD flags, PROCESS_INFORMATION *pi)
{
    char cmd[2 * MAX_PATH];
    STARTUPINFOA si;
    SECURITY_ATTRIBUTES sa = { sizeof sa, NULL, TRUE };
    HANDLE nul = CreateFileA("NUL", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, &sa, OPEN_EXISTING, 0, NULL);
    HANDLE o = GetStdHandle(STD_OUTPUT_HANDLE);
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdInput = nul;
    si.hStdOutput = o;
    si.hStdError = o;
    SetHandleInformation(o, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
    sprintf(cmd, "\"%s\" %s", self, args);
    if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, flags, NULL, NULL, &si, pi)) {
        printf("CreateProcess failed (%lu): %s\n", GetLastError(), cmd);
        CloseHandle(nul);
        return NULL;
    }
    CloseHandle(nul);
    return pi->hProcess;
}

static void child(char mode, int n)
{
    char args[100];
    PROCESS_INFORMATION pi;
    DWORD code = 0;
    sprintf(args, "one %s %c %d", dll, mode, n);
    run(n, 1);
    if (!start(args, 0, &pi))
        return;
    if (WaitForSingleObject(pi.hProcess, 20000) != WAIT_OBJECT_0) {
        TerminateProcess(pi.hProcess, 0x7e57);
        WaitForSingleObject(pi.hProcess, 5000);
        printf("exit %s %c %d %s=timeout\n", dll, mode, n, label);
    } else {
        GetExitCodeProcess(pi.hProcess, &code);
        printf("exit %s %c %d %s=%lx\n", dll, mode, n, label, code);
    }
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
}

/* Case N without handler, this program its debugger: the exceptions it
 * is told of. */
static void debugged(int n)
{
    char args[100];
    PROCESS_INFORMATION pi;
    DEBUG_EVENT ev;
    sprintf(args, "one %s n %d", dll, n);
    run(n, 1);
    if (!start(args, DEBUG_ONLY_THIS_PROCESS, &pi))
        return;
    for (;;) {
        DWORD go = DBG_CONTINUE;
        if (!WaitForDebugEvent(&ev, 20000)) {
            TerminateProcess(pi.hProcess, 0x7e57);
            printf("debug %s %d %s: timeout\n", dll, n, label);
            break;
        }
        if (ev.dwDebugEventCode == EXCEPTION_DEBUG_EVENT) {
            EXCEPTION_RECORD *r = &ev.u.Exception.ExceptionRecord;
            if (r->ExceptionCode != 0x80000003 && r->ExceptionCode != 0x4000001F) {
                printf("debug %s %d %s: exception code=%lx flags=%lx first=%lu parameters=%lu first parameter=%Ix\n", dll, n, label,
                       r->ExceptionCode, r->ExceptionFlags, ev.u.Exception.dwFirstChance, r->NumberParameters,
                       r->NumberParameters ? (size_t)r->ExceptionInformation[0] : 0);
                go = DBG_EXCEPTION_NOT_HANDLED;
            }
        } else if (ev.dwDebugEventCode == CREATE_PROCESS_DEBUG_EVENT) {
            CloseHandle(ev.u.CreateProcessInfo.hFile);
        } else if (ev.dwDebugEventCode == LOAD_DLL_DEBUG_EVENT) {
            CloseHandle(ev.u.LoadDll.hFile);
        } else if (ev.dwDebugEventCode == EXIT_PROCESS_DEBUG_EVENT) {
            printf("debug %s %d %s: exit=%lx\n", dll, n, label, ev.u.ExitProcess.dwExitCode);
            ContinueDebugEvent(ev.dwProcessId, ev.dwThreadId, DBG_CONTINUE);
            break;
        }
        ContinueDebugEvent(ev.dwProcessId, ev.dwThreadId, go);
    }
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
}

static void some(void)
{
    static const char *const wanted[] = {
        "strcpy_s(NULL, Z(4), \"ab\")", "_close(-1)", "_invalid_parameter_noinfo()", "_invalid_parameter_noinfo_noreturn()",
        "_invoke_watson(NULL, NULL, NULL, 0, Z(0))", "_invalid_parameter(NULL, NULL, NULL, 0, Z(0))",
    };
    int n, i;
    for (n = 0; n < COUNT; n++) {
        run(n, 1);
        for (i = 0; i < (int)(sizeof wanted / sizeof wanted[0]); i++) {
            if (!strcmp(label, wanted[i])) {
                child('f', n);
                debugged(n);
            }
        }
    }
}

/* ── The process's handler and the thread's ── */

static int ran_a, ran_b;
static void __cdecl handler_a(const wchar_t *e, const wchar_t *f, const wchar_t *file, unsigned line, uintptr_t r)
{
    (void)e; (void)f; (void)file; (void)line; (void)r;
    ran_a++;
}
static void __cdecl handler_b(const wchar_t *e, const wchar_t *f, const wchar_t *file, unsigned line, uintptr_t r)
{
    (void)e; (void)f; (void)file; (void)line; (void)r;
    ran_b++;
}

static const char *which(Handler h)
{
    return h == NULL ? "NULL" : h == handler_a ? "A" : h == handler_b ? "B" : "another";
}

static FP bad;
static void bad_call(const char *what)
{
    int r;
    ran_a = ran_b = 0;
    *errno_() = 0;
    r = (int)bad(NULL, Z(0), NULL);
    printf("handlers %s %s: strcpy_s(NULL, 0, NULL)=%d errno=%d A ran %d B ran %d\n", dll, what, r, *errno_(), ran_a, ran_b);
}

static GetHandler get_process, get_thread;
static DWORD WINAPI other_thread(void *arg)
{
    (void)arg;
    printf("handlers %s another thread: process=%s thread=%s\n", dll, which(get_process()), which(get_thread()));
    bad_call("another thread");
    return 0;
}

static void handlers(void)
{
    SetHandler set_process = (SetHandler)get("_set_invalid_parameter_handler");
    SetHandler set_thread = (SetHandler)get("_set_thread_local_invalid_parameter_handler");
    HANDLE t;
    get_process = (GetHandler)get("_get_invalid_parameter_handler");
    get_thread = (GetHandler)get("_get_thread_local_invalid_parameter_handler");
    bad = (FP)get("strcpy_s");
    printf("handlers %s exported: set=%d get=%d set thread=%d get thread=%d\n", dll, set_process != NULL, get_process != NULL,
           set_thread != NULL, get_thread != NULL);
    if (!set_process || !get_process || !set_thread || !get_thread || !bad)
        return;
    printf("handlers %s at first: process=%s thread=%s\n", dll, which(get_process()), which(get_thread()));
    printf("handlers %s set process A: before=%s\n", dll, which(set_process(handler_a)));
    printf("handlers %s then: process=%s thread=%s\n", dll, which(get_process()), which(get_thread()));
    bad_call("process A");
    printf("handlers %s set thread B: before=%s\n", dll, which(set_thread(handler_b)));
    printf("handlers %s then: process=%s thread=%s\n", dll, which(get_process()), which(get_thread()));
    bad_call("process A, thread B");
    t = CreateThread(NULL, 0, other_thread, NULL, 0, NULL);
    WaitForSingleObject(t, 10000);
    CloseHandle(t);
    printf("handlers %s set process NULL: before=%s\n", dll, which(set_process(NULL)));
    bad_call("process NULL, thread B");
    printf("handlers %s set process B: before=%s\n", dll, which(set_process(handler_b)));
    printf("handlers %s set thread A: before=%s\n", dll, which(set_thread(handler_a)));
    bad_call("process B, thread A");
    printf("handlers %s set thread NULL: before=%s\n", dll, which(set_thread(NULL)));
    printf("handlers %s then: process=%s thread=%s\n", dll, which(get_process()), which(get_thread()));
    bad_call("process B, thread NULL");
}

int main(int argc, char **argv)
{
    const char *what;
    if (argc < 3)
        return 2;
    what = argv[1];
    dll = argv[2];
    setvbuf(stdout, NULL, _IONBF, 0);
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
    GetModuleFileNameA(NULL, self, sizeof self);
    crt = LoadLibraryA(dll);
    if (!crt) {
        printf("%s %s: not loaded (%lu)\n", what, dll, GetLastError());
        return 1;
    }
    errno_ = (Errno)get("_errno");
    doserrno_ = (Errno)get("__doserrno");
    if (!errno_)
        return 1;
    if (!strcmp(what, "all") && argc > 3) {
        char dir[40];
        int n;
        sprintf(dir, "w%c%c%d", dll[0], argv[3][0], (int)sizeof(void *) * 8);
        CreateDirectoryA(dir, NULL);
        SetCurrentDirectoryA(dir);
        printf("all %s %c: %d cases\n", dll, argv[3][0], (int)COUNT);
        for (n = 0; n < COUNT; n++)
            child(argv[3][0], n);
    } else if (!strcmp(what, "one") && argc > 4) {
        one(argv[3][0], atoi(argv[4]));
        fflush(stdout);
        TerminateProcess(GetCurrentProcess(), 0);
    } else if (!strcmp(what, "some")) {
        some();
    } else if (!strcmp(what, "handlers")) {
        handlers();
    } else {
        return 2;
    }
    fflush(stdout);
    return 0;
}
