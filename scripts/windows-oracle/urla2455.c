/* What SHLWAPI's UrlCanonicalize, UrlEscape, UrlUnescape, UrlCombine and
 * UrlGetPart (A and W) and PathCreateFromUrlAlloc make of a table of URLs
 * and flags, which characters they escape where, and what they do with
 * buffers too small, in place and missing (#2455, #2454).
 *
 *   cl /nologo /W3 urla2455.c shlwapi.lib user32.lib
 *
 * One line an input: `NAME "INPUT" | RESULT | FLAGS RESULT ...`, the flags
 * (hex) with the same result together, the ones with flag 0's result left
 * out: a `flags NAME` line has them all. For UrlCombine the line is a base
 * and its keys the relative URLs, for UrlGetPart its keys are the parts
 * (`+1` with URL_PARTFLAG_KEEPSCHEME). RESULT is `=` (S_OK, as given),
 * `"TEXT"` (S_OK) or `HRESULT`, then `#N` when *pcch is not the text's
 * length (after a failure when it changed). ` A:RESULT` follows when the A
 * function does not answer with the W one's text in the ANSI code page.
 * In a text, \uXXXX is one UTF-16 unit (or one byte of the A function's).
 *
 * It calls only the functions above; it starts nothing and writes nothing.
 */
#define _CRT_SECURE_NO_WARNINGS
#define UNICODE
#include <windows.h>
#include <shlwapi.h>
#include <objbase.h>
#include <stdio.h>
#include <string.h>

#define ROOM 8000
#define UNTOUCHED 0x7777
#define COUNT(table) (int)(sizeof table / sizeof *table)

typedef HRESULT (WINAPI *PLAIN_W)(PCWSTR, PWSTR, DWORD *, DWORD);
typedef HRESULT (WINAPI *PLAIN_A)(PCSTR, PSTR, DWORD *, DWORD);

typedef struct { const char *name; PLAIN_W w; PLAIN_A a; } PLAIN;

static const PLAIN canonicalize = { "canon", UrlCanonicalizeW, UrlCanonicalizeA };
static const PLAIN escape = { "escape", UrlEscapeW, UrlEscapeA };
static const PLAIN unescape = { "unescape", (PLAIN_W)UrlUnescapeW, (PLAIN_A)UrlUnescapeA };

static char *put(char *to, unsigned unit)
{
    if (unit < 0x20 || unit > 0x7E || unit == '"' || unit == '|')
        return to + sprintf(to, "\\u%04X", unit);
    *to++ = (char)unit;
    *to = 0;
    return to;
}

static char *quote_w(char *to, const WCHAR *text)
{
    *to++ = '"';
    while (*text)
        to = put(to, *text++);
    strcpy(to, "\"");
    return to + 1;
}

static char *quote_a(char *to, const char *text)
{
    *to++ = '"';
    while (*text)
        to = put(to, (unsigned char)*text++);
    strcpy(to, "\"");
    return to + 1;
}

/* Results of one input, the flags with the same one together. */
static struct { char flags[4000]; char result[40000]; } groups[120];
static int group_count;

static void note(const char *flags, const char *result)
{
    int i;
    for (i = 0; i < group_count; i++)
        if (!strcmp(groups[i].result, result)) {
            strcat(strcat(groups[i].flags, ","), flags);
            return;
        }
    strcpy(groups[group_count].flags, flags);
    strcpy(groups[group_count++].result, result);
}

/* `keyed`: the first group's keys are shown too. */
static void show(int keyed)
{
    int i;
    for (i = 0; i < group_count; i++)
        if (i || keyed)
            printf(" | %s %s", groups[i].flags, groups[i].result);
        else
            printf(" | %s", groups[i].result);
    printf("\n");
    group_count = 0;
}

/* A failure, with *pcch where it is not the ROOM it was. */
static char *failure(char *to, HRESULT hr, DWORD n)
{
    return to + (n == ROOM ? sprintf(to, "%08lx", hr) : sprintf(to, "%08lx#%lu", hr, n));
}

/* The W result and, when it differs, the A one's. */
static void result(char *to, HRESULT hw, const WCHAR *w, DWORD nw, const WCHAR *given, int has_a, HRESULT ha, const char *a, DWORD na)
{
    static char expected[ROOM * 2];
    if (hw == S_OK) {
        if (given && !wcscmp(w, given))
            to += sprintf(to, "=");
        else
            to = quote_w(to, w);
        if (nw != wcslen(w))
            to += sprintf(to, "#%lu", nw);
    } else
        to = failure(to, hw, nw);
    if (!has_a)
        return;
    WideCharToMultiByte(CP_ACP, 0, w, -1, expected, sizeof expected, NULL, NULL);
    if (ha == hw && na == nw && (hw != S_OK || !strcmp(expected, a)))
        return;
    to += sprintf(to, " A:");
    if (ha == S_OK) {
        to = quote_a(to, a);
        if (na != strlen(a))
            sprintf(to, "#%lu", na);
    } else
        failure(to, ha, na);
}

/* `text` in the ANSI code page; 0 when that loses some of it. */
static int ansi(const WCHAR *text, char *to, int size)
{
    WCHAR back[ROOM];
    WideCharToMultiByte(CP_ACP, 0, text, -1, to, size, NULL, NULL);
    MultiByteToWideChar(CP_ACP, 0, to, -1, back, ROOM);
    return !wcscmp(back, text);
}

static WCHAR out_w[ROOM];
static char out_a[ROOM * 2], in_a[ROOM * 2], other_a[ROOM * 2], line[60000];

static void plain(const PLAIN *f, const WCHAR *text, const DWORD *flags, int count)
{
    int i, has_a = ansi(text, in_a, sizeof in_a);
    quote_w(line, text);
    printf("%s %s", f->name, line);
    for (i = 0; i < count; i++) {
        DWORD nw = ROOM, na = ROOM;
        HRESULT hw, ha = 0;
        char name[20];
        out_w[0] = 0;
        out_a[0] = 0;
        hw = f->w(text, out_w, &nw, flags[i]);
        if (has_a)
            ha = f->a(in_a, out_a, &na, flags[i]);
        result(line, hw, out_w, nw, text, has_a, ha, out_a, na);
        sprintf(name, "%lx", flags[i]);
        note(name, line);
    }
    show(0);
}

static void combine(const WCHAR *base, DWORD flags, const WCHAR **relatives, int count)
{
    int i;
    quote_w(line, base);
    printf("combine %lx %s", flags, line);
    for (i = 0; i < count; i++) {
        int has_a = ansi(base, in_a, sizeof in_a) & ansi(relatives[i], other_a, sizeof other_a);
        DWORD nw = ROOM, na = ROOM;
        HRESULT hw, ha = 0;
        char name[200];
        out_w[0] = 0;
        out_a[0] = 0;
        hw = UrlCombineW(base, relatives[i], out_w, &nw, flags);
        if (has_a)
            ha = UrlCombineA(in_a, other_a, out_a, &na, flags);
        result(line, hw, out_w, nw, relatives[i], has_a, ha, out_a, na);
        quote_w(name, relatives[i]);
        note(name, line);
    }
    show(1);
}

/* Parts 0 to 7 without and 1 to 6 with URL_PARTFLAG_KEEPSCHEME (`+1`). */
static void parts(const WCHAR *text)
{
    DWORD part, keep;
    int has_a = ansi(text, in_a, sizeof in_a);
    quote_w(line, text);
    printf("part %s", line);
    for (keep = 0; keep < 2; keep++)
        for (part = keep; part < 8 - keep; part++) {
            DWORD nw = ROOM, na = ROOM;
            HRESULT hw, ha = 0;
            char name[20];
            out_w[0] = 0;
            out_a[0] = 0;
            hw = UrlGetPartW(text, out_w, &nw, part, keep);
            if (has_a)
                ha = UrlGetPartA(in_a, out_a, &na, part, keep);
            result(line, hw, out_w, nw, NULL, has_a, ha, out_a, na);
            sprintf(name, keep ? "%lu+1" : "%lu", part);
            note(name, line);
        }
    show(1);
}

/* Which units U+0001 to U+0180 come out as other than themselves, put
 * between `before` and `after`: `e:` as a %XX, `d:` left out, `o:` another
 * way, in ranges. */
static void characters(const PLAIN *f, const WCHAR *before, const WCHAR *after, const DWORD *flags, int count)
{
    int i, k;
    WCHAR shown[200];
    wsprintfW(shown, L"%s*%s", before, after);
    quote_w(line, shown);
    printf("chars-%s %s", f->name, line);
    for (i = 0; i < count; i++) {
        static unsigned char kind[3][0x182];
        char name[20], *to = line;
        int differs = 0;
        unsigned unit;
        memset(kind, 0, sizeof kind);
        for (unit = 1; unit <= 0x180; unit++) {
            WCHAR in[200], expected[200];
            DWORD size = ROOM;
            wsprintfW(in, L"%s%c%s", before, unit, after);
            out_w[0] = 0;
            f->w(in, out_w, &size, flags[i]);
            wsprintfW(expected, L"%s%%%02X%s", before, unit, after);
            if (!wcscmp(out_w, expected))
                kind[0][unit] = 1;
            else {
                wsprintfW(expected, L"%s%s", before, after);
                if (!wcscmp(out_w, expected))
                    kind[1][unit] = 1;
                else if (wcscmp(out_w, in))
                    kind[2][unit] = 1;
            }
            if (ansi(in, in_a, sizeof in_a)) {
                char wanted[400];
                size = ROOM;
                out_a[0] = 0;
                f->a(in_a, out_a, &size, flags[i]);
                WideCharToMultiByte(CP_ACP, 0, out_w, -1, wanted, sizeof wanted, NULL, NULL);
                differs += strcmp(wanted, out_a) != 0;
            }
        }
        for (k = 0; k < 3; k++) {
            const char *separator = "";
            for (unit = 1; unit <= 0x180; unit++) {
                unsigned from = unit;
                if (!kind[k][unit])
                    continue;
                while (kind[k][unit + 1])
                    unit++;
                if (!*separator)
                    to += sprintf(to, "%s%c:", to == line ? "" : " ", "edo"[k]);
                to += from == unit ? sprintf(to, "%s%X", separator, from) : sprintf(to, "%s%X-%X", separator, from, unit);
                separator = ",";
            }
        }
        if (to == line)
            to += sprintf(to, "none");
        if (differs)
            sprintf(to, " A:%d", differs);
        sprintf(name, "%lx", flags[i]);
        note(name, line);
    }
    show(0);
}

/* Every byte 80 to FF through an A function: the ones whose answer is not
 * the W one's in the ANSI code page. */
static void bytes(const PLAIN *f, const DWORD *flags, int count)
{
    int i;
    printf("bytes-%s", f->name);
    for (i = 0; i < count; i++) {
        char name[20], *to = line;
        unsigned byte;
        *to = 0;
        for (byte = 0x80; byte < 0x100; byte++) {
            char in[40], wanted[100];
            WCHAR wide[40];
            DWORD size = ROOM;
            sprintf(in, "http://h/a%cb", byte);
            MultiByteToWideChar(CP_ACP, 0, in, -1, wide, 40);
            f->w(wide, out_w, &size, flags[i]);
            WideCharToMultiByte(CP_ACP, 0, out_w, -1, wanted, sizeof wanted, NULL, NULL);
            size = ROOM;
            out_a[0] = 0;
            f->a(in, out_a, &size, flags[i]);
            if (strcmp(wanted, out_a)) {
                to += sprintf(to, "%s%X=", to == line ? "" : ",", byte);
                to = quote_a(to, out_a);
            }
        }
        if (to == line)
            strcpy(line, "same");
        sprintf(name, "%lx", flags[i]);
        note(name, line);
    }
    show(0);
}

/* --- buffers ------------------------------------------------------------ */

enum { CANON, ESCAPE, UNESCAPE, COMBINE, PART, FUNCTIONS };
static const char *function_names[] = { "canon", "escape", "unescape", "combine", "part" };

static HRESULT call(int function, int wide, const void *text, void *out, DWORD *size, DWORD flags)
{
    switch (function) {
    case CANON:
        return wide ? UrlCanonicalizeW(text, out, size, flags) : UrlCanonicalizeA(text, out, size, flags);
    case ESCAPE:
        return wide ? UrlEscapeW(text, out, size, flags) : UrlEscapeA(text, out, size, flags);
    case UNESCAPE:
        return wide ? UrlUnescapeW((PWSTR)text, out, size, flags) : UrlUnescapeA((PSTR)text, out, size, flags);
    case COMBINE:
        return wide ? UrlCombineW(text, L"x", out, size, flags) : UrlCombineA(text, "x", out, size, flags);
    default:
        return wide ? UrlGetPartW(text, out, size, URL_PART_HOSTNAME, flags) : UrlGetPartA(text, out, size, URL_PART_HOSTNAME, flags);
    }
}

/* What is in a buffer filled with 5A: `-` when all is, else its text. */
static void buffer(char *to, const void *data, int wide)
{
    const unsigned char *b = data;
    int i;
    for (i = 0; i < 400 && b[i] == 0x5A; i++)
        ;
    if (i == 400)
        strcpy(to, "-");
    else if (wide)
        quote_w(to, data);
    else
        quote_a(to, data);
}

/* missing: 1 no text, 2 no buffer, 4 no size, 8 in place. */
static void room(int function, const WCHAR *text, DWORD size, int missing, DWORD flags)
{
    int wide;
    static char shown[2][2000];
    for (wide = 0; wide < 2; wide++) {
        static WCHAR given[1000], out[1000];
        DWORD n = size;
        HRESULT hr = 0;
        char *to = shown[wide];
        void *target = missing & 2 ? NULL : missing & 8 ? (void *)given : (void *)out;
        memset(given, 0x5A, sizeof given);
        memset(out, 0x5A, sizeof out);
        if (wide)
            wcscpy(given, text);
        else
            WideCharToMultiByte(CP_ACP, 0, text, -1, (char *)given, sizeof given, NULL, NULL);
        __try {
            hr = call(function, wide, missing & 1 ? NULL : given, target, missing & 4 ? NULL : &n, flags);
            to += sprintf(to, "%08lx#%lu ", hr, n);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            to += sprintf(to, "fault#%lu ", n);
        }
        buffer(to, out, wide);
        to += strlen(to);
        if (missing & 8 || flags & 0x100000) {
            *to++ = ' ';
            buffer(to, given, wide);
        }
    }
    quote_w(line, text);
    printf("room %s %s %lu%s%s%s%s %lx -> %s%s%s\n", function_names[function], line, size, missing & 1 ? " no-text" : "", missing & 2 ? " no-buffer" : "",
        missing & 4 ? " no-size" : "", missing & 8 ? " in-place" : "", flags, shown[1], strcmp(shown[0], shown[1]) ? " A:" : "", strcmp(shown[0], shown[1]) ? shown[0] : "");
}

static void rooms(void)
{
    static const struct { int function; const WCHAR *text; DWORD length; DWORD flags; } cases[] = {
        { CANON, L"http://h/a/../b c", 17, 0x20000000 },
        { ESCAPE, L"http://h/b c", 14, 0 },
        { UNESCAPE, L"http://h/b%20c", 12, 0 },
        { COMBINE, L"http://h/b", 10, 0 },
        { PART, L"http://host/b", 4, 0 },
        { PART, L"http://host/b", 9, 1 },
    };
    int i;
    DWORD n;
    for (i = 0; i < COUNT(cases); i++) {
        for (n = 0; n < 5; n++) {
            DWORD sizes[] = { 0, 1, cases[i].length - 1, cases[i].length, cases[i].length + 1 };
            room(cases[i].function, cases[i].text, sizes[n], 0, cases[i].flags);
        }
        for (n = 1; n < 8; n++)
            room(cases[i].function, cases[i].text, 100, n, cases[i].flags);
        room(cases[i].function, cases[i].text, 0, 2, cases[i].flags);
        room(cases[i].function, cases[i].text, 100, 8, cases[i].flags);
        room(cases[i].function, cases[i].text, 5, 8, cases[i].flags);
        room(cases[i].function, L"", 100, 0, cases[i].flags);
        room(cases[i].function, L"", 1, 0, cases[i].flags);
    }
    /* URL_UNESCAPE_INPLACE */
    room(UNESCAPE, L"a%20b%E9", 100, 0, 0x100000);
    room(UNESCAPE, L"a%20b%E9", 1, 0, 0x100000);
    room(UNESCAPE, L"a%20b%E9", 100, 2, 0x100000);
    room(UNESCAPE, L"a%20b%E9", 100, 4, 0x100000);
    room(UNESCAPE, L"a%20b%E9", 100, 6, 0x100000);
    room(UNESCAPE, L"a%20b%E9", 100, 7, 0x100000);
    room(UNESCAPE, L"a%20b%E9", 0, 0, 0x100000);
    room(UNESCAPE, L"a%20b%C3%A9", 100, 6, 0x140000);
    room(UNESCAPE, L"a%20b?c%20d", 100, 6, 0x2100000);
    room(UNESCAPE, L"a b", 100, 6, 0x100000);
    room(UNESCAPE, L"a%20b%00c", 100, 6, 0x100000);
    room(UNESCAPE, L"a%00b", 1, 0, 0);
    room(UNESCAPE, L"%00b", 100, 0, 0);
    /* A part there is not. */
    room(PART, L"mailto:a", 100, 0, 0);
    room(PART, L"mailto:a", 0, 0, 0);
    room(PART, L"mailto:a", 100, 2, 0);
    room(PART, L"no url", 100, 0, 0);
    room(PART, L"no url", 100, 2, 0);
    room(PART, L"file:///C:/a", 100, 0, 0);
    room(PART, L"file:///C:/a", 1, 0, 0);
}

/* Texts longer than INTERNET_MAX_URL_LENGTH (2083). */
static void lengths(void)
{
    static const int sizes[] = { 2083, 5000 };
    int i, function, wide;
    for (function = 0; function < FUNCTIONS; function++)
        for (i = 0; i < COUNT(sizes); i++) {
            static WCHAR text[ROOM];
            char shown[2][60];
            int k;
            wcscpy(text, function == PART ? L"http://" : L"http://h/");
            for (k = (int)wcslen(text); k < sizes[i]; k++)
                text[k] = L'a';
            text[k] = 0;
            for (wide = 0; wide < 2; wide++) {
                DWORD n = ROOM;
                HRESULT hr;
                memset(out_w, 0, sizeof out_w);
                ansi(text, in_a, sizeof in_a);
                hr = call(function, wide, wide ? (void *)text : (void *)in_a, out_w, &n, 0);
                sprintf(shown[wide], "%08lx#%lu %d", hr, n, wide ? (int)wcslen(out_w) : (int)strlen((char *)out_w));
            }
            printf("long %s %d -> %s%s%s\n", function_names[function], sizes[i], shown[1], strcmp(shown[0], shown[1]) ? " A:" : "", strcmp(shown[0], shown[1]) ? shown[0] : "");
        }
}

/* --- PathCreateFromUrlAlloc --------------------------------------------- */

static void alloc(const WCHAR *url, DWORD reserved)
{
    PWSTR path = (PWSTR)(ULONG_PTR)0x1230;
    HRESULT hr = 0;
    if (url)
        quote_w(line, url);
    printf("alloc %s %lx -> ", url ? line : "NULL", reserved);
    __try {
        hr = PathCreateFromUrlAlloc(url, &path, reserved);
        printf("%08lx ", hr);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("fault ");
    }
    if (path == (PWSTR)(ULONG_PTR)0x1230)
        printf("untouched\n");
    else if (!path)
        printf("NULL\n");
    else {
        quote_w(line, path);
        printf("%s heap %d local %d flags %x", line, (int)HeapSize(GetProcessHeap(), 0, path), (int)LocalSize(path), LocalFlags(path));
        printf(" freed %d\n", LocalFree(path) == NULL);
    }
}

static void allocs(void)
{
    static WCHAR text[ROOM];
    HRESULT hr = 0;
    int i;
    alloc(L"file:///C:/a%20b/c", 0);
    alloc(L"file:///C:/a%20b/c", 1);
    alloc(L"file://server/share/a", 0);
    alloc(L"file:///C:/a?b", 0);
    alloc(L"file:///C:/a.htm#b", 0);
    alloc(L"file:///C:/%C5%BC\x17C", 0);
    alloc(L"file:///", 0);
    alloc(L"file:", 0);
    alloc(L"file:///C:/a%00b", 0);
    alloc(L"http://h/a", 0);
    alloc(L"C:\\a", 0);
    alloc(L"", 0);
    alloc(NULL, 0);
    __try {
        hr = PathCreateFromUrlAlloc(L"file:///C:/a", NULL, 0);
        printf("alloc no-out -> %08lx\n", hr);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("alloc no-out -> fault\n");
    }
    for (i = 0; i < 3; i++) {
        static const int sizes[] = { 270, 2100, 5000 };
        PWSTR path = NULL;
        int k;
        wcscpy(text, L"file:///C:/");
        for (k = 11; k < sizes[i]; k++)
            text[k] = L'a';
        text[k] = 0;
        hr = PathCreateFromUrlAlloc(text, &path, 0);
        printf("alloc-long %d -> %08lx %d\n", sizes[i], hr, path ? (int)wcslen(path) : -1);
        LocalFree(path);
    }
}

/* --- the tables ---------------------------------------------------------- */

static const DWORD escape_flags[] = {
    0, 0x1000, 0x2000, 0x3000, 0x10000, 0x40000, 0x42000, 0x80000, 0x100000, 0x2000000, 0x2001000, 0x2002000,
    0x4000000, 0x4001000, 0x4002000, 0x6000000, 0x8000000, 0x10000000, 0x20000000, 0x80000000,
};

static const DWORD canon_flags[] = {
    0, 0x1000, 0x2000, 0x10000, 0x40000, 0x80000, 0x2000000, 0x4000000, 0x8000000, 0x10000000, 0x12000000, 0x14000000,
    0x18000000, 0x20000000, 0x20001000, 0x20002000, 0x20010000, 0x20040000, 0x22000000, 0x24000000, 0x28000000, 0x30000000,
    0x80000000, 0xA0000000,
};

static const DWORD unescape_flags[] = { 0, 0x40000, 0x80000, 0x2000000, 0x2040000, 0x10000000 };

/* (0x40000000, URL_PLUGGABLE_PROTOCOL, is left out: for a text without a
 * scheme the answer is another one by width and by run.) */
static const DWORD escape_few[] = { 0, 0x2000, 0x10000, 0x4000000, 0x6000000, 0x80000000 };
static const DWORD canon_few[] = { 0, 0x10000, 0x4000000, 0x8000000, 0x10000000, 0x20000000, 0x20010000, 0x30000000, 0x80000000 };
static const DWORD escape_chars[] = { 0, 0x2000, 0x80000, 0x4000000 };
static const DWORD canon_chars[] = { 0, 0x4000000, 0x10000000, 0x20000000, 0x30000000 };

static void flag_list(const char *name, const DWORD *flags, int count)
{
    int i;
    printf("flags %s ", name);
    for (i = 0; i < count; i++)
        printf(i ? ",%lx" : "%lx", flags[i]);
    printf("\n");
}

static const WCHAR *escaped[] = {
    L"", L"a b", L" a b ", L"a b/c d?e f#g h", L"a b#c d?e f", L"/a b", L"#a b", L"?a b", L"a\\b c", L"a%20b\xE9\x17C\x20AC",
    L"http://h/a b?c d#e f", L"http://h/a b#c d?e f", L"http://h/a?b?c d#e#f g", L"http://h/a b#c d", L"http://h/a b.htm#c d?e",
    L"http://h/a\\b%41&[d]{e}^`<f>;=+,'!*()~:@$", L"http://h", L"http://h/", L"http://h?a b", L"http://h#a b",
    L"http://h x/a b", L"HTTP://H/A b", L"http://u:p w@h:80/a b", L"http:a b", L"http:/a b", L"http:///a b", L"http:\\\\h\\a b",
    L"http://h/a/../b c", L"http://h/a/./b c", L"http://h/a/..", L"http://h//a//b c", L"http://h/a/", L"http://h/a/.", L" http://h/a b ",
    L"http://h/\xE9\x17C\x20AC\xD83D\xDE00 b?\xE9\x17C#\xE9\x17C",
    L"file:///C:/a#b?c%41&[d].txt", L"file:///C:/a b.htm#c d?e f", L"file:///C:/a b?c d#e f", L"file:///C:/a b#c d", L"file:///C:\\a b\\c",
    L"file://C:\\a b#c", L"file:C:\\a b", L"file://server/a b#c d", L"file:a b#c", L"file:///a b/../c", L"file:///C:/a/../b", L"file://localhost/C:/a b", L"file:///",
    L"C:\\a#b?c%41&[d].txt", L"C:\\a b", L"C:\\a#b", L"C:\\a?b", L"C:\\a.htm#b c", L"C:/a b/../c", L"C:a b", L"\\\\server\\share\\a b#c", L"\\a b",
    L"mailto:a b?c d#e f", L"mailto:a/b\\c d", L"javascript:a b#c d?e", L"about:a b#c d", L"news:a b", L"foo://h/a b\\c?d e#f g", L"foo:a/../b c", L"ftp://h/a b?c d#e f",
    L"https://h/a b?c d#e f", L"local:a b", L"res://a b/c d#e", L"gopher://h/a b?c#d e",
};

static const WCHAR *canonicalized[] = {
    L"", L"a b", L" a b ", L"a/../b", L"./a", L"../a b?c d#e f", L"/a/./b", L"#a b", L"?a b", L"a\\b\\..\\c",
    L"http://h/a b?c d#e f", L"http://h/a b#c d?e f", L"http://h/a?b?c d#e#f g", L"http://h/a/../b?c/../d#e/../f",
    L"http://h/a\\b%41%20&[d]{e}^`<f>;=+,'!*()~:@$?%41%20&[d]#%41%20&[d]", L"http://h", L"http://h/", L"http://h?a b", L"http://h#a b", L"http://h?a/b", L"http://H/A b",
    L"HTTP://H.Example/A", L"http://h:80/a", L"http://h:/a", L"http://u:p@H:8080/a", L"http://h x/a", L"http:a b", L"http:/a b", L"http:///a b", L"http:\\\\h\\a b", L"http://h\\a\\..\\b",
    L"http://h/a/..", L"http://h/a/.", L"http://h/..", L"http://h/../../a", L"http://h/a//../b", L"http://h//a//b", L"http://h/a/b/../../../c", L"http://h/a/...", L"http://h/a./b..", L"http://h/a%2F..%2Fb",
    L"http://h/a/%2e%2e/b", L" http://h/a b ", L"ht\ttp://h/a\tb\nc", L"\x1http://h/a\x1\x7F",
    L"https://h/a/../b c#d e", L"HTTPS://H:443/A", L"ftp://h/a/../b c?d e#f g", L"ftp://H:21/A",
    L"http://h/\xE9\x17C\x20AC\xD83D\xDE00 b?\xE9\x17C#\xE9\x17C",
    L"file:///C:/a#b?c%41&[d].txt", L"file:///C:/a b.htm#c d?e f", L"file:///C:/a b?c d#e f", L"file:///C:/a b#c d", L"file:///C:\\a b\\..\\c",
    L"file://C:\\a b#c", L"file:C:\\a b", L"file:/C:/a", L"file:////C:/a", L"file://server/a b#c d", L"file://SERVER/a", L"file:a b#c", L"file:/a", L"file:///a b/../c", L"file:///C:/a/../../b",
    L"file://localhost/C:/a b", L"file:///", L"file://", L"file:", L"file:///c|/a", L"file:///C:", L"file:///C:/", L"file:///C:/a.html#b\\c d", L"FILE:///c:/A", L"file:\\\\server\\a", L"file://///server/a",
    L"C:\\a#b?c%41&[d].txt", L"C:\\a b", L"C:\\a b#c d", L"C:\\a?b c", L"C:\\a.htm#b c", L"C:\\a\\..\\b", L"C:/a/./b", L"C:a b", L"C:", L"C:\\", L"c|\\a", L" C:\\a b ",
    L"\\\\server\\share\\a b#c", L"\\\\server\\share\\..\\..\\a", L"\\\\server", L"\\a b\\c", L"\\\\?\\C:\\a b", L"C:\\a\\..", L"C:\\a\\.",
    L"mailto:a b?c d#e f", L"MAILTO:A/../b", L"javascript:a b#c d", L"JavaScript:a/../b\\c", L"about:a b/../c", L"news:a b", L"foo://h/a/../b c\\d?e f#g h", L"FOO://H/a", L"foo:a/../b c", L"foo:/a/../b", L"foo://h", L"foo:",
    L"local:a b/../c", L"res://a/b/../c d", L"gopher://h/a/../b", L"http:", L"http:/", L"http://", L"a:b", L"1a:b/../c", L"a_b:c/../d", L"www.h.com/a/../b", L"http://h/a;b/../c;d",
};

static const WCHAR *unescaped[] = {
    L"", L"a%20b", L"%", L"%4", L"%41", L"%zz%4z%z4", L"%2541", L"a%00b", L"%u0041+", L"%0a%0D%7f%80%9f", L"%e9%E9",
    L"%C3%A9%C5%BC%E2%82%AC", L"%F0%9F%98%80", L"%C3x%A9", L"%E2%82", L"\xE9%41", L"\x17C%C5%BC", L"\x20AC%80",
    L"http://h/a%20b?c%20d#e%20f", L"http://h/a%20b#c%20d?e", L"a%20b?c%20d", L"a%20b#c%20d", L"a%3Fb%20c", L"a%23b%20c", L"file:///C:/a%20b#c%20d", L"C:\\a%20b#c%20d", L"mailto:a%20b?c%20d",
};

static const WCHAR *relatives[] = {
    L"g:h", L"g", L"./g", L"g/", L"/g", L"//g", L"?y", L"g?y", L"#s", L"g#s", L"g?y#s", L";x", L"g;x", L"", L".", L"./", L"..", L"../", L"../g", L"../..", L"../../", L"../../g",
    L"../../../g", L"/./g", L"/../g", L"g.", L".g", L"..g", L"./../g", L"g/./h", L"g/../h", L"g?y/../x", L"g#s/../x", L"http:g", L"http:/g", L"http://i/j", L"https:g", L"\\g", L"\\\\s\\t",
    L"a b", L" g ", L"C:\\x y", L"file:///C:/x", L"mailto:x", L"x\\..\\y",
};

static const WCHAR *file_relatives[] = {
    L"g", L"../g", L"../../../../g", L"/g", L"\\g", L"//g/h", L"\\\\g\\h", L"?y", L"#s", L"g h#s", L"", L"D:\\x", L"D:x", L"g\\..\\h", L"http:g", L"file:g", L"/D:/x",
};

static const WCHAR *file_bases[] = { L"file:///C:/b/c/d.htm?q#f", L"C:\\b\\c\\d e", L"C:\\b\\c\\", L"file://server/share/d", L"\\\\server\\share\\d", L"file:///C:/", L"file:///b/c", L"file://C:\\b\\c" };

static const WCHAR *other_bases[] = { L"http://a", L"http://a?q", L"http://a/", L"http://a/b/", L"http://a/b?q/r", L"mailto:b/c", L"foo://a/b/c", L"foo:b/c", L"about:blank", L"b/c/d", L"/b/c", L"", L"javascript:b", L"https://a/b/c#f" };
static const WCHAR *other_relatives[] = { L"g", L"/g", L"../g", L"?y", L"#s", L"", L"//g/h", L"C:\\x" };

static const WCHAR *taken_apart[] = {
    L"http://user:pw@host.example:8080/a/b?q=1#f", L"http://host", L"http://host/", L"http://host/a", L"http://host:80", L"http://host:/a", L"http://user@host/a", L"http://user:@host/a", L"http://:pw@host/a", L"http://@host/a",
    L"http://a@b@c:1:2/d", L"http://u:p:q@h/a", L"http://host?q", L"http://host#f?q", L"http://host/a?q?r#s", L"http://host/a#f?q", L"http://host/a?", L"HTTP://HOST/a", L"https://h:1/a", L"ftp://u:p@h:21/a?q", L"http:/h/a", L"http:h", L"http://", L"http:///a",
    L"http://[::1]:80/a", L"http://h x:8 0/a", L"http:\\\\h:1\\a?q", L"http://h/a@b:c", L"http://\xE9:1/?\xE9",
    L"file:///C:/a?q", L"file://server/a?q#f", L"file://server", L"file:C:\\a", L"C:\\a?q", L"\\\\server\\a", L"mailto:u@h?s", L"mailto:u:p@h:1", L"news:a", L"about:blank?q", L"javascript:a?b", L"foo://u:p@h:1/a?q", L"foo:a?q", L"res://h/a?q",
    L"local:a", L"gopher://h:1/a?q", L"telnet://u:p@h:1", L"nntp://h:1/a", L"wais://h:1/a", L"mk:@a:b?q", L"", L"a", L"a?q", L"?q", L" http://h/a", L"http", L":a", L"a:b",
    L"snews://h:1/a", L"news://h:1/a", L"ldap://h:1/a", L"ws://h:1/a", L"file:///C:/a.htm#f?q", L"file:///C:/a#f?q", L"file://localhost/C:/a", L"FTP:\\\\u@h", L"http://h?", L"foo:a#f?q", L"hTtP:x",
};

/* A second round: what the tables above left open. */
static const WCHAR *escaped_more[] = {
    L"a/../b c", L"/a/..", L"a/..", L"C:/a/..", L"foo://h", L"foo://h/a/..", L"foo:/a/..", L"foo:/a/b c", L"foo:a/..", L"http:a/..", L"http:a/b", L"http:/a/..", L"http:/a/b c", L"http:///a/b", L"file:a/b", L"file:/a/b", L"file:////s/a",
    L"file:///a/..", L"file://s", L"file://s/", L"file:", L"http:", L"foo:", L"a#b?c#d", L"http://h/a#b?c#d", L"http://h/a#b#c", L"http://h?a#b", L"http://h\\a?b", L"http://h\\", L"file:///C:/a.htm#b?c.htm#d", L"file:///C:/a.htm?b#c", L"file:///c|/a", L"file://c|\\a", L"file:\\\\s\\a b",
    L"file:///C:/a#b.htm#c d", L"file:///C:/a.pdf#b\\c", L"vbscript:a/b#c", L"telnet://h/a\\b", L"nntp://h/a\\b", L"wais://h/a\\b", L"gopher://h/a\\b", L"ftp://h/a\\b", L"https://h\\a\\b", L"res://h/a\\b", L"news:a/b#c?d\\e", L"news://h/a\\b", L"snews:a/b#c?d\\e", L"local:a/b#c?d\\e", L"mk:a/b#c?d\\e",
    L"shell:a/b#c?d\\e", L"ms-settings:a/b#c?d\\e", L"data:a/b#c?d\\e", L"ldap:a/b#c?d\\e", L"tel:a/b#c?d\\e", L"urn:a/b#c?d\\e", L"cid:a/b#c?d\\e", L"hcp:a/b#c?d\\e", L"ws://h\\a\\b", L"\\\\s", L"//s/a b", L"//s", L"/", L"\\",
};

static const WCHAR *canonicalized_more[] = {
    L"http://h/./a", L"http://h/./../a", L"http://h/a/../../../b", L"http://h/a/../..", L"http://h/../a/../b", L"http://h/../a/../../b", L"http://h/a/../", L"http://h/a/./", L"http://h/a/..?q", L"http://h/a/..#f", L"http://h/a/b/..//c", L"http://h//..", L"http://h//../a",
    L"a/../../b", L"a/b/../../../c", L"/a/../../b", L"/../a", L"/./a", L"./../a", L".././a", L"a/..", L"a/.", L".", L"..", L"/", L"/.", L"/..", L"/a/..", L"//a/../b", L"a//../b", L"\\", L"\\a\\..\\b",
    L"foo://h/a/../../b", L"foo:/a/../../b", L"foo:/../a", L"foo://h/a/..", L"foo://h/a/.", L"foo://h/./a", L"foo://h?q", L"foo://h#f", L"foo://h/a?b#c#d", L"http:/a/../b", L"http:a/../b", L"http:///a/../b", L"http:/a/..", L"ws://H:80/a\\b",
    L"http://h/a#b#c", L"http://h/a?b#c?d#e", L"file:///C:/a.htm?x#e#f", L"file:///C:/a?x#e#f", L"a?b#c#d",
    L"file://s/a/../../b", L"file://s/..", L"file:///../a", L"file:///C:/..", L"file:///C:/../a", L"file:///C:/a/..", L"file:///C:/a/../..", L"file:///C:/./a", L"C:\\..\\a", L"C:\\.\\a", L"C:\\a\\..\\..\\b", L"C:\\a\\b\\..\\..\\..\\c", L"C:a\\..\\b", L"\\\\s\\..\\a",
    L"local:a/../../b", L"local:../a", L"local:a\\b", L"news:a/../b", L"news:/a/../b", L"news://h/a/../b", L"news:a?b c#d e", L"news:a\\b", L"snews:a/../b\\c", L"res:a/../b\\c", L"mk:a/../b\\c", L"mk:@a:b/../c d", L"wais://H:210/a/../b\\c", L"telnet://H:23/a/../b\\c", L"nntp://H:119/a/../b\\c", L"gopher://H:70/a/../b\\c", L"vbscript:a/../b c", L"shell:a/../b c",
    L"http://h/a%b", L"http://h/a%bz", L"http://h/a%", L"http://h/a%zz", L"foo://h/a%20b", L"foo:a%20b", L"a%20b", L"/a%20b", L"mailto:a%20b", L"news:a%20b", L"local:a%20b", L"ftp://h/a%20b", L"gopher://h/a%20b", L"res://h/a%20b", L"mk:a%20b", L"ws://h/a%20b", L"http://h%20x/a", L"http://h/a%00b", L"http://h/a%23b%3Fc",
    L"file:/C:/a b%41", L"file:////C:/a b%41", L"file://C:/a b%41", L"file:C:/a b%41", L"file:///C:/a b%41", L"file://C|/a b%41", L"file:C|/a b", L"file:\\\\s\\a b%41", L"file://s/a b%41", L"file:////s/a b%41", L"file://///s/a b%41", L"file:///\\\\s\\a b%41", L"file://localhost\\C:\\a b", L"file://localhost/a b", L"file:/a b%41", L"file:\\a b%41", L"file://\\\\s\\a b%41", L"file://s\\a b%41", L"file:///C:\\a b%41", L"file:\\\\\\C:\\a b", L"file:a\\b c",
    L"file://C:", L"file://C:?a b", L"file:C:", L"file://s", L"file://s?q", L"file://S/A?b%20c", L"file:///C:/a%20b?c%20d", L"file:///C:/a%20b.htm#c%20d", L"file://C:\\a.htm#b c", L"file://C:\\a?b c", L"file:///C:/a%2Fb", L"file:///C:/a%23b",
    L"http://H?Q", L"http://H\\A", L"http://U:P@H", L"HTTP://H:80", L"http://h:80?q", L"http://h:080/a", L"http://h:443/a", L"https://h:80/a", L"http://H:80a/a", L"http://\xC9/\xC9", L"http://[::A]:80/a", L"http://h%41/a",
    L"http://h/a?b\\c", L"http://h/a#b\\c", L"http://h/a?b\\..\\c", L"C:\\a b?c d#e f", L"C:\\a%20b", L"C:\\a\\", L"C:\\a\\.\\", L"\\\\s\\", L"\\\\s\\a\\..", L"\\\\", L"\\\\\\a", L"//s/a", L"//s/../a b", L"C|/a b", L"c:/A/B", L"\xE9:\\a", L"1:\\a",
};

static const WCHAR *more_bases[] = {
    L"http://a/b/c?q#f", L"http://a/?q", L"http://a?q#f", L"http://a/b#f", L"/b/c?q#f", L"/b/c/d", L"b/c?q", L"foo:/b/c", L"foo:b/c?q#f", L"foo://a", L"foo://a/b?q#f", L"file:///C:/b.htm#f", L"file:///C:/b?q", L"file:", L"file:///", L"http:b/c", L"http:/b/c", L"local:b/c", L"news:b/c", L"res://a/b/c", L"mk:@b:c", L"C:", L"C:\\b", L" http://a/b/c ",
};
static const WCHAR *more_relatives[] = {
    L"g", L"", L"?y", L"#s", L"/g", L"//g", L"../../../g", L"/a/../g", L"//g/a/../b", L"..", L"/", L"g\\h", L"g b", L"http:g", L"foo:g", L"foo:/g", L"local:g", L"file:/g", L"g/../../..", L"\\g\\..\\h", L"g#s?t", L"g%20h",
};

/* The inputs that get every flag. */
static const WCHAR *thorough[] = {
    L"", L" a b/../c ", L"http://h/a\\b%41 &[d]{e}^`<f>;=+,'!*()~:@$?c d%20#e f%20", L"http://h/a b#c d?e%20f", L"file:///C:/a b/../c%20#d?e f#g", L"file:///C:/a b.htm#c d?e f", L"C:\\a b/../c%20#d?e f", L"foo://h/a/../b%20 \\\xE9\x17C?c d%20#e", L"mailto:a/b c%20?d e#f g",
};

int main(void)
{
    int i, k;
    static const DWORD combine_flags[] = { 0, 0x8000000, 0x10000000, 0x20000000, 0x80000000 };
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("code page %u, pointers %d\n", GetACP(), (int)sizeof(void *) * 8);
    printf("== escape\n");
    flag_list("escape", escape_few, COUNT(escape_few));
    for (i = 0; i < COUNT(escaped); i++)
        plain(&escape, escaped[i], escape_few, COUNT(escape_few));
    printf("== escape more\n");
    for (i = 0; i < COUNT(escaped_more); i++)
        plain(&escape, escaped_more[i], escape_few, COUNT(escape_few));
    printf("== canon\n");
    flag_list("canon", canon_few, COUNT(canon_few));
    for (i = 0; i < COUNT(canonicalized); i++)
        plain(&canonicalize, canonicalized[i], canon_few, COUNT(canon_few));
    printf("== canon more\n");
    for (i = 0; i < COUNT(canonicalized_more); i++)
        plain(&canonicalize, canonicalized_more[i], canon_few, COUNT(canon_few));
    printf("== every flag\n");
    flag_list("escape", escape_flags, COUNT(escape_flags));
    flag_list("canon", canon_flags, COUNT(canon_flags));
    for (i = 0; i < COUNT(thorough); i++) {
        plain(&escape, thorough[i], escape_flags, COUNT(escape_flags));
        plain(&canonicalize, thorough[i], canon_flags, COUNT(canon_flags));
    }
    printf("== unescape\n");
    flag_list("unescape", unescape_flags, COUNT(unescape_flags));
    for (i = 0; i < COUNT(unescaped); i++)
        plain(&unescape, unescaped[i], unescape_flags, COUNT(unescape_flags));
    printf("== characters\n");
    {
        static const WCHAR *before[] = { L"http://h/a", L"http://h/a?x", L"http://h/a#x", L"http://a", L"http:a", L"file:///C:/a", L"file:///C:/a?x", L"file:///C:/a.htm#x", L"file://s/a", L"mailto:a", L"foo://h/a", L"foo:a", L"javascript:a", L"a", L"C:\\a", L"\\\\s\\a" };
        for (i = 0; i < COUNT(before); i++) {
            characters(&escape, before[i], L"b", escape_chars, COUNT(escape_chars));
            characters(&canonicalize, before[i], L"b", canon_chars, COUNT(canon_chars));
        }
        for (i = 0; i < COUNT(before); i += 10) {
            characters(&escape, before[i], L"b", escape_flags, COUNT(escape_flags));
            characters(&canonicalize, before[i], L"b", canon_flags, COUNT(canon_flags));
        }
    }
    bytes(&escape, escape_flags, COUNT(escape_flags));
    bytes(&canonicalize, canon_flags, COUNT(canon_flags));
    printf("== combine\n");
    for (i = 0; i < COUNT(combine_flags); i++)
        combine(L"http://a/b/c/d;p?q#f", combine_flags[i], relatives, COUNT(relatives));
    for (k = 0; k < COUNT(file_bases); k++)
        combine(file_bases[k], 0, file_relatives, COUNT(file_relatives));
    for (k = 0; k < COUNT(other_bases); k++)
        combine(other_bases[k], 0, other_relatives, COUNT(other_relatives));
    printf("== combine more\n");
    for (k = 0; k < COUNT(more_bases); k++)
        combine(more_bases[k], 0, more_relatives, COUNT(more_relatives));
    for (i = 1; i < COUNT(combine_flags); i++)
        combine(L"file:///C:/b c/d", combine_flags[i], more_relatives, COUNT(more_relatives));
    printf("== part\n");
    for (i = 0; i < COUNT(taken_apart); i++)
        parts(taken_apart[i]);
    printf("== room\n");
    rooms();
    lengths();
    printf("== alloc\n");
    allocs();
    printf("== done\n");
    return 0;
}
