/* What WinINet's InternetCanonicalizeUrl and InternetCombineUrl (A and W)
 * make of a table of URLs and flags beside what SHLWAPI's UrlCanonicalize
 * and UrlCombine make of the same, which characters they escape, what they
 * do with buffers too small or missing, and their last errors (#2642).
 *
 *   cl /nologo /W3 inet2642.c wininet.lib shlwapi.lib
 *
 * `canon|shlcanon "URL" | RESULT | FLAGS RESULT...` and
 * `combine|shlcombine "BASE" "RELATIVE" | RESULT | FLAGS RESULT...`: the
 * flags (hex) with the same result together, the ones with the first flag's
 * left out (the `flags` line has all). RESULT is `=` (worked, the URL or the
 * relative one as given), `"TEXT"` or `!ERROR` (the last error; a SHLWAPI
 * HRESULT), then `#N` where the length is not the text's (after a failure
 * where it changed). ` A:RESULT` follows where the A function does not
 * answer with the W one's text in the ANSI code page. \uXXXX is one UTF-16
 * unit, or one byte of an A function's.
 *
 * It calls only the functions above; it starts nothing, connects nowhere and
 * writes nothing.
 */
#define _CRT_SECURE_NO_WARNINGS
#define UNICODE
#include <windows.h>
#include <wininet.h>
#include <shlwapi.h>
#include <stdio.h>
#include <string.h>

#define ROOM 4000
#define SENTINEL 12345
#define COUNT(table) (int)(sizeof table / sizeof *table)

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

static struct { char flags[2000]; char result[30000]; } groups[140];
static int group_count;

static void note(DWORD flag, const char *result)
{
    int i;
    for (i = 0; i < group_count; i++)
        if (!strcmp(groups[i].result, result)) {
            sprintf(groups[i].flags + strlen(groups[i].flags), ",%lx", flag);
            return;
        }
    sprintf(groups[group_count].flags, "%lx", flag);
    strcpy(groups[group_count++].result, result);
}

static void show(void)
{
    int i;
    for (i = 0; i < group_count; i++)
        if (i)
            printf(" | %s %s", groups[i].flags, groups[i].result);
        else
            printf(" | %s", groups[i].result);
    printf("\n");
    group_count = 0;
}

static WCHAR out_w[ROOM];
static char out_a[ROOM * 2], in_a[ROOM * 2], other_a[ROOM * 2], line[40000];

/* ok, the error when not, the length after. */
typedef struct { int ok; DWORD error; DWORD n; } ANSWER;

static char *render(char *to, ANSWER r, const char *quoted, size_t length, int same)
{
    if (r.ok) {
        to += sprintf(to, "%s", same ? "=" : quoted);
        if (r.n != length)
            to += sprintf(to, "#%lu", r.n);
    } else {
        to += sprintf(to, "!%lu", r.error);
        if (r.n != ROOM)
            to += sprintf(to, "#%lu", r.n);
    }
    return to;
}

static void result(char *to, ANSWER w, const WCHAR *given, int has_a, ANSWER a)
{
    static char expected[ROOM * 2], quoted[30000];
    quote_w(quoted, out_w);
    to = render(to, w, quoted, wcslen(out_w), given && !wcscmp(out_w, given));
    if (!has_a)
        return;
    WideCharToMultiByte(CP_ACP, 0, out_w, -1, expected, sizeof expected, NULL, NULL);
    if (a.ok == w.ok && a.n == w.n && (w.ok ? !strcmp(expected, out_a) : a.error == w.error))
        return;
    to += sprintf(to, " A:");
    quote_a(quoted, out_a);
    render(to, a, quoted, strlen(out_a), 0);
}

static int ansi(const WCHAR *text, char *to, int size)
{
    WCHAR back[ROOM];
    WideCharToMultiByte(CP_ACP, 0, text, -1, to, size, NULL, NULL);
    MultiByteToWideChar(CP_ACP, 0, to, -1, back, ROOM);
    return !wcscmp(back, text);
}

static ANSWER answer(int ok, DWORD n)
{
    ANSWER r;
    r.ok = ok;
    r.error = ok ? 0 : GetLastError();
    r.n = n;
    return r;
}

static DWORD flag_table[80];
static int flag_count;

static void canon(const WCHAR *url)
{
    int i, has_a = ansi(url, in_a, sizeof in_a);
    quote_w(line, url);
    printf("canon %s", line);
    for (i = 0; i < flag_count; i++) {
        DWORD nw = ROOM, na = ROOM;
        ANSWER w, a = {0};
        out_w[0] = 0;
        out_a[0] = 0;
        SetLastError(SENTINEL);
        w = answer(InternetCanonicalizeUrlW(url, out_w, &nw, flag_table[i]), 0);
        w.n = nw;
        if (has_a) {
            SetLastError(SENTINEL);
            a = answer(InternetCanonicalizeUrlA(in_a, out_a, &na, flag_table[i]), 0);
            a.n = na;
        }
        result(line, w, url, has_a, a);
        note(flag_table[i], line);
    }
    show();
    quote_w(line, url);
    printf("shlcanon %s", line);
    for (i = 0; i < flag_count; i++) {
        DWORD nw = ROOM, na = ROOM;
        ANSWER w, a = {0};
        HRESULT hr;
        out_w[0] = 0;
        out_a[0] = 0;
        hr = UrlCanonicalizeW(url, out_w, &nw, flag_table[i]);
        w.ok = hr == S_OK;
        w.error = hr;
        w.n = nw;
        result(line, w, url, 0, a);
        note(flag_table[i], line);
    }
    show();
}

static void combine(const WCHAR *base, const WCHAR *relative)
{
    int i, has_a = ansi(base, in_a, sizeof in_a) & ansi(relative, other_a, sizeof other_a);
    char second[2000];
    quote_w(line, base);
    quote_w(second, relative);
    printf("combine %s %s", line, second);
    for (i = 0; i < flag_count; i++) {
        DWORD nw = ROOM, na = ROOM;
        ANSWER w, a = {0};
        out_w[0] = 0;
        out_a[0] = 0;
        SetLastError(SENTINEL);
        w = answer(InternetCombineUrlW(base, relative, out_w, &nw, flag_table[i]), 0);
        w.n = nw;
        if (has_a) {
            SetLastError(SENTINEL);
            a = answer(InternetCombineUrlA(in_a, other_a, out_a, &na, flag_table[i]), 0);
            a.n = na;
        }
        result(line, w, relative, has_a, a);
        note(flag_table[i], line);
    }
    show();
    quote_w(line, base);
    printf("shlcombine %s %s", line, second);
    for (i = 0; i < flag_count; i++) {
        DWORD nw = ROOM;
        ANSWER w, a = {0};
        HRESULT hr;
        out_w[0] = 0;
        hr = UrlCombineW(base, relative, out_w, &nw, flag_table[i]);
        w.ok = hr == S_OK;
        w.error = hr;
        w.n = nw;
        result(line, w, relative, 0, a);
        note(flag_table[i], line);
    }
    show();
}

static void flags_line(void)
{
    int i;
    printf("flags ");
    for (i = 0; i < flag_count; i++)
        printf(i ? ",%lx" : "%lx", flag_table[i]);
    printf("\n");
}

/* Which of U+0001 to U+0180 in place of the * come out escaped, left out or
 * in another way. */
static void chars(const WCHAR *before, const WCHAR *after, DWORD flags, int wide)
{
    static char list[3][20000];
    WCHAR url[200], base[200];
    char url_a[400], base_a[400], name[400];
    DWORD nb = ROOM;
    unsigned c;
    int kind;
    list[0][0] = list[1][0] = list[2][0] = 0;
    swprintf(url, 200, L"%lsQ%ls", before, after);
    for (c = 1; c <= 0x180; c++) {
        WCHAR got[1000], plain[1000], expected[1000];
        WCHAR *at;
        char got_a[2000];
        DWORD n = 1000;
        int ok;
        swprintf(url, 200, L"%lsQ%ls", before, after);
        InternetCanonicalizeUrlW(url, plain, &n, flags);
        at = wcschr(plain, L'Q');
        if (!at)
            continue;
        url[wcslen(before)] = (WCHAR)c;
        n = 1000;
        got[0] = 0;
        if (wide) {
            ok = InternetCanonicalizeUrlW(url, got, &n, flags);
        } else {
            if (!ansi(url, url_a, sizeof url_a))
                continue;
            ok = InternetCanonicalizeUrlA(url_a, got_a, &n, flags);
            if (ok)
                MultiByteToWideChar(CP_ACP, 0, got_a, -1, got, 1000);
        }
        swprintf(expected, 1000, L"%.*ls%lc%ls", (int)(at - plain), plain, (WCHAR)c, at + 1);
        if (ok && !wcscmp(got, expected))
            continue;
        swprintf(expected, 1000, L"%.*ls%%%02X%ls", (int)(at - plain), plain, c, at + 1);
        if (ok && !wcscmp(got, expected))
            kind = 0;
        else {
            swprintf(expected, 1000, L"%.*ls%ls", (int)(at - plain), plain, at + 1);
            kind = ok && !wcscmp(got, expected) ? 1 : 2;
        }
        sprintf(list[kind] + strlen(list[kind]), "%s%X", list[kind][0] ? "," : "", c);
    }
    swprintf(url, 200, L"%ls*%ls", before, after);
    quote_w(name, url);
    printf("chars%s %lx %s e:%s d:%s o:%s\n", wide ? "" : "A", flags, name, list[0], list[1], list[2]);
}

/* Buffers: `size` characters offered (-1: no buffer). */
static void room(const char *what, const WCHAR *base, const WCHAR *url, int size, DWORD flags)
{
    DWORD n;
    char u[400], b[400], q[400], qb[400];
    int ok, i;
    ansi(url ? url : L"", u, sizeof u);
    ansi(base ? base : L"", b, sizeof b);
    quote_w(q, url ? url : L"");
    quote_w(qb, base ? base : L"");
    for (i = 0; i < 2; i++) {
        n = size < 0 ? 0 : size;
        if (size == -2)
            n = ROOM;
        for (ok = 0; ok < 100; ok++) {
            out_w[ok] = L'~';
            out_a[ok] = '~';
        }
        out_w[100] = 0;
        out_a[100] = 0;
        SetLastError(SENTINEL);
        if (!strcmp(what, "canon"))
            ok = i ? InternetCanonicalizeUrlA(url ? u : NULL, size < 0 ? NULL : out_a, &n, flags)
                   : InternetCanonicalizeUrlW(url, size < 0 ? NULL : out_w, &n, flags);
        else
            ok = i ? InternetCombineUrlA(base ? b : NULL, url ? u : NULL, size < 0 ? NULL : out_a, &n, flags)
                   : InternetCombineUrlW(base, url, size < 0 ? NULL : out_w, &n, flags);
        {
            DWORD error = GetLastError();
            char got[1000];
            if (i)
                quote_a(got, out_a);
            else
                quote_w(got, out_w);
            if (!ok && out_a[0] == '~' && out_w[0] == L'~')
                strcpy(got, "-");
            else if (strlen(got) > 60)
                strcpy(got + 40, "...");
            printf("room %s%c %s %s size %d flags %lx -> %d error %lu length %lu %s\n", what, i ? 'A' : 'W',
                   base ? qb : "NULL", url ? q : "NULL", size, flags, ok, error, n, got);
        }
    }
}

static void nulls(void)
{
    int i;
    for (i = 0; i < 4; i++) {
        DWORD n = ROOM;
        int ok = 0;
        SetLastError(SENTINEL);
        __try {
            if (i == 0)
                ok = InternetCanonicalizeUrlW(L"http://h/", out_w, NULL, 0);
            else if (i == 1)
                ok = InternetCanonicalizeUrlA("http://h/", out_a, NULL, 0);
            else if (i == 2)
                ok = InternetCombineUrlW(L"http://h/", L"a", out_w, NULL, 0);
            else
                ok = InternetCombineUrlA("http://h/", "a", out_a, NULL, 0);
            printf("nolength %d -> %d error %lu\n", i, ok, GetLastError());
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            printf("nolength %d -> exception %08lx\n", i, GetExceptionCode());
        }
    }
}

static const WCHAR *urls[] = {
    L"http://h/a b?c d#e f", L"HTTP://H.Com/A/./b/../c%41%20d", L"http://h/a/../../b", L"http://h", L"http://h?x=1 2",
    L"http://u:p@h:80/a", L"https://h:443/", L"http:\\\\h\\a b\\c", L"  http://h/a  ", L"http://h/a\tb\r\nc",
    L"http://h/%2e%2e/%25%zz%4", L"http://h/\"<>[]{}|^`&", L"http://h/\x00e9\x017c\x20ac", L"http://h/?q=%C3%A9#%23",
    L"ftp://h/a b;type=a", L"file:///C:/a b#c?d", L"file://server/share/a b", L"C:\\dir\\a b.txt", L"\\\\server\\share\\a b",
    L"mailto:a b@h?subject=x y", L"javascript:a ( ) b", L"about:blank", L"res://h/a b", L"foo://H/a b/../c#d?e",
    L"data:text/plain,a b", L"h/a b/../c", L"/a/./b c", L"www.h.com/a b", L"?a b", L"#a b", L"", L" ", L"a b",
    L"http://h/a b.htm#c d?e", L"http://h x/a", L"url:http://h/a b", L"ws://h/a b",
};

static const WCHAR *bases[] = { L"http://h/d/e/f?q#g", L"HTTP://H/a b/", L"file:///C:/d/e", L"foo://h/d/e", L"d/e/f", L"" };
static const WCHAR *relatives[] = { L"g", L"../g h", L"/g", L"?y z", L"#s t", L"//o/p q", L"https://X/y z", L"", L"g%20%41 h", L"\\g\\h" };

int main(void)
{
    int i, j;
    /* The six flags asked about, every combination. */
    static const DWORD bits[] = { ICU_NO_ENCODE, ICU_DECODE, ICU_NO_META, ICU_ENCODE_SPACES_ONLY, ICU_BROWSER_MODE, 0x1000 };
    static const DWORD few[] = { 0, 0x20000000, 0x10000000, 0x30000000, 0x08000000, 0x28000000, 0x04000000, 0x24000000,
                                 0x02000000, 0x22000000, 0x1000, 0x20001000, 0x80000000 };
    static const DWORD others[] = { 0x80000000, 0x40000000, 0x00040000, 0x00080000, 0x00010000, 0x2000, 1 };
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("constants %lx %lx %lx %lx %lx acp %u\n", (DWORD)ICU_NO_ENCODE, (DWORD)ICU_DECODE, (DWORD)ICU_NO_META,
           (DWORD)ICU_ENCODE_SPACES_ONLY, (DWORD)ICU_BROWSER_MODE, GetACP());

    for (i = 0; i < 64; i++) {
        flag_table[i] = 0;
        for (j = 0; j < 6; j++)
            if (i & (1 << j))
                flag_table[i] |= bits[j];
    }
    flag_count = 64;
    for (i = 0; i < COUNT(others); i++)
        flag_table[flag_count++] = others[i];
    printf("== canon\n");
    flags_line();
    for (i = 0; i < COUNT(urls); i++)
        canon(urls[i]);

    memcpy(flag_table, few, sizeof few);
    flag_count = COUNT(few);
    printf("== combine\n");
    flags_line();
    for (i = 0; i < COUNT(bases); i++)
        for (j = 0; j < COUNT(relatives); j++)
            combine(bases[i], relatives[j]);

    printf("== chars\n");
    for (i = 0; i < COUNT(few); i++) {
        chars(L"http://h/a", L"b", few[i], 1);
        chars(L"http://h/?a", L"b", few[i], 1);
        chars(L"http://h/#a", L"b", few[i], 1);
        chars(L"foo://h/a", L"b", few[i], 1);
        chars(L"a", L"b", few[i], 1);
    }
    chars(L"http://h/a", L"b", 0, 0);
    chars(L"file:///C:/a", L"b", 0, 1);
    chars(L"mailto:a", L"b", 0, 1);

    printf("== room\n");
    {
        static const int sizes[] = { 0, 1, 11, 12, 13, 14, -1, -2 };
        for (i = 0; i < COUNT(sizes); i++) {
            /* "http://h/a%20b" is 14, "http://h/a b" 12. */
            room("canon", NULL, L"http://h/a b", sizes[i], 0);
            room("canon", NULL, L"http://h/a b", sizes[i], ICU_NO_ENCODE);
            room("combine", L"http://h/", L"a b", sizes[i], 0);
        }
        room("canon", NULL, L"http://h/a b", 15, 0);
        room("canon", NULL, L"", 0, 0);
        room("canon", NULL, L"", 1, 0);
        room("canon", NULL, L"", -2, 0);
        room("canon", NULL, L"", -2, ICU_ENCODE_SPACES_ONLY);
        room("canon", NULL, NULL, -2, 0);
        room("canon", NULL, NULL, 0, 0);
        room("canon", NULL, NULL, -1, 0);
        room("combine", NULL, L"a", -2, 0);
        room("combine", L"http://h/", NULL, -2, 0);
        room("combine", NULL, NULL, -2, 0);
        room("combine", L"", L"", -2, 0);
        room("combine", L"", L"", 0, 0);
    }
    nulls();
    printf("end\n");
    return 0;
}
