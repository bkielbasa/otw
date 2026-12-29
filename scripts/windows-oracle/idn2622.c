/*
 * IdnToAscii, IdnToUnicode, IdnToNameprepUnicode, their Rtl forms,
 * RtlNormalizeString and RtlIsNormalizedString (#2622). One argument picks
 * the section:
 *
 *   cases    chosen calls of the Win32 functions
 *   rtl      chosen calls of the ntdll functions
 *   map      what IdnToNameprepUnicode makes of every code point alone,
 *            with no flags (m0) and IDN_ALLOW_UNASSIGNED (m1)
 *   context  which of five words around each code point pass
 *   decode   what IdnToUnicode makes of every code point's own xn-- label
 *   bit      where a normalization form with 0x100 answers differently
 *
 * The last error is 48879 (0xBEEF) before each call. Text is UTF-16 units in
 * hex, or "-" for none.
 */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define MARK 48879

typedef LONG(NTAPI *RtlIdn)(ULONG, const WCHAR *, LONG, WCHAR *, LONG *);
typedef LONG(NTAPI *RtlNorm)(ULONG, const WCHAR *, LONG, WCHAR *, LONG *);
typedef LONG(NTAPI *RtlIsNorm)(ULONG, const WCHAR *, LONG, BOOLEAN *);

static void units(const WCHAR *text, int length) {
    int i;
    if (length <= 0) printf("-");
    for (i = 0; i < length; i++) printf("%s%X", i ? "," : "", (unsigned)text[i]);
}

static int call(char what, DWORD flags, const WCHAR *source, int length, WCHAR *out, int room) {
    if (what == 'a') return IdnToAscii(flags, source, length, out, room);
    if (what == 'u') return IdnToUnicode(flags, source, length, out, room);
    return IdnToNameprepUnicode(flags, source, length, out, room);
}

/* "WHAT FLAGS LENGTH ROOM SOURCE = RETURN ERROR [OUTPUT]": ROOM -2 is no
 * buffer with room 0, -3 no buffer with room 100. */
static void one(char what, DWORD flags, const WCHAR *source, int count, int length, int room) {
    static WCHAR out[4096];
    int result, i;
    DWORD error;
    for (i = 0; i < 4096; i++) out[i] = 0x2A2A;
    SetLastError(MARK);
    result = call(what, flags, source, length, room < 0 ? NULL : out, room == -2 ? 0 : room == -3 ? 100 : room);
    error = GetLastError();
    printf("%c %lX %d %d ", what, flags, length, room);
    if (source) units(source, count);
    else printf("null");
    printf(" = %d %lu", result, error);
    if (room > 0) {
        printf(" ");
        units(out, result > 0 ? result : (room < 12 ? room : 12));
        if (result > 0) printf(" next %X", (unsigned)out[result]);
    }
    printf("\n");
}

/* The three functions on a text with its length. */
static void all(DWORD flags, const WCHAR *source) {
    int n = (int)wcslen(source);
    one('a', flags, source, n, n, 1024);
    one('u', flags, source, n, n, 1024);
    one('n', flags, source, n, n, 1024);
}

static const WCHAR *texts[] = {
    L"a", L"example.com", L"EXAMPLE.Com", L"b\xfc" L"cher.example", L"B\xdc" L"CHER.Example",
    L"xn--bcher-kva.example", L"XN--BCHER-KVA.EXAMPLE", L"Xn--Bcher-Kva", L"xn--bcher-KVA",
    L"m\xfcnchen.de.", L"a.", L"a..b", L".a", L".", L"..", L"a..", L"\x3002", L"a\x3002" L"b", L"a\xff0e" L"b",
    L"a\xff61" L"b", L"a\x3002", L"a\x2024" L"b", L"a\x2025" L"b", L"a\xfe52" L"b", L"xn--bcher-kva\x3002" L"de",
    L"fa\xdf.de", L"\x3b2\x3cc\x3bb\x3bf\x3c2", L"\x3a3\x3a3", L"a\x200d" L"b", L"a\x200c" L"b",
    L"\x915\x94d\x200d\x937", L"\x915\x94d\x200c\x937", L"\x200d", L"a\xad" L"b", L"\xad", L"a.\xad.b",
    L"\x131", L"\x130", L"\x1e9e", L"\xff21\xff22\xff23", L"\x2460", L"\xfb01", L"\x2168", L"\x212a", L"\xbd",
    L"\x2488", L"a\x2100", L"-a", L"a-", L"-", L"ab--c", L"a--b", L"\xfc--a", L"-\xfc", L"\xfc-", L"ab--\xfc",
    L"a_b", L"a b", L"a!b", L"a@b", L"a/b", L"a:b", L"a*b", L"a<b", L"a%b", L"a\x1" L"b", L"a\x7f" L"b",
    L"a\x80" L"b", L"a\xa0" L"b", L"a\x2000" L"b", L"a\xff01" L"b", L"a\xff0f" L"b", L"\xff0d" L"a",
    L"xn--", L"xn--a", L"xn--abc", L"xn--abc-", L"xn---", L"xn--a-", L"xn--ls8h", L"xn--ls8h-", L"xn--zz",
    L"xn--99999999", L"xn--bcher-kv!", L"xn--bcher-kvaa", L"xn--\xfc", L"xn--\xfc-kva", L"xn--maana-pta",
    L"xn--MaaNa-pta", L"xn--nxasmm1c", L"xn--nxasmq6b", L"xn--zca", L"xn--ida", L"xn--fiqs8s",
    L"xn--xn--a-ova", L"a.xn--a", L"xn--a.b",
    /* punycode of an upper case U+DC, of a fullwidth A, of an ASCII label */
    L"xn--wba", L"xn--zg7c", L"xn--example-", L"xn---a", L"xn--a-b",
    L"\x5d0", L"\x5d0\x5d1", L"\x5d0" L"1", L"1\x5d0", L"\x5d0" L"a", L"a\x5d0", L"\x5d0-1\x5d1", L"\x5d0.a",
    L"\x5d0.1", L"\x5d0.a1", L"\x5d0._", L"1.\x5d0", L"\x627\x660", L"\x627" L"1\x660", L"\x660", L"\x627\x6f0",
    L"a\x660", L"\x5d0\x5b4", L"\x5b4\x5d0", L"\x301" L"a", L"a\x301", L"\x301", L"a.\x301",
    L"\x378", L"a\x378", L"\x221", L"\x23a", L"\x10d0", L"\x1c90", L"\x2c00", L"\x13a0", L"\x13f8",
    L"\xd83d\xde00", L"\xd800", L"\xdc00", L"a\xd800" L"b", L"\xffff", L"\xfdd0", L"\xfffd", L"\xe000",
    L"\xd87e\xdc68", L"\x340", L"\x2126", L"\x387", L"\x3000", L"\x2044", L"\xfe12", L"\xb7",
    L"l\xb7l", L"\x375\x3b1", L"\x5f3\x5d0", L"\x30fb", L"\x661\x6f1", L"\x6dd", L"\xe01\xe33",
};

static void long_cases(void) {
    static WCHAR big[2048];
    static const int lengths[] = {62, 63, 64, 65, 200, 251, 252, 253, 254, 255, 256, 257, 300, 1000};
    int i, j, k;
    /* One label of a's. */
    for (i = 0; i < 4; i++) {
        for (j = 0; j < lengths[i]; j++) big[j] = 'a';
        big[j] = 0;
        printf("# label %d\n", j);
        all(0, big);
    }
    /* Labels of 49 a's and dots, with and without a last dot. */
    for (i = 4; i < (int)(sizeof(lengths) / sizeof(*lengths)); i++) {
        for (j = 0; j < lengths[i]; j++) big[j] = j % 50 == 49 ? '.' : 'a';
        big[j] = 0;
        printf("# name %d\n", j);
        all(0, big);
        big[j - 1] = '.';
        printf("# name %d dot\n", j);
        all(0, big);
    }
    /* Labels whose punycode is as long as, and longer than, 63. */
    for (k = 50; k < 64; k++) {
        for (j = 0; j < k; j++) big[j] = 0xFC;
        big[j] = 0;
        printf("# umlauts %d\n", j);
        one('a', 0, big, j, j, 1024);
        one('n', 0, big, j, j, 1024);
    }
    /* Names short in Unicode and long in ASCII. */
    for (k = 8; k <= 14; k++) {
        int at = 0;
        for (i = 0; i < k; i++) {
            for (j = 0; j < 20; j++) big[at++] = (WCHAR)(0x4E00 + 97 * j);
            big[at++] = '.';
        }
        big[--at] = 0;
        printf("# cjk %d\n", k);
        one('a', 0, big, at, at, 1024);
        one('n', 0, big, at, at, 1024);
    }
}

static void cases(void) {
    static const DWORD flags[] = {1, 2, 3, 8, 9, 0xA, 4, 5, 6, 0xC, 0x10, 0x20, 0x80000000};
    static const WCHAR *flagged[] = {
        L"example.com", L"B\xdc" L"cher", L"a_b", L"a b", L"-a", L"a-", L"a\xff01" L"b", L"a..b", L"a\x3002" L"b",
        L"\x221", L"\x378", L"a\x200d" L"b", L"\x5d0" L"a", L"a\x1" L"b", L"xn--a", L"xn--bcher-kva", L"XN--BCHER-KVA",
        L"user@b\xfc" L"cher.de", L"b\xfc" L"cher@b\xfc" L"cher.de", L"User@EXAMPLE.com", L"a@b@c", L"@b", L"a@",
        L"@", L"a\xff20" L"b", L"a b@c", L"a..b@c", L"xn--bcher-kva@xn--bcher-kva", L"\x5d0@a", L"fa\xdf.de",
    };
    static const WCHAR word[] = L"B\xfc" L"cher.example";
    static const WCHAR back[] = L"xn--bcher-kva.example";
    static const WCHAR bad[] = L"a_b.\x5d0" L"a";
    const char *whats = "aun";
    int i, j, k;
    for (i = 0; i < (int)(sizeof(texts) / sizeof(*texts)); i++) all(0, texts[i]);
    for (i = 0; i < (int)(sizeof(flagged) / sizeof(*flagged)); i++)
        for (j = 0; j < (int)(sizeof(flags) / sizeof(*flags)); j++) all(flags[j], flagged[i]);
    /* Lengths, NULs and room. */
    for (k = 0; k < 3; k++) {
        char what = whats[k];
        const WCHAR *text = what == 'u' ? back : word;
        int n = (int)wcslen(text);
        one(what, 0, text, n + 1, -1, 1024);
        one(what, 0, text, n + 1, n + 1, 1024);
        one(what, 0, text, n, n, 0);
        one(what, 0, text, n, n, -2);
        one(what, 0, text, n + 1, -1, -2);
        one(what, 0, text, n, n, -3);
        for (i = 1; i <= n + 2; i++)
            if (i < 3 || i > n - 9) one(what, 0, text, n, n, i);
        one(what, 0, text, n, 0, 100);
        one(what, 0, text, n, -2, 100);
        one(what, 0, text, n, n, -1);
        one(what, 0, NULL, 0, 3, 100);
        one(what, 0, NULL, 0, -1, 100);
        one(what, 0, NULL, 0, 0, 100);
        one(what, 0, L"a\0b", 3, 3, 100);
        one(what, 0, L"ab\0", 3, 3, 100);
        one(what, 0, L"ab\0\0", 4, 4, 100);
        one(what, 0, L"ab.\0", 4, 4, 100);
        one(what, 0, L"", 1, -1, 100);
        one(what, 0, L"", 1, 1, 100);
        one(what, 0, L"a.b.\x301", 5, 5, 0);
        one(what, 0x100, text, n, n, 100);
        one(what, 0x100, NULL, 0, -5, -1);
        one(what, 0, bad, 6, 6, 1);
        one(what, 2, bad, 6, 6, 1);
        one(what, 2, bad, 6, 6, 0);
    }
    /* The buffer in the text's memory. */
    for (k = 0; k < 3; k++) {
        static WCHAR same[64];
        DWORD error;
        int result;
        wcscpy(same, whats[k] == 'u' ? back : word);
        SetLastError(MARK);
        result = call(whats[k], 0, same, -1, same, 64);
        error = GetLastError();
        printf("same %c = %d %lu ", whats[k], result, error);
        units(same, result);
        printf("\n");
    }
    long_cases();
}

static void rtl_idn(const char *name, RtlIdn function, ULONG flags, const WCHAR *source, int count, LONG length,
                    int room) {
    static WCHAR out[4096];
    LONG status, size = room < 0 ? (room == -2 ? 0 : 100) : room;
    DWORD error;
    int i;
    for (i = 0; i < 4096; i++) out[i] = 0x2A2A;
    SetLastError(MARK);
    status = function(flags, source, length, room < 0 ? NULL : out, &size);
    error = GetLastError();
    printf("%s %lX %ld %d ", name, flags, length, room);
    if (source) units(source, count);
    else printf("null");
    printf(" = %08lX %ld %lu", (unsigned long)status, size, error);
    if (room > 0) {
        printf(" ");
        units(out, status >= 0 && size > 0 && size < 4096 ? size : (room < 12 ? room : 12));
    }
    printf("\n");
}

static void rtl_norm(RtlNorm function, ULONG form, const WCHAR *source, int count, LONG length, int room) {
    static WCHAR out[4096];
    LONG status, size = room < 0 ? (room == -2 ? 0 : 100) : room;
    DWORD error;
    int i;
    for (i = 0; i < 4096; i++) out[i] = 0x2A2A;
    SetLastError(MARK);
    status = function(form, source, length, room < 0 ? NULL : out, &size);
    error = GetLastError();
    printf("norm %lX %ld %d ", form, length, room);
    if (source) units(source, count);
    else printf("null");
    printf(" = %08lX %ld %lu", (unsigned long)status, size, error);
    if (room > 0) {
        printf(" ");
        units(out, status >= 0 && size > 0 && size < 4096 ? size : (room < 12 ? room : 12));
    }
    printf("\n");
}

static void rtl_is(RtlIsNorm function, ULONG form, const WCHAR *source, int count, LONG length) {
    BOOLEAN answer = 0x55;
    LONG status;
    DWORD error;
    SetLastError(MARK);
    status = function(form, source, length, &answer);
    error = GetLastError();
    printf("is %lX %ld ", form, length);
    if (source) units(source, count);
    else printf("null");
    printf(" = %08lX %u %lu\n", (unsigned long)status, answer, error);
}

static void rtl(void) {
    HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
    RtlIdn ascii = (RtlIdn)GetProcAddress(ntdll, "RtlIdnToAscii");
    RtlIdn unicode = (RtlIdn)GetProcAddress(ntdll, "RtlIdnToUnicode");
    RtlIdn prep = (RtlIdn)GetProcAddress(ntdll, "RtlIdnToNameprepUnicode");
    RtlNorm norm = (RtlNorm)GetProcAddress(ntdll, "RtlNormalizeString");
    RtlIsNorm is = (RtlIsNorm)GetProcAddress(ntdll, "RtlIsNormalizedString");
    static const WCHAR word[] = L"B\xfc" L"cher.example";
    static const WCHAR back[] = L"xn--bcher-kva.example";
    static const WCHAR *bad[] = {
        L"a..b", L"xn--a", L"\x378", L"a_b", L"\x5d0" L"a", L"\xd800", L"a\x200d" L"b", L"-a", L"a.",
        L"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", L"", L"user@b\xfc" L"cher.de",
    };
    static const WCHAR *forms_text[] = {
        L"a", L"caf\xe9", L"cafe\x301", L"\xfb01\x2460", L"\x378", L"a\xd800" L"b", L"a\xffff", L"\x301\x323",
    };
    static const ULONG forms[] = {0, 1, 2, 3, 5, 6, 0x101, 0x102, 0x105, 0x106, 0x201, 0x10001};
    int i, j, k;
    printf("# present %d %d %d %d %d\n", !!ascii, !!unicode, !!prep, !!norm, !!is);
    for (k = 0; k < 3; k++) {
        const char *name = k == 0 ? "a" : k == 1 ? "u" : "n";
        RtlIdn f = k == 0 ? ascii : k == 1 ? unicode : prep;
        const WCHAR *text = k == 1 ? back : word;
        int n = (int)wcslen(text);
        rtl_idn(name, f, 0, text, n, n, 1024);
        rtl_idn(name, f, 0, text, n + 1, -1, 1024);
        rtl_idn(name, f, 0, text, n + 1, n + 1, 1024);
        rtl_idn(name, f, 0, text, n, n, 0);
        rtl_idn(name, f, 0, text, n, n, -2);
        rtl_idn(name, f, 0, text, n, n, -3);
        rtl_idn(name, f, 0, text, n + 1, -1, -2);
        rtl_idn(name, f, 0, text, n, n, 1);
        rtl_idn(name, f, 0, text, n, n, 10);
        rtl_idn(name, f, 0, text, n, n, n - 1);
        rtl_idn(name, f, 0, text, n, n, n);
        rtl_idn(name, f, 0, text, n, 0, 100);
        rtl_idn(name, f, 0, text, n, -2, 100);
        rtl_idn(name, f, 0, text, n, n, -1000);
        rtl_idn(name, f, 0, NULL, 0, 3, 100);
        rtl_idn(name, f, 0, NULL, 0, 0, 100);
        rtl_idn(name, f, 0x100, text, n, n, 100);
        rtl_idn(name, f, 0x10, NULL, 0, -5, 100);
        for (i = 0; i < (int)(sizeof(bad) / sizeof(*bad)); i++) {
            int m = (int)wcslen(bad[i]);
            rtl_idn(name, f, 0, bad[i], m, m, 100);
            rtl_idn(name, f, 2, bad[i], m, m, 100);
        }
        rtl_idn(name, f, 0, bad[0], 4, 4, 1);
    }
    for (i = 0; i < (int)(sizeof(forms_text) / sizeof(*forms_text)); i++) {
        const WCHAR *text = forms_text[i];
        int n = (int)wcslen(text);
        for (j = 0; j < (int)(sizeof(forms) / sizeof(*forms)); j++) {
            rtl_norm(norm, forms[j], text, n, n, 100);
            rtl_is(is, forms[j], text, n, n);
            rtl_norm(norm, forms[j], text, n, n, 0);
        }
    }
    for (j = 1; j <= 5; j += 4) {
        static const WCHAR *text = L"caf\xe9 \xfb01";
        int n = (int)wcslen(text);
        rtl_norm(norm, j, text, n + 1, -1, 100);
        rtl_norm(norm, j, text, n + 1, n + 1, 100);
        rtl_norm(norm, j, text, n, n, -2);
        rtl_norm(norm, j, text, n, n, -3);
        rtl_norm(norm, j, text, n + 1, -1, 0);
        rtl_norm(norm, j, text, n, n, 1);
        rtl_norm(norm, j, text, n, n, 4);
        rtl_norm(norm, j, text, n, n, n);
        rtl_norm(norm, j, text, n, 0, 100);
        rtl_norm(norm, j, text, n, -2, 100);
        rtl_norm(norm, j, text, n, n, -1000);
        rtl_norm(norm, j, NULL, 0, 3, 100);
        rtl_norm(norm, j, NULL, 0, 0, 100);
        rtl_is(is, j, text, n + 1, -1);
        rtl_is(is, j, text, n, 0);
        rtl_is(is, j, text, n, -2);
        rtl_is(is, j, NULL, 0, 3);
        rtl_is(is, j, NULL, 0, 0);
    }
}

static int encode(unsigned code, WCHAR *out) {
    if (code < 0x10000) {
        out[0] = (WCHAR)code;
        return 1;
    }
    out[0] = (WCHAR)(0xD800 + ((code - 0x10000) >> 10));
    out[1] = (WCHAR)(0xDC00 + (code & 0x3FF));
    return 2;
}

/* The outcome of one code point, run together with its neighbours'. */
typedef struct {
    const char *name;
    unsigned first, last;
    char what[200];
} Run;

static void flush(Run *run) {
    if (run->what[0]) printf("%s %X %X %s\n", run->name, run->first, run->last, run->what);
    run->what[0] = 0;
}

static void note(Run *run, unsigned code, const char *what) {
    if (run->what[0] && run->last + 1 == code && !strcmp(run->what, what)) {
        run->last = code;
        return;
    }
    flush(run);
    run->first = run->last = code;
    strcpy(run->what, what);
}

/* s: itself; dN: one code point N away; =units: that text ("=-": nothing
 * left); eN: that error. */
static void outcome(char *what, unsigned code, const WCHAR *out, int result, DWORD error) {
    int i, at;
    unsigned got = 0;
    if (result <= 0) {
        sprintf(what, "e%lu", error);
        return;
    }
    if (result == 1) got = out[0];
    if (result == 2 && out[0] >= 0xD800 && out[0] < 0xDC00)
        got = 0x10000 + ((out[0] - 0xD800) << 10) + (out[1] - 0xDC00);
    if (got) {
        if (got == code) strcpy(what, "s");
        else sprintf(what, "d%d", (int)got - (int)code);
        return;
    }
    at = sprintf(what, "=");
    for (i = 0; i < result && at < 180; i++) at += sprintf(what + at, "%s%X", i ? "," : "", (unsigned)out[i]);
}

static void map(void) {
    DWORD flags;
    for (flags = 0; flags < 2; flags++) {
        Run run = {flags ? "m1" : "m0"};
        unsigned code;
        for (code = 0; code <= 0x10FFFF; code++) {
            WCHAR text[4], out[256];
            char what[200];
            int n = encode(code, text), result;
            DWORD error;
            SetLastError(MARK);
            result = IdnToNameprepUnicode(flags, text, n, out, 256);
            error = GetLastError();
            outcome(what, code, out, result, error);
            note(&run, code, what);
        }
        flush(&run);
    }
}

/* Each code point that passes alone (IDN_ALLOW_UNASSIGNED) in "a?", "?a",
 * "H?H", "H?" and "H??" + "H" (H is U+05D0): a letter each, "." for pass,
 * "x" for ERROR_NO_UNICODE_TRANSLATION, "n" for ERROR_INVALID_NAME. */
static void context(void) {
    Run run = {"c"};
    unsigned code;
    for (code = 0; code <= 0x10FFFF; code++) {
        WCHAR text[8], out[256], one_[4];
        char what[16];
        int n = encode(code, one_), i, at = 0;
        if (IdnToNameprepUnicode(1, one_, n, out, 256) <= 0) continue;
        for (i = 0; i < 6; i++) {
            DWORD error;
            int length = 0, result;
            if (i == 0) text[length++] = 'a';
            if (i == 2 || i == 3 || i == 4) text[length++] = 0x5D0;
            if (i == 5) text[length++] = '1';
            length += encode(code, text + length);
            if (i == 1) text[length++] = 'a';
            if (i == 2) text[length++] = 0x5D0;
            if (i == 4) text[length++] = '1';
            SetLastError(MARK);
            result = IdnToNameprepUnicode(1, text, length, out, 256);
            error = GetLastError();
            what[at++] = result > 0 ? '.' : error == 1113 ? 'x' : error == 123 ? 'n' : '?';
        }
        what[at] = 0;
        note(&run, code, what);
    }
    flush(&run);
}

/* RFC 3492's encoding of a label of one code point. */
static int punycode_of(unsigned code, WCHAR *out) {
    const char *digits = "abcdefghijklmnopqrstuvwxyz0123456789";
    int n = 0, k, bias = 72;
    unsigned q = code - 128;
    out[n++] = 'x';
    out[n++] = 'n';
    out[n++] = '-';
    out[n++] = '-';
    for (k = 36;; k += 36) {
        unsigned t = k <= bias ? 1 : k >= bias + 26 ? 26 : k - bias;
        if (q < t) break;
        out[n++] = digits[t + (q - t) % (36 - t)];
        q = (q - t) / (36 - t);
    }
    out[n++] = digits[q];
    out[n] = 0;
    return n;
}

static void decode(void) {
    DWORD flags;
    for (flags = 0; flags < 2; flags++) {
        Run run = {flags ? "u1" : "u0"};
        unsigned code;
        for (code = 128; code <= 0x10FFFF; code++) {
            WCHAR text[32], out[256];
            char what[200];
            int n = punycode_of(code, text), result;
            DWORD error;
            SetLastError(MARK);
            result = IdnToUnicode(flags, text, n, out, 256);
            error = GetLastError();
            outcome(what, code, out, result, error);
            note(&run, code, what);
        }
        flush(&run);
    }
}

/* Where form N | 0x100 does not answer as N does, for each code point
 * alone: both returns and errors of NormalizeString. */
static void bit(void) {
    static const int forms[4] = {1, 2, 5, 6};
    int f;
    for (f = 0; f < 4; f++) {
        char name[8];
        Run run = {0};
        unsigned code;
        sprintf(name, "b%d", forms[f]);
        run.name = name;
        for (code = 0; code <= 0x10FFFF; code++) {
            WCHAR text[4], a[64], b[64];
            int n = encode(code, text), r, s;
            DWORD e, g;
            char what[64];
            SetLastError(MARK);
            r = NormalizeString((NORM_FORM)forms[f], text, n, a, 64);
            e = GetLastError();
            SetLastError(MARK);
            s = NormalizeString((NORM_FORM)(forms[f] | 0x100), text, n, b, 64);
            g = GetLastError();
            if (r == s && e == g && (r <= 0 || !memcmp(a, b, r * 2))) continue;
            sprintf(what, "%d,%lu/%d,%lu%s", r > 0 ? 1 : r, e, s > 0 ? 1 : s, g,
                    r > 0 && s > 0 ? "/other" : "");
            note(&run, code, what);
        }
        flush(&run);
    }
}

/* Each code point that fails alone (IDN_ALLOW_UNASSIGNED), between an a and
 * a b: removed ("=61,62"), mapped, or refused. */
static void inside(void) {
    Run run = {"i"};
    unsigned code;
    for (code = 0; code <= 0x10FFFF; code++) {
        WCHAR text[8], out[256], alone[4];
        char what[200];
        int n = encode(code, alone), length = 0, result;
        DWORD error;
        if (IdnToNameprepUnicode(1, alone, n, out, 256) > 0) continue;
        text[length++] = 'a';
        length += encode(code, text + length);
        text[length++] = 'b';
        SetLastError(MARK);
        result = IdnToNameprepUnicode(1, text, length, out, 256);
        error = GetLastError();
        if (result > 0) {
            int i, at = sprintf(what, "=");
            for (i = 0; i < result && at < 180; i++) at += sprintf(what + at, "%s%X", i ? "," : "", (unsigned)out[i]);
        } else
            sprintf(what, "e%lu", error);
        note(&run, code, what);
    }
    flush(&run);
}

/* "len WHAT FLAGS NAME LENGTH = RETURN ERROR": NAME repeated pieces. */
static void sized(char what, DWORD flags, const char *name, const WCHAR *text, int length) {
    static WCHAR out[4096];
    int result;
    DWORD error;
    SetLastError(MARK);
    result = call(what, flags, text, length, out, 4096);
    error = GetLastError();
    printf("len %c %lX %s %d = %d %lu\n", what, flags, name, length, result, error);
}

/* LABELS labels of EACH times FILL, with dots between. */
static int labels(WCHAR *at, int count, int each, WCHAR fill) {
    int i, j, n = 0;
    for (i = 0; i < count; i++) {
        if (i) at[n++] = '.';
        for (j = 0; j < each; j++) at[n++] = fill;
    }
    at[n] = 0;
    return n;
}

static void more(void) {
    static const WCHAR *plain[] = {
        L"\xfc-", L"-\xfc", L"\xfc_", L"\xfc b", L"a.\xfc!", L"\xfc.-a", L"\xfc.xn--zz", L"\xfc.XN--A",
        L"\xff58\xff4e--a", L"\xff58\xff4e--\xfc", L"e\xad\x301", L"\x1100\x1161", L"a\x323\x302",
        L"A\x30A.B", L"\xfc.EXAMPLE", L"a.\xfc\x3002", L"a\xff20" L"b", L"\xfc\x3002\x3002", L"\x3002\xfc",
    };
    static const DWORD std3[] = {0, 2};
    static const WCHAR *decoded[] = {
        L"XN--BCHER-KVA", L"xn--wba", L"xn--zg7c", L"xn---a", L"xn--", L"xn--a-", L"xn--zz", L"xn--99999999",
        L"xn--a", L"xn--example-", L"A.XN--WBA.b", L"xn--_-eha", L"xn---eha", L"xn----eha", L"xn--a b-eha",
        L"xn--e-xbb", L"xn--y7f", L"xn--14g", L"xn--a.b-", L"xn--kva.xn--wba", L"xn--ida..",
        L"xn--bcher-kva.", L"XN--MAANA-PTA", L"xn--Bcher-kva-", L"xn--11b2ezcw70k",
    };
    static const WCHAR *mail[] = {
        L"\xfc@\xfc@\xfc", L"a b@c", L"a@b@c", L"U@b\xfc.Com", L"\xfc@B.Com", L"b\xfc.de", L"B\xfc.DE",
        L"a\x3002" L"b@x\x3002y", L"\xd800@a", L"a\xffff@a", L"a\0@a", L"xl--a@b", L"XL--BCHER-KVA@x",
        L"xl--bcher-kva", L"xn--bcher-kva", L"xl--wba@b", L"xl--bcher-kva@b", L"xl--zz@b", L"xl--@b",
        L"xl--bcher-kva.xl--bcher-kva@b", L"a@xl--bcher-kva", L"\xfc@xn--zz", L"\xfc@a..b", L"\xfc@-a",
        L"-\xfc_@a", L"a@\xfc", L"a@b.", L"a.@b", L"xl--a-@b", L"xl--99999999@b", L"xl--ab-@b",
    };
    static const DWORD mail_flags[] = {4, 6, 0xC, 0};
    static WCHAR big[4096];
    static WCHAR out[4096];
    char name[64];
    int i, j, k, n;
    for (i = 0; i < (int)(sizeof(plain) / sizeof(*plain)); i++)
        for (j = 0; j < 2; j++) all(std3[j], plain[i]);
    for (i = 0; i < (int)(sizeof(decoded) / sizeof(*decoded)); i++) {
        n = (int)wcslen(decoded[i]);
        for (j = 0; j < 2; j++) {
            one('u', std3[j], decoded[i], n, n, 1024);
            one('u', std3[j] | 8, decoded[i], n, n, 1024);
        }
        one('a', 0, decoded[i], n, n, 1024);
    }
    for (i = 0; i < (int)(sizeof(mail) / sizeof(*mail)); i++) {
        n = (int)wcslen(mail[i]);
        for (j = 0; j < 4; j++) {
            one('a', mail_flags[j], mail[i], n, n, 1024);
            one('u', mail_flags[j], mail[i], n, n, 1024);
            one('n', mail_flags[j], mail[i], n, n, 1024);
        }
    }
    /* Removed characters make a long text a short name. */
    for (k = 60; k <= 1000; k += (k < 260 ? 49 : 120)) {
        big[0] = 'a';
        for (j = 0; j < k; j++) big[1 + j] = 0xAD;
        big[k + 1] = 'b';
        sized('a', 0, "soft", big, k + 2);
        sized('n', 0, "soft", big, k + 2);
    }
    /* Many short labels of one non-ASCII letter: xn--tda is 7 for 1. */
    for (k = 1; k <= 140; k += (k < 30 ? 1 : 5)) {
        n = labels(big, k, 1, 0xFC);
        sprintf(name, "umlaut-labels-%d", k);
        sized('a', 0, name, big, n);
        sized('n', 0, name, big, n);
        n = labels(out, k, 7, 'a');
        sprintf(name, "a-labels-%d", k);
        sized('a', 0, name, out, n);
    }
    /* Long local parts. */
    for (k = 10; k <= 1000; k += (k < 300 ? 29 : 100)) {
        for (j = 0; j < k; j++) big[j] = 'a';
        wcscpy(big + k, L"@b");
        sprintf(name, "local-a-%d", k);
        sized('a', 4, name, big, k + 2);
        sized('u', 4, name, big, k + 2);
        sized('n', 4, name, big, k + 2);
        for (j = 0; j < k; j++) big[j] = 0xFC;
        sprintf(name, "local-u-%d", k);
        sized('a', 4, name, big, k + 2);
        sized('n', 4, name, big, k + 2);
    }
    /* Local part and a domain near the limit. */
    for (k = 240; k <= 262; k++) {
        static WCHAR at[600];
        wcscpy(at, L"abcdefgh@");
        for (j = 0; j < k; j++) at[9 + j] = j % 50 == 49 ? '.' : 'a';
        at[9 + k] = 0;
        sprintf(name, "mail-domain-%d", k);
        sized('a', 4, name, at, 9 + k);
    }
    /* xn-- labels too long, and ones that decode to a long label. */
    for (k = 55; k <= 75; k += 2) {
        wcscpy(big, L"xn--");
        for (j = 4; j < k; j++) big[j] = 'a';
        sprintf(name, "xn-a-%d", k);
        sized('a', 0, name, big, k);
        sized('u', 0, name, big, k);
        sized('u', 8, name, big, k);
    }
    /* Flags beyond the measured in the Rtl functions. */
    {
        HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
        RtlIdn ascii = (RtlIdn)GetProcAddress(ntdll, "RtlIdnToAscii");
        RtlIdn unicode = (RtlIdn)GetProcAddress(ntdll, "RtlIdnToUnicode");
        static const WCHAR *text = L"b\xfc@b\xfc";
        static const ULONG flags[] = {1, 3, 4, 8, 0xC, 0x10};
        for (i = 0; i < 6; i++) {
            rtl_idn("a", ascii, flags[i], text, 5, 5, 100);
            rtl_idn("u", unicode, flags[i], L"xn--wba", 7, 7, 100);
        }
        for (k = 8; k <= 14; k++) {
            int at = 0;
            for (i = 0; i < k; i++) {
                for (j = 0; j < 20; j++) big[at++] = (WCHAR)(0x4E00 + 97 * j);
                big[at++] = '.';
            }
            big[--at] = 0;
            {
                LONG size = 4096;
                LONG status = ascii(0, big, at, out, &size);
                printf("rtlcjk %d = %08lX %ld\n", k, (unsigned long)status, size);
            }
        }
    }
}

int main(int argc, char **argv) {
    const char *section = argc > 1 ? argv[1] : "cases";
    if (!strcmp(section, "cases")) cases();
    else if (!strcmp(section, "rtl")) rtl();
    else if (!strcmp(section, "map")) map();
    else if (!strcmp(section, "context")) context();
    else if (!strcmp(section, "decode")) decode();
    else if (!strcmp(section, "bit")) bit();
    else if (!strcmp(section, "inside")) inside();
    else if (!strcmp(section, "more")) more();
    return 0;
}
