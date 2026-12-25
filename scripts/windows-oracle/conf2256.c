/* What Windows' C runtimes (msvcrt.dll and ucrtbase.dll) answer for the
 * functions a conformance run found OTW lacking (#2256, #2257): the
 * multibyte character functions under several code pages, _tolower,
 * isblank, _isctype, wcstok, the counted collations, _ecvt and _fcvt,
 * _strdate and _strtime, the 32-bit time functions, _tempnam, tmpnam,
 * _searchenv, the floating-point control word, MSVCRT's version and
 * environment variables, and _beginthread.
 *
 * Each line is `section dll name case: values`. A function the DLL does
 * not export prints `absent`. Text that depends on the clock or the
 * machine is printed by its shape only (digits as 9, the temporary folder
 * as <T>).
 *
 * conf2256 SECTION DLL
 * cl /nologo /W3 /MT conf2256.c   (x64 and x86)
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

static HMODULE crt;
static const char *dll, *sec;

#define GET(type, name) type p_##name = (type)GetProcAddress(crt, #name)
#define ABSENT(name) printf("%s %s %s: absent\n", sec, dll, #name)

typedef int (__cdecl *I_I)(int);
typedef int (__cdecl *I_II)(int, int);
typedef int (__cdecl *I_IP)(int, void *);
typedef int (__cdecl *I_V)(void);
typedef unsigned (__cdecl *U_U)(unsigned);
typedef unsigned (__cdecl *U_S)(const unsigned char *);
typedef unsigned (__cdecl *U_UU)(unsigned, unsigned);
typedef size_t (__cdecl *Z_S)(const unsigned char *);
typedef size_t (__cdecl *Z_SS)(const unsigned char *, const unsigned char *);
typedef unsigned char *(__cdecl *S_SS)(const unsigned char *, const unsigned char *);
typedef unsigned char *(__cdecl *S_SZ)(const unsigned char *, size_t);
typedef unsigned char *(__cdecl *S_S)(unsigned char *);
typedef int (__cdecl *I_SZ)(const unsigned char *, size_t);
typedef int (__cdecl *I_SS)(const unsigned char *, const unsigned char *);
typedef void (__cdecl *V_SS)(unsigned char *, const unsigned char *);
typedef int (__cdecl *I_SSZ)(const char *, const char *, size_t);
typedef int (__cdecl *I_SSZP)(const char *, const char *, size_t, void *);
typedef int (__cdecl *I_WWZ)(const WCHAR *, const WCHAR *, size_t);
typedef WCHAR *(__cdecl *W_WWP)(WCHAR *, const WCHAR *, WCHAR **);
typedef char *(__cdecl *Cvt)(double, int, int *, int *);
typedef int (__cdecl *Atodbl)(double *, char *);
typedef char *(__cdecl *S_B)(char *);
typedef WCHAR *(__cdecl *W_B)(WCHAR *);
typedef int (__cdecl *I_BZ)(char *, size_t);
typedef void *(__cdecl *P_P)(const void *);
typedef int (__cdecl *I_PP)(void *, const void *);
typedef int (__cdecl *I_P)(void *);
typedef __int64 (__cdecl *Q_P)(void *);
typedef char *(__cdecl *Tempnam)(const char *, const char *);
typedef void (__cdecl *Searchenv)(const char *, const char *, char *);
typedef int (__cdecl *Putenv)(const char *);
typedef void (__cdecl *Free)(void *);
typedef int *(__cdecl *Errno)(void);
typedef unsigned (__cdecl *Controlfp)(unsigned, unsigned);
typedef int (__cdecl *Control2)(unsigned, unsigned, unsigned *, unsigned *);
typedef int (__cdecl *I_PI)(void *, int);
typedef uintptr_t (__cdecl *Beginthread)(void (__cdecl *)(void *), unsigned, void *);
typedef void (__cdecl *Handler)(const WCHAR *, const WCHAR *, const WCHAR *, unsigned, uintptr_t);
typedef Handler (__cdecl *SetHandler)(Handler);

static void __cdecl quiet(const WCHAR *a, const WCHAR *b, const WCHAR *c, unsigned d, uintptr_t e)
{
    (void)a; (void)b; (void)c; (void)d; (void)e;
}

static void hex(const char *what, const unsigned char *bytes, size_t count)
{
    size_t i;
    printf("%s %s %s:", sec, dll, what);
    for (i = 0; i < count; i++)
        printf(" %02x", bytes[i]);
    printf("\n");
}

/* ── The multibyte character functions ──────────────────────────────── */

static void mbcs_page(int page)
{
    static const unsigned char s1[] = "a\x81\x40" "b\x82\xA0" "c";
    static const unsigned char s2[] = "ab\xB1\xB2\x81";
    static const unsigned char set[] = "a\x81\x40";
    static const unsigned chars[] = {0x20, 0x41, 0x61, 0x7E, 0xA1, 0xB1, 0xDF, 0x8140, 0x8260, 0x8281, 0x829F,
                                     0x82A0, 0x82F1, 0x8340, 0x8393, 0x8396, 0x889F, 0x9872, 0x989F, 0xEAA4,
                                     0x2121, 0x2422, 0x2522, 0x3021, 0x7E7E, 0x8540, 0x817F, 0xFFFF};
    GET(I_I, _setmbcp); GET(I_V, _getmbcp); GET(I_I, _ismbblead); GET(I_I, _ismbbtrail); GET(I_II, _mbbtype);
    GET(Z_S, _mbslen); GET(U_S, _mbsnextc); GET(S_SZ, _mbsninc); GET(S_S, _mbsrev); GET(S_SS, _mbsspnp);
    GET(Z_SS, _mbsspn); GET(I_SZ, _mbsbtype); GET(I_SS, _ismbslead); GET(I_SS, _ismbstrail); GET(V_SS, _mbccpy);
    GET(U_U, _ismbcl0); GET(U_U, _ismbcl1); GET(U_U, _ismbcl2); GET(U_U, _ismbclegal); GET(U_U, _ismbckata);
    GET(U_U, _ismbchira); GET(U_U, _mbbtombc); GET(U_U, _mbctombb); GET(U_U, _mbcjistojms); GET(U_U, _mbcjmstojis);
    GET(U_U, _mbctohira); GET(U_U, _mbctokata); GET(U_U, _mbctolower); GET(U_U, _mbctoupper);
    unsigned char *table = (unsigned char *)GetProcAddress(crt, "_mbctype");
    char name[64], map[257];
    int i, c;
    if (!p__setmbcp || !p__getmbcp) {
        ABSENT(_setmbcp);
        return;
    }
    if (page != 1)
        printf("%s %s cp%d _setmbcp: %d\n", sec, dll, page, p__setmbcp(page));
    printf("%s %s cp%d _getmbcp: %d\n", sec, dll, page, p__getmbcp());
#define MAP(fn, expr) \
    if (p_##fn) { \
        for (c = 0; c < 256; c++) { int v = (expr); map[c] = v < 0 ? 'x' : v > 9 ? '+' : (char)('0' + v); } \
        map[256] = 0; printf("%s %s cp%d %s: %s\n", sec, dll, page, name, map); \
    } else printf("%s %s cp%d %s: absent\n", sec, dll, page, name);
    strcpy(name, "_ismbblead"); MAP(_ismbblead, p__ismbblead(c) != 0)
    strcpy(name, "_ismbbtrail"); MAP(_ismbbtrail, p__ismbbtrail(c) != 0)
    strcpy(name, "_mbbtype0"); MAP(_mbbtype, p__mbbtype(c, 0))
    strcpy(name, "_mbbtype1"); MAP(_mbbtype, p__mbbtype(c, 1))
    strcpy(name, "_mbbtype2"); MAP(_mbbtype, p__mbbtype(c, 2))
    if (table) {
        sprintf(name, "cp%d _mbctype", page);
        hex(name, table, 257);
    }
#define STR(label, s) \
    if (p__mbslen) printf("%s %s cp%d _mbslen %s: %d\n", sec, dll, page, label, (int)p__mbslen(s)); \
    if (p__mbsnextc) { printf("%s %s cp%d _mbsnextc %s:", sec, dll, page, label); \
        for (i = 0; i < (int)sizeof(s) - 1; i++) printf(" %x", p__mbsnextc(s + i)); printf("\n"); } \
    if (p__mbsninc) { printf("%s %s cp%d _mbsninc %s:", sec, dll, page, label); \
        for (i = 0; i < 6; i++) { unsigned char *at = p__mbsninc(s, i); printf(" %d", at ? (int)(at - s) : -1); } printf("\n"); } \
    if (p__mbsbtype) { printf("%s %s cp%d _mbsbtype %s:", sec, dll, page, label); \
        for (i = 0; i < (int)sizeof(s) + 1; i++) printf(" %d", p__mbsbtype(s, i)); printf("\n"); } \
    if (p__ismbslead) { printf("%s %s cp%d _ismbslead %s:", sec, dll, page, label); \
        for (i = 0; i < (int)sizeof(s) - 1; i++) printf(" %d", p__ismbslead(s, s + i)); printf("\n"); } \
    if (p__ismbstrail) { printf("%s %s cp%d _ismbstrail %s:", sec, dll, page, label); \
        for (i = 0; i < (int)sizeof(s) - 1; i++) printf(" %d", p__ismbstrail(s, s + i)); printf("\n"); } \
    if (p__mbsrev) { unsigned char copy[16]; memcpy(copy, s, sizeof(s)); p__mbsrev(copy); \
        sprintf(name, "cp%d _mbsrev %s", page, label); hex(name, copy, sizeof(s) - 1); } \
    if (p__mbsspn) printf("%s %s cp%d _mbsspn %s: %d\n", sec, dll, page, label, (int)p__mbsspn(s, set)); \
    if (p__mbsspnp) { unsigned char *at = p__mbsspnp(s, set); \
        printf("%s %s cp%d _mbsspnp %s: %d\n", sec, dll, page, label, at ? (int)(at - s) : -1); } \
    if (p__mbccpy) { for (i = 0; i < (int)sizeof(s) - 1; i++) { unsigned char out[4] = {0xEE, 0xEE, 0xEE, 0xEE}; \
        p__mbccpy(out, s + i); sprintf(name, "cp%d _mbccpy %s %d", page, label, i); hex(name, out, 3); } }
    STR("s1", s1)
    STR("s2", s2)
    if (!p__mbslen) ABSENT(_mbslen);
    if (!p__mbsnextc) ABSENT(_mbsnextc);
    if (!p__mbsninc) ABSENT(_mbsninc);
    if (!p__mbsbtype) ABSENT(_mbsbtype);
    if (!p__ismbslead) ABSENT(_ismbslead);
    if (!p__ismbstrail) ABSENT(_ismbstrail);
    if (!p__mbsrev) ABSENT(_mbsrev);
    if (!p__mbsspn) ABSENT(_mbsspn);
    if (!p__mbsspnp) ABSENT(_mbsspnp);
    if (!p__mbccpy) ABSENT(_mbccpy);
#define CH(fn) \
    if (p_##fn) { printf("%s %s cp%d %s:", sec, dll, page, #fn); \
        for (i = 0; i < (int)(sizeof(chars) / sizeof(chars[0])); i++) printf(" %x", p_##fn(chars[i])); printf("\n"); } \
    else printf("%s %s cp%d %s: absent\n", sec, dll, page, #fn);
    CH(_ismbcl0) CH(_ismbcl1) CH(_ismbcl2) CH(_ismbclegal) CH(_ismbckata) CH(_ismbchira) CH(_mbbtombc) CH(_mbctombb)
    CH(_mbcjistojms) CH(_mbcjmstojis) CH(_mbctohira) CH(_mbctokata) CH(_mbctolower) CH(_mbctoupper)
    /* The whole single-byte to double-byte table, and its way back. */
    if (p__mbbtombc && p__mbctombb && page == 932) {
        printf("%s %s cp%d _mbbtombc table:", sec, dll, page);
        for (c = 0x20; c < 0xE0; c++)
            printf(" %x", p__mbbtombc(c));
        printf("\n%s %s cp%d _mbctombb table:", sec, dll, page);
        for (c = 0x8140; c < 0x8400; c++) {
            unsigned back = p__mbctombb(c);
            if (back != (unsigned)c)
                printf(" %x=%x", c, back);
        }
        printf("\n");
    }
}

static void mbcs(void)
{
    static const int pages[] = {1, 932, 1252, 936, 949, 950, 0, 99999, -3, -2, 65001};
    int i;
    for (i = 0; i < (int)(sizeof(pages) / sizeof(pages[0])); i++)
        mbcs_page(pages[i]);
}

/* ── Characters, tokens and collation ───────────────────────────────── */

static void chars(void)
{
    static const int cs[] = {'A', 'Z', 'a', 'z', '1', '[', '@', ' ', 9, 10, 0xA0, 0xC9, 0xE9, 0, 255};
    static const int masks[] = {1, 2, 4, 8, 0x10, 0x20, 0x40, 0x80, 0x100, 0x103, 0x8000};
    static const char *const pairs[][2] = {{"abc", "abd"}, {"ABC", "abd"}, {"a", "B"}, {"B", "a"}, {"abc", "ABC"}, {"a_", "aB"}};
    static const WCHAR *const wpairs[][2] = {{L"abc", L"abd"}, {L"ABC", L"abd"}, {L"a", L"B"}, {L"B", L"a"}, {L"abc", L"ABC"}, {L"a_", L"aB"}};
    GET(I_I, _tolower); GET(I_I, _toupper); GET(I_I, isblank); GET(I_I, iswblank); GET(I_IP, _isblank_l);
    GET(I_IP, _iswblank_l); GET(I_II, _isctype); GET(I_IP, _tolower_l); GET(I_IP, _toupper_l);
    GET(I_SSZP, _memicmp_l); GET(I_SSZP, _strnicmp_l); GET(W_WWP, wcstok); GET(I_SSZ, _strncoll);
    GET(I_SSZ, _strnicoll); GET(I_WWZ, _wcsncoll); GET(I_WWZ, _wcsnicoll);
    int i, k;
#define EACH(fn, expr) \
    if (p_##fn) { printf("%s %s %s:", sec, dll, #fn); \
        for (i = 0; i < (int)(sizeof(cs) / sizeof(cs[0])); i++) printf(" %x", (unsigned)(expr)); printf("\n"); } \
    else ABSENT(fn);
    EACH(_tolower, p__tolower(cs[i]))
    EACH(_toupper, p__toupper(cs[i]))
    EACH(isblank, p_isblank(cs[i]) != 0)
    EACH(iswblank, p_iswblank(cs[i]) != 0)
    EACH(_isblank_l, p__isblank_l(cs[i], NULL) != 0)
    EACH(_iswblank_l, p__iswblank_l(cs[i], NULL) != 0)
    EACH(_tolower_l, p__tolower_l(cs[i], NULL))
    EACH(_toupper_l, p__toupper_l(cs[i], NULL))
    if (p_iswblank)
        printf("%s %s iswblank wide: %d %d %d\n", sec, dll, p_iswblank(0x3000) != 0, p_iswblank(0x2003) != 0, p_iswblank(0x200B) != 0);
    if (p__isctype) {
        for (k = 0; k < (int)(sizeof(masks) / sizeof(masks[0])); k++) {
            printf("%s %s _isctype %x:", sec, dll, masks[k]);
            for (i = 0; i < (int)(sizeof(cs) / sizeof(cs[0])); i++)
                printf(" %x", p__isctype(cs[i], masks[k]));
            printf("\n");
        }
    } else ABSENT(_isctype);
    for (i = 0; i < 6; i++) {
        size_t n;
        for (n = 0; n <= 3; n++) {
            if (p__memicmp_l) printf("%s %s _memicmp_l %d %d: %d\n", sec, dll, i, (int)n, p__memicmp_l(pairs[i][0], pairs[i][1], n, NULL));
            if (p__strnicmp_l) printf("%s %s _strnicmp_l %d %d: %d\n", sec, dll, i, (int)n, p__strnicmp_l(pairs[i][0], pairs[i][1], n, NULL));
            if (p__strncoll) printf("%s %s _strncoll %d %d: %d\n", sec, dll, i, (int)n, p__strncoll(pairs[i][0], pairs[i][1], n));
            if (p__strnicoll) printf("%s %s _strnicoll %d %d: %d\n", sec, dll, i, (int)n, p__strnicoll(pairs[i][0], pairs[i][1], n));
            if (p__wcsncoll) printf("%s %s _wcsncoll %d %d: %d\n", sec, dll, i, (int)n, p__wcsncoll(wpairs[i][0], wpairs[i][1], n));
            if (p__wcsnicoll) printf("%s %s _wcsnicoll %d %d: %d\n", sec, dll, i, (int)n, p__wcsnicoll(wpairs[i][0], wpairs[i][1], n));
        }
    }
    if (!p__memicmp_l) ABSENT(_memicmp_l);
    if (!p__strnicmp_l) ABSENT(_strnicmp_l);
    if (!p__strncoll) ABSENT(_strncoll);
    if (!p__strnicoll) ABSENT(_strnicoll);
    if (!p__wcsncoll) ABSENT(_wcsncoll);
    if (!p__wcsnicoll) ABSENT(_wcsnicoll);
    if (p_wcstok) {
        WCHAR text[] = L" a,b  c,", other[] = L"x y", *context = (WCHAR *)1, *token;
        /* (MSVCRT's takes two arguments: the third is not read.) */
        token = p_wcstok(text, L" ,", &context);
        for (i = 0; i < 6; i++) {
            printf("%s %s wcstok %d: %d\n", sec, dll, i, token ? (int)(token - text) : -1);
            if (!token) break;
            token = p_wcstok(NULL, L" ,", &context);
        }
        hex("wcstok text", (const unsigned char *)text, sizeof(text));
        token = p_wcstok(other, L" ", &context);
        printf("%s %s wcstok other: %d\n", sec, dll, token ? (int)(token - other) : -1);
        token = p_wcstok(NULL, L" ", &context);
        printf("%s %s wcstok other next: %d\n", sec, dll, token ? (int)(token - other) : -1);
    } else ABSENT(wcstok);
}

/* ── _ecvt, _fcvt, _atodbl ──────────────────────────────────────────── */

static void cvt(void)
{
    static const double values[] = {0.0, 1.0, 123.456, 0.00123, -9.995, 1e21, 0.5, 99.999, -0.0, 1e-10, 2.5, 0.05};
    static const int digits[] = {0, 1, 3, 10, 20, -1, -3};
    GET(Cvt, _ecvt); GET(Cvt, _fcvt); GET(Atodbl, _atodbl);
    int i, k;
    for (i = 0; i < (int)(sizeof(values) / sizeof(values[0])); i++) {
        for (k = 0; k < (int)(sizeof(digits) / sizeof(digits[0])); k++) {
            int dec = -99, sign = -99;
            if (p__ecvt) {
                char *text = p__ecvt(values[i], digits[k], &dec, &sign);
                printf("%s %s _ecvt %d %d: \"%s\" %d %d\n", sec, dll, i, digits[k], text ? text : "(null)", dec, sign);
            }
            dec = sign = -99;
            if (p__fcvt) {
                char *text = p__fcvt(values[i], digits[k], &dec, &sign);
                printf("%s %s _fcvt %d %d: \"%s\" %d %d\n", sec, dll, i, digits[k], text ? text : "(null)", dec, sign);
            }
        }
    }
    if (!p__ecvt) ABSENT(_ecvt);
    if (!p__fcvt) ABSENT(_fcvt);
    if (p__atodbl) {
        static const char *const texts[] = {"1.5e3", "  -2.25x", "abc", "", "1e400", "1e-400", "0x10", "inf"};
        for (i = 0; i < 8; i++) {
            double value = 7.0;
            char copy[16];
            int ret;
            strcpy(copy, texts[i]);
            ret = p__atodbl(&value, copy);
            printf("%s %s _atodbl %d: %d %.17g\n", sec, dll, i, ret, value);
        }
    } else ABSENT(_atodbl);
}

/* ── Dates, times and the 32-bit time functions ─────────────────────── */

static const char *shape(const char *text, char *out)
{
    int i;
    for (i = 0; text[i] && i < 60; i++)
        out[i] = text[i] >= '0' && text[i] <= '9' ? '9' : text[i];
    out[i] = 0;
    return out;
}

struct tm32 { int sec, min, hour, mday, mon, year, wday, yday, isdst; };

static void print_tm(const char *what, int index, const struct tm32 *tm)
{
    if (!tm)
        printf("%s %s %s %d: null\n", sec, dll, what, index);
    else
        printf("%s %s %s %d: %d %d %d %d %d %d %d %d %d\n", sec, dll, what, index, tm->sec, tm->min, tm->hour,
               tm->mday, tm->mon, tm->year, tm->wday, tm->yday, tm->isdst);
}

static void times(void)
{
    static const int stamps[] = {0, 86399, 86400, 951782400, 1700000000, 0x7FFFFFFF, 43200};
    static const struct tm32 made[] = {{0, 0, 0, 1, 0, 70, 0, 0, 0}, {59, 59, 23, 31, 11, 99, 0, 0, 0},
                                       {0, 0, 0, 29, 1, 100, 0, 0, 0}, {70, 61, 25, 32, 12, 100, 0, 0, 0},
                                       {0, 0, 0, 1, 0, 69, 0, 0, 0}, {7, 14, 3, 19, 0, 138, 0, 0, 0},
                                       {8, 14, 3, 19, 0, 138, 0, 0, 0}, {0, 0, 0, 1, 0, 70, 0, 0, 1}};
    GET(S_B, _strdate); GET(S_B, _strtime); GET(W_B, _wstrdate); GET(W_B, _wstrtime); GET(I_BZ, _strdate_s);
    GET(I_BZ, _strtime_s); GET(P_P, _gmtime32); GET(I_PP, _gmtime32_s); GET(P_P, _localtime32);
    GET(I_PP, _localtime32_s); GET(I_P, _mkgmtime32); GET(I_P, _mktime32); GET(P_P, gmtime); GET(P_P, _gmtime64);
    GET(Q_P, mktime); GET(S_B, _ctime32); GET(S_B, ctime); GET(Errno, _errno);
    char text[64], out[64];
    WCHAR wide[64];
    int i;
    if (p__strdate) {
        memset(text, 'x', sizeof(text));
        printf("%s %s _strdate: %d \"%s\" %d\n", sec, dll, p__strdate(text) == text, shape(text, out), text[9] == 'x');
    } else ABSENT(_strdate);
    if (p__strtime) {
        memset(text, 'x', sizeof(text));
        printf("%s %s _strtime: %d \"%s\" %d\n", sec, dll, p__strtime(text) == text, shape(text, out), text[9] == 'x');
    } else ABSENT(_strtime);
    if (p__wstrdate) {
        p__wstrdate(wide);
        WideCharToMultiByte(CP_ACP, 0, wide, -1, text, sizeof(text), NULL, NULL);
        printf("%s %s _wstrdate: \"%s\"\n", sec, dll, shape(text, out));
    } else ABSENT(_wstrdate);
    if (p__wstrtime) {
        p__wstrtime(wide);
        WideCharToMultiByte(CP_ACP, 0, wide, -1, text, sizeof(text), NULL, NULL);
        printf("%s %s _wstrtime: \"%s\"\n", sec, dll, shape(text, out));
    } else ABSENT(_wstrtime);
    for (i = 8; i <= 10; i++) {
        if (p__strdate_s && p__errno) {
            int ret;
            memset(text, 'x', sizeof(text));
            *p__errno() = 0;
            ret = p__strdate_s(text, i);
            printf("%s %s _strdate_s %d: %d errno %d \"%s\"\n", sec, dll, i, ret, *p__errno(), text[0] ? shape(text, out) : "");
        }
        if (p__strtime_s && p__errno) {
            int ret;
            memset(text, 'x', sizeof(text));
            *p__errno() = 0;
            ret = p__strtime_s(text, i);
            printf("%s %s _strtime_s %d: %d errno %d \"%s\"\n", sec, dll, i, ret, *p__errno(), text[0] ? shape(text, out) : "");
        }
    }
    if (!p__strdate_s) ABSENT(_strdate_s);
    if (!p__strtime_s) ABSENT(_strtime_s);
    for (i = 0; i < 7; i++) {
        int stamp = stamps[i];
        struct tm32 tm;
        if (p__gmtime32) print_tm("_gmtime32", i, (const struct tm32 *)p__gmtime32(&stamp));
        if (p__gmtime32_s) {
            int ret;
            memset(&tm, 0x55, sizeof(tm));
            ret = p__gmtime32_s(&tm, &stamp);
            printf("%s %s _gmtime32_s %d ret: %d\n", sec, dll, i, ret);
            print_tm("_gmtime32_s", i, &tm);
        }
    }
    if (!p__gmtime32) ABSENT(_gmtime32);
    if (!p__gmtime32_s) ABSENT(_gmtime32_s);
    printf("%s %s _localtime32: %s\n", sec, dll, p__localtime32 ? "present" : "absent");
    printf("%s %s _localtime32_s: %s\n", sec, dll, p__localtime32_s ? "present" : "absent");
    printf("%s %s _mktime32: %s\n", sec, dll, p__mktime32 ? "present" : "absent");
    printf("%s %s _ctime32: %s\n", sec, dll, p__ctime32 ? "present" : "absent");
    printf("%s %s ctime: %s\n", sec, dll, p_ctime ? "present" : "absent");
    printf("%s %s mktime: %s\n", sec, dll, p_mktime ? "present" : "absent");
    printf("%s %s __p__timezone: %s\n", sec, dll, GetProcAddress(crt, "__p__timezone") ? "present" : "absent");
    printf("%s %s __p__daylight: %s\n", sec, dll, GetProcAddress(crt, "__p__daylight") ? "present" : "absent");
    printf("%s %s __p__dstbias: %s\n", sec, dll, GetProcAddress(crt, "__p__dstbias") ? "present" : "absent");
    printf("%s %s __p__tzname: %s\n", sec, dll, GetProcAddress(crt, "__p__tzname") ? "present" : "absent");
    for (i = 0; i < 8; i++) {
        struct tm32 tm = made[i];
        if (p__mkgmtime32) {
            int ret = p__mkgmtime32(&tm);
            printf("%s %s _mkgmtime32 %d ret: %d\n", sec, dll, i, ret);
            print_tm("_mkgmtime32", i, &tm);
        }
    }
    if (!p__mkgmtime32) ABSENT(_mkgmtime32);
    {
        /* Which width `gmtime` reads: a 64-bit stamp past 2038. */
        __int64 big = 0x100000000;
        int negative = -1;
        __int64 negative64 = -1;
        if (p_gmtime) print_tm("gmtime 2^32", 0, (const struct tm32 *)p_gmtime(&big));
        else ABSENT(gmtime);
        if (p__gmtime32) print_tm("_gmtime32 -1", 0, (const struct tm32 *)p__gmtime32(&negative));
        if (p__gmtime64) print_tm("_gmtime64 -1", 0, (const struct tm32 *)p__gmtime64(&negative64));
        if (p__gmtime32_s && p__errno) {
            struct tm32 tm;
            int ret;
            memset(&tm, 0x55, sizeof(tm));
            *p__errno() = 0;
            ret = p__gmtime32_s(&tm, &negative);
            printf("%s %s _gmtime32_s -1 ret: %d errno %d\n", sec, dll, ret, *p__errno());
            print_tm("_gmtime32_s -1", 0, &tm);
        }
    }
}

/* ── _tempnam, tmpnam, _searchenv ───────────────────────────────────── */

static char temp[MAX_PATH];

/* `text` with the temporary folder as <T> and digits as 9. */
static const char *place(const char *text, char *out)
{
    size_t n = strlen(temp);
    char rest[MAX_PATH];
    if (!text)
        return "(null)";
    if (n && !_strnicmp(text, temp, n)) {
        strcpy(out, "<T>");
        shape(text + n, rest);
        strcat(out, rest);
    } else
        shape(text, out);
    return out;
}

static void temps(void)
{
    GET(Tempnam, _tempnam); GET(S_B, tmpnam); GET(Searchenv, _searchenv); GET(Putenv, _putenv); GET(Free, free);
    GET(Errno, _errno);
    char out[MAX_PATH], path[MAX_PATH], buffer[MAX_PATH], line[2 * MAX_PATH], *name;
    size_t n;
    HANDLE file;
    n = GetTempPathA(MAX_PATH, temp);
    if (n && temp[n - 1] == '\\')
        temp[n - 1] = 0;
    sprintf(path, "%s\\otw2256d", temp);
    CreateDirectoryA(path, NULL);
    if (p__tempnam && p__putenv && p_free) {
        name = p__tempnam(path, "pre");
        printf("%s %s _tempnam TMP set: %s\n", sec, dll, place(name, out));
        p_free(name);
        name = p__tempnam(NULL, NULL);
        printf("%s %s _tempnam TMP set, no arguments: %s\n", sec, dll, place(name, out));
        p_free(name);
        p__putenv("TMP=");
        name = p__tempnam(path, "pre");
        printf("%s %s _tempnam folder: %s\n", sec, dll, place(name, out));
        p_free(name);
        name = p__tempnam(path, "pre");
        printf("%s %s _tempnam folder again: %s\n", sec, dll, place(name, out));
        p_free(name);
        name = p__tempnam(path, NULL);
        printf("%s %s _tempnam folder, no prefix: %s\n", sec, dll, place(name, out));
        p_free(name);
        name = p__tempnam("C:\\otw2256-no-such-folder", "pre");
        printf("%s %s _tempnam no such folder: %s\n", sec, dll, place(name, out));
        p_free(name);
        name = p__tempnam(NULL, "pre");
        printf("%s %s _tempnam no folder: %s\n", sec, dll, place(name, out));
        p_free(name);
        sprintf(line, "TMP=%s", path);
        p__putenv(line);
        name = p__tempnam("C:\\", "p");
        printf("%s %s _tempnam TMP is the folder: %s\n", sec, dll, place(name, out));
        p_free(name);
        p__putenv("TMP=C:\\otw2256-no-such-folder");
        name = p__tempnam(path, "p");
        printf("%s %s _tempnam TMP is no folder: %s\n", sec, dll, place(name, out));
        p_free(name);
    } else ABSENT(_tempnam);
    if (p_tmpnam) {
        name = p_tmpnam(NULL);
        printf("%s %s tmpnam static: %s\n", sec, dll, place(name, out));
        name = p_tmpnam(buffer);
        printf("%s %s tmpnam buffer: %d %s\n", sec, dll, name == buffer, place(name, out));
        name = p_tmpnam(buffer);
        printf("%s %s tmpnam buffer again: %d %s\n", sec, dll, name == buffer, place(name, out));
    } else ABSENT(tmpnam);
    if (p__searchenv && p__putenv && p__errno) {
        sprintf(line, "%s\\otw2256.tmp", path);
        file = CreateFileA(line, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
        CloseHandle(file);
        sprintf(line, "OTWP=C:\\otw2256-no-such-folder;%s;C:\\", path);
        p__putenv(line);
        memset(buffer, 'x', 16);
        *p__errno() = 0;
        p__searchenv("otw2256.tmp", "OTWP", buffer);
        printf("%s %s _searchenv found: %s errno %d\n", sec, dll, place(buffer, out), *p__errno());
        memset(buffer, 'x', 16);
        *p__errno() = 0;
        p__searchenv("otw2256-none.tmp", "OTWP", buffer);
        printf("%s %s _searchenv not found: \"%s\" errno %d\n", sec, dll, buffer, *p__errno());
        memset(buffer, 'x', 16);
        *p__errno() = 0;
        p__searchenv("otw2256.tmp", "OTW_NO_SUCH_VARIABLE", buffer);
        printf("%s %s _searchenv no variable: \"%s\" errno %d\n", sec, dll, buffer, *p__errno());
        sprintf(line, "OTWP=%s\\", path);
        p__putenv(line);
        p__searchenv("otw2256.tmp", "OTWP", buffer);
        printf("%s %s _searchenv folder with a backslash: %s\n", sec, dll, place(buffer, out));
        SetCurrentDirectoryA(path);
        p__putenv("OTWP=C:\\");
        p__searchenv("otw2256.tmp", "OTWP", buffer);
        printf("%s %s _searchenv current folder: %s\n", sec, dll, place(buffer, out));
        SetCurrentDirectoryA(temp);
        sprintf(line, "%s\\otw2256.tmp", path);
        DeleteFileA(line);
    } else ABSENT(_searchenv);
    RemoveDirectoryA(path);
}

/* ── The floating-point control and status words ────────────────────── */

static void fp(void)
{
    GET(Controlfp, _controlfp); GET(Controlfp, _control87); GET(I_V, _statusfp); GET(I_V, _clearfp);
    GET(Control2, __control87_2); GET(I_I, feclearexcept); GET(I_I, fetestexcept); GET(I_V, fegetround);
    GET(I_I, fesetround); GET(I_P, fegetenv); GET(I_P, fesetenv); GET(I_PI, fegetexceptflag);
    GET(I_PI, fesetexceptflag); GET(I_I, feraiseexcept);
    volatile double one = 1.0, three = 3.0, zero = 0.0, result;
    unsigned before;
    if (p__controlfp) {
        before = p__controlfp(0, 0);
        printf("%s %s _controlfp start: %x\n", sec, dll, before);
        printf("%s %s _controlfp round up: %x\n", sec, dll, p__controlfp(0x200, 0x300));
        printf("%s %s _controlfp read: %x\n", sec, dll, p__controlfp(0, 0));
        printf("%s %s _controlfp chop, 24 bits: %x\n", sec, dll, p__controlfp(0x300 | 0x20000, 0x300 | 0x30000));
        printf("%s %s _controlfp denormal bit: %x\n", sec, dll, p__controlfp(0x80000, 0x80000));
        printf("%s %s _controlfp unknown bits: %x\n", sec, dll, p__controlfp(0xFFF00000, 0xFFF00000));
        printf("%s %s _controlfp restored: %x\n", sec, dll, p__controlfp(before, 0xFFFFFFFF));
    } else ABSENT(_controlfp);
    if (p__control87) {
        printf("%s %s _control87 start: %x\n", sec, dll, p__control87(0, 0));
        printf("%s %s _control87 denormal bit: %x\n", sec, dll, p__control87(0x80000, 0x80000));
        printf("%s %s _control87 restored: %x\n", sec, dll, p__control87(0x9001F, 0xFFFFFFFF));
    } else ABSENT(_control87);
    if (p___control87_2) {
        unsigned x87 = 0xEEEE, sse = 0xEEEE;
        int ret = p___control87_2(0, 0, &x87, &sse);
        printf("%s %s __control87_2 read: %d %x %x\n", sec, dll, ret, x87, sse);
        ret = p___control87_2(0x100, 0x300, &x87, NULL);
        printf("%s %s __control87_2 x87 down: %d %x\n", sec, dll, ret, x87);
        ret = p___control87_2(0, 0, &x87, &sse);
        printf("%s %s __control87_2 after: %d %x %x\n", sec, dll, ret, x87, sse);
        p___control87_2(0, 0x300, &x87, &sse);
    } else ABSENT(__control87_2);
    if (p__statusfp && p__clearfp) {
        printf("%s %s _clearfp: %x\n", sec, dll, p__clearfp() & 0);
        printf("%s %s _statusfp clear: %x\n", sec, dll, p__statusfp());
        result = one / three;
        printf("%s %s _statusfp inexact: %x\n", sec, dll, p__statusfp());
        result = one / zero;
        printf("%s %s _statusfp divide by zero: %x\n", sec, dll, p__statusfp());
        printf("%s %s _clearfp gives: %x\n", sec, dll, p__clearfp());
        printf("%s %s _statusfp cleared: %x\n", sec, dll, p__statusfp());
    } else ABSENT(_statusfp);
    if (p_feclearexcept && p_fetestexcept) {
        printf("%s %s feclearexcept all: %d\n", sec, dll, p_feclearexcept(0x3F));
        printf("%s %s fetestexcept clear: %x\n", sec, dll, p_fetestexcept(0x3F));
        result = one / three;
        printf("%s %s fetestexcept inexact: %x\n", sec, dll, p_fetestexcept(0x3F));
        result = one / zero;
        printf("%s %s fetestexcept divide by zero: %x\n", sec, dll, p_fetestexcept(0x3F));
        printf("%s %s fetestexcept only invalid: %x\n", sec, dll, p_fetestexcept(0x10));
        printf("%s %s feclearexcept inexact: %d\n", sec, dll, p_feclearexcept(1));
        printf("%s %s fetestexcept after: %x\n", sec, dll, p_fetestexcept(0x3F));
        if (p_feraiseexcept) {
            printf("%s %s feraiseexcept overflow: %d\n", sec, dll, p_feraiseexcept(0x08));
            printf("%s %s fetestexcept raised: %x\n", sec, dll, p_fetestexcept(0x3F));
        }
        if (p_fegetexceptflag && p_fesetexceptflag) {
            unsigned flags = 0xEEEEEEEE;
            printf("%s %s fegetexceptflag: %d %x\n", sec, dll, p_fegetexceptflag(&flags, 0x3F), flags);
            p_feclearexcept(0x3F);
            printf("%s %s fesetexceptflag: %d\n", sec, dll, p_fesetexceptflag(&flags, 0x04));
            printf("%s %s fetestexcept set: %x\n", sec, dll, p_fetestexcept(0x3F));
        }
        p_feclearexcept(0x3F);
    } else ABSENT(fetestexcept);
    if (p_fegetround && p_fesetround) {
        printf("%s %s fegetround: %x\n", sec, dll, p_fegetround());
        printf("%s %s fesetround up: %d\n", sec, dll, p_fesetround(0x200));
        printf("%s %s fegetround up: %x\n", sec, dll, p_fegetround());
        printf("%s %s fesetround bad: %d\n", sec, dll, p_fesetround(0x7));
        printf("%s %s fesetround nearest: %d\n", sec, dll, p_fesetround(0));
    } else ABSENT(fegetround);
    if (p_fegetenv && p_fesetenv) {
        unsigned env[4] = {0xEEEEEEEE, 0xEEEEEEEE, 0xEEEEEEEE, 0xEEEEEEEE};
        if (p_feclearexcept) p_feclearexcept(0x3F);
        printf("%s %s fegetenv: %d %x %x %x\n", sec, dll, p_fegetenv(env), env[0], env[1], env[2]);
        printf("%s %s fesetenv: %d\n", sec, dll, p_fesetenv(env));
    } else ABSENT(fegetenv);
    (void)result;
}

/* ── MSVCRT's variables ─────────────────────────────────────────────── */

static void data(void)
{
    static const char *const names[] = {"_osver", "_winver", "_winmajor", "_winminor", "_osplatform", "__mb_cur_max",
                                        "_fmode", "_commode", "_sys_nerr", "_timezone", "_daylight", "_dstbias",
                                        "__argc", "_HUGE", "_fileinfo"};
    static const char *const functions[] = {"_get_environ", "_get_wenviron", "_get_pgmptr", "_get_wpgmptr", "_get_osver",
                                            "_get_winver", "_get_winmajor", "_get_winminor", "_get_osplatform",
                                            "__p__environ", "__p__wenviron", "__p___mb_cur_max", "__p__osver",
                                            "__p__winver", "__p__winmajor", "__p__winminor", "__p__pgmptr",
                                            "__crtGetStringTypeW", "_pctype", "__pctype_func", "_environ", "_wenviron",
                                            "__initenv", "__winitenv", "_acmdln", "_wcmdln", "_pgmptr", "_wpgmptr",
                                            "_mbctype", "_mbcasemap", "_tzname", "_iob", "__badioinfo", "__pioinfo"};
    char ***environ_ = (char ***)GetProcAddress(crt, "_environ");
    WCHAR ***wenviron_ = (WCHAR ***)GetProcAddress(crt, "_wenviron");
    DWORD version = GetVersion();
    OSVERSIONINFOA info;
    int i;
    info.dwOSVersionInfoSize = sizeof(info);
#pragma warning(suppress : 4996)
    GetVersionExA(&info);
    printf("%s %s GetVersion: %x\n", sec, dll, version);
    printf("%s %s GetVersionEx: %lu %lu %lu %lu\n", sec, dll, info.dwMajorVersion, info.dwMinorVersion, info.dwBuildNumber,
           info.dwPlatformId);
    for (i = 0; i < (int)(sizeof(names) / sizeof(names[0])); i++) {
        unsigned *value = (unsigned *)GetProcAddress(crt, names[i]);
        if (value)
            printf("%s %s %s: %x\n", sec, dll, names[i], *value);
        else
            printf("%s %s %s: absent\n", sec, dll, names[i]);
    }
    for (i = 0; i < (int)(sizeof(functions) / sizeof(functions[0])); i++)
        printf("%s %s export %s: %s\n", sec, dll, functions[i], GetProcAddress(crt, functions[i]) ? "present" : "absent");
    if (environ_) {
        char **list = *environ_;
        printf("%s %s _environ: %s\n", sec, dll, !list ? "null" : !list[0] ? "empty" : strchr(list[0], '=') ? "strings" : "other");
    }
    if (wenviron_) {
        WCHAR **list = *wenviron_;
        printf("%s %s _wenviron: %s\n", sec, dll, !list ? "null" : !list[0] ? "empty" : wcschr(list[0], L'=') ? "strings" : "other");
    }
    {
        typedef int (__cdecl *GetEnviron)(char ***);
        GetEnviron get = (GetEnviron)GetProcAddress(crt, "_get_environ");
        if (get) {
            char **list = (char **)1;
            int ret = get(&list);
            printf("%s %s _get_environ: %d %s\n", sec, dll, ret, !list ? "null" : environ_ && list == *environ_ ? "_environ" : "other");
        }
    }
    {
        typedef int (__cdecl *GetPgm)(char **);
        GetPgm get = (GetPgm)GetProcAddress(crt, "_get_pgmptr");
        char **pgm = (char **)GetProcAddress(crt, "_pgmptr");
        if (get) {
            char *text = (char *)1;
            int ret = get(&text);
            printf("%s %s _get_pgmptr: %d %s\n", sec, dll, ret, !text ? "null" : pgm && text == *pgm ? "_pgmptr" : "other");
        }
        if (pgm && *pgm) {
            const char *base = strrchr(*pgm, '\\');
            printf("%s %s _pgmptr: %s %s\n", sec, dll, (*pgm)[1] == ':' ? "full path" : "not a full path", base ? base + 1 : *pgm);
        }
    }
}

/* ── _beginthread ───────────────────────────────────────────────────── */

static HANDLE ran;
static void *seen;

static void __cdecl thread(void *argument)
{
    seen = argument;
    SetEvent(ran);
}

static void threads(void)
{
    GET(Beginthread, _beginthread);
    GET(Errno, _errno);
    uintptr_t handle;
    if (!p__beginthread) {
        ABSENT(_beginthread);
        return;
    }
    ran = CreateEventA(NULL, TRUE, FALSE, NULL);
    handle = p__beginthread(thread, 0, (void *)(uintptr_t)0x1234);
    printf("%s %s _beginthread: %s\n", sec, dll, handle == (uintptr_t)-1 ? "-1" : handle ? "a handle" : "0");
    printf("%s %s _beginthread ran: %lu %x\n", sec, dll, WaitForSingleObject(ran, 5000), (unsigned)(uintptr_t)seen);
    if (p__errno) {
        *p__errno() = 0;
        handle = p__beginthread(NULL, 0, NULL);
        printf("%s %s _beginthread NULL: %s errno %d\n", sec, dll, handle == (uintptr_t)-1 ? "-1" : handle ? "a handle" : "0",
               *p__errno());
    }
}

int main(int argc, char **argv)
{
    SetHandler set;
    if (argc < 3) {
        printf("usage: conf2256 mbcs|chars|cvt|times|temps|fp|data|threads DLL\n");
        return 2;
    }
    sec = argv[1];
    dll = argv[2];
    crt = LoadLibraryA(dll);
    if (!crt) {
        printf("%s %s: not loaded\n", sec, dll);
        return 3;
    }
    setvbuf(stdout, NULL, _IONBF, 0);
    set = (SetHandler)GetProcAddress(crt, "_set_invalid_parameter_handler");
    if (set)
        set(quiet);
    if (!strcmp(sec, "mbcs")) mbcs();
    else if (!strcmp(sec, "chars")) chars();
    else if (!strcmp(sec, "cvt")) cvt();
    else if (!strcmp(sec, "times")) times();
    else if (!strcmp(sec, "temps")) temps();
    else if (!strcmp(sec, "fp")) fp();
    else if (!strcmp(sec, "data")) data();
    else if (!strcmp(sec, "threads")) threads();
    else return 2;
    return 0;
}
