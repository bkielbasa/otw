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
 * Every line is `op key=value ... => key=value ...`; bytes and UTF-16
 * units are in hex, buffers are filled with 0xCC first and printed whole.
 */
#include <windows.h>
#include <stdarg.h>
#include <stdio.h>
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
