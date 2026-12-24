/* What the C run-time's conversions do in a _locale_t of their own (#796):
 * _create_locale's names, and _mbstowcs_l, _wcstombs_l, _mbtowc_l,
 * _wctomb_l, _mblen_l, _mbstrlen_l, their _s forms and the printf family
 * with a locale, while setlocale's locale is another one.
 *
 * The functions are looked up in the DLL named on the command line
 * (ucrtbase or msvcrt) with GetProcAddress, so one program measures both
 * run-times, whatever it is built against:
 *
 *     cl /nologo /W3 crtlocale.c
 *     crtlocale.exe ucrtbase > crtlocale-ucrtbase.txt
 *     crtlocale.exe msvcrt > crtlocale-msvcrt.txt
 *
 * `crtlocale.exe DLL streams PART` prints a stream's text mode instead
 * (#942: PART is basic, reads, or uN for the Nth Unicode mode, each of
 * those in a process of its own), `crtlocale.exe DLL dbcs` the
 * conversions of the double-byte locales .932, .936, .949 and .950 and
 * of .1253's bytes that are no character (#963), `crtlocale.exe DLL mui`
 * prints KERNEL32's UI languages, GetCPInfoEx, GetSystemWindowsDirectory and
 * EnumCalendarInfo (#1850).
 *
 * Every line is `op key=value ... => key=value ...`; bytes and UTF-16
 * units are in hex, buffers are filled with 0xCC first and printed whole.
 */
#include <windows.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef void *LOC;
typedef unsigned __int64 U64;

static HMODULE dll;
static int *(__cdecl *p_errno)(void);
static char *(__cdecl *p_setlocale)(int, const char *);
static LOC (__cdecl *p_create)(int, const char *);
static LOC (__cdecl *p_wcreate)(int, const wchar_t *);
static void (__cdecl *p_free)(LOC);
static LOC (__cdecl *p_current)(void);
static size_t (__cdecl *p_mbstowcs_l)(wchar_t *, const char *, size_t, LOC);
static int (__cdecl *p_mbstowcs_s_l)(size_t *, wchar_t *, size_t, const char *, size_t, LOC);
static size_t (__cdecl *p_wcstombs_l)(char *, const wchar_t *, size_t, LOC);
static int (__cdecl *p_wcstombs_s_l)(size_t *, char *, size_t, const wchar_t *, size_t, LOC);
static int (__cdecl *p_mbtowc_l)(wchar_t *, const char *, size_t, LOC);
static int (__cdecl *p_wctomb_l)(char *, wchar_t, LOC);
static int (__cdecl *p_wctomb_s_l)(int *, char *, size_t, wchar_t, LOC);
static int (__cdecl *p_mblen_l)(const char *, size_t, LOC);
static size_t (__cdecl *p_mbstrlen_l)(const char *, LOC);
static size_t (__cdecl *p_mbstrnlen_l)(const char *, size_t, LOC);
static int (__cdecl *p_mbcurmax_l)(LOC);
static void *(__cdecl *p_fopen)(const char *, const char *);
static int (__cdecl *p_fclose)(void *);

static const char *const EXPORTS[] = {
    "_create_locale", "_wcreate_locale", "_free_locale", "_get_current_locale", "__create_locale", "__free_locale",
    "__get_current_locale", "_mbstowcs_l", "_mbstowcs_s_l", "_wcstombs_l", "_wcstombs_s_l", "_mbtowc_l", "_wctomb_l",
    "_wctomb_s_l", "_mblen_l", "_mbstrlen_l", "_mbstrnlen_l", "_mbstrlen", "_mbstrnlen", "___mb_cur_max_l_func",
    "___mb_cur_max_func", "___lc_codepage_func", "_mbsrtowcs_l", "_wcsrtombs_l", "_btowc_l", "_wctob_l", "_mbrtowc_l",
    "_wcrtomb_l", "_sprintf_l", "_snprintf_l", "_vsprintf_l", "_vsnprintf_l", "_scprintf_l", "_vscprintf_l",
    "_sprintf_s_l", "_snprintf_s_l", "_vsprintf_s_l", "_vsnprintf_s_l", "_snprintf_c_l", "_vsnprintf_c_l",
    "_sprintf_p_l", "_vsprintf_p_l", "_printf_l", "_fprintf_l", "_vprintf_l", "_vfprintf_l", "_printf_s_l",
    "_fprintf_s_l", "_vfprintf_s_l", "_swprintf_l", "__swprintf_l", "_vswprintf_l", "__vswprintf_l", "_snwprintf_l",
    "_vsnwprintf_l", "_swprintf_c_l", "_vswprintf_c_l", "_scwprintf_l", "_vscwprintf_l", "_swprintf_s_l",
    "_snwprintf_s_l", "_vswprintf_s_l", "_vsnwprintf_s_l", "_swprintf_p_l", "_wprintf_l", "_fwprintf_l",
    "_vwprintf_l", "_vfwprintf_l", "_wprintf_s_l", "_fwprintf_s_l", "__stdio_common_vsprintf",
    "__stdio_common_vswprintf", "__stdio_common_vsprintf_s", "__stdio_common_vswprintf_s",
    "__stdio_common_vsnprintf_s", "__stdio_common_vsnwprintf_s", "__stdio_common_vfprintf",
    "__stdio_common_vfwprintf", "__stdio_common_vsprintf_p", "_set_invalid_parameter_handler", "_isalpha_l",
    "_iswalpha_l", "_tolower_l", "_toupper_l", "_towlower_l", "_towupper_l", "_strtod_l", "_atof_l", "_strcoll_l",
    "_stricmp_l", "_strlwr_l", "_strupr_l", "_mbsicmp_l", "_setmbcp", "_getmbcp", "_configthreadlocale",
};

static void *get(const char *name)
{
    return (void *)GetProcAddress(dll, name);
}

static void hexb(const char *key, const unsigned char *bytes, int count)
{
    int i;
    printf(" %s=", key);
    for (i = 0; i < count; i++)
        printf("%02x", bytes[i]);
}

static void hexw(const char *key, const wchar_t *units, int count)
{
    int i;
    printf(" %s=", key);
    for (i = 0; i < count; i++)
        printf("%s%04x", i ? "," : "", (unsigned)units[i]);
}

/* A zero-terminated source, its terminator not printed. */
static void srcb(const char *bytes)
{
    if (!bytes) {
        printf(" src=NULL");
        return;
    }
    hexb("src", (const unsigned char *)bytes, (int)strlen(bytes));
    if (!*bytes)
        printf("-");
}

static void srcw(const wchar_t *units)
{
    hexw("src", units, (int)wcslen(units));
    if (!*units)
        printf("-");
}

static void begin(const char *op, const char *loc)
{
    printf("%s loc=%s", op, loc);
    *p_errno() = 0;
}

static void flush(void)
{
    printf(" =>");
    fflush(stdout);
}

static void end(void)
{
    printf(" errno=%d\n", *p_errno());
    fflush(stdout);
}

#define TRUNC ((size_t)-1)

static void mbstowcs_case(const char *loc_name, LOC loc, const char *src, int n, int with_dst)
{
    wchar_t out[8];
    size_t r;
    if (!p_mbstowcs_l)
        return;
    memset(out, 0xCC, sizeof out);
    begin("mbstowcs_l", loc_name);
    srcb(src);
    printf(" n=%d dst=%d", n, with_dst);
    flush();
    r = p_mbstowcs_l(with_dst ? out : NULL, src, (size_t)n, loc);
    printf(" ret=%d", (int)r);
    hexw("out", out, 8);
    end();
}

static void mbstowcs_s_case(const char *loc_name, LOC loc, const char *src, int size, int n, int with_dst)
{
    wchar_t out[8];
    size_t converted = 777;
    int r;
    if (!p_mbstowcs_s_l)
        return;
    memset(out, 0xCC, sizeof out);
    begin("mbstowcs_s_l", loc_name);
    srcb(src);
    printf(" size=%d n=%d dst=%d", size, n, with_dst);
    flush();
    r = p_mbstowcs_s_l(&converted, with_dst ? out : NULL, (size_t)size, src, n < 0 ? TRUNC : (size_t)n, loc);
    printf(" ret=%d converted=%d", r, (int)converted);
    hexw("out", out, 8);
    end();
}

static void wcstombs_case(const char *loc_name, LOC loc, const wchar_t *src, int n, int with_dst)
{
    unsigned char out[16];
    size_t r;
    if (!p_wcstombs_l)
        return;
    memset(out, 0xCC, sizeof out);
    begin("wcstombs_l", loc_name);
    srcw(src);
    printf(" n=%d dst=%d", n, with_dst);
    flush();
    r = p_wcstombs_l(with_dst ? (char *)out : NULL, src, (size_t)n, loc);
    printf(" ret=%d", (int)r);
    hexb("out", out, 16);
    end();
}

static void wcstombs_s_case(const char *loc_name, LOC loc, const wchar_t *src, int size, int n, int with_dst)
{
    unsigned char out[16];
    size_t converted = 777;
    int r;
    if (!p_wcstombs_s_l)
        return;
    memset(out, 0xCC, sizeof out);
    begin("wcstombs_s_l", loc_name);
    srcw(src);
    printf(" size=%d n=%d dst=%d", size, n, with_dst);
    flush();
    r = p_wcstombs_s_l(&converted, with_dst ? (char *)out : NULL, (size_t)size, src, n < 0 ? TRUNC : (size_t)n, loc);
    printf(" ret=%d converted=%d", r, (int)converted);
    hexb("out", out, 16);
    end();
}

static void mbtowc_case(const char *loc_name, LOC loc, const char *src, int n, int with_dst)
{
    wchar_t out[2];
    int r;
    memset(out, 0xCC, sizeof out);
    if (p_mbtowc_l) {
        begin("mbtowc_l", loc_name);
        srcb(src);
        printf(" n=%d dst=%d", n, with_dst);
        flush();
        r = p_mbtowc_l(with_dst ? out : NULL, src, (size_t)n, loc);
        printf(" ret=%d", r);
        hexw("out", out, 2);
        end();
    }
    if (p_mblen_l && with_dst) {
        begin("mblen_l", loc_name);
        srcb(src);
        printf(" n=%d", n);
        flush();
        r = p_mblen_l(src, (size_t)n, loc);
        printf(" ret=%d", r);
        end();
    }
}

static void wctomb_case(const char *loc_name, LOC loc, unsigned wc)
{
    unsigned char out[8];
    int r, written = 777;
    if (p_wctomb_l) {
        memset(out, 0xCC, sizeof out);
        begin("wctomb_l", loc_name);
        printf(" wc=%04x", wc);
        flush();
        r = p_wctomb_l((char *)out, (wchar_t)wc, loc);
        printf(" ret=%d", r);
        hexb("out", out, 8);
        end();
    }
    if (p_wctomb_s_l) {
        memset(out, 0xCC, sizeof out);
        begin("wctomb_s_l", loc_name);
        printf(" wc=%04x size=8", wc);
        flush();
        r = p_wctomb_s_l(&written, (char *)out, 8, (wchar_t)wc, loc);
        printf(" ret=%d written=%d", r, written);
        hexb("out", out, 8);
        end();
    }
}

static void mbstrlen_case(const char *loc_name, LOC loc, const char *src, int n)
{
    size_t r;
    if (p_mbstrlen_l) {
        begin("mbstrlen_l", loc_name);
        srcb(src);
        flush();
        r = p_mbstrlen_l(src, loc);
        printf(" ret=%d", (int)r);
        end();
    }
    if (p_mbstrnlen_l) {
        begin("mbstrnlen_l", loc_name);
        srcb(src);
        printf(" n=%d", n);
        flush();
        r = p_mbstrnlen_l(src, (size_t)n, loc);
        printf(" ret=%d", (int)r);
        end();
    }
}

/* ── printf: every format takes one value of a pointer's size ── */

typedef struct {
    const char *id;
    int wide;
    const void *format;
    UINT_PTR value;
} FORMAT;

static const wchar_t W_ZAZ[] = {'Z', 'a', 0x17C, 0x20AC, 0};
static const wchar_t W_BAD[] = {'a', 0x436, 'z', 0};
static const wchar_t W_Z[] = {0x17C, 0};
static const wchar_t W_ZZZ[] = {0x17C, 0x17C, 0x17C, 0};
/* A character 1250 has only a best fit for, one it has, one it has none for. */
static const wchar_t W_FIT[] = {0xB3, 0x142, 0x436, 'x', 0};
static const char B_A[] = "a\xB3\x80";
static const char B_U[] = "\xC5\xBCx";
static const char B_BAD[] = "a\xC5";

static const FORMAT FORMATS[] = {
    {"n_ls", 0, "[%ls]", (UINT_PTR)W_ZAZ},
    {"n_S", 0, "[%S]", (UINT_PTR)W_ZAZ},
    {"n_hs", 0, "[%hs]", (UINT_PTR)B_A},
    {"n_s", 0, "[%s]", (UINT_PTR)B_A},
    {"n_lc", 0, "[%lc]", 0x142},
    {"n_C", 0, "[%C]", 0x142},
    {"n_c", 0, "[%c]", 0xB3},
    {"n_ls_bad", 0, "[%ls]", (UINT_PTR)W_BAD},
    {"n_lc_bad", 0, "[%lc]", 0x436},
    {"n_ls_w", 0, "[%5ls]", (UINT_PTR)W_Z},
    {"n_ls_p", 0, "[%.2ls]", (UINT_PTR)W_ZZZ},
    {"n_d", 0, "[%d]", 42},
    {"w_hs", 1, L"[%hs]", (UINT_PTR)B_A},
    {"w_S", 1, L"[%S]", (UINT_PTR)B_A},
    {"w_s", 1, L"[%s]", (UINT_PTR)W_Z},
    {"w_ls", 1, L"[%ls]", (UINT_PTR)W_Z},
    {"w_hc", 1, L"[%hc]", 0xB3},
    {"w_C", 1, L"[%C]", 0xB3},
    {"w_c", 1, L"[%c]", 0x142},
    {"w_hc_80", 1, L"[%hc]", 0x80},
    {"w_hs_u", 1, L"[%hs]", (UINT_PTR)B_U},
    {"w_hs_bad", 1, L"[%hs]", (UINT_PTR)B_BAD},
    {"w_hs_p", 1, L"[%.1hs]", (UINT_PTR)B_U},
    {"w_ls_fit", 1, L"[%ls]\n", (UINT_PTR)W_FIT},
};

/* How a printer takes its arguments. */
enum {
    BUF_FMT,         /* (buffer, format, locale, ...) */
    BUF_N_FMT,       /* (buffer, count, format, locale, ...) */
    BUF_N_MAX_FMT,   /* (buffer, size, _TRUNCATE, format, locale, ...) */
    FMT_ONLY,        /* (format, locale, ...): the length */
    FILE_FMT,        /* (stream, format, locale, ...) */
    V_BUF_FMT,       /* (buffer, format, locale, va_list) */
    V_BUF_N_FMT,     /* (buffer, count, format, locale, va_list) */
    U_BUF,           /* __stdio_common_vs(w)printf(options, buffer, count, format, locale, va_list) */
    U_BUF_MAX,       /* __stdio_common_vsn(w)printf_s(options, buffer, size, _TRUNCATE, format, locale, va_list) */
    U_FILE,          /* __stdio_common_vf(w)printf(options, stream, format, locale, va_list) */
};

typedef struct {
    const char *name;
    int wide;
    int shape;
    int everywhere; /* run for every locale, not only the first two */
} PRINTER;

static const PRINTER PRINTERS[] = {
    {"_sprintf_l", 0, BUF_FMT, 1},
    {"_snprintf_l", 0, BUF_N_FMT, 0},
    {"_sprintf_s_l", 0, BUF_N_FMT, 0},
    {"_snprintf_s_l", 0, BUF_N_MAX_FMT, 0},
    {"_snprintf_c_l", 0, BUF_N_FMT, 0},
    {"_scprintf_l", 0, FMT_ONLY, 0},
    {"_vsprintf_l", 0, V_BUF_FMT, 0},
    {"_vsnprintf_l", 0, V_BUF_N_FMT, 0},
    {"_fprintf_l", 0, FILE_FMT, 0},
    {"__swprintf_l", 1, BUF_FMT, 1},
    {"_snwprintf_l", 1, BUF_N_FMT, 0},
    {"_swprintf_c_l", 1, BUF_N_FMT, 0},
    {"_swprintf_s_l", 1, BUF_N_FMT, 0},
    {"_snwprintf_s_l", 1, BUF_N_MAX_FMT, 0},
    {"_scwprintf_l", 1, FMT_ONLY, 0},
    {"__vswprintf_l", 1, V_BUF_FMT, 0},
    {"_vsnwprintf_l", 1, V_BUF_N_FMT, 0},
    {"_vswprintf_c_l", 1, V_BUF_N_FMT, 0},
    {"_fwprintf_l", 1, FILE_FMT, 0},
    {"__stdio_common_vsprintf", 0, U_BUF, 1},
    {"__stdio_common_vsprintf_s", 0, U_BUF, 0},
    {"__stdio_common_vsnprintf_s", 0, U_BUF_MAX, 0},
    {"__stdio_common_vfprintf", 0, U_FILE, 0},
    {"__stdio_common_vswprintf", 1, U_BUF, 1},
    {"__stdio_common_vswprintf_s", 1, U_BUF, 0},
    {"__stdio_common_vsnwprintf_s", 1, U_BUF_MAX, 0},
    {"__stdio_common_vfwprintf", 1, U_FILE, 0},
};

#define UNITS 12

static int with_list(void *fn, int shape, void *buffer, void *stream, const void *format, LOC loc, ...)
{
    va_list list;
    int r = -99;
    va_start(list, loc);
    switch (shape) {
    case V_BUF_FMT:
        r = ((int (__cdecl *)(void *, const void *, LOC, va_list))fn)(buffer, format, loc, list);
        break;
    case V_BUF_N_FMT:
        r = ((int (__cdecl *)(void *, size_t, const void *, LOC, va_list))fn)(buffer, UNITS, format, loc, list);
        break;
    case U_BUF:
        r = ((int (__cdecl *)(U64, void *, size_t, const void *, LOC, va_list))fn)(0, buffer, UNITS, format, loc, list);
        break;
    case U_BUF_MAX:
        r = ((int (__cdecl *)(U64, void *, size_t, size_t, const void *, LOC, va_list))fn)(0, buffer, UNITS, TRUNC, format, loc, list);
        break;
    case U_FILE:
        r = ((int (__cdecl *)(U64, void *, const void *, LOC, va_list))fn)(0, stream, format, loc, list);
        break;
    }
    va_end(list);
    return r;
}

/* `mode`: how a stream printer's file is opened when it is not "w" (the
 * line then says `mode=`): "wb", a binary stream (#915). */
static void print_case(const char *loc_name, LOC loc, const PRINTER *printer, const FORMAT *f, const char *mode)
{
    void *fn = get(printer->name);
    union { unsigned char b[UNITS * 2]; wchar_t w[UNITS]; } out;
    void *stream = NULL;
    int to_file = printer->shape == FILE_FMT || printer->shape == U_FILE;
    int r = -99;
    if (!fn || printer->wide != f->wide)
        return;
    /* ucrtbase 10.0.26100 crashes (c0000005) here: a narrow string in
     * wide output whose precision ends inside a UTF-8 character. */
    if (!strcmp(f->id, "w_hs_p") && !strcmp(loc_name, ".UTF8"))
        return;
    memset(&out, 0xCC, sizeof out);
    if (to_file) {
        if (!p_fopen || !p_fclose)
            return;
        stream = p_fopen("crtlocale.tmp", mode ? mode : "w");
        if (!stream)
            return;
    }
    begin(printer->name, loc_name);
    printf(" fmt=%s", f->id);
    if (mode)
        printf(" mode=%s", mode);
    flush();
    switch (printer->shape) {
    case BUF_FMT:
        r = ((int (__cdecl *)(void *, const void *, LOC, ...))fn)(&out, f->format, loc, f->value);
        break;
    case BUF_N_FMT:
        r = ((int (__cdecl *)(void *, size_t, const void *, LOC, ...))fn)(&out, UNITS, f->format, loc, f->value);
        break;
    case BUF_N_MAX_FMT:
        r = ((int (__cdecl *)(void *, size_t, size_t, const void *, LOC, ...))fn)(&out, UNITS, TRUNC, f->format, loc, f->value);
        break;
    case FMT_ONLY:
        r = ((int (__cdecl *)(const void *, LOC, ...))fn)(f->format, loc, f->value);
        break;
    case FILE_FMT:
        r = ((int (__cdecl *)(void *, const void *, LOC, ...))fn)(stream, f->format, loc, f->value);
        break;
    default:
        r = with_list(fn, printer->shape, &out, stream, f->format, loc, f->value);
        break;
    }
    printf(" ret=%d", r);
    if (to_file) {
        FILE *back;
        int count = 0;
        p_fclose(stream);
        back = fopen("crtlocale.tmp", "rb");
        if (back) {
            count = (int)fread(out.b, 1, sizeof out.b, back);
            fclose(back);
        }
        hexb("file", out.b, count);
        if (!count)
            printf("-");
    } else if (printer->shape == FMT_ONLY) {
        /* (nothing written) */
    } else if (printer->wide) {
        hexw("out", out.w, UNITS);
    } else {
        hexb("out", out.b, UNITS);
    }
    end();
}

static void conversions(const char *loc_name, LOC loc, int all_printers)
{
    static const wchar_t w_zazolc[] = {'Z', 'a', 0x17C, 0xF3, 0x142, 0x20AC, 0};
    static const wchar_t w_lone[] = {'a', 0xD800, 0};
    static const wchar_t w_pair[] = {0xD83D, 0xDE00, 0};
    static const unsigned wcs[] = {0x41, 0x142, 0x17C, 0x436, 0x20AC, 0xE9, 0x80, 0};
    int i, j;

    if (p_mbcurmax_l) {
        begin("mb_cur_max_l", loc_name);
        flush();
        printf(" ret=%d", p_mbcurmax_l(loc));
        end();
    }
    mbstowcs_case(loc_name, loc, "a\xB3\x80\xE9", 8, 1);
    mbstowcs_case(loc_name, loc, "a\xB3\x80\xE9", 0, 0);
    mbstowcs_case(loc_name, loc, "a\xB3\x80\xE9", 2, 1);
    mbstowcs_case(loc_name, loc, "a\xB3\x80\xE9", 4, 1);
    mbstowcs_case(loc_name, loc, B_U, 8, 1);
    mbstowcs_case(loc_name, loc, B_BAD, 8, 1);
    mbstowcs_case(loc_name, loc, B_BAD, 1, 1);
    mbstowcs_case(loc_name, loc, B_BAD, 0, 0);
    mbstowcs_s_case(loc_name, loc, "a\xB3\x80\xE9", 8, -1, 1);
    mbstowcs_s_case(loc_name, loc, "a\xB3\x80\xE9", 3, -1, 1);
    mbstowcs_s_case(loc_name, loc, "a\xB3\x80\xE9", 8, 2, 1);
    mbstowcs_s_case(loc_name, loc, "a\xB3\x80\xE9", 0, 0, 0);
    mbstowcs_s_case(loc_name, loc, B_U, 8, -1, 1);
    mbstowcs_s_case(loc_name, loc, B_BAD, 8, -1, 1);
    wcstombs_case(loc_name, loc, w_zazolc, 16, 1);
    wcstombs_case(loc_name, loc, w_zazolc, 0, 0);
    wcstombs_case(loc_name, loc, w_zazolc, 2, 1);
    wcstombs_case(loc_name, loc, W_BAD, 16, 1);
    wcstombs_case(loc_name, loc, w_zazolc, 3, 1);
    wcstombs_case(loc_name, loc, w_zazolc, 4, 1);
    wcstombs_case(loc_name, loc, W_BAD, 1, 1);
    wcstombs_case(loc_name, loc, W_BAD, 2, 1);
    wcstombs_case(loc_name, loc, W_BAD, 3, 1);
    wcstombs_case(loc_name, loc, W_BAD, 0, 0);
    wcstombs_case(loc_name, loc, w_lone, 16, 1);
    wcstombs_case(loc_name, loc, w_pair, 16, 1);
    wcstombs_s_case(loc_name, loc, w_zazolc, 16, -1, 1);
    wcstombs_s_case(loc_name, loc, w_zazolc, 3, -1, 1);
    wcstombs_s_case(loc_name, loc, w_zazolc, 4, -1, 1);
    wcstombs_s_case(loc_name, loc, w_zazolc, 16, 2, 1);
    wcstombs_s_case(loc_name, loc, w_zazolc, 16, 3, 1);
    wcstombs_s_case(loc_name, loc, w_zazolc, 0, 0, 0);
    wcstombs_s_case(loc_name, loc, W_BAD, 16, -1, 1);
    mbtowc_case(loc_name, loc, "\xB3", 1, 1);
    mbtowc_case(loc_name, loc, "\x80", 1, 1);
    mbtowc_case(loc_name, loc, B_U, 1, 1);
    mbtowc_case(loc_name, loc, B_U, 2, 1);
    mbtowc_case(loc_name, loc, B_U, 4, 1);
    mbtowc_case(loc_name, loc, B_U, 3, 1);
    mbtowc_case(loc_name, loc, "\xE2\x82\xAC", 1, 1);
    mbtowc_case(loc_name, loc, "\xE2\x82\xAC", 2, 1);
    mbtowc_case(loc_name, loc, "\xE2\x82\xAC", 3, 1);
    mbtowc_case(loc_name, loc, "\xE2\x82\xAC", 4, 1);
    mbtowc_case(loc_name, loc, "\xF0\x9F\x98\x80", 4, 1);
    mbtowc_case(loc_name, loc, "\xF0\x9F\x98\x80", 5, 1);
    mbtowc_case(loc_name, loc, "", 1, 1);
    mbtowc_case(loc_name, loc, "a", 0, 1);
    mbtowc_case(loc_name, loc, NULL, 0, 1);
    mbtowc_case(loc_name, loc, "a", 1, 0);
    for (i = 0; i < (int)(sizeof wcs / sizeof *wcs); i++)
        wctomb_case(loc_name, loc, wcs[i]);
    mbstrlen_case(loc_name, loc, "a\xB3\xC5\xBC", 2);
    mbstrlen_case(loc_name, loc, B_BAD, 1);
    for (i = 0; i < (int)(sizeof PRINTERS / sizeof *PRINTERS); i++) {
        if (!all_printers && !PRINTERS[i].everywhere)
            continue;
        for (j = 0; j < (int)(sizeof FORMATS / sizeof *FORMATS); j++)
            print_case(loc_name, loc, &PRINTERS[i], &FORMATS[j], NULL);
        if (PRINTERS[i].shape == FILE_FMT || PRINTERS[i].shape == U_FILE)
            for (j = 0; j < (int)(sizeof FORMATS / sizeof *FORMATS); j++)
                print_case(loc_name, loc, &PRINTERS[i], &FORMATS[j], "wb");
    }
}

/* What a locale makes of three bytes tells its code page. */
static void describe(LOC loc)
{
    wchar_t out[4];
    size_t r;
    if (!loc) {
        printf(" null");
        return;
    }
    printf(" made");
    if (p_mbcurmax_l)
        printf(" mb_cur_max=%d", p_mbcurmax_l(loc));
    if (p_mbstowcs_l) {
        memset(out, 0xCC, sizeof out);
        r = p_mbstowcs_l(out, "\xB3\x80\xE6", 4, loc);
        printf(" widen=%d", (int)r);
        hexw("units", out, 3);
    }
}

static void create_case(int category, const char *name)
{
    LOC loc;
    *p_errno() = 0;
    printf("create category=%d name=%s%s%s", category, name ? "\"" : "", name ? name : "NULL", name ? "\"" : "");
    flush();
    loc = p_create(category, name);
    describe(loc);
    end();
    if (loc)
        p_free(loc);
}

static void set_global(const char *name)
{
    const char *got = p_setlocale(0, name);
    printf("global name=\"%s\" => \"%s\"\n", name, got ? got : "NULL");
}

static void __cdecl quiet(const wchar_t *e, const wchar_t *f, const wchar_t *file, unsigned line, uintptr_t r)
{
    (void)e; (void)f; (void)file; (void)line; (void)r;
    printf(" invalid-parameter");
    fflush(stdout);
}

static LONG WINAPI crashed(EXCEPTION_POINTERS *info)
{
    printf(" CRASH %08lx\n", info->ExceptionRecord->ExceptionCode);
    fflush(stdout);
    ExitProcess(3);
}

/* _swprintf_l and _vswprintf_l have had two shapes (with and without the
 * buffer's size): which one a DLL's has is told by which call survives. */
static void shapes(LOC loc)
{
    static const char *const names[] = {"_swprintf_l", "_vswprintf_l"};
    int i, shape;
    for (i = 0; i < 2; i++) {
        void *fn = get(names[i]);
        if (!fn)
            continue;
        for (shape = 0; shape < 2; shape++) {
            wchar_t out[UNITS];
            int r = -99;
            memset(out, 0xCC, sizeof out);
            printf("shape name=%s counted=%d =>", names[i], shape);
            fflush(stdout);
            __try {
                if (i == 0 && shape == 1)
                    r = ((int (__cdecl *)(void *, size_t, const void *, LOC, ...))fn)(out, UNITS, L"[%hs]", loc, B_A);
                else if (i == 0)
                    r = ((int (__cdecl *)(void *, const void *, LOC, ...))fn)(out, L"[%hs]", loc, B_A);
                else
                    r = with_list(fn, shape ? V_BUF_N_FMT : V_BUF_FMT, out, NULL, L"[%hs]", loc, B_A);
                printf(" ret=%d", r);
                hexw("out", out, UNITS);
                printf("\n");
            } __except (EXCEPTION_EXECUTE_HANDLER) {
                printf(" CRASH\n");
            }
            fflush(stdout);
        }
    }
}

/* ── #942: a stream's text mode; #963: a double-byte locale ── */

typedef void *(__cdecl *OPEN_FN)(const char *, const char *);
static int (__cdecl *p_fputs)(const char *, void *);
static int (__cdecl *p_fputc)(int, void *);
static size_t (__cdecl *p_fwrite)(const void *, size_t, size_t, void *);
static size_t (__cdecl *p_fread)(void *, size_t, size_t, void *);
static unsigned short (__cdecl *p_fputwc)(wchar_t, void *);
static int (__cdecl *p_fputws)(const wchar_t *, void *);
static unsigned short (__cdecl *p_fgetwc)(void *);
static int (__cdecl *p_fgetc)(void *);
static char *(__cdecl *p_fgets)(char *, int, void *);
static long (__cdecl *p_ftell)(void *);
static int (__cdecl *p_fflush)(void *);
static int (__cdecl *p_fileno)(void *);
static int (__cdecl *p_setmode)(int, int);
static int (__cdecl *p_open)(const char *, int, ...);
static int (__cdecl *p_write)(int, const void *, unsigned);
static int (__cdecl *p_read)(int, void *, unsigned);
static int (__cdecl *p_close)(int);
static int (__cdecl *p_set_fmode)(int);
static int (__cdecl *p_get_fmode)(int *);

#define TMP "crtlocale.tmp"

/* The file's bytes, as `file=`. */
static void dump(void)
{
    unsigned char bytes[64];
    int count = 0;
    FILE *back = fopen(TMP, "rb");
    if (back) {
        count = (int)fread(bytes, 1, sizeof bytes, back);
        fclose(back);
    }
    hexb("file", bytes, count);
    if (!count)
        printf("-");
}

/* Make the file hold `count` bytes, written by this program's own C library. */
static void put_raw(const char *bytes, int count)
{
    FILE *f = fopen(TMP, "wb");
    if (f) {
        fwrite(bytes, 1, (size_t)count, f);
        fclose(f);
    }
}

static void sbegin(const char *name, const char *mode)
{
    printf("stream case=%s mode=%s", name, mode);
    *p_errno() = 0;
}

static void sret(const char *key, long value)
{
    printf(" %s=%ld", key, value);
    fflush(stdout);
}

static void serr(void)
{
    printf(" errno=%d", *p_errno());
    *p_errno() = 0;
    fflush(stdout);
}

static void send_(void)
{
    dump();
    printf("\n");
    fflush(stdout);
}

static void *sopen(const char *mode)
{
    void *f = p_fopen(TMP, mode);
    if (!f)
        printf(" fopen=NULL errno=%d\n", *p_errno());
    return f;
}

/* Narrow output to a stream opened with `mode`. */
static void narrow_out(const char *mode)
{
    void *f;
    sbegin("fputs", mode);
    printf(" =>");
    if (!(f = sopen(mode)))
        return;
    sret("ret", p_fputs("a\nb\r\nc\n\n", f));
    p_fclose(f);
    send_();

    sbegin("fputc", mode);
    printf(" =>");
    if (!(f = sopen(mode)))
        return;
    sret("ret", p_fputc('\n', f));
    sret("ret2", p_fputc('\r', f));
    sret("ret3", p_fputc(0x1A, f));
    p_fclose(f);
    send_();

    sbegin("fwrite", mode);
    printf(" =>");
    if (!(f = sopen(mode)))
        return;
    sret("ret", (long)p_fwrite("x\ny\n\0z", 1, 6, f));
    sret("ret2", (long)p_fwrite("ab\ncd\n", 3, 2, f));
    p_fclose(f);
    send_();
}

/* Wide output (fputwc, fputws) to a stream opened with `mode`. */
static void wide_out(const char *mode)
{
    static const wchar_t text[] = {'a', 0x142, 0x436, '\n', 'b', 0};
    void *f;
    if (!p_fputwc || !p_fputws)
        return;
    sbegin("fputwc", mode);
    printf(" =>");
    if (!(f = sopen(mode)))
        return;
    sret("ret", p_fputwc(L'\n', f));
    serr();
    sret("ret2", p_fputwc(0x142, f));
    serr();
    sret("ret3", p_fputwc(0x436, f));
    serr();
    sret("ret4", p_fputwc('z', f));
    serr();
    p_fclose(f);
    send_();

    sbegin("fputws", mode);
    printf(" =>");
    if (!(f = sopen(mode)))
        return;
    sret("ret", p_fputws(text, f));
    serr();
    p_fclose(f);
    send_();
}

/* A stream's reads of what `bytes` holds, opened with `mode`. */
static void reads(const char *name, const char *bytes, int count, const char *mode)
{
    void *f;
    int i, c;
    char line[16];
    unsigned char buf[32];
    put_raw(bytes, count);
    printf("stream case=read-%s mode=%s", name, mode);
    hexb("src", (const unsigned char *)bytes, count);
    printf(" =>");
    *p_errno() = 0;
    if (!(f = sopen(mode)))
        return;
    printf(" fgetc=");
    for (i = 0; i < 20; i++) {
        c = p_fgetc(f);
        printf("%s%d", i ? "," : "", c);
        if (c == -1)
            break;
    }
    if (p_ftell)
        sret("tell", p_ftell(f));
    p_fclose(f);
    if (!(f = sopen(mode)))
        return;
    memset(buf, 0xCC, sizeof buf);
    sret("fread", (long)p_fread(buf, 1, sizeof buf, f));
    hexb("got", buf, 16);
    if (p_ftell)
        sret("tell", p_ftell(f));
    p_fclose(f);
    if (!(f = sopen(mode)))
        return;
    printf(" fgets=");
    for (i = 0; i < 8; i++) {
        memset(line, 0xCC, sizeof line);
        if (!p_fgets(line, sizeof line, f)) {
            printf("%sNULL", i ? "|" : "");
            break;
        }
        printf("%s", i ? "|" : "");
        hexb("", (const unsigned char *)line, (int)strlen(line));
    }
    p_fclose(f);
    printf("\n");
    fflush(stdout);
}

/* Wide reads (fgetwc) of what `bytes` holds, opened with `mode`. */
static void wide_reads(const char *name, const char *bytes, int count, const char *mode)
{
    void *f;
    int i;
    unsigned c;
    if (!p_fgetwc)
        return;
    put_raw(bytes, count);
    printf("stream case=wread-%s mode=%s", name, mode);
    hexb("src", (const unsigned char *)bytes, count);
    printf(" =>");
    *p_errno() = 0;
    if (!(f = sopen(mode)))
        return;
    printf(" fgetwc=");
    for (i = 0; i < 12; i++) {
        c = p_fgetwc(f);
        printf("%s%04x/%d", i ? "," : "", c, *p_errno());
        *p_errno() = 0;
        if (c == 0xFFFF)
            break;
    }
    p_fclose(f);
    printf("\n");
    fflush(stdout);
}

/* The descriptor's functions: _open with `flags`, _write, _read. */
static void lowio(const char *name, int flags)
{
    int fd;
    unsigned char buf[16];
    if (!p_open || !p_write || !p_read || !p_close)
        return;
    printf("stream case=open-%s mode=%x =>", name, flags);
    fd = p_open(TMP, 0x0301 | flags, 0x180); /* _O_WRONLY | _O_CREAT | _O_TRUNC */
    sret("fd", fd >= 0 ? 1 : fd);
    if (fd < 0) {
        serr();
        printf("\n");
        return;
    }
    sret("write", p_write(fd, "a\nb\r\n", 5));
    p_close(fd);
    dump();
    fd = p_open(TMP, flags, 0); /* _O_RDONLY */
    memset(buf, 0xCC, sizeof buf);
    sret("read", p_read(fd, buf, sizeof buf));
    hexb("got", buf, 8);
    p_close(fd);
    printf("\n");
    fflush(stdout);
}

/* _setmode on a stream's descriptor between writes. */
static void setmode_case(const char *name, int first, int second, int flush_between)
{
    void *f;
    int fd;
    if (!p_setmode || !p_fileno)
        return;
    sbegin(name, "w");
    printf(" =>");
    if (!(f = sopen("w")))
        return;
    fd = p_fileno(f);
    p_fputs("a\n", f);
    if (flush_between)
        p_fflush(f);
    sret("set1", p_setmode(fd, first));
    serr();
    p_fputs("b\n", f);
    if (flush_between)
        p_fflush(f);
    sret("set2", p_setmode(fd, second));
    serr();
    p_fputs("c\n", f);
    p_fclose(f);
    send_();
}

/* A Unicode mode (_setmode's _O_U16TEXT, _O_U8TEXT, _O_WTEXT, or a
 * "ccs=" mode): what each output function does there. */
static void unicode_out(const char *name, const char *mode, int set)
{
    static const wchar_t text[] = {'a', 0x142, '\n', 0};
    void *f;
    sbegin(name, mode);
    printf(" =>");
    if (!(f = sopen(mode)))
        return;
    if (set) {
        sret("set", p_setmode(p_fileno(f), set));
        serr();
    }
    if (p_fputws) {
        sret("fputws", p_fputws(text, f));
        serr();
    }
    if (p_fputwc) {
        sret("fputwc", p_fputwc(0x436, f));
        serr();
    }
    sret("fputs", p_fputs("x\n", f));
    serr();
    sret("fputc", p_fputc('y', f));
    serr();
    sret("fwrite", (long)p_fwrite("zz", 1, 2, f));
    serr();
    p_fclose(f);
    send_();
}

static void streams(const char *part)
{
    static const char *const out_modes[] = {"w", "wt", "wb", "w+", "a", "w+b"};
    static const char text_file[] = "a\r\nb\rc\r\r\nd\n\re\x1A" "f\r\n";
    static const char cr_end[] = "a\r";
    static const char cr_cr[] = "x\r\r";
    static const char u16_bom[] = "\xFF\xFE" "a\0" "\r\0" "\n\0" "\x42\x01" "b\0";
    static const char u16_plain[] = "a\0" "\r\0" "\n\0" "\x42\x01";
    static const char u8_bom[] = "\xEF\xBB\xBF" "a\r\n\xC5\x82" "b";
    static const char u8_plain[] = "a\r\n\xC5\x82" "b";
    static const char narrow_wide[] = "a\r\n\xB3" "b";
    int i, before = 777;

    p_fputs = get("fputs");
    p_fputc = get("fputc");
    p_fwrite = get("fwrite");
    p_fread = get("fread");
    p_fputwc = get("fputwc");
    p_fputws = get("fputws");
    p_fgetwc = get("fgetwc");
    p_fgetc = get("fgetc");
    p_fgets = get("fgets");
    p_ftell = get("ftell");
    p_fflush = get("fflush");
    p_fileno = get("_fileno");
    p_setmode = get("_setmode");
    p_open = get("_open");
    p_write = get("_write");
    p_read = get("_read");
    p_close = get("_close");
    p_set_fmode = get("_set_fmode");
    p_get_fmode = get("_get_fmode");
    if (!p_fopen || !p_fclose || !p_fputs || !p_fputc || !p_fwrite || !p_fread || !p_fgetc || !p_fgets) {
        printf("no stream functions\n");
        return;
    }

    if (!strcmp(part, "basic")) {
        set_global("C");
        for (i = 0; i < (int)(sizeof out_modes / sizeof *out_modes); i++)
            narrow_out(out_modes[i]);
        for (i = 0; i < 2; i++) {
            set_global(i ? ".1250" : "C");
            wide_out("w");
            wide_out("wb");
        }
        set_global("C");

        reads("text", text_file, (int)sizeof text_file - 1, "r");
        reads("text", text_file, (int)sizeof text_file - 1, "rt");
        reads("text", text_file, (int)sizeof text_file - 1, "rb");
        reads("cr-end", cr_end, (int)sizeof cr_end - 1, "r");
        reads("cr-cr", cr_cr, (int)sizeof cr_cr - 1, "r");
        reads("text", text_file, (int)sizeof text_file - 1, "r+");

        lowio("default", 0);
        lowio("text", 0x4000);
        lowio("binary", 0x8000);

        setmode_case("setmode-flushed", 0x8000, 0x4000, 1);
        setmode_case("setmode-buffered", 0x8000, 0x4000, 0);
        setmode_case("setmode-same", 0x4000, 0x4000, 1);
        setmode_case("setmode-bad", 0x1234, 0, 1);
        if (p_setmode) {
            printf("stream case=setmode-bad-fd mode=- =>");
            *p_errno() = 0;
            sret("ret", p_setmode(99, 0x8000));
            serr();
            printf("\n");
            printf("stream case=setmode-stdout mode=- =>");
            sret("ret", p_setmode(1, 0x8000));
            serr();
            sret("ret2", p_setmode(1, 0x4000));
            serr();
            printf("\n");
            fflush(stdout);
        }

        if (p_set_fmode && p_get_fmode) {
            printf("stream case=fmode mode=- =>");
            *p_errno() = 0;
            sret("get", p_get_fmode(&before));
            sret("was", before);
            sret("set", p_set_fmode(0x8000));
            p_get_fmode(&before);
            sret("now", before);
            sret("bad", p_set_fmode(0x1234));
            serr();
            printf("\n");
            narrow_out("w");
            narrow_out("wt");
            lowio("fmode-binary", 0);
            p_set_fmode(0x4000);
        }
    } else if (part[0] == 'u') {
        /* One a process: a run-time may end the process for what it
         * takes as a programming error. */
        static const struct { const char *name, *mode; int set; } UNICODE[] = {
            {"u16text", "w", 0x20000}, {"u8text", "w", 0x40000}, {"wtext", "w", 0x10000},
            {"u16text-wb", "wb", 0x20000}, {"ccs", "w, ccs=UTF-8", 0}, {"ccs", "w, ccs=UTF-16LE", 0},
            {"ccs", "w, ccs=UNICODE", 0}, {"ccs", "wt,ccs=UTF-8", 0}, {"ccs", "wb, ccs=UTF-8", 0},
            {"ccs", "w, ccs=ANSI", 0}, {"setmode-u16", NULL, 0x20000}, {"setmode-u8", NULL, 0x40000},
            {"setmode-wtext", NULL, 0x10000},
        };
        int n = atoi(part + 1);
        if (n < 0 || n >= (int)(sizeof UNICODE / sizeof *UNICODE))
            return;
        if (UNICODE[n].mode)
            unicode_out(UNICODE[n].name, UNICODE[n].mode, UNICODE[n].set);
        else
            setmode_case(UNICODE[n].name, UNICODE[n].set, 0x4000, 1);
    } else if (!strcmp(part, "reads")) {
        wide_reads("u16-bom", u16_bom, (int)sizeof u16_bom - 1, "r, ccs=UNICODE");
        wide_reads("u16-bom", u16_bom, (int)sizeof u16_bom - 1, "r, ccs=UTF-16LE");
        wide_reads("u16-bom", u16_bom, (int)sizeof u16_bom - 1, "r, ccs=UTF-8");
        wide_reads("u16-plain", u16_plain, (int)sizeof u16_plain - 1, "r, ccs=UTF-16LE");
        wide_reads("u16-plain", u16_plain, (int)sizeof u16_plain - 1, "r, ccs=UNICODE");
        wide_reads("u8-bom", u8_bom, (int)sizeof u8_bom - 1, "r, ccs=UTF-8");
        wide_reads("u8-bom", u8_bom, (int)sizeof u8_bom - 1, "r, ccs=UNICODE");
        wide_reads("u8-plain", u8_plain, (int)sizeof u8_plain - 1, "r, ccs=UTF-8");
        wide_reads("u8-plain", u8_plain, (int)sizeof u8_plain - 1, "r, ccs=UNICODE");
        wide_reads("narrow", narrow_wide, (int)sizeof narrow_wide - 1, "r");
        wide_reads("narrow", narrow_wide, (int)sizeof narrow_wide - 1, "rb");
        wide_reads("u16-plain", u16_plain, (int)sizeof u16_plain - 1, "rb");
        set_global(".1250");
        wide_reads("narrow", narrow_wide, (int)sizeof narrow_wide - 1, "r");
        set_global("C");
    }
    remove(TMP);
}

/* A double-byte locale's conversions (#963): the same lines as
 * `conversions` prints, of the bytes of a character of the code page and
 * of characters cut short. */
static void dbcs_conversions(const char *loc_name, LOC loc, int code_page)
{
    wchar_t han[] = {0x4E2D, 0};
    wchar_t han_a[] = {0x4E2D, 'a', 0};
    wchar_t a_han[] = {'a', 0x4E2D, 0};
    wchar_t thai[] = {0x0E01, 'a', 0};
    char pair[4] = {0}, lead[2] = {0}, trail[2] = {0}, pair_a[8] = {0}, a_lead[4] = {0}, lead_nul[4] = {0};
    char tail[8] = {0};
    int got;

    got = WideCharToMultiByte(code_page, 0, han, 1, pair, 2, NULL, NULL);
    printf("# loc=%s cp=%d han=%d %02x%02x\n", loc_name, code_page, got, (unsigned char)pair[0], (unsigned char)pair[1]);
    lead[0] = pair[0];
    trail[0] = pair[1];
    pair_a[0] = pair[0];
    pair_a[1] = pair[1];
    pair_a[2] = 'a';
    a_lead[0] = 'a';
    a_lead[1] = pair[0];
    lead_nul[0] = pair[0];
    strcpy(tail, pair_a);
    tail[3] = pair[0];

    if (p_mbcurmax_l) {
        begin("mb_cur_max_l", loc_name);
        flush();
        printf(" ret=%d", p_mbcurmax_l(loc));
        end();
    }
    mbstowcs_case(loc_name, loc, pair_a, 8, 1);
    mbstowcs_case(loc_name, loc, pair_a, 1, 1);
    mbstowcs_case(loc_name, loc, pair_a, 2, 1);
    mbstowcs_case(loc_name, loc, pair_a, 0, 0);
    mbstowcs_case(loc_name, loc, lead, 8, 1);
    mbstowcs_case(loc_name, loc, lead, 0, 0);
    mbstowcs_case(loc_name, loc, a_lead, 8, 1);
    mbstowcs_case(loc_name, loc, a_lead, 1, 1);
    mbstowcs_case(loc_name, loc, tail, 8, 1);
    mbstowcs_case(loc_name, loc, tail, 0, 0);
    mbstowcs_case(loc_name, loc, trail, 8, 1);
    mbstowcs_s_case(loc_name, loc, pair_a, 8, -1, 1);
    mbstowcs_s_case(loc_name, loc, pair_a, 2, -1, 1);
    mbstowcs_s_case(loc_name, loc, pair_a, 8, 1, 1);
    mbstowcs_s_case(loc_name, loc, a_lead, 8, -1, 1);
    mbstowcs_s_case(loc_name, loc, pair_a, 0, 0, 0);
    wcstombs_case(loc_name, loc, han_a, 16, 1);
    wcstombs_case(loc_name, loc, han_a, 1, 1);
    wcstombs_case(loc_name, loc, han_a, 2, 1);
    wcstombs_case(loc_name, loc, han_a, 3, 1);
    wcstombs_case(loc_name, loc, han_a, 0, 0);
    wcstombs_case(loc_name, loc, a_han, 2, 1);
    wcstombs_case(loc_name, loc, a_han, 3, 1);
    wcstombs_case(loc_name, loc, thai, 16, 1);
    wcstombs_case(loc_name, loc, thai, 0, 0);
    wcstombs_s_case(loc_name, loc, han_a, 16, -1, 1);
    wcstombs_s_case(loc_name, loc, han_a, 2, -1, 1);
    wcstombs_s_case(loc_name, loc, han_a, 3, -1, 1);
    wcstombs_s_case(loc_name, loc, a_han, 3, -1, 1);
    wcstombs_s_case(loc_name, loc, han_a, 16, 1, 1);
    wcstombs_s_case(loc_name, loc, a_han, 16, 1, 1);
    wcstombs_s_case(loc_name, loc, han_a, 0, 0, 0);
    wcstombs_s_case(loc_name, loc, thai, 16, -1, 1);
    mbtowc_case(loc_name, loc, pair_a, 1, 1);
    mbtowc_case(loc_name, loc, pair_a, 2, 1);
    mbtowc_case(loc_name, loc, pair_a, 3, 1);
    mbtowc_case(loc_name, loc, lead_nul, 2, 1);
    mbtowc_case(loc_name, loc, trail, 1, 1);
    mbtowc_case(loc_name, loc, "\xB1", 1, 1);
    mbtowc_case(loc_name, loc, "\x80", 1, 1);
    mbtowc_case(loc_name, loc, "\xFF", 1, 1);
    mbtowc_case(loc_name, loc, "\xA0", 1, 1);
    mbtowc_case(loc_name, loc, pair_a, 2, 0);
    wctomb_case(loc_name, loc, 0x4E2D);
    wctomb_case(loc_name, loc, 0x0E01);
    wctomb_case(loc_name, loc, 0xFF71);
    if (p_wctomb_s_l) {
        unsigned char out[8];
        int r, written = 777, size;
        for (size = 0; size <= 2; size++) {
            memset(out, 0xCC, sizeof out);
            begin("wctomb_s_l", loc_name);
            printf(" wc=4e2d size=%d", size);
            flush();
            r = p_wctomb_s_l(&written, (char *)out, (size_t)size, 0x4E2D, loc);
            printf(" ret=%d written=%d", r, written);
            hexb("out", out, 8);
            end();
        }
    }
    mbstrlen_case(loc_name, loc, pair_a, 1);
    mbstrlen_case(loc_name, loc, pair_a, 2);
    mbstrlen_case(loc_name, loc, pair_a, 3);
    mbstrlen_case(loc_name, loc, a_lead, 2);
    mbstrlen_case(loc_name, loc, tail, 4);
    mbstrlen_case(loc_name, loc, trail, 1);
}

/* .1253's bytes that are no character. */
static void greek_holes(const char *loc_name, LOC loc)
{
    static const char *const bytes[] = {"\xAA", "\xD2", "\xFF", "a\xAA" "b", "\xB3"};
    int i;
    if (p_mbcurmax_l) {
        begin("mb_cur_max_l", loc_name);
        flush();
        printf(" ret=%d", p_mbcurmax_l(loc));
        end();
    }
    for (i = 0; i < (int)(sizeof bytes / sizeof *bytes); i++) {
        mbstowcs_case(loc_name, loc, bytes[i], 8, 1);
        mbstowcs_case(loc_name, loc, bytes[i], 0, 0);
        mbstowcs_s_case(loc_name, loc, bytes[i], 8, -1, 1);
        mbtowc_case(loc_name, loc, bytes[i], 1, 1);
        mbstrlen_case(loc_name, loc, bytes[i], 4);
    }
    wctomb_case(loc_name, loc, 0xF8F9);
    wctomb_case(loc_name, loc, 0x03B6);
}

static void global_case(int category, const char *name)
{
    const char *got = p_setlocale(category, name);
    printf("global2 category=%d name=%s%s%s => \"%s\"\n", category, name ? "\"" : "", name ? name : "NULL", name ? "\"" : "",
           got ? got : "NULL");
    fflush(stdout);
}

/* fgetwc and fputwc on a narrow stream in setlocale's locale. */
static void dbcs_streams(const char *loc_name, int code_page)
{
    wchar_t han[] = {0x4E2D, 0};
    char pair[4] = {0}, bytes[8];
    void *f;
    int i;
    unsigned c;
    if (!p_fgetwc || !p_fputwc)
        return;
    WideCharToMultiByte(code_page, 0, han, 1, pair, 2, NULL, NULL);
    bytes[0] = pair[0];
    bytes[1] = pair[1];
    bytes[2] = 'a';
    bytes[3] = pair[0];
    wide_reads(loc_name, bytes, 4, "r");
    wide_reads(loc_name, bytes, 4, "rb");
    bytes[3] = '\r';
    bytes[4] = '\n';
    bytes[5] = pair[0];
    bytes[6] = '\n';
    wide_reads(loc_name, bytes, 7, "r");
    for (i = 0; i < 2; i++) {
        const char *mode = i ? "wb" : "w";
        printf("stream case=wput-%s mode=%s =>", loc_name, mode);
        *p_errno() = 0;
        if (!(f = sopen(mode)))
            return;
        c = p_fputwc(0x4E2D, f);
        printf(" ret=%04x", c);
        serr();
        c = p_fputwc(0x0E01, f);
        printf(" ret2=%04x", c);
        serr();
        c = p_fputwc('\n', f);
        printf(" ret3=%04x", c);
        serr();
        p_fclose(f);
        send_();
    }
}

static void dbcs(void)
{
    static const struct { const char *name; int cp; } LOCALES[] = {
        {".932", 932}, {".936", 936}, {".949", 949}, {".950", 950},
    };
    int i;
    p_fgetwc = get("fgetwc");
    p_fputwc = get("fputwc");
    p_ftell = get("ftell");
    set_global("C");
    for (i = 0; i < 4; i++) {
        LOC loc = p_create(0, LOCALES[i].name);
        if (!loc) {
            printf("# no %s\n", LOCALES[i].name);
            continue;
        }
        dbcs_conversions(LOCALES[i].name, loc, LOCALES[i].cp);
        p_free(loc);
    }
    {
        LOC loc = p_create(0, ".1253");
        if (loc) {
            greek_holes(".1253", loc);
            p_free(loc);
        }
    }
    /* setlocale's names, and the functions without a locale in it. */
    global_case(0, ".932");
    global_case(0, NULL);
    global_case(2, NULL);
    dbcs_conversions("NULL", NULL, 932);
    dbcs_streams("932", 932);
    global_case(0, "C");
    global_case(2, ".932");
    global_case(0, NULL);
    global_case(2, NULL);
    global_case(0, "C");
    global_case(0, ".936");
    dbcs_streams("936", 936);
    global_case(0, ".949");
    global_case(0, ".950");
    global_case(0, ".1253");
    global_case(2, NULL);
    greek_holes("NULL", NULL);
    wide_reads("1253", "\xAA\xD2" "a", 3, "r");
    global_case(0, "Japanese_Japan.932");
    global_case(0, "ja-JP");
    global_case(0, "Greek_Greece.1253");
    global_case(0, "C");
    remove(TMP);
}

/* ---- `crtlocale.exe DLL mui` (#1850): KERNEL32's UI languages, as the
 * Delphi run-time (Inno Setup's) asks them at start, GetCPInfoEx,
 * GetSystemWindowsDirectory and EnumCalendarInfo. Lists print as text, a
 * NUL as `|`, a unit never written (0xCCCC) as `~`. */
typedef BOOL (WINAPI *MUI_GET)(DWORD, PULONG, PZZWSTR, PULONG);
typedef BOOL (WINAPI *MUI_SET)(DWORD, PCZZWSTR, PULONG);
static MUI_GET mui_thread_get, mui_process_get, mui_user_get, mui_system_get;
static MUI_SET mui_thread_set, mui_process_set;
static LANGID (WINAPI *mui_thread_lang)(void);
static LANGID (WINAPI *mui_set_thread_lang)(LANGID);
static int cal_calls, cal_stop;

static void mui_list(const wchar_t *units, ULONG count)
{
    ULONG i;
    printf(" list=");
    for (i = 0; i < count && i < 128; i++)
        if (units[i] == 0)
            printf("|");
        else if (units[i] == 0xCCCC)
            printf("~");
        else
            printf("%c", (char)units[i]);
}

/* One Get call: with no buffer and size 0, then with a buffer of `room`. */
static void mui_get(const char *fn, MUI_GET get_fn, DWORD flags, ULONG room)
{
    wchar_t buffer[128];
    ULONG count = 77, size = 0;
    BOOL ok;
    if (!get_fn) {
        printf("%s missing\n", fn);
        return;
    }
    SetLastError(0);
    ok = get_fn(flags, &count, NULL, &size);
    printf("%s flags=%#lx buffer=null size=0 => ret=%d err=%lu count=%lu size=%lu\n", fn, flags, ok, GetLastError(), count, size);
    memset(buffer, 0xCC, sizeof buffer);
    count = 77;
    size = room;
    SetLastError(0);
    ok = get_fn(flags, &count, buffer, &size);
    printf("%s flags=%#lx size=%lu => ret=%d err=%lu count=%lu size=%lu", fn, flags, room, ok, GetLastError(), count, size);
    mui_list(buffer, room < 40 ? room + 2 : 40);
    printf("\n");
}

static void mui_set(const char *fn, MUI_SET set_fn, DWORD flags, const wchar_t *list, int with_count)
{
    ULONG count = 77;
    BOOL ok;
    SetLastError(0);
    ok = set_fn(flags, list, with_count ? &count : NULL);
    printf("%s flags=%#lx list=", fn, flags);
    if (!list)
        printf("null");
    else {
        const wchar_t *at = list;
        while (*at) {
            printf("%ls|", at);
            at += wcslen(at) + 1;
        }
    }
    printf(" => ret=%d err=%lu count=%lu thread=%04x\n", ok, GetLastError(), with_count ? count : 0, mui_thread_lang ? mui_thread_lang() : 0);
}

/* The thread's lists in every format a program asks them in. */
static void mui_thread_lists(void)
{
    static const DWORD FLAGS[] = {0, 0x4, 0x8, 0x44, 0x48, 0x34, 0x38, 0x24, 0x28, 0x14, 0x18, 0x0c, 0x64, 0x10};
    int i;
    printf("GetThreadUILanguage => %04x\n", mui_thread_lang());
    for (i = 0; i < (int)(sizeof FLAGS / sizeof *FLAGS); i++)
        mui_get("GetThreadPreferredUILanguages", mui_thread_get, FLAGS[i], 64);
}

static DWORD WINAPI mui_other_thread(void *unused)
{
    (void)unused;
    printf("# another thread\n");
    printf("GetThreadUILanguage => %04x\n", mui_thread_lang());
    mui_get("GetThreadPreferredUILanguages", mui_thread_get, 0x48, 64);
    mui_get("GetThreadPreferredUILanguages", mui_thread_get, 0x38, 64);
    return 0;
}

static BOOL CALLBACK cal_proc_w(LPWSTR text)
{
    printf(" [%ls]", text);
    return ++cal_calls < cal_stop;
}

static BOOL CALLBACK cal_proc_ex_w(LPWSTR text, CALID calendar)
{
    printf(" [%lu:%ls]", calendar, text);
    return ++cal_calls < cal_stop;
}

static BOOL CALLBACK cal_proc_a(LPSTR text)
{
    printf(" [%s]", text);
    return ++cal_calls < cal_stop;
}

static void calendar(const char *fn, LCID lcid, CALID cal, CALTYPE type, int stop)
{
    BOOL ok;
    cal_calls = 0;
    cal_stop = stop;
    printf("%s lcid=%04lx cal=%#lx type=%#lx stop=%d =>", fn, lcid, cal, type, stop);
    SetLastError(0);
    if (!strcmp(fn, "EnumCalendarInfoW"))
        ok = EnumCalendarInfoW(cal_proc_w, lcid, cal, type);
    else if (!strcmp(fn, "EnumCalendarInfoExW"))
        ok = EnumCalendarInfoExW(cal_proc_ex_w, lcid, cal, type);
    else
        ok = EnumCalendarInfoA(cal_proc_a, lcid, cal, type);
    printf(" ret=%d err=%lu calls=%d\n", ok, GetLastError(), cal_calls);
}

static void code_pages(void)
{
    static const UINT PAGES[] = {0, 1, 2, 3, 1252, 1250, 437, 850, 932, 65001, 65000, 1200, 12345,
        852, 866, 936, 949, 950, 1251, 1253, 20127, 28591, 10000};
    int i;
    for (i = 0; i < (int)(sizeof PAGES / sizeof *PAGES); i++) {
        CPINFOEXW w;
        CPINFOEXA a;
        BOOL ok;
        memset(&w, 0xCC, sizeof w);
        SetLastError(0);
        ok = GetCPInfoExW(PAGES[i], 0, &w);
        printf("GetCPInfoExW cp=%u => ret=%d err=%lu", PAGES[i], ok, GetLastError());
        if (ok) {
            printf(" max=%u", w.MaxCharSize);
            hexb("default", w.DefaultChar, MAX_DEFAULTCHAR);
            hexb("lead", w.LeadByte, MAX_LEADBYTES);
            printf(" udefault=%04x cp=%u name=[%ls]", (unsigned)w.UnicodeDefaultChar, w.CodePage, w.CodePageName);
            hexw("after", w.CodePageName + wcslen(w.CodePageName), 2);
        }
        printf("\n");
        memset(&a, 0xCC, sizeof a);
        SetLastError(0);
        ok = GetCPInfoExA(PAGES[i], 0, &a);
        printf("GetCPInfoExA cp=%u => ret=%d err=%lu", PAGES[i], ok, GetLastError());
        if (ok)
            printf(" max=%u udefault=%04x cp=%u name=[%s]", a.MaxCharSize, (unsigned)a.UnicodeDefaultChar, a.CodePage, a.CodePageName);
        printf("\n");
    }
    {
        CPINFOEXW w;
        SetLastError(0);
        printf("GetCPInfoExW cp=1252 flags=1 => ret=%d", GetCPInfoExW(1252, 1, &w));
        printf(" err=%lu\n", GetLastError());
        SetLastError(0);
        printf("GetCPInfoExW cp=1252 info=null => ret=%d", GetCPInfoExW(1252, 0, NULL));
        printf(" err=%lu\n", GetLastError());
    }
    printf("sizeof CPINFOEXW=%u CPINFOEXA=%u\n", (unsigned)sizeof(CPINFOEXW), (unsigned)sizeof(CPINFOEXA));
}

static void windows_folders(void)
{
    static const UINT SIZES[] = {0, 1, 5, 10, 11, 260};
    int i;
    for (i = 0; i < (int)(sizeof SIZES / sizeof *SIZES); i++) {
        wchar_t w[300];
        char a[300];
        UINT ret;
        wmemset(w, 0xCCCC, 300);
        memset(a, 0xCC, 300);
        SetLastError(0);
        ret = GetSystemWindowsDirectoryW(SIZES[i] ? w : NULL, SIZES[i]);
        printf("GetSystemWindowsDirectoryW size=%u => ret=%u err=%lu", SIZES[i], ret, GetLastError());
        mui_list(w, 14);
        printf("\n");
        SetLastError(0);
        ret = GetSystemWindowsDirectoryA(SIZES[i] ? a : NULL, SIZES[i]);
        printf("GetSystemWindowsDirectoryA size=%u => ret=%u err=%lu", SIZES[i], ret, GetLastError());
        hexb("bytes", (unsigned char *)a, 14);
        printf("\n");
        SetLastError(0);
        ret = GetWindowsDirectoryW(SIZES[i] ? w : NULL, SIZES[i]);
        printf("GetWindowsDirectoryW size=%u => ret=%u err=%lu\n", SIZES[i], ret, GetLastError());
    }
}

static void mui(void)
{
    HMODULE k32 = GetModuleHandleA("kernel32.dll");
    HANDLE thread;
    mui_thread_get = (MUI_GET)GetProcAddress(k32, "GetThreadPreferredUILanguages");
    mui_process_get = (MUI_GET)GetProcAddress(k32, "GetProcessPreferredUILanguages");
    mui_user_get = (MUI_GET)GetProcAddress(k32, "GetUserPreferredUILanguages");
    mui_system_get = (MUI_GET)GetProcAddress(k32, "GetSystemPreferredUILanguages");
    mui_thread_set = (MUI_SET)GetProcAddress(k32, "SetThreadPreferredUILanguages");
    mui_process_set = (MUI_SET)GetProcAddress(k32, "SetProcessPreferredUILanguages");
    mui_thread_lang = (LANGID (WINAPI *)(void))GetProcAddress(k32, "GetThreadUILanguage");
    mui_set_thread_lang = (LANGID (WINAPI *)(LANGID))GetProcAddress(k32, "SetThreadUILanguage");
    printf("# mui user=%04x system=%04x thread_locale=%04lx\n", GetUserDefaultUILanguage(), GetSystemDefaultUILanguage(), GetThreadLocale());
    printf("# start\n");
    mui_thread_lists();
    mui_get("GetUserPreferredUILanguages", mui_user_get, 0x8, 64);
    mui_get("GetUserPreferredUILanguages", mui_user_get, 0x4, 64);
    mui_get("GetUserPreferredUILanguages", mui_user_get, 0, 64);
    mui_get("GetSystemPreferredUILanguages", mui_system_get, 0x8, 64);
    mui_get("GetSystemPreferredUILanguages", mui_system_get, 0x4, 64);
    mui_get("GetProcessPreferredUILanguages", mui_process_get, 0x8, 64);
    mui_get("GetProcessPreferredUILanguages", mui_process_get, 0x4, 64);
    printf("# buffer sizes\n");
    mui_get("GetThreadPreferredUILanguages", mui_thread_get, 0x8, 2);
    mui_get("GetThreadPreferredUILanguages", mui_thread_get, 0x8, 6);
    mui_get("GetThreadPreferredUILanguages", mui_thread_get, 0x8, 7);
    {
        ULONG count = 77, size = 10;
        BOOL ok;
        SetLastError(0);
        ok = mui_thread_get(0x8, &count, NULL, &size);
        printf("GetThreadPreferredUILanguages flags=0x8 buffer=null size=10 => ret=%d err=%lu count=%lu size=%lu\n", ok, GetLastError(), count, size);
    }
    printf("# the Delphi run-time's: the user's language by ID, then the lists\n");
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0x4, L"0409\0", 1);
    mui_thread_lists();
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0, NULL, 1);
    mui_thread_lists();
    printf("# another language\n");
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0x4, L"0415\0", 1);
    mui_thread_lists();
    thread = CreateThread(NULL, 0, mui_other_thread, NULL, 0, NULL);
    WaitForSingleObject(thread, INFINITE);
    CloseHandle(thread);
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0x8, L"de-DE\0fr-FR\0", 1);
    mui_thread_lists();
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0x8, L"en\0", 1);
    mui_thread_lists();
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0x8, L"de-de\0", 1);
    mui_get("GetThreadPreferredUILanguages", mui_thread_get, 0x48, 64);
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0x8, L"pl-PL\0de-DE\0fr-FR\0ru-RU\0cs-CZ\0uk-UA\0ja-JP\0", 1);
    mui_get("GetThreadPreferredUILanguages", mui_thread_get, 0x48, 64);
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0x8, L"pl-PL\0pl-PL\0en-US\0", 1);
    mui_get("GetThreadPreferredUILanguages", mui_thread_get, 0x48, 64);
    mui_get("GetThreadPreferredUILanguages", mui_thread_get, 0x38, 64);
    printf("# what is no language\n");
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0x8, L"xx-XX\0", 1);
    mui_get("GetThreadPreferredUILanguages", mui_thread_get, 0x48, 64);
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0x8, L"xx-XX\0de-DE\0", 1);
    mui_get("GetThreadPreferredUILanguages", mui_thread_get, 0x48, 64);
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0x4, L"zz\0", 1);
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0x4, L"0400\0", 1);
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0x4, L"1234\0", 1);
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0x4, L"0007\0", 1);
    mui_get("GetThreadPreferredUILanguages", mui_thread_get, 0x48, 64);
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0x4, L"0407\0", 0);
    mui_get("GetThreadPreferredUILanguages", mui_thread_get, 0x48, 64);
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0xc, L"0407\0", 1);
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0x8, L"\0", 1);
    mui_get("GetThreadPreferredUILanguages", mui_thread_get, 0x48, 64);
    printf("# filters\n");
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0x100, NULL, 0);
    mui_thread_lists();
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0x100, NULL, 1);
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0x200, NULL, 0);
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0x1, NULL, 0);
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0x108, L"de-DE\0", 1);
    mui_thread_lists();
    mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0, NULL, 1);
    printf("# SetThreadUILanguage\n");
    if (mui_set_thread_lang) {
        static const LANGID IDS[] = {0x0415, 0x0409, 0, 0x1234, 0x0400, 0x0007, 0x0c0c};
        int i;
        for (i = 0; i < (int)(sizeof IDS / sizeof *IDS); i++) {
            LANGID ret;
            SetLastError(0);
            ret = mui_set_thread_lang(IDS[i]);
            printf("SetThreadUILanguage id=%04x => ret=%04x err=%lu thread=%04x\n", IDS[i], ret, GetLastError(), mui_thread_lang());
            mui_get("GetThreadPreferredUILanguages", mui_thread_get, 0x48, 64);
            mui_get("GetThreadPreferredUILanguages", mui_thread_get, 0x38, 64);
        }
        mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0, NULL, 1);
        mui_get("GetThreadPreferredUILanguages", mui_thread_get, 0x48, 64);
    }
    printf("# the process's\n");
    if (mui_process_set) {
        mui_set("SetProcessPreferredUILanguages", mui_process_set, 0x8, L"pl-PL\0de-DE\0", 1);
        mui_get("GetProcessPreferredUILanguages", mui_process_get, 0x8, 64);
        mui_get("GetProcessPreferredUILanguages", mui_process_get, 0x4, 64);
        mui_thread_lists();
        mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0x8, L"fr-FR\0", 1);
        mui_thread_lists();
        mui_set("SetThreadPreferredUILanguages", mui_thread_set, 0, NULL, 1);
        mui_set("SetProcessPreferredUILanguages", mui_process_set, 0x4, L"0419\0", 1);
        mui_get("GetProcessPreferredUILanguages", mui_process_get, 0x8, 64);
        mui_set("SetProcessPreferredUILanguages", mui_process_set, 0x100, NULL, 0);
        mui_set("SetProcessPreferredUILanguages", mui_process_set, 0x8, L"xx-XX\0", 1);
        mui_set("SetProcessPreferredUILanguages", mui_process_set, 0x8, NULL, 1);
        mui_get("GetProcessPreferredUILanguages", mui_process_get, 0x8, 64);
        mui_thread_lists();
    }
    printf("# code pages\n");
    code_pages();
    printf("# windows folders\n");
    windows_folders();
    printf("# calendars\n");
    {
        static const CALTYPE TYPES[] = {1, 2, 3, 4, 5, 6, 47, 48, 0x2000002f, 0x20000030, 0x20000001, 57, 33, 999, 0x80000005};
        static const LCID LCIDS[] = {0x0409, 0x0400, 0x0800, 0x0415, 0x0411, 0x0404, 0x0412};
        int i, j;
        for (j = 0; j < (int)(sizeof LCIDS / sizeof *LCIDS); j++) {
            calendar("EnumCalendarInfoW", LCIDS[j], ENUM_ALL_CALENDARS, 4, 99);
            calendar("EnumCalendarInfoW", LCIDS[j], ENUM_ALL_CALENDARS, 3, 99);
            calendar("EnumCalendarInfoExW", LCIDS[j], ENUM_ALL_CALENDARS, 2, 99);
            calendar("EnumCalendarInfoExW", LCIDS[j], ENUM_ALL_CALENDARS, 5, 99);
        }
        for (i = 0; i < (int)(sizeof TYPES / sizeof *TYPES); i++) {
            calendar("EnumCalendarInfoW", 0x0409, 1, TYPES[i], 99);
            calendar("EnumCalendarInfoW", 0x0409, ENUM_ALL_CALENDARS, TYPES[i], 99);
        }
        calendar("EnumCalendarInfoW", 0x0409, ENUM_ALL_CALENDARS, 5, 1);
        calendar("EnumCalendarInfoW", 0x0409, 2, 4, 99);
        calendar("EnumCalendarInfoW", 0x0409, 3, 4, 99);
        calendar("EnumCalendarInfoW", 0x0409, 99, 4, 99);
        calendar("EnumCalendarInfoW", 0x0409, 0, 4, 99);
        calendar("EnumCalendarInfoW", 0x1234, 1, 4, 99);
        calendar("EnumCalendarInfoA", 0x0409, ENUM_ALL_CALENDARS, 4, 99);
        calendar("EnumCalendarInfoA", 0x0409, 1, 6, 99);
        calendar("EnumCalendarInfoA", 0x0415, 1, 21, 99);
        calendar("EnumCalendarInfoW", 0x0415, 1, 21, 99);
        calendar("EnumCalendarInfoExW", 0x0409, 1, 6, 99);
        {
            static const CALTYPE MORE[] = {7, 13, 14, 21, 32, 34, 45, 49, 55, 56, 0x20000030};
            for (i = 0; i < (int)(sizeof MORE / sizeof *MORE); i++) {
                calendar("EnumCalendarInfoW", 0x0409, 1, MORE[i], 99);
                calendar("EnumCalendarInfoW", 0x0409, 2, MORE[i], 99);
            }
            calendar("EnumCalendarInfoW", 0x0000, 1, 4, 99);
            calendar("EnumCalendarInfoW", 0x007F, ENUM_ALL_CALENDARS, 5, 99);
            calendar("EnumCalendarInfoW", 0x0809, ENUM_ALL_CALENDARS, 5, 99);
        }
        SetLastError(0);
        printf("EnumCalendarInfoW proc=null => ret=%d", EnumCalendarInfoW(NULL, 0x409, 1, 4));
        printf(" err=%lu\n", GetLastError());
    }
}

int main(int argc, char **argv)
{
    static const struct { int category; const char *name; } CREATED[] = {
        {0, "C"}, {0, ".1250"}, {0, ".1252"}, {0, ".1251"}, {0, ".437"}, {0, ".852"}, {0, ".866"}, {0, ".850"},
        {0, ""}, {0, ".ACP"}, {0, ".OCP"}, {0, ".UTF8"}, {0, ".utf-8"}, {0, ".65001"}, {0, "Polish_Poland.1250"},
        {0, "Polish"}, {0, "polish_poland"}, {0, "pl-PL"}, {0, "pl-PL.UTF8"}, {0, "Polish.OCP"}, {0, "Polish.ACP"}, {0, "Polish_Poland.OCP"}, {0, "Polish_Poland.ACP"}, {0, "Polish.1250"},
        {0, "Russian_Russia.1251"}, {0, "German"}, {0, "en-US"}, {0, "Klingon"}, {0, ".99999"}, {0, ".932"},
        {0, ".1253"}, {0, "POSIX"}, {0, "c"}, {0, NULL},
        {2, ".1250"}, {1, ".1250"}, {3, ".1250"}, {4, ".1250"}, {5, ".1250"}, {2, "C"}, {6, ".1250"}, {-1, ".1250"},
        {99, ".1250"},
        {0, "LC_COLLATE=C;LC_CTYPE=Polish_Poland.1250;LC_MONETARY=C;LC_NUMERIC=C;LC_TIME=C"},
    };
    const char *name = argc > 1 ? argv[1] : "ucrtbase";
    LOC l1250, l1252, lc, lutf8, lnum, lctype, current;
    void *handler;
    int i;
    char path[64];

    SetUnhandledExceptionFilter(crashed);
    sprintf(path, "%s.dll", name);
    dll = LoadLibraryA(path);
    if (!dll) {
        printf("no %s\n", path);
        return 2;
    }
    printf("# dll=%s pointer=%d\n", name, (int)sizeof(void *) * 8);
    for (i = 0; i < (int)(sizeof EXPORTS / sizeof *EXPORTS); i++)
        printf("export name=%s => %s\n", EXPORTS[i], get(EXPORTS[i]) ? "yes" : "no");

    p_errno = get("_errno");
    p_setlocale = get("setlocale");
    p_create = get("_create_locale");
    p_wcreate = get("_wcreate_locale");
    p_free = get("_free_locale");
    p_current = get("_get_current_locale");
    p_mbstowcs_l = get("_mbstowcs_l");
    p_mbstowcs_s_l = get("_mbstowcs_s_l");
    p_wcstombs_l = get("_wcstombs_l");
    p_wcstombs_s_l = get("_wcstombs_s_l");
    p_mbtowc_l = get("_mbtowc_l");
    p_wctomb_l = get("_wctomb_l");
    p_wctomb_s_l = get("_wctomb_s_l");
    p_mblen_l = get("_mblen_l");
    p_mbstrlen_l = get("_mbstrlen_l");
    p_mbstrnlen_l = get("_mbstrnlen_l");
    p_mbcurmax_l = get("___mb_cur_max_l_func");
    p_fopen = get("fopen");
    p_fclose = get("fclose");
    if (!p_errno || !p_setlocale || !p_create || !p_free) {
        printf("no locale functions\n");
        return 2;
    }
    handler = get("_set_invalid_parameter_handler");
    if (handler)
        ((void *(__cdecl *)(void *))handler)((void *)quiet);

    /* `crtlocale.exe DLL streams PART` (#942), `crtlocale.exe DLL dbcs` (#963). */
    if (argc > 2 && !strcmp(argv[2], "streams")) {
        streams(argc > 3 ? argv[3] : "basic");
        return 0;
    }
    if (argc > 2 && !strcmp(argv[2], "dbcs")) {
        dbcs();
        return 0;
    }
    /* `crtlocale.exe DLL mui` (#1850). */
    if (argc > 2 && !strcmp(argv[2], "mui")) {
        mui();
        return 0;
    }

    set_global("C");
    for (i = 0; i < (int)(sizeof CREATED / sizeof *CREATED); i++)
        create_case(CREATED[i].category, CREATED[i].name);
    if (p_wcreate) {
        LOC loc;
        *p_errno() = 0;
        printf("wcreate category=0 name=\".1250\"");
        flush();
        loc = p_wcreate(0, L".1250");
        describe(loc);
        end();
        if (loc)
            p_free(loc);
    }

    l1250 = p_create(0, ".1250");
    l1252 = p_create(0, ".1252");
    lc = p_create(0, "C");
    lutf8 = p_create(0, ".UTF8");
    lnum = p_create(4, ".1250");
    lctype = p_create(2, ".1250");

    for (i = 0; i < 2; i++) {
        set_global(i ? ".1250" : "C");
        conversions("NULL", NULL, 1);
        if (l1250)
            conversions(".1250", l1250, 1);
        if (l1252)
            conversions(".1252", l1252, 0);
        if (lc)
            conversions("C", lc, 0);
        if (lutf8)
            conversions(".UTF8", lutf8, 0);
        if (lnum)
            conversions("numeric.1250", lnum, 0);
        if (lctype)
            conversions("ctype.1250", lctype, 0);
    }
    /* The current locale, taken while it is .1250 and used when it is
     * "C" again. */
    if (p_current) {
        current = p_current();
        printf("current => %s\n", current ? "made" : "null");
        set_global("C");
        if (current) {
            conversions("current", current, 0);
            p_free(current);
        }
    }
    set_global("C");
    printf("free loc=NULL =>");
    fflush(stdout);
    p_free(NULL);
    printf(" back\n");
    p_free(l1250);
    p_free(l1252);
    p_free(lc);
    if (lutf8)
        p_free(lutf8);
    if (lnum)
        p_free(lnum);
    if (lctype)
        p_free(lctype);
    /* A freed locale's name can be made again. */
    create_case(0, ".1250");
    shapes(p_create(0, ".1250"));
    printf("done\n");
    return 0;
}
