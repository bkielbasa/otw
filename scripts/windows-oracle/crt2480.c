/* What ucrtbase.dll and msvcrt.dll answer for the C runtime functions
 * #2480 added and the calls #2479 left open: each function with inputs it
 * takes and inputs at the edge of what it refuses.
 *
 *   crt2480 all DLL MODE      every case, each in a child process
 *   crt2480 one DLL MODE N    case N (what `all` starts)
 *
 * MODE: h (a handler set with _set_invalid_parameter_handler) or n (none:
 * MSVCRT has none to set).
 *
 * A case prints
 *   crt DLL MODE N CALL: ret= errno= dos= invalid= eih= buf= str= wbuf=
 *       wstr= up= wup= ip= ip2= zp= pp= arr= un= np= [text=] [wtext=]
 *       [msize=] [file=] [biglen=] [extra=] fault=
 * the answer, errno and _doserrno after, how often the handler ran and
 * errno as it first read it, and the scratch values after: the buffers as
 * hex with the fill they started with ('x') cut from their ends. The
 * parent prints `exit DLL MODE N CALL=CODE` after each child.
 *
 * Build: cl /nologo /W3 /MT crt2480.c    (x64 and x86)
 * The functions are called through GetProcAddress, so one build measures
 * both runtimes.
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>

#pragma warning(disable : 4113 4047 4024 4133 4020 4029 4305 4244)

typedef intptr_t (__cdecl *FP)();
typedef __int64 (__cdecl *FQ)();
typedef double (__cdecl *FD)();
typedef int *(__cdecl *Errno)(void);
typedef void (__cdecl *Handler)(const wchar_t *, const wchar_t *, const wchar_t *, unsigned, uintptr_t);
typedef Handler (__cdecl *SetHandler)(Handler);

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

static char buf[64], str[64], up[64], big[300];
static char *str1 = str + 1;
static wchar_t wbuf[32], wstr[32], wup[32], wbig[300];
static int ipv, *ip = &ipv, ip2v, *ip2 = &ip2v;
static size_t zpv, *zp = &zpv;
static void *ppv, **pp = &ppv;
static void *fs, *fr, *loc932, *locc;
static int fd;
static __int64 t0v, tnegv = -1, tbigv = 0x7fffffffffffffffLL;
static __int64 *t0 = &t0v, *tneg = &tnegv, *tbig = &tbigv;
/* (Saturday 1 January 2000.) */
static int tmvv[9] = { 0, 0, 0, 1, 0, 100, 6, 0, 0 };
static int *tmv = tmvv;
static intptr_t va_slots[4];
static void *va_ip = va_slots;
static intptr_t va_numbers[4] = { 42, 7, 0, 0 };
static void *va_n = va_numbers;
static int arr[8], un[8];
static int k5v = 5, *k5 = &k5v, k4v = 4, *k4 = &k4v;
static unsigned npv, *np = &npv;
static void *mem, *am, *am64;
static struct { int *entry; size_t size; int use; } hiv, hibadv, *hi = &hiv, *hibad = &hibadv;

static int tmslots[9];
static int *TM(int sec, int min, int hour, int mday, int mon, int year, int wday, int yday)
{
    tmslots[0] = sec, tmslots[1] = min, tmslots[2] = hour, tmslots[3] = mday, tmslots[4] = mon;
    tmslots[5] = year, tmslots[6] = wday, tmslots[7] = yday, tmslots[8] = 0;
    return tmslots;
}

static __int64 tvslot;
static __int64 *TV(__int64 seconds)
{
    tvslot = seconds;
    return &tvslot;
}

static int __cdecl cb(const void *a, const void *b)
{
    return memcmp(a, b, 4);
}

/* (bsearch_s's and qsort_s's: the context first. It notes that it came.) */
static int __cdecl cbs(void *context, const void *a, const void *b)
{
    if (context)
        *(int *)context = 1;
    return memcmp(a, b, 4);
}

static const char *label;

static int starts(const char *prefix)
{
    return label && !strncmp(label, prefix, strlen(prefix));
}

static void write_file(const char *name, const char *text, DWORD attributes)
{
    DWORD n;
    HANDLE h;
    SetFileAttributesA(name, FILE_ATTRIBUTE_NORMAL);
    h = CreateFileA(name, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (h == INVALID_HANDLE_VALUE)
        return;
    WriteFile(h, text, (DWORD)strlen(text), &n, NULL);
    CloseHandle(h);
    if (attributes != FILE_ATTRIBUTE_NORMAL)
        SetFileAttributesA(name, attributes);
}

static void prepare(void)
{
    FP open_ = (FP)get("_open"), fopen_ = (FP)get("fopen"), freopen_ = (FP)get("freopen");
    FP iob = (FP)get("__acrt_iob_func"), iob_old = (FP)get("__iob_func");
    FP malloc_ = (FP)get("malloc"), aligned = (FP)get("_aligned_malloc"), create_locale = (FP)get("_create_locale");
    static const int sorted[5] = { 1, 3, 5, 7, 9 }, unsorted[5] = { 9, 1, 7, 3, 5 };
    int i;
    memset(buf, 'x', 63);
    memset(str, 'x', 63);
    memcpy(str, "abc", 4);
    memset(up, 'x', 63);
    memcpy(up, "AbC1", 5);
    memset(big, 'x', 299);
    for (i = 0; i < 31; i++)
        wbuf[i] = wstr[i] = wup[i] = L'x';
    for (i = 0; i < 299; i++)
        wbig[i] = L'x';
    memcpy(wstr, L"abc", 4 * sizeof(wchar_t));
    memcpy(wup, L"AbC1", 5 * sizeof(wchar_t));
    ipv = ip2v = 0x77;
    zpv = 0x77;
    ppv = (void *)(intptr_t)0x11;
    va_slots[0] = (intptr_t)ip;
    memset(arr, 'x', sizeof arr);
    memset(un, 'x', sizeof un);
    memcpy(arr, sorted, sizeof sorted);
    memcpy(un, unsorted, sizeof unsorted);
    npv = 5;
    hibadv.entry = arr;
    DeleteFileA("crt2480n.tmp");
    DeleteFileA("crt2480w.tmp");
    write_file("crt2480r.tmp", "0123456789abcdef\nline2\n", FILE_ATTRIBUTE_NORMAL);
    write_file("crt2480ro.tmp", "ro", FILE_ATTRIBUTE_READONLY);
    if (fopen_) {
        fs = (void *)fopen_("inv2424.tmp", "w+");
        fr = (void *)fopen_("crt2480r.tmp", "rb");
    }
    if (open_)
        fd = (int)open_("inv2424b.tmp", 0x0102, 0x180);
    if (malloc_)
        mem = (void *)malloc_(Z(100));
    if (aligned) {
        am = (void *)aligned(Z(100), Z(16));
        am64 = (void *)aligned(Z(100), Z(64));
    }
    if (create_locale && (strstr(label, "loc932") || strstr(label, "locc"))) {
        loc932 = (void *)create_locale(0, ".932");
        locc = (void *)create_locale(0, "C");
    }
    /* (gets_s reads the standard input: the file.) */
    if (freopen_ && starts("gets_s")) {
        void *in = iob ? (void *)iob(0) : iob_old ? (void *)iob_old() : NULL;
        if (in)
            freopen_("crt2480r.tmp", "r", in);
    }
}

/* ── The handler ── */

static int invalid, eih = -1;

static void __cdecl on_invalid(const wchar_t *e, const wchar_t *f, const wchar_t *file, unsigned line, uintptr_t r)
{
    if (!invalid++)
        eih = *errno_();
}

/* ── The cases ── */

static char kind;
static int absent;
static intptr_t rp;
static __int64 rq;
static double rd;
static char extra[200];

/* _heapwalk from the start: how it ends, and the block `mem` as it
 * tells it. */
static intptr_t walk_mem(void)
{
    FP walk = (FP)get("_heapwalk");
    int r = 0, n = 0, found = 0, use = -1;
    size_t size = 0;
    if (!walk) {
        absent = 1;
        return 0;
    }
    hiv.entry = NULL;
    while (n < 4000000 && (r = (int)walk(hi)) == -2) {
        n++;
        if ((void *)hiv.entry == mem) {
            found++;
            size = hiv.size;
            use = hiv.use;
        }
    }
    sprintf(extra, "end=%d,found=%d,size=%Iu,use=%d,some=%d", r, found, size, use, n > 10);
    return r;
}

/* _set_error_mode: what each call answers. */
static intptr_t error_modes(void)
{
    FP set = (FP)get("_set_error_mode");
    int a, b, c, d, e, f;
    if (!set) {
        absent = 1;
        return 0;
    }
    a = (int)set(3);
    b = (int)set(1);
    c = (int)set(3);
    d = (int)set(2);
    e = (int)set(0);
    f = (int)set(3);
    sprintf(extra, "%d,%d,%d,%d,%d,%d", a, b, c, d, e, f);
    return 0;
}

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

/* A case this program makes itself. */
#define S(name) \
    case __COUNTER__ - FIRST: \
        label = #name "()"; \
        kind = 'i'; \
        if (dry) break; \
        rp = name(); \
        break;

enum { FIRST = __COUNTER__ + 1 };

static void run(int n, int dry)
{
    void *fn;
    label = NULL;
    switch (n) {
    /* ── Multibyte and bounded strings ── */
    T('i', _mbscpy_s, buf, Z(8), "abc")
    T('i', _mbscpy_s, buf, Z(4), "abc")
    T('i', _mbscpy_s, buf, Z(3), "abc")
    T('i', _mbscpy_s, buf, Z(4), NULL)
    T('i', _mbscpy_s, buf, Z(0), "a")
    T('i', _mbscat_s, str, Z(8), "de")
    T('i', _mbscat_s, str, Z(6), "de")
    T('i', _mbscat_s, str, Z(8), NULL)
    T('i', _mbscat_s, str, Z(0), "de")
    T('i', _mbscat_s, str, Z(3), "de")
    T('i', _mbsnbcat_s, str, Z(8), "defg", Z(2))
    T('i', _mbsnbcat_s, str, Z(8), "defg", Z(9))
    T('i', _mbsnbcat_s, str, Z(5), "defg", Z(3))
    T('i', _mbsnbcat_s, str, Z(5), "defg", Z(-1))
    T('i', _mbsnbcat_s, str, Z(8), "defg", Z(0))
    T('i', _mbsnbcat_s, str, Z(8), NULL, Z(1))
    T('i', _mbsnbcat_s, str, Z(8), NULL, Z(0))
    T('i', _mbsnbcat_s, str, Z(0), "d", Z(1))
    T('i', _mbsnbcat_s, str, Z(3), "d", Z(1))
    T('i', _mbsnbcpy_s, buf, Z(8), "abcdef", Z(3))
    T('i', _mbsnbcpy_s, buf, Z(4), "abcdef", Z(3))
    T('i', _mbsnbcpy_s, buf, Z(4), "abcdef", Z(4))
    T('i', _mbsnbcpy_s, buf, Z(4), "abcdef", Z(-1))
    T('i', _mbslwr_s, up, Z(8))
    T('i', _mbslwr_s, up, Z(5))
    T('i', _mbslwr_s, up, Z(4))
    T('i', _mbslwr_s, up, Z(0))
    T('i', _mbsupr_s, str, Z(8))
    T('i', _mbsupr_s, str, Z(4))
    T('i', _mbsupr_s, str, Z(3))
    T('i', _mbsupr_s, NULL, Z(4))
    T('p', _strlwr, up)
    T('p', _strupr, str)
    T('i', _strlwr_s, up, Z(8))
    T('i', _strlwr_s, up, Z(5))
    T('i', _strlwr_s, up, Z(4))
    T('i', _strlwr_s, up, Z(0))
    T('i', _strupr_s, str, Z(8))
    T('i', _strupr_s, str, Z(4))
    T('i', _strupr_s, str, Z(3))
    T('p', _wcsupr, wstr)
    T('p', _wcslwr, wup)
    T('i', _wcslwr_s, wup, Z(8))
    T('i', _wcslwr_s, wup, Z(5))
    T('i', _wcslwr_s, wup, Z(4))
    T('i', _wcslwr_s, wup, Z(0))
    T('i', _wcsupr_s, wstr, Z(8))
    T('i', _wcsupr_s, wstr, Z(4))
    T('i', _mbsicmp, "abc", "ABC")
    T('i', _mbsicmp, "abc", "abd")
    T('i', _mbsicmp, "b", "A")
    T('i', _mbsicmp, "a_", "aB")
    T('i', _mbsicmp, "ab", "abc")
    T('i', _mbsicmp, "abc", NULL)
    T('i', _mbsnbcmp, "abc", "abd", Z(2))
    T('i', _mbsnbcmp, "abc", "abd", Z(3))
    T('i', _mbsnbcmp, "abd", "abc", Z(3))
    T('i', _mbsnbcmp, "abc", "abd", Z(0))
    T('i', _mbsnbcmp, "ab", "abc", Z(9))
    T('i', _mbsnbcmp, NULL, "a", Z(0))
    T('i', _mbsnbcmp, "abc", NULL, Z(1))
    T('i', _mbsnicmp, "ABC", "abd", Z(2))
    T('i', _mbsnicmp, "ABC", "abd", Z(3))
    T('i', _mbsnicmp, "abd", "ABC", Z(3))
    T('i', _mbsnicmp, "a_", "aB", Z(2))
    T('i', _mbsnicmp, "ab", "abc", Z(9))
    T('i', _mbsnicmp, NULL, "a", Z(0))
    T('i', _mbsnicmp, "abc", NULL, Z(1))
    T('i', _mbsicoll, "abc", "ABC")
    T('i', _mbsicoll, "abc", "abd")
    T('i', _mbsicoll, "b", "A")
    T('i', _mbsicoll, "a_", "aB")
    T('i', _mbsicoll, "ab", "abc")
    T('i', _mbsicoll, "abc", NULL)
    T('i', memmove_s, buf, Z(8), "abcd", Z(4))
    T('i', memmove_s, buf, Z(4), "abcd", Z(4))
    T('i', memmove_s, buf, Z(4), "abcd", Z(0))
    T('i', memmove_s, buf, Z(0), "abcd", Z(2))
    T('i', memmove_s, NULL, Z(0), NULL, Z(0))
    T('i', memmove_s, buf, Z(4), NULL, Z(0))
    T('i', memmove_s, str1, Z(8), str, Z(3))
    T('i', wmemmove_s, wbuf, Z(4), L"abcd", Z(4))
    T('i', wmemmove_s, wbuf, Z(4), L"abcd", Z(0))
    T('i', wmemmove_s, NULL, Z(4), L"a", Z(1))
    T('i', wmemmove_s, wbuf, Z(4), NULL, Z(1))
    T('i', wmemmove_s, NULL, Z(0), NULL, Z(0))
    /* ── Numbers and text ── */
    T('p', _itoa, -255, buf, 10)
    T('p', _itoa, -255, buf, 16)
    T('p', _itoa, 255, buf, 2)
    T('p', _itoa, 35, buf, 36)
    T('p', _itoa, 0, buf, 10)
    T('p', _itow, -255, wbuf, 10)
    T('p', _itow, -255, wbuf, 16)
    T('p', _itow, 35, wbuf, 36)
    T('i', _itoa_s, 12345, buf, Z(6), 10)
    T('i', _itoa_s, 12345, buf, Z(5), 10)
    T('i', _itoa_s, -5, buf, Z(3), 10)
    T('i', _itoa_s, -255, buf, Z(16), 16)
    T('i', _itoa_s, 5, buf, Z(1), 99)
    T('i', _itoa_s, -12345, buf, Z(4), 10)
    T('i', _ltoa_s, -5, buf, Z(2), 10)
    T('i', _itow_s, -5, wbuf, Z(2), 10)
    T('i', _itow_s, 12345, wbuf, Z(6), 10)
    T('i', _ultow_s, 5, wbuf, Z(1), 10)
    T('i', _ultoa_s, 0xEE6B2800, buf, Z(16), 10)
    T('i', _ultoa_s, 255, buf, Z(3), 16)
    T('i', _ultoa_s, 255, buf, Z(2), 16)
    T('i', _ultoa_s, 5, NULL, Z(8), 10)
    T('i', _ultoa_s, 5, buf, Z(0), 10)
    T('i', _ultoa_s, 5, buf, Z(8), 1)
    T('i', _i64toa_s, Q(-1234567890123), buf, Z(32), 10)
    T('i', _i64toa_s, Q(-1), buf, Z(32), 16)
    T('i', _i64toa_s, Q(-5), buf, Z(2), 10)
    T('i', _i64toa_s, Q(5), buf, Z(8), 1)
    T('i', _i64toa_s, Q(5), buf, Z(0), 10)
    T('i', _ui64toa_s, Q(-1), buf, Z(32), 10)
    T('i', _ui64toa_s, Q(255), buf, Z(3), 16)
    T('i', _ui64toa_s, Q(255), buf, Z(2), 16)
    T('i', _ui64toa_s, Q(5), NULL, Z(8), 10)
    T('i', _wtol, L" -12x")
    T('i', _wtol, L"99999999999")
    T('i', _wtol, L"-99999999999")
    T('i', _wtol, L"")
    T('i', _wtol, L"+7")
    T('q', _wtoi64, L"-9223372036854775808")
    T('q', _wtoi64, L"99999999999999999999")
    T('q', _wtoi64, L" +42abc")
    T('q', _wtoi64, L"x")
    T('d', _wtof, L"1.5e2x")
    T('d', _wtof, L"abc")
    T('d', _wtof, L" -0.25")
    T('d', _wtof, L"1e999")
    T('d', _wtof, L"")
    T('i', _atodbl, buf, "1.5")
    T('i', _atodbl, buf, "1e999")
    T('i', _atodbl, buf, "1e-999")
    T('i', _atodbl, buf, "x")
    T('i', _ecvt_s, buf, Z(16), -123.456, 5, ip, ip2)
    T('i', _ecvt_s, buf, Z(16), 0.0, 3, ip, ip2)
    T('i', _ecvt_s, buf, Z(4), 1.5, 3, ip, ip2)
    T('i', _ecvt_s, buf, Z(3), 1.5, 3, ip, ip2)
    T('i', _ecvt_s, buf, Z(1), 1.5, 3, ip, ip2)
    T('i', _ecvt_s, buf, Z(8), 1.5, 0, ip, ip2)
    T('i', _ecvt_s, buf, Z(8), 1.5, -1, ip, ip2)
    T('i', _ecvt_s, buf, Z(0), 1.5, 3, ip, ip2)
    T('i', _ecvt_s, buf, Z(16), 1.5, 3, ip, NULL)
    T('i', _ecvt_s, buf, Z(32), 1.0e20, 5, ip, ip2)
    T('i', _ecvt_s, buf, Z(16), 0.00123, 2, ip, ip2)
    T('i', _ecvt_s, buf, Z(16), 99.999, 3, ip, ip2)
    T('i', _fcvt_s, buf, Z(16), 1.5, 3, ip, ip2)
    T('i', _fcvt_s, buf, Z(16), -0.00123, 4, ip, ip2)
    T('i', _fcvt_s, buf, Z(16), 0.0, 2, ip, ip2)
    T('i', _fcvt_s, buf, Z(5), 1.5, 3, ip, ip2)
    T('i', _fcvt_s, buf, Z(4), 1.5, 3, ip, ip2)
    T('i', _fcvt_s, buf, Z(16), 123.456, 0, ip, ip2)
    T('i', _fcvt_s, buf, Z(16), 0.5, 0, ip, ip2)
    T('i', _fcvt_s, buf, Z(16), 1.5, 3, NULL, ip2)
    T('i', _fcvt_s, buf, Z(16), 1.5, 3, ip, NULL)
    T('i', _fcvt_s, buf, Z(0), 1.5, 3, ip, ip2)
    T('i', _fcvt_s, buf, Z(16), 123.456, -1, ip, ip2)
    T('p', _gcvt, 1.5, 3, buf)
    T('p', _gcvt, 100.0, 5, buf)
    T('p', _gcvt, 1.0e10, 5, buf)
    T('p', _gcvt, 0.000012345, 3, buf)
    T('p', _gcvt, -123.456, 4, buf)
    T('p', _gcvt, 0.0, 3, buf)
    T('p', _gcvt, 123456.0, 3, buf)
    T('p', _gcvt, 123456.0, 6, buf)
    T('p', _gcvt, 0.1, 20, buf)
    T('p', _gcvt, 1.5, 0, buf)
    T('p', _gcvt, 0.0001, 5, buf)
    T('p', _gcvt, 0.001, 5, buf)
    T('p', _gcvt, 1.0e100, 3, buf)
    T('p', _gcvt, -1.0e-100, 3, buf)
    T('p', _gcvt, 999.96, 4, buf)
    T('p', _gcvt, 12.0, 2, buf)
    T('i', _gcvt_s, buf, Z(16), 1.5, 3)
    T('i', _gcvt_s, buf, Z(4), 1.5, 3)
    T('i', _gcvt_s, buf, Z(3), 1.5, 3)
    T('i', _gcvt_s, buf, Z(16), 1.0e10, 5)
    T('i', _gcvt_s, buf, Z(0), 1.5, 3)
    T('i', _gcvt_s, buf, Z(8), 1.5, 7)
    T('i', _gcvt_s, buf, Z(8), 1.5, 8)
    T('i', _gcvt_s, buf, Z(16), -1.0e-5, 3)
    T('i', _gcvt_s, buf, Z(16), 100.0, 5)
    T('i', _gcvt_s, buf, Z(16), 1.5, 0)
    T('i', _gcvt_s, buf, Z(16), 1.5, -1)
    /* ── wctomb_s beside _wctomb_s_l (#963) ── */
    T('i', wctomb_s, ip, buf, Z(0), 65)
    T('i', wctomb_s, ip, buf, Z(1), 65)
    T('i', wctomb_s, ip, NULL, Z(0), 65)
    T('i', wctomb_s, NULL, buf, Z(4), 65)
    T('i', wctomb_s, NULL, buf, Z(0), 65)
    T('i', wctomb_s, ip, buf, Z(4), 0x100)
    T('i', _wctomb_s_l, ip, buf, Z(0), 65, NULL)
    T('i', _wctomb_s_l, ip, buf, Z(1), 65, NULL)
    T('i', _wctomb_s_l, ip, buf, Z(0), 65, locc)
    T('i', _wctomb_s_l, ip, buf, Z(0), 65, loc932)
    T('i', _wctomb_s_l, ip, buf, Z(1), 65, loc932)
    T('i', _wctomb_s_l, ip, buf, Z(0), 0x4e2d, loc932)
    T('i', _wctomb_s_l, ip, buf, Z(1), 0x4e2d, loc932)
    T('i', _wctomb_s_l, ip, buf, Z(2), 0x4e2d, loc932)
    T('i', _wctomb_s_l, ip, NULL, Z(0), 0x4e2d, loc932)
    T('i', wcrtomb_s, zp, buf, Z(0), 65, NULL)
    T('i', wcrtomb_s, zp, buf, Z(1), 65, NULL)
    T('i', wcrtomb_s, zp, NULL, Z(0), 65, NULL)
    T('i', wcrtomb_s, NULL, buf, Z(4), 65, NULL)
    /* ── The printf family's buffers ── */
    T('i', __stdio_common_vsprintf, Q(0), buf, Z(4), "abcdef", NULL, NULL)
    T('i', __stdio_common_vsprintf, Q(1), buf, Z(4), "abcdef", NULL, NULL)
    T('i', __stdio_common_vsprintf, Q(2), buf, Z(4), "abcdef", NULL, NULL)
    T('i', __stdio_common_vsprintf, Q(3), buf, Z(4), "abcdef", NULL, NULL)
    T('i', __stdio_common_vsprintf, Q(0), buf, Z(4), "abcd", NULL, NULL)
    T('i', __stdio_common_vsprintf, Q(1), buf, Z(4), "abcd", NULL, NULL)
    T('i', __stdio_common_vsprintf, Q(2), buf, Z(4), "abcd", NULL, NULL)
    T('i', __stdio_common_vsprintf, Q(0), buf, Z(4), "abc", NULL, NULL)
    T('i', __stdio_common_vsprintf, Q(1), buf, Z(4), "abc", NULL, NULL)
    T('i', __stdio_common_vsprintf, Q(0), NULL, Z(0), "abcdef", NULL, NULL)
    T('i', __stdio_common_vsprintf, Q(2), NULL, Z(0), "abcdef", NULL, NULL)
    T('i', __stdio_common_vsprintf, Q(0), buf, Z(0), "abcdef", NULL, NULL)
    T('i', __stdio_common_vsprintf, Q(2), buf, Z(0), "abcdef", NULL, NULL)
    T('i', __stdio_common_vsprintf, Q(0), buf, Z(8), "%d-%d", NULL, va_n)
    T('i', __stdio_common_vsprintf, Q(0), buf, Z(8), "a%n", NULL, va_ip)
    T('i', __stdio_common_vsprintf, Q(0), buf, Z(8), "a%nb", NULL, va_ip)
    T('i', __stdio_common_vsprintf_s, Q(0), buf, Z(8), "a%n", NULL, va_ip)
    T('i', __stdio_common_vsprintf_p, Q(0), buf, Z(8), "a%1$n", NULL, va_ip)
    T('i', __stdio_common_vswprintf, Q(0), wbuf, Z(8), L"a%n", NULL, va_ip)
    T('i', __stdio_common_vfprintf, Q(0), fs, "a%n", NULL, va_ip)
    T('i', __stdio_common_vswprintf, Q(0), wbuf, Z(4), L"abcdef", NULL, NULL)
    T('i', __stdio_common_vswprintf, Q(1), wbuf, Z(4), L"abcdef", NULL, NULL)
    T('i', __stdio_common_vswprintf, Q(2), wbuf, Z(4), L"abcdef", NULL, NULL)
    T('i', __stdio_common_vswprintf, Q(0), wbuf, Z(4), L"abcd", NULL, NULL)
    T('i', __stdio_common_vswprintf, Q(1), wbuf, Z(4), L"abcd", NULL, NULL)
    T('i', __stdio_common_vswprintf, Q(2), wbuf, Z(4), L"abcd", NULL, NULL)
    T('i', __stdio_common_vswprintf, Q(0), wbuf, Z(4), L"abc", NULL, NULL)
    T('i', __stdio_common_vsprintf_s, Q(0), buf, Z(4), "abc", NULL, NULL)
    T('i', __stdio_common_vsprintf_s, Q(0), buf, Z(4), "abcd", NULL, NULL)
    T('i', __stdio_common_vsprintf_s, Q(0), buf, Z(4), "abcdef", NULL, NULL)
    T('i', __stdio_common_vswprintf_s, Q(0), wbuf, Z(4), L"abc", NULL, NULL)
    T('i', __stdio_common_vswprintf_s, Q(0), wbuf, Z(4), L"abcd", NULL, NULL)
    T('i', __stdio_common_vsnprintf_s, Q(0), buf, Z(4), Z(6), "abcdef", NULL, NULL)
    T('i', __stdio_common_vsnprintf_s, Q(0), buf, Z(4), Z(4), "abcdef", NULL, NULL)
    T('i', __stdio_common_vsnprintf_s, Q(0), buf, Z(4), Z(3), "abcdef", NULL, NULL)
    T('i', __stdio_common_vsnprintf_s, Q(0), buf, Z(4), Z(-1), "abcdef", NULL, NULL)
    T('i', __stdio_common_vsnprintf_s, Q(0), buf, Z(8), Z(2), "abcdef", NULL, NULL)
    T('i', __stdio_common_vsnprintf_s, Q(0), buf, Z(8), Z(6), "abcdef", NULL, NULL)
    T('i', __stdio_common_vsnprintf_s, Q(0), buf, Z(4), Z(3), "abc", NULL, NULL)
    T('i', __stdio_common_vsnprintf_s, Q(0), buf, Z(4), Z(0), "abc", NULL, NULL)
    T('i', __stdio_common_vsnwprintf_s, Q(0), wbuf, Z(4), Z(6), L"abcdef", NULL, NULL)
    T('i', __stdio_common_vsnwprintf_s, Q(0), wbuf, Z(4), Z(-1), L"abcdef", NULL, NULL)
    T('i', __stdio_common_vsnwprintf_s, Q(0), wbuf, Z(4), Z(3), L"abcdef", NULL, NULL)
    T('i', __stdio_common_vsprintf_p, Q(0), buf, Z(4), "abcdef", NULL, NULL)
    T('i', __stdio_common_vsprintf_p, Q(0), buf, Z(8), "%2$d-%1$d", NULL, va_n)
    T('i', __stdio_common_vfprintf_p, Q(0), fs, "%2$d-%1$d", NULL, va_n)
    T('i', __stdio_common_vfprintf_p, Q(0), fs, "%d-%d", NULL, va_n)
    T('i', __stdio_common_vfprintf_p, Q(0), NULL, "x", NULL, NULL)
    T('i', __stdio_common_vfprintf_p, Q(0), fs, NULL, NULL, NULL)
    /* ── Opening modes ── */
    T('p', fopen, "inv2424.tmp", "r+")
    T('p', fopen, "inv2424.tmp", "rb")
    T('p', fopen, "inv2424.tmp", "rt")
    T('p', fopen, "inv2424.tmp", "rc")
    T('p', fopen, "inv2424.tmp", "rn")
    T('p', fopen, "inv2424.tmp", "rN")
    T('p', fopen, "inv2424.tmp", "rS")
    T('p', fopen, "inv2424.tmp", "rR")
    T('p', fopen, "inv2424.tmp", "rT")
    T('p', fopen, "inv2424.tmp", "rD")
    T('p', fopen, "inv2424.tmp", "rx")
    T('p', fopen, "inv2424.tmp", "re")
    T('p', fopen, "inv2424.tmp", "rm")
    T('p', fopen, "inv2424.tmp", "rB")
    T('p', fopen, "inv2424.tmp", "r ")
    T('p', fopen, "inv2424.tmp", " r")
    T('p', fopen, "inv2424.tmp", "r b")
    T('p', fopen, "inv2424.tmp", "rb+")
    T('p', fopen, "inv2424.tmp", "r+b")
    T('p', fopen, "inv2424.tmp", "rbt")
    T('p', fopen, "inv2424.tmp", "rbb")
    T('p', fopen, "inv2424.tmp", "r++")
    T('p', fopen, "inv2424.tmp", "rcn")
    T('p', fopen, "inv2424.tmp", "rcc")
    T('p', fopen, "inv2424.tmp", "rSR")
    T('p', fopen, "inv2424.tmp", "rSS")
    T('p', fopen, "inv2424.tmp", "rTD")
    T('p', fopen, "inv2424.tmp", "rTT")
    T('p', fopen, "inv2424.tmp", "rNN")
    T('p', fopen, "inv2424.tmp", "rw")
    T('p', fopen, "inv2424.tmp", "ra")
    T('p', fopen, "inv2424.tmp", "rr")
    T('p', fopen, "inv2424.tmp", "r,ccs=UTF-8")
    T('p', fopen, "inv2424.tmp", "r, ccs=UTF-8")
    T('p', fopen, "inv2424.tmp", "r,ccs=UNICODE")
    T('p', fopen, "inv2424.tmp", "r,ccs=UTF-16LE")
    T('p', fopen, "inv2424.tmp", "rb,ccs=UTF-8")
    T('p', fopen, "inv2424.tmp", "r,ccs=UTF-8b")
    T('p', fopen, "inv2424.tmp", "r,")
    T('p', fopen, "inv2424.tmp", "r,x")
    T('p', fopen, "inv2424.tmp", "r1")
    T('p', fopen, "inv2424.tmp", "r-")
    T('p', fopen, "inv2424.tmp", "R")
    T('p', fopen, "crt2480w.tmp", "wx")
    T('p', fopen, "inv2424.tmp", "wx")
    T('p', fopen, "crt2480w.tmp", "wz")
    T('p', fopen, "crt2480w.tmp", "az")
    T('p', fopen, "crt2480w.tmp", "w+x")
    T('p', fopen, "crt2480w.tmp", "wbx")
    T('p', fopen, "crt2480w.tmp", "wD")
    T('p', _wfopen, L"inv2424.tmp", L"rz")
    T('p', _wfopen, L"inv2424.tmp", L"rb")
    T('i', fopen_s, pp, "inv2424.tmp", "rz")
    T('i', fopen_s, pp, "inv2424.tmp", "rb")
    T('p', freopen, "inv2424.tmp", "rz", fs)
    T('p', freopen, "inv2424.tmp", "rb", fs)
    T('p', _fsopen, "inv2424.tmp", "rz", 0x40)
    T('p', _fsopen, "inv2424.tmp", "rb", 0x40)
    T('p', _fdopen, fd, "wz")
    T('p', _fdopen, fd, "wb")
    T('p', _wfdopen, fd, L"w")
    T('p', _wfdopen, fd, L"wb")
    T('p', _wfdopen, fd, L"z")
    T('p', _wfdopen, fd, L"wz")
    T('p', _wfdopen, fd, NULL)
    T('p', _wfdopen, 9999, L"w")
    /* ── Streams ── */
    T('i', freopen_s, pp, "crt2480r.tmp", "r", fs)
    T('i', freopen_s, pp, "crt2480-none.tmp", "r", fs)
    T('i', freopen_s, pp, NULL, "r", fs)
    T('i', freopen_s, pp, "crt2480r.tmp", NULL, fs)
    T('i', tmpfile_s, pp)
    T('i', tmpnam_s, big, Z(260))
    T('i', tmpnam_s, buf, Z(0))
    T('i', _wtmpnam_s, wbig, Z(260))
    T('i', _wtmpnam_s, wbuf, Z(2))
    T('i', _fclose_nolock, fs)
    T('u', _fread_nolock, buf, Z(1), Z(4), fr)
    T('u', _fread_nolock, buf, Z(3), Z(2), fr)
    T('u', _fread_nolock, buf, Z(1), Z(0), fr)
    T('u', _fread_nolock, buf, Z(0), Z(4), fr)
    T('u', _fread_nolock, buf, Z(1), Z(40), fr)
    T('u', _fread_nolock, NULL, Z(1), Z(0), fr)
    T('u', _fread_nolock, buf, Z(1), Z(4), NULL)
    T('u', _fwrite_nolock, "abcd", Z(1), Z(4), fs)
    T('u', _fwrite_nolock, "abcdef", Z(3), Z(2), fs)
    T('u', _fwrite_nolock, "abcd", Z(0), Z(4), fs)
    T('u', _fwrite_nolock, "abcd", Z(1), Z(4), NULL)
    T('u', _fwrite_nolock, NULL, Z(1), Z(0), fs)
    T('u', fread_s, buf, Z(8), Z(1), Z(4), fr)
    T('u', fread_s, buf, Z(4), Z(1), Z(4), fr)
    T('u', fread_s, buf, Z(2), Z(1), Z(4), fr)
    T('u', fread_s, buf, Z(8), Z(3), Z(2), fr)
    T('u', fread_s, buf, Z(8), Z(0), Z(4), fr)
    T('u', fread_s, buf, Z(8), Z(1), Z(0), fr)
    T('u', fread_s, buf, Z(4), Z(1), Z(40), fr)
    T('u', fread_s, buf, Z(40), Z(1), Z(40), fr)
    T('u', fread_s, buf, Z(0), Z(1), Z(4), fr)
    T('u', fread_s, NULL, Z(0), Z(1), Z(0), fr)
    T('i', clearerr_s, fs)
    T('i', _putw, 0x64636261, fs)
    T('i', _putw, -1, fs)
    T('i', _putw, 7, fr)
    T('p', gets_s, buf, Z(32))
    T('p', gets_s, buf, Z(17))
    T('p', gets_s, buf, Z(16))
    T('p', gets_s, buf, Z(8))
    T('p', gets_s, buf, Z(1))
    /* ── Files, drives and paths ── */
    T('i', _access_s, "inv2424.tmp", 0)
    T('i', _access_s, "inv2424.tmp", 2)
    T('i', _access_s, "inv2424.tmp", 4)
    T('i', _access_s, "inv2424.tmp", 6)
    T('i', _access_s, "inv2424.tmp", 1)
    T('i', _access_s, "inv2424.tmp", 3)
    T('i', _access_s, "inv2424.tmp", 5)
    T('i', _access_s, "inv2424.tmp", 7)
    T('i', _access_s, "inv2424.tmp", 8)
    T('i', _access_s, "crt2480-none.tmp", 0)
    T('i', _access_s, "crt2480ro.tmp", 0)
    T('i', _access_s, "crt2480ro.tmp", 2)
    T('i', _access_s, "crt2480ro.tmp", 4)
    T('i', _access_s, "crt2480ro.tmp", 6)
    T('i', _access_s, "", 0)
    T('i', _waccess_s, L"inv2424.tmp", 0)
    T('i', _waccess_s, L"crt2480-none.tmp", 0)
    T('i', _waccess_s, L"crt2480ro.tmp", 2)
    T('i', _waccess_s, L"inv2424.tmp", 99)
    T('i', _access, "inv2424.tmp", 1)
    T('i', _access, "inv2424.tmp", 3)
    T('i', _access, "inv2424.tmp", 5)
    T('i', _access, "inv2424.tmp", 7)
    T('i', _access, "inv2424.tmp", 8)
    T('i', _access, "crt2480ro.tmp", 2)
    T('i', _waccess, L"inv2424.tmp", 1)
    T('i', _chdrive, 3)
    T('i', _chdrive, 26)
    T('i', _chdrive, 27)
    T('i', _chdrive, -1)
    T('p', _getdcwd, 26, buf, 60)
    T('p', _getdcwd, 27, buf, 60)
    T('p', _getdcwd, -1, buf, 60)
    T('p', _getdcwd, 3, big, 260)
    T('p', _wgetdcwd, 26, wbuf, 30)
    T('p', _wgetdcwd, 3, wbig, 260)
    T('i', _wmakepath_s, wbuf, Z(30), L"c", L"dir", L"name", L"ext")
    T('i', _wmakepath_s, wbuf, Z(30), NULL, NULL, NULL, NULL)
    T('i', _wmakepath_s, wbuf, Z(15), L"c", L"dir", L"name", L"ext")
    T('i', _wmakepath_s, wbuf, Z(14), L"c", L"dir", L"name", L"ext")
    T('i', _wmakepath_s, wbuf, Z(30), L"c:", L"dir\\", L"name", L".ext")
    T('i', _wmakepath_s, NULL, Z(0), L"c", NULL, NULL, NULL)
    T('i', _makepath_s, buf, Z(14), "c", "dir", "name", "ext")
    T('i', _get_pgmptr, pp)
    T('i', _get_wpgmptr, pp)
    T('i', _open, "crt2480n.tmp", 0x0102, 0x180)
    T('i', _open, "crt2480n.tmp", 0x0102, 0x1234)
    T('i', _open, "crt2480n.tmp", 0x8102, 0x180)
    T('i', _open, "crt2480n.tmp", 0x8102, 0x1234)
    T('i', _open, "crt2480n.tmp", 0x0101, 0x180)
    T('i', _open, "crt2480n.tmp", 0x0100, 0x180)
    T('i', _open, "crt2480n.tmp", 0x0102, 0)
    T('i', _open, "inv2424.tmp", 2)
    T('i', _sopen_s, ip, "crt2480n.tmp", 0x0102, 0x40, 0x180)
    T('i', _sopen_s, ip, "crt2480n.tmp", 0x0102, 0x40, 0x1B6)
    T('i', _sopen_s, ip, "crt2480n.tmp", 0x0102, 0x40, 0x1FF)
    T('i', _sopen_s, ip, "crt2480n.tmp", 0x0102, 0x40, 0x200)
    T('i', _sopen_s, ip, "crt2480n.tmp", 0x0102, 0x40, 0x40)
    T('i', _sopen_s, ip, "crt2480n.tmp", 0x0102, 0x40, 0)
    T('i', _sopen_s, ip, "crt2480n.tmp", 0x0102, 0x10, 0x180)
    T('i', _sopen_s, ip, "crt2480n.tmp", 0x0102, 0x20, 0x180)
    T('i', _sopen_s, ip, "crt2480n.tmp", 0x0102, 0x30, 0x180)
    T('i', _sopen_s, ip, "crt2480n.tmp", 0x0102, 0x50, 0x180)
    T('i', _sopen_s, ip, "crt2480n.tmp", 0x0102, 0x80, 0x180)
    T('i', _sopen_s, ip, "crt2480n.tmp", 0x0102, 0, 0x180)
    T('i', _sopen_s, ip, "crt2480n.tmp", 0x0102, 0x41, 0x180)
    T('i', _umask_s, 0x180, ip)
    T('i', _umask_s, 0x1B6, ip)
    T('i', _umask_s, 0x200, ip)
    T('i', _umask_s, 0x40, ip)
    T('i', _umask, 0x1B6)
    T('i', _lseek, fd, -5, 0)
    T('i', _lseek, fd, -5, 1)
    T('i', _lseek, fd, -5, 2)
    T('i', _lseek, fd, 5, 0)
    T('i', _isatty, 40)
    T('i', _isatty, 100)
    T('i', _close, 40)
    T('i', _close, 100)
    T('i', _read, 40, buf, 1)
    T('i', _lseek, 40, 0, 0)
    T('h', _get_osfhandle, 40)
    T('i', _fstat64, 40, big)
    T('v', _searchenv, "crt2480-none.exe", "PATH", buf)
    T('v', _searchenv, "crt2480-none.exe", "CRT2480NOVAR", buf)
    T('v', _searchenv, "crt2480r.tmp", "CRT2480NOVAR", big)
    T('i', _searchenv_s, "crt2480-none.exe", "CRT2480NOVAR", buf, Z(60))
    T('i', _searchenv_s, "crt2480r.tmp", "CRT2480NOVAR", buf, Z(2))
    T('i', _searchenv_s, "crt2480r.tmp", "CRT2480NOVAR", big, Z(260))
    T('i', _searchenv_s, "crt2480-none.exe", "CRT2480NOVAR", buf, Z(2))
    T('v', _wsearchenv, L"crt2480-none.exe", L"CRT2480NOVAR", wbuf)
    T('v', _wsearchenv, L"cmd.exe", NULL, wbuf)
    /* ── Time ── */
    T('w', _wctime64, t0)
    T('w', _wctime64, tneg)
    T('w', _wctime64, tbig)
    T('s', _ctime64, t0)
    T('s', _ctime64, TV(946684800))
    T('i', _ctime64_s, buf, Z(26), t0)
    T('i', _ctime64_s, buf, Z(25), t0)
    T('i', _ctime64_s, buf, Z(30), tbig)
    T('i', _ctime64_s, buf, Z(30), TV(946684800))
    T('i', _ctime32_s, buf, Z(26), t0)
    T('i', _ctime32_s, buf, Z(25), t0)
    T('i', _ctime32_s, buf, Z(30), NULL)
    T('i', _ctime32_s, buf, Z(0), t0)
    T('i', _wctime64_s, wbuf, Z(26), t0)
    T('i', _wctime64_s, wbuf, Z(25), t0)
    T('i', _wctime64_s, wbuf, Z(30), NULL)
    T('i', _wctime64_s, wbuf, Z(30), tneg)
    T('i', _wctime64_s, wbuf, Z(0), t0)
    T('s', asctime, tmv)
    T('s', asctime, TM(59, 59, 23, 31, 11, 8099, 6, 365))
    T('s', asctime, TM(0, 0, 0, 1, 12, 100, 6, 0))
    T('s', asctime, TM(0, 0, 0, 1, -1, 100, 6, 0))
    T('s', asctime, TM(0, 0, 0, 1, 0, 100, 7, 0))
    T('s', asctime, TM(0, 0, 0, 1, 0, 100, -1, 0))
    T('s', asctime, TM(0, 0, 0, 0, 0, 100, 6, 0))
    T('s', asctime, TM(0, 0, 0, 32, 0, 100, 6, 0))
    T('s', asctime, TM(0, 0, 0, 31, 1, 100, 6, 0))
    T('s', asctime, TM(0, 0, 24, 1, 0, 100, 6, 0))
    T('s', asctime, TM(0, 0, -1, 1, 0, 100, 6, 0))
    T('s', asctime, TM(0, 60, 0, 1, 0, 100, 6, 0))
    T('s', asctime, TM(0, -1, 0, 1, 0, 100, 6, 0))
    T('s', asctime, TM(60, 0, 0, 1, 0, 100, 6, 0))
    T('s', asctime, TM(61, 0, 0, 1, 0, 100, 6, 0))
    T('s', asctime, TM(-1, 0, 0, 1, 0, 100, 6, 0))
    T('s', asctime, TM(0, 0, 0, 1, 0, -1, 6, 0))
    T('s', asctime, TM(0, 0, 0, 1, 0, 0, 6, 0))
    T('s', asctime, TM(0, 0, 0, 1, 0, -1900, 6, 0))
    T('s', asctime, TM(0, 0, 0, 1, 0, -1901, 6, 0))
    T('s', asctime, TM(0, 0, 0, 1, 0, 8100, 6, 0))
    T('s', asctime, TM(0, 0, 0, 1, 0, 100, 6, 366))
    T('s', asctime, TM(0, 0, 0, 1, 0, 100, 6, -1))
    T('s', asctime, TM(5, 4, 3, 9, 1, 101, 2, 39))
    T('i', asctime_s, buf, Z(26), tmv)
    T('i', asctime_s, buf, Z(25), tmv)
    T('i', asctime_s, buf, Z(30), TM(0, 0, 0, 1, 12, 100, 6, 0))
    T('i', asctime_s, buf, Z(30), TM(0, 0, 0, 1, 0, 100, 7, 0))
    T('i', asctime_s, buf, Z(30), TM(0, 0, 0, 1, 0, -1, 6, 0))
    T('i', asctime_s, buf, Z(30), TM(0, 0, 0, 1, 0, 8100, 6, 0))
    T('w', _wasctime, tmv)
    T('w', _wasctime, TM(0, 0, 0, 1, 12, 100, 6, 0))
    T('i', _wasctime_s, wbuf, Z(26), tmv)
    T('i', _wasctime_s, wbuf, Z(25), tmv)
    T('i', _wasctime_s, wbuf, Z(30), NULL)
    T('i', _wasctime_s, wbuf, Z(30), TM(0, 0, 0, 1, 12, 100, 6, 0))
    T('i', _wasctime_s, wbuf, Z(0), tmv)
    T('u', strftime, buf, Z(40), "%a", tmv)
    T('u', strftime, buf, Z(40), "%A", tmv)
    T('u', strftime, buf, Z(40), "%b", tmv)
    T('u', strftime, buf, Z(40), "%B", tmv)
    T('u', strftime, buf, Z(40), "%c", tmv)
    T('u', strftime, buf, Z(40), "%C", tmv)
    T('u', strftime, buf, Z(40), "%d", tmv)
    T('u', strftime, buf, Z(40), "%D", tmv)
    T('u', strftime, buf, Z(40), "%e", tmv)
    T('u', strftime, buf, Z(40), "%E", tmv)
    T('u', strftime, buf, Z(40), "%f", tmv)
    T('u', strftime, buf, Z(40), "%F", tmv)
    T('u', strftime, buf, Z(40), "%g", tmv)
    T('u', strftime, buf, Z(40), "%G", tmv)
    T('u', strftime, buf, Z(40), "%h", tmv)
    T('u', strftime, buf, Z(40), "%H", tmv)
    T('u', strftime, buf, Z(40), "%i", tmv)
    T('u', strftime, buf, Z(40), "%I", tmv)
    T('u', strftime, buf, Z(40), "%j", tmv)
    T('u', strftime, buf, Z(40), "%J", tmv)
    T('u', strftime, buf, Z(40), "%k", tmv)
    T('u', strftime, buf, Z(40), "%K", tmv)
    T('u', strftime, buf, Z(40), "%l", tmv)
    T('u', strftime, buf, Z(40), "%L", tmv)
    T('u', strftime, buf, Z(40), "%m", tmv)
    T('u', strftime, buf, Z(40), "%M", tmv)
    T('u', strftime, buf, Z(40), "%n", tmv)
    T('u', strftime, buf, Z(40), "%N", tmv)
    T('u', strftime, buf, Z(40), "%o", tmv)
    T('u', strftime, buf, Z(40), "%O", tmv)
    T('u', strftime, buf, Z(40), "%p", tmv)
    T('u', strftime, buf, Z(40), "%P", tmv)
    T('u', strftime, buf, Z(40), "%q", tmv)
    T('u', strftime, buf, Z(40), "%r", tmv)
    T('u', strftime, buf, Z(40), "%R", tmv)
    T('u', strftime, buf, Z(40), "%s", tmv)
    T('u', strftime, buf, Z(40), "%S", tmv)
    T('u', strftime, buf, Z(40), "%t", tmv)
    T('u', strftime, buf, Z(40), "%T", tmv)
    T('u', strftime, buf, Z(40), "%u", tmv)
    T('u', strftime, buf, Z(40), "%U", tmv)
    T('u', strftime, buf, Z(40), "%v", tmv)
    T('u', strftime, buf, Z(40), "%V", tmv)
    T('u', strftime, buf, Z(40), "%w", tmv)
    T('u', strftime, buf, Z(40), "%W", tmv)
    T('u', strftime, buf, Z(40), "%x", tmv)
    T('u', strftime, buf, Z(40), "%X", tmv)
    T('u', strftime, buf, Z(40), "%y", tmv)
    T('u', strftime, buf, Z(40), "%Y", tmv)
    T('u', strftime, buf, Z(40), "%z", tmv)
    T('u', strftime, buf, Z(40), "%Z", tmv)
    T('u', strftime, buf, Z(40), "%%", tmv)
    T('u', strftime, buf, Z(40), "%", tmv)
    T('u', strftime, buf, Z(40), "a%", tmv)
    T('u', strftime, buf, Z(40), "%#", tmv)
    T('u', strftime, buf, Z(40), "%#c", tmv)
    T('u', strftime, buf, Z(40), "%#x", tmv)
    T('u', strftime, buf, Z(40), "%#d", tmv)
    T('u', strftime, buf, Z(40), "%#Q", tmv)
    T('u', strftime, buf, Z(40), "%##d", tmv)
    T('u', strftime, buf, Z(40), "%Ey", tmv)
    T('u', strftime, buf, Z(40), "%EY", tmv)
    T('u', strftime, buf, Z(40), "%Ec", tmv)
    T('u', strftime, buf, Z(40), "%Ed", tmv)
    T('u', strftime, buf, Z(40), "%Od", tmv)
    T('u', strftime, buf, Z(40), "%OY", tmv)
    T('u', strftime, buf, Z(40), "%1", tmv)
    T('u', strftime, buf, Z(40), "%-d", tmv)
    T('u', strftime, buf, Z(40), "%_d", tmv)
    T('u', strftime, buf, Z(40), "ab%Qcd", tmv)
    T('u', strftime, buf, Z(40), "%A", TM(0, 0, 0, 1, 0, 100, 7, 0))
    T('u', strftime, buf, Z(40), "%A", TM(0, 0, 0, 1, 0, 100, -1, 0))
    T('u', strftime, buf, Z(40), "%A", TM(0, 0, 0, 1, 12, 100, 6, 0))
    T('u', strftime, buf, Z(40), "%a", TM(0, 0, 0, 1, 0, 100, 7, 0))
    T('u', strftime, buf, Z(40), "%B", TM(0, 0, 0, 1, 12, 100, 6, 0))
    T('u', strftime, buf, Z(40), "%B", TM(0, 0, 0, 1, -1, 100, 6, 0))
    T('u', strftime, buf, Z(40), "%B", TM(0, 0, 0, 1, 0, 100, 7, 0))
    T('u', strftime, buf, Z(40), "%b", TM(0, 0, 0, 1, 12, 100, 6, 0))
    T('u', strftime, buf, Z(40), "%m", TM(0, 0, 0, 1, 12, 100, 6, 0))
    T('u', strftime, buf, Z(40), "%d", TM(0, 0, 0, 0, 0, 100, 6, 0))
    T('u', strftime, buf, Z(40), "%d", TM(0, 0, 0, 32, 0, 100, 6, 0))
    T('u', strftime, buf, Z(40), "%e", TM(0, 0, 0, 32, 0, 100, 6, 0))
    T('u', strftime, buf, Z(40), "%H", TM(0, 0, 24, 1, 0, 100, 6, 0))
    T('u', strftime, buf, Z(40), "%H", TM(0, 0, -1, 1, 0, 100, 6, 0))
    T('u', strftime, buf, Z(40), "%I", TM(0, 0, 24, 1, 0, 100, 6, 0))
    T('u', strftime, buf, Z(40), "%p", TM(0, 0, 24, 1, 0, 100, 6, 0))
    T('u', strftime, buf, Z(40), "%M", TM(0, 60, 0, 1, 0, 100, 6, 0))
    T('u', strftime, buf, Z(40), "%S", TM(60, 0, 0, 1, 0, 100, 6, 0))
    T('u', strftime, buf, Z(40), "%S", TM(61, 0, 0, 1, 0, 100, 6, 0))
    T('u', strftime, buf, Z(40), "%S", TM(-1, 0, 0, 1, 0, 100, 6, 0))
    T('u', strftime, buf, Z(40), "%j", TM(0, 0, 0, 1, 0, 100, 6, 366))
    T('u', strftime, buf, Z(40), "%j", TM(0, 0, 0, 1, 0, 100, 6, -1))
    T('u', strftime, buf, Z(40), "%Y", TM(0, 0, 0, 1, 0, -1901, 6, 0))
    T('u', strftime, buf, Z(40), "%Y", TM(0, 0, 0, 1, 0, -1900, 6, 0))
    T('u', strftime, buf, Z(40), "%Y", TM(0, 0, 0, 1, 0, 8100, 6, 0))
    T('u', strftime, buf, Z(40), "%Y", TM(0, 0, 0, 1, 0, 8099, 6, 0))
    T('u', strftime, buf, Z(40), "%y", TM(0, 0, 0, 1, 0, -1, 6, 0))
    T('u', strftime, buf, Z(40), "%w", TM(0, 0, 0, 1, 0, 100, 7, 0))
    T('u', strftime, buf, Z(40), "%U", TM(0, 0, 0, 1, 0, 100, 7, 0))
    T('u', strftime, buf, Z(40), "%U", TM(0, 0, 0, 1, 0, 100, 6, 366))
    T('u', strftime, buf, Z(40), "%c", TM(0, 0, 0, 1, 12, 100, 6, 0))
    T('u', strftime, buf, Z(40), "%x", TM(0, 0, 0, 32, 0, 100, 6, 0))
    T('u', strftime, buf, Z(40), "%X", TM(0, 0, 24, 1, 0, 100, 6, 0))
    T('u', strftime, buf, Z(40), "%Y", TM(0, 0, 24, 1, 12, 100, 7, 0))
    T('u', strftime, buf, Z(40), "abc", TM(0, 0, 24, 1, 12, 100, 7, 0))
    T('u', strftime, buf, Z(40), "%A %d %B %Y %H:%M:%S", TM(5, 4, 3, 9, 1, 101, 2, 39))
    T('u', wcsftime, wbuf, Z(30), L"%A", tmv)
    T('u', wcsftime, wbuf, Z(30), L"%A", TM(0, 0, 0, 1, 0, 100, 7, 0))
    T('u', wcsftime, wbuf, Z(30), L"%k", tmv)
    T('u', wcsftime, wbuf, Z(30), L"%", tmv)
    T('p', _gmtime64, TV(0x793582aff))
    T('p', _gmtime64, TV(0x793582b00))
    T('p', _gmtime64, TV(0x7935de67f))
    T('p', _gmtime64, TV(0x7935de680))
    T('p', _gmtime64, TV(-43200))
    T('p', _gmtime64, TV(-43201))
    T('p', _localtime64, TV(0x793582aff))
    T('p', _localtime64, TV(0x793582b00))
    T('p', _localtime64, TV(0x7935de67f))
    T('p', _localtime64, TV(0x7935de680))
    T('p', _localtime64, t0)
    T('p', _localtime64, TV(-43200))
    T('i', _gmtime64_s, buf, TV(0x7935de67f))
    T('i', _gmtime64_s, buf, TV(0x7935de680))
    T('i', _gmtime64_s, buf, TV(-43200))
    T('i', _gmtime64_s, buf, TV(-43201))
    T('i', _localtime64_s, buf, tbig)
    T('i', _localtime64_s, buf, t0)
    T('i', _get_tzname, zp, buf, Z(30), 0)
    T('i', _get_tzname, zp, buf, Z(30), 1)
    T('i', _get_tzname, zp, buf, Z(30), 2)
    T('i', _get_tzname, zp, buf, Z(30), -1)
    T('i', _get_tzname, zp, buf, Z(4), 0)
    T('i', _get_tzname, zp, buf, Z(3), 0)
    T('i', _get_tzname, zp, buf, Z(0), 0)
    T('i', _ftime64_s, big)
    /* ── Searching and sorting ── */
    T('p', bsearch_s, k5, arr, Z(5), Z(4), cbs, ip)
    T('p', bsearch_s, k4, arr, Z(5), Z(4), cbs, ip)
    T('p', bsearch_s, k5, arr, Z(5), Z(4), cbs, NULL)
    T('p', bsearch_s, k5, arr, Z(0), Z(4), cbs, NULL)
    T('p', bsearch_s, k5, NULL, Z(0), Z(4), cbs, NULL)
    T('p', bsearch_s, NULL, arr, Z(5), Z(4), cbs, NULL)
    T('p', bsearch_s, k5, arr, Z(5), Z(0), cbs, NULL)
    T('p', bsearch_s, k5, arr, Z(5), Z(4), NULL, NULL)
    T('p', bsearch_s, NULL, arr, Z(0), Z(4), cbs, NULL)
    T('v', qsort_s, un, Z(5), Z(4), cbs, ip)
    T('v', qsort_s, un, Z(5), Z(4), cbs, NULL)
    T('v', qsort_s, un, Z(1), Z(4), cbs, ip)
    T('v', qsort_s, un, Z(0), Z(4), cbs, ip)
    T('v', qsort_s, NULL, Z(0), Z(4), cbs, NULL)
    T('v', qsort_s, un, Z(5), Z(0), cbs, NULL)
    T('v', qsort_s, un, Z(0), Z(4), NULL, NULL)
    T('p', _lfind, k5, arr, np, 4, cb)
    T('p', _lfind, k4, arr, np, 4, cb)
    T('p', _lfind, k5, arr, np, 0, cb)
    T('p', _lsearch, k5, arr, np, 4, cb)
    T('p', _lsearch, k4, arr, np, 4, cb)
    T('p', _lsearch, NULL, arr, np, 4, cb)
    T('p', _lsearch, k4, arr, NULL, 4, cb)
    T('p', _lsearch, k4, arr, np, 4, NULL)
    T('p', _lsearch, k4, arr, np, 0, cb)
    /* ── Memory ── */
    T('u', _aligned_msize, am, Z(16), Z(0))
    T('u', _aligned_msize, am, Z(32), Z(0))
    T('u', _aligned_msize, am, Z(8), Z(0))
    T('u', _aligned_msize, am, Z(1), Z(0))
    T('u', _aligned_msize, am, Z(16), Z(4))
    T('u', _aligned_msize, am, Z(16), Z(8))
    T('u', _aligned_msize, am, Z(3), Z(0))
    T('u', _aligned_msize, am, Z(0), Z(0))
    T('u', _aligned_msize, am64, Z(64), Z(0))
    T('p', _expand, mem, Z(8))
    T('p', _expand, mem, Z(100))
    T('p', _expand, mem, Z(101))
    T('p', _expand, mem, Z(200))
    T('p', _expand, mem, Z(100000))
    T('p', _expand, mem, Z(0))
    T('p', _expand, mem, Z(-1))
    T('p', _expand, mem, Z(-64))
    T('i', _heapwalk, hi)
    T('i', _heapwalk, hibad)
    S(walk_mem)
    S(error_modes)
    T('i', _set_error_mode, 3)
    T('i', _set_error_mode, 4)
    T('i', _set_error_mode, -1)
    T('p', malloc, Z(-32))
    T('p', malloc, Z(-33))
    T('p', calloc, Z(0x10000), Z(0x10000))
    T('p', calloc, Z(-1), Z(0))
    T('p', realloc, mem, Z(-1))
    T('p', _recalloc, mem, Z(-1), Z(2))
    T('i', _setmbcp, 12345678)
    T('i', _setmbcp, 932)
    T('i', _setmbcp, 1)
    T('i', _setmbcp, 65001)
    T('i', _register_onexit_function, NULL, cb)
    T('i', _register_onexit_function, buf, NULL)
    T('i', _configthreadlocale, -1)
    T('i', _configthreadlocale, 0)
    T('i', raise, 0)
    T('i', raise, 1)
    T('i', raise, 3)
    T('i', raise, 5)
    T('i', raise, 7)
    T('i', raise, 9)
    T('i', raise, 10)
    T('i', raise, 12)
    T('i', raise, 14)
    T('i', raise, 16)
    T('i', raise, 20)
    T('i', raise, 23)
    T('i', raise, -1)
    default:
        break;
    }
}

enum { COUNT = __COUNTER__ - FIRST };

/* ── One case ── */

static void show_pointer(char *to, intptr_t p)
{
    char *c = (char *)p;
    if (!p) strcpy(to, "NULL");
    else if ((void *)p == (void *)buf) strcpy(to, "buf");
    else if ((void *)p == (void *)str) strcpy(to, "str");
    else if ((void *)p == (void *)up) strcpy(to, "up");
    else if ((void *)p == (void *)big) strcpy(to, "big");
    else if ((void *)p == (void *)wbuf) strcpy(to, "wbuf");
    else if ((void *)p == (void *)wstr) strcpy(to, "wstr");
    else if ((void *)p == (void *)wup) strcpy(to, "wup");
    else if ((void *)p == (void *)wbig) strcpy(to, "wbig");
    else if ((void *)p == mem) strcpy(to, "mem");
    else if ((void *)p == fs) strcpy(to, "fs");
    else if (c >= (char *)arr && c < (char *)(arr + 8)) sprintf(to, "arr+%d", (int)((c - (char *)arr) / 4));
    else if (c >= (char *)un && c < (char *)(un + 8)) sprintf(to, "un+%d", (int)((c - (char *)un) / 4));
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

/* `count` bytes as hex, the fill cut from the end. */
static void hex(char *to, const void *from, int count)
{
    const unsigned char *p = (const unsigned char *)from;
    int i;
    while (count > 0 && p[count - 1] == 'x')
        count--;
    *to = 0;
    for (i = 0; i < count; i++)
        to += sprintf(to, "%02x", p[i]);
}

static void whex(char *to, const wchar_t *p, int count)
{
    int i;
    while (count > 0 && p[count - 1] == L'x')
        count--;
    *to = 0;
    for (i = 0; i < count; i++)
        to += sprintf(to, i ? ",%04x" : "%04x", p[i]);
}

static void ints(char *to, const int *p, int count)
{
    int i;
    while (count > 0 && p[count - 1] == 0x78787878)
        count--;
    *to = 0;
    for (i = 0; i < count; i++)
        to += sprintf(to, i ? ",%d" : "%d", p[i]);
}

/* The file's first bytes, as it is on the disk. */
static void file_hex(char *to, const char *name)
{
    unsigned char data[24];
    DWORD n = 0, i;
    HANDLE h = CreateFileA(name, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING, 0, NULL);
    strcpy(to, "none");
    if (h == INVALID_HANDLE_VALUE)
        return;
    ReadFile(h, data, sizeof data, &n, NULL);
    CloseHandle(h);
    *to = 0;
    for (i = 0; i < n; i++)
        to += sprintf(to, "%02x", data[i]);
}

static void one(char mode, int n)
{
    static char line[4096], b[200], s[80], w[400], ws[80], u[80], wu[80], a[120], un_[120], more[1200], ret[64];
    char *m = more;
    unsigned fault;
    int e, d;
    run(n, 1);
    if (!label)
        return;
    prepare();
    if (mode == 'h') {
        SetHandler set = (SetHandler)get("_set_invalid_parameter_handler");
        if (!set) {
            printf("crt %s %c %d %s: no handler to set\n", dll, mode, n, label);
            return;
        }
        set(on_invalid);
    }
    *errno_() = 0;
    if (doserrno_)
        *doserrno_() = 0;
    fault = (unsigned)guarded(n);
    e = *errno_();
    d = doserrno_ ? *doserrno_() : -1;
    if (absent) {
        printf("crt %s %c %d %s: absent\n", dll, mode, n, label);
        return;
    }
    switch (kind) {
    case 'i': sprintf(ret, "%d", (int)rp); break;
    case 'p': show_pointer(ret, rp); break;
    case 's':
    case 'w': strcpy(ret, rp ? "ptr" : "NULL"); break;
    case 'h': if (rp >= -16 && rp <= 16) sprintf(ret, "%d", (int)rp); else strcpy(ret, "other"); break;
    case 'u': if ((size_t)rp == (size_t)-1) strcpy(ret, "-1"); else sprintf(ret, "%Iu", (size_t)rp); break;
    case 'q': sprintf(ret, "%lld", rq); break;
    case 'd': sprintf(ret, "%.17g", rd); break;
    default: strcpy(ret, "void"); break;
    }
    hex(b, buf, 48);
    hex(s, str, 16);
    whex(w, wbuf, 30);
    whex(ws, wstr, 8);
    hex(u, up, 16);
    whex(wu, wup, 8);
    ints(a, arr, 8);
    ints(un_, un, 8);
    *m = 0;
    if (!fault && rp && kind == 's') {
        m += sprintf(m, " text=");
        hex(m, (void *)rp, (int)strlen((char *)rp));
        m += strlen(m);
    }
    if (!fault && rp && kind == 'w') {
        m += sprintf(m, " wtext=");
        whex(m, (wchar_t *)rp, (int)wcslen((wchar_t *)rp));
        m += strlen(m);
    }
    if (starts("_expand") && get("_msize")) {
        void *block = rp && !fault ? (void *)rp : mem;
        m += sprintf(m, " msize=%Iu", (size_t)((FP)get("_msize"))(block));
    }
    if (starts("_fwrite_nolock") || starts("_putw") || starts("__stdio_common_vfprintf")) {
        FP flush = (FP)get("fflush");
        if (flush && fs)
            flush(fs);
        m += sprintf(m, " file=");
        file_hex(m, "inv2424.tmp");
        m += strlen(m);
    }
    if (starts("tmpnam_s(big") || starts("_getdcwd(3") || starts("_searchenv") || starts("_get_pgmptr")) {
        int i, length = -1;
        for (i = 0; i < 299; i++)
            if (!big[i]) { length = i; break; }
        m += sprintf(m, " biglen=%d", length);
    }
    if (starts("_wtmpnam_s(wbig") || starts("_wgetdcwd(3")) {
        int i, length = -1;
        for (i = 0; i < 299; i++)
            if (!wbig[i]) { length = i; break; }
        m += sprintf(m, " biglen=%d", length);
    }
    if (extra[0])
        m += sprintf(m, " extra=%s", extra);
    sprintf(line,
            "crt %s %c %d %s: ret=%s errno=%d dos=%d invalid=%d eih=%d buf=%s str=%s wbuf=%s wstr=%s up=%s wup=%s "
            "ip=%d ip2=%d zp=%Iu pp=%s arr=%s un=%s np=%u%s fault=%x\n",
            dll, mode, n, label, ret, e, d, invalid, eih, b, s, w, ws, u, wu, ipv, ip2v, zpv,
            ppv == NULL ? "NULL" : ppv == (void *)(intptr_t)0x11 ? "kept" : ppv == fs ? "fs" : "set", a, un_, npv, more, fault);
    fputs(line, stdout);
}

/* ── The parent: each case in a process of its own ── */

static char self[MAX_PATH];

static HANDLE start(const char *args, PROCESS_INFORMATION *pi)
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
    if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, pi)) {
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
    if (!label)
        return;
    if (!start(args, &pi))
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

int main(int argc, char **argv)
{
    const char *what;
    if (argc < 4)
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
    if (!strcmp(what, "all")) {
        char dir[40];
        int n;
        sprintf(dir, "c%c%c%d", dll[0], argv[3][0], (int)sizeof(void *) * 8);
        CreateDirectoryA(dir, NULL);
        SetCurrentDirectoryA(dir);
        printf("all %s %c: %d cases\n", dll, argv[3][0], (int)COUNT);
        for (n = 0; n < COUNT; n++)
            child(argv[3][0], n);
    } else if (!strcmp(what, "one") && argc > 4) {
        one(argv[3][0], atoi(argv[4]));
        fflush(stdout);
        TerminateProcess(GetCurrentProcess(), 0);
    } else {
        return 2;
    }
    fflush(stdout);
    return 0;
}
